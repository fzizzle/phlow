//! Symphonia-backed decoding to interleaved f32, with gapless trimming (on by default in 0.6).

use crate::AudioError;
use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use symphonia::core::audio::GenericAudioBufferRef;
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::{Error as SymError, SeekErrorKind};
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType};
use symphonia::core::io::{MediaSource, MediaSourceStream};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::packet::Packet;
use symphonia::core::units::{TimeBase, Timestamp};

/// Consecutive undecodable packets after which `read` reports an error instead of skipping.
const MAX_BAD_PACKETS_IN_A_ROW: u32 = 3;

/// What a seek that is only a preview leaves of the song, so that it is not over while the
/// pointer still holds the rail.
pub const PREVIEW_CLEAR_MS: u64 = 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamSpec {
    pub rate: u32,
    pub channels: u16,
}

pub trait Decoder: Send {
    fn spec(&self) -> StreamSpec;
    fn duration_ms(&self) -> Option<u64>;
    /// Appends interleaved f32 frames to `out` and returns the frame count; 0 means end of stream.
    fn read(&mut self, out: &mut Vec<f32>) -> Result<usize, AudioError>;
    /// Seeks and returns the position actually reached, in milliseconds.
    fn seek(&mut self, ms: u64) -> Result<u64, AudioError>;
    /// Seeks like [`Self::seek`], but no closer to the last of the audio than
    /// [`PREVIEW_CLEAR_MS`], wherever the file says that is: the length of an MP3 without a
    /// Xing header is a guess. `end` is what [`Self::end_ms`] said of this file before, if it
    /// did; it saves looking for the end again.
    fn seek_preview(&mut self, ms: u64, end: Option<u64>) -> Result<u64, AudioError>;
    /// Where the audio ends, in milliseconds, once a preview has come within
    /// [`PREVIEW_CLEAR_MS`] of it: at once, or while reading on from a place before that. It is
    /// the end of a packet, so in a file that was cut off it can be up to one packet late.
    fn end_ms(&self) -> Option<u64>;
    /// True when the decoded length is exact: lossless audio, or lossy audio whose encoder delay
    /// and padding are known and trimmed. Joins between untrimmed files get a short declick.
    fn gapless(&self) -> bool {
        true
    }
}

fn map_err(e: SymError) -> AudioError {
    match e {
        SymError::IoError(e) => AudioError::Io(e),
        SymError::Unsupported(s) | SymError::LimitError(s) => AudioError::Unsupported(s.to_string()),
        SymError::DecodeError(s) => AudioError::Decode(s.to_string()),
        SymError::SeekError(k) => AudioError::Decode(format!("seek: {k:?}")),
        SymError::ResetRequired => AudioError::Unsupported("stream reset required".to_string()),
        other => AudioError::Decode(other.to_string()),
    }
}

struct SymphoniaDecoder {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track_id: u32,
    time_base: Option<TimeBase>,
    spec: StreamSpec,
    duration_ms: Option<u64>,
    /// Packets read before their turn, to see how much audio is left, and what stopped that.
    ahead: VecDeque<Result<Packet, AudioError>>,
    /// Frames to keep read ahead, so that the end shows before it is played. 0 once it did.
    lookout: u64,
    /// Where the audio ends.
    end_ms: Option<u64>,
    /// Frames still to discard after an accurate seek that landed before the target.
    skip_frames: u64,
    ended: bool,
    /// Frames delivered since open; zero at end of stream means the audio never decoded.
    delivered: u64,
    seeked: bool,
    gapless: bool,
}

/// Opens `path`, probing by content; the extension is only a hint.
pub fn open(path: &Path) -> Result<Box<dyn Decoder>, AudioError> {
    let file = File::open(path)?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    open_stream(mss, &hint)
}

/// Moves `mss` past the ID3v2 tags that it starts with. The probe does not know them: it looks
/// for a song byte by byte, gives up after 1 MiB, and could find one in the bytes of a cover.
/// What is damaged, or longer than the file, is left to the probe all the same.
fn skip_id3(mss: &mut MediaSourceStream<'_>) -> io::Result<()> {
    const HEADER: u64 = 10;
    loop {
        let start = mss.stream_position()?;
        let mut head = [0u8; HEADER as usize];
        let next = match mss.read_exact(&mut head) {
            // The size has seven bits in a byte. It counts neither the header nor the footer.
            Ok(()) if head.starts_with(b"ID3") && head[6..].iter().all(|b| b & 0x80 == 0) => {
                let size = head[6..].iter().fold(0, |n, b| n << 7 | *b as u64);
                let footer = if head[5] & 0x10 != 0 { HEADER } else { 0 };
                Some(start + HEADER + size + footer)
            }
            Ok(()) => None,
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => None,
            Err(e) => return Err(e),
        };
        match next.filter(|next| mss.byte_len().is_some_and(|len| *next < len)) {
            Some(next) => mss.seek(SeekFrom::Start(next))?,
            None => {
                mss.seek(SeekFrom::Start(start))?;
                return Ok(());
            }
        };
    }
}

fn open_stream(mut mss: MediaSourceStream<'static>, hint: &Hint) -> Result<Box<dyn Decoder>, AudioError> {
    skip_id3(&mut mss)?;
    let format = symphonia::default::get_probe()
        .probe(hint, mss, FormatOptions::default(), MetadataOptions::default())
        .map_err(map_err)?;

    let track = format
        .default_track(TrackType::Audio)
        .ok_or_else(|| AudioError::Unsupported("no audio track".into()))?;
    let params = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .ok_or_else(|| AudioError::Unsupported("no audio codec parameters".into()))?;
    let decoder = symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default()) // gapless defaults to on
        .map_err(map_err)?;

    let rate = params
        .sample_rate
        .filter(|&r| r > 0)
        .ok_or_else(|| AudioError::Unsupported("unknown sample rate".into()))?;
    let channels = params
        .channels
        .as_ref()
        .map(|c| c.count() as u16)
        .filter(|&c| c > 0)
        .ok_or_else(|| AudioError::Unsupported("unknown channel layout".into()))?;
    let time_base = track.time_base;
    let duration_ms = match (track.duration, time_base) {
        (Some(d), Some(tb)) => tb.calc_duration(d).map(|t| t.as_millis().max(0) as u64),
        _ => track.num_frames.map(|n| n * 1000 / rate as u64),
    };
    let track_id = track.id;
    // Lossy codecs with encoder priming only join exactly when the container states the delay.
    let primed = {
        use symphonia::core::codecs::audio::well_known::{CODEC_ID_AAC, CODEC_ID_MP1, CODEC_ID_MP2, CODEC_ID_MP3};
        [CODEC_ID_MP1, CODEC_ID_MP2, CODEC_ID_MP3, CODEC_ID_AAC].contains(&params.codec)
    };
    let gapless = !primed || track.delay.is_some();

    Ok(Box::new(SymphoniaDecoder {
        format,
        decoder,
        track_id,
        time_base,
        spec: StreamSpec { rate, channels },
        duration_ms,
        ahead: VecDeque::new(),
        lookout: 0,
        end_ms: None,
        skip_frames: 0,
        ended: false,
        delivered: 0,
        seeked: false,
        gapless,
    }))
}

impl SymphoniaDecoder {
    /// End of stream. A file that yielded under half of its declared length never decoded
    /// properly (corrupt or truncated audio), which is an error rather than a normal end.
    fn finish(&mut self) -> Result<usize, AudioError> {
        self.ended = true;
        if !self.seeked {
            let expected = self.duration_ms.map_or(0, |d| d * self.spec.rate as u64 / 1000);
            if self.delivered == 0 || self.delivered * 2 < expected {
                return Err(AudioError::Decode(format!(
                    "audio ended after {} of {expected} frames",
                    self.delivered
                )));
            }
        }
        Ok(0)
    }

    /// The next packet of the audio track; `None` at the end of the stream.
    fn next_packet(&mut self) -> Result<Option<Packet>, AudioError> {
        loop {
            return match self.format.next_packet() {
                Ok(Some(p)) if p.track_id != self.track_id => continue,
                Ok(p) => Ok(p),
                Err(SymError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => Ok(None),
                Err(e) => Err(map_err(e)),
            };
        }
    }

    /// Reads packets before their turn until [`Self::lookout`] frames are there to be played.
    /// If the audio ends before that, its end is known from then on.
    fn look_out(&mut self) {
        while self.lookout > 0 {
            let span = match (self.ahead.front(), self.ahead.back()) {
                (Some(Ok(first)), Some(Ok(last))) => self.end_of(last) - self.frame_at(first.pts),
                _ => 0,
            };
            if span >= (self.lookout + self.skip_frames) as i128 {
                return;
            }
            match self.next_packet() {
                Ok(Some(packet)) => self.ahead.push_back(Ok(packet)),
                Ok(None) => {
                    if let Some(Ok(last)) = self.ahead.back() {
                        self.end_ms = Some(self.to_ms(self.end_of(last)));
                    }
                    self.lookout = 0;
                }
                // What is broken shows in its turn.
                Err(e) => {
                    self.ahead.push_back(Err(e));
                    self.lookout = 0;
                }
            }
        }
    }

    /// True when at least one unskipped frame (or a read error) is buffered ahead.
    fn has_audio(&self) -> bool {
        match (self.ahead.front(), self.ahead.back()) {
            (_, Some(Err(_))) => true,
            (Some(Ok(first)), Some(Ok(last))) => {
                self.end_of(last) - self.frame_at(first.pts) > self.skip_frames as i128
            }
            _ => false,
        }
    }

    /// Reads the file from its start to find where the audio ends.
    fn measure(&mut self) -> Result<u64, AudioError> {
        self.seek(0)?;
        let mut end = 0;
        while let Some(packet) = self.next_packet()? {
            end = self.end_of(&packet);
        }
        Ok(self.to_ms(end))
    }

    /// The frame that has the timestamp `ts`.
    fn frame_at(&self, ts: Timestamp) -> i128 {
        match self.time_base {
            Some(tb) => {
                ts.get() as i128 * tb.numer.get() as i128 * self.spec.rate as i128 / tb.denom.get() as i128
            }
            None => ts.get() as i128,
        }
    }

    /// Frames in `packet`.
    fn packet_frames(&self, packet: &Packet) -> u64 {
        self.frame_at(Timestamp::new(packet.dur.get() as i64)).max(0) as u64
    }

    /// The frame after the last one of `packet`.
    fn end_of(&self, packet: &Packet) -> i128 {
        self.frame_at(packet.pts) + self.packet_frames(packet) as i128
    }

    fn to_ms(&self, frame: i128) -> u64 {
        (frame.max(0) * 1000 / self.spec.rate.max(1) as i128) as u64
    }
}

impl Decoder for SymphoniaDecoder {
    fn spec(&self) -> StreamSpec {
        self.spec
    }

    fn duration_ms(&self) -> Option<u64> {
        self.duration_ms
    }

    fn gapless(&self) -> bool {
        self.gapless
    }

    fn end_ms(&self) -> Option<u64> {
        self.end_ms
    }

    fn read(&mut self, out: &mut Vec<f32>) -> Result<usize, AudioError> {
        if self.ended {
            return Ok(0);
        }
        let ch = self.spec.channels as usize;
        let mut bad_in_a_row = 0u32;
        loop {
            self.look_out();
            let packet = match self.ahead.pop_front() {
                Some(p) => p?,
                None => match self.next_packet()? {
                    Some(p) => p,
                    None => return self.finish(),
                },
            };
            let buf = match self.decoder.decode(&packet) {
                Ok(b) => b,
                // An isolated corrupt packet is skipped; a run of them means the file is bad.
                Err(SymError::DecodeError(msg)) => {
                    bad_in_a_row += 1;
                    if bad_in_a_row >= MAX_BAD_PACKETS_IN_A_ROW {
                        return Err(AudioError::Decode(format!(
                            "{bad_in_a_row} undecodable packets in a row: {msg}"
                        )));
                    }
                    // Keep the position honest: a dropped packet still occupied time.
                    let lost = self.packet_frames(&packet);
                    self.skip_frames = self.skip_frames.saturating_sub(lost);
                    continue;
                }
                Err(e) => return Err(map_err(e)),
            };
            bad_in_a_row = 0;
            let mut frames = buf.frames();
            if frames == 0 {
                // Vorbis gives nothing for the first packet after a seek, which occupied time too.
                self.skip_frames = self.skip_frames.saturating_sub(self.packet_frames(&packet));
                continue;
            }
            let skip = (self.skip_frames as usize).min(frames);
            self.skip_frames -= skip as u64;
            if skip == frames {
                continue;
            }
            let old = out.len();
            out.resize(old + frames * ch, 0.0);
            copy_f32(&buf, &mut out[old..]);
            if skip > 0 {
                out.drain(old..old + skip * ch);
                frames -= skip;
            }
            self.delivered += frames as u64;
            return Ok(frames);
        }
    }

    fn seek(&mut self, ms: u64) -> Result<u64, AudioError> {
        let time = symphonia::core::units::Time::from_millis_u64(ms);
        self.ahead.clear();
        self.lookout = 0;
        let seeked = self
            .format
            .seek(SeekMode::Accurate, SeekTo::Time { time, track_id: Some(self.track_id) });
        let seeked = match seeked {
            Ok(s) => s,
            Err(SymError::SeekError(SeekErrorKind::OutOfRange)) => {
                // Past the end: land at the end, and the next read reports end of stream.
                self.decoder.reset();
                self.ended = true;
                self.seeked = true;
                self.skip_frames = 0;
                return Ok(self.duration_ms.map_or(ms, |d| d.min(ms)));
            }
            Err(e) => return Err(map_err(e)),
        };
        self.decoder.reset();
        self.ended = false;
        self.seeked = true;

        let actual = self.frame_at(seeked.actual_ts).max(0);
        let required = self.frame_at(seeked.required_ts).max(0);
        // Decode and discard the gap so the position we report is the position we deliver.
        self.skip_frames = (required - actual).max(0) as u64;
        Ok(self.to_ms(actual + self.skip_frames as i128))
    }

    fn seek_preview(&mut self, ms: u64, end: Option<u64>) -> Result<u64, AudioError> {
        self.end_ms = end.or(self.end_ms);
        if let Some(remembered) = self.end_ms {
            let target = ms.min(remembered.saturating_sub(PREVIEW_CLEAR_MS));
            let at = self.seek(target)?;
            if !self.ended {
                self.lookout = self.spec.rate as u64 * PREVIEW_CLEAR_MS / 1000;
                self.look_out();
            }
            if !self.has_audio() {
                // Remembered end was past the real audio: forget it and measure once.
                let measured = self.measure()?;
                self.end_ms = Some(measured);
                return self.seek(ms.min(measured.saturating_sub(PREVIEW_CLEAR_MS)));
            }
            let actual_end = self.end_ms.unwrap_or(remembered);
            let clamped = ms.min(actual_end.saturating_sub(PREVIEW_CLEAR_MS));
            if clamped < target {
                return self.seek(clamped);
            }
            return Ok(at);
        }
        let at = self.seek(ms)?;
        if !self.ended {
            self.lookout = self.spec.rate as u64 * PREVIEW_CLEAR_MS / 1000;
            self.look_out();
        }
        if !self.has_audio() {
            // Nothing is there: that is past the end, however far.
            self.end_ms = Some(self.measure()?);
        }
        let Some(end) = self.end_ms else {
            return Ok(at);
        };
        self.seek(ms.min(end.saturating_sub(PREVIEW_CLEAR_MS)))
    }
}

fn copy_f32(buf: &GenericAudioBufferRef<'_>, dst: &mut [f32]) {
    buf.copy_to_slice_interleaved::<f32, _>(dst);
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FailingWav {
        bytes: Vec<u8>,
        pos: usize,
        fail_at: usize,
    }

    impl FailingWav {
        fn new(duration_ms: u32, fail_at_ms: u32) -> Self {
            let rate = 8_000u32;
            let frames = rate * duration_ms / 1_000;
            let data_len = frames * 2;
            let mut bytes = Vec::with_capacity(44 + data_len as usize);
            bytes.extend_from_slice(b"RIFF");
            bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
            bytes.extend_from_slice(b"WAVEfmt ");
            bytes.extend_from_slice(&16u32.to_le_bytes());
            bytes.extend_from_slice(&1u16.to_le_bytes());
            bytes.extend_from_slice(&1u16.to_le_bytes());
            bytes.extend_from_slice(&rate.to_le_bytes());
            bytes.extend_from_slice(&(rate * 2).to_le_bytes());
            bytes.extend_from_slice(&2u16.to_le_bytes());
            bytes.extend_from_slice(&16u16.to_le_bytes());
            bytes.extend_from_slice(b"data");
            bytes.extend_from_slice(&data_len.to_le_bytes());
            for i in 0..frames {
                let v = (0.5 * (i as f32 * 0.3).sin() * 32_000.0) as i16;
                bytes.extend_from_slice(&v.to_le_bytes());
            }
            let fail_at = 44 + (fail_at_ms as usize) * 16;
            Self { bytes, pos: 0, fail_at }
        }
    }

    impl Read for FailingWav {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.pos >= self.fail_at {
                return Err(io::Error::other("simulated disk read error"));
            }
            let avail = (self.fail_at - self.pos).min(self.bytes.len().saturating_sub(self.pos));
            let n = buf.len().min(avail);
            buf[..n].copy_from_slice(&self.bytes[self.pos..self.pos + n]);
            self.pos += n;
            Ok(n)
        }
    }

    impl Seek for FailingWav {
        fn seek(&mut self, style: SeekFrom) -> io::Result<u64> {
            let next: i64 = match style {
                SeekFrom::Start(n) => n as i64,
                SeekFrom::End(n) => self.bytes.len() as i64 + n,
                SeekFrom::Current(n) => self.pos as i64 + n,
            };
            if next < 0 {
                return Err(io::Error::new(io::ErrorKind::InvalidInput, "negative seek"));
            }
            self.pos = next as usize;
            Ok(self.pos as u64)
        }
    }

    impl MediaSource for FailingWav {
        fn is_seekable(&self) -> bool {
            true
        }

        fn byte_len(&self) -> Option<u64> {
            Some(self.bytes.len() as u64)
        }
    }

    #[test]
    fn seek_preview_with_read_error_in_lookahead_keeps_good_audio() {
        for remembered in [None, Some(4_000)] {
            let src = FailingWav::new(4_000, 2_000);
            let mss = MediaSourceStream::new(Box::new(src), Default::default());
            let mut hint = Hint::new();
            hint.with_extension("wav");
            let mut dec = open_stream(mss, &hint).unwrap();

            // 500 ms before the read error: look-ahead reads good packets, then hits the error.
            let at = dec
                .seek_preview(1_500, remembered)
                .unwrap_or_else(|e| panic!("remembered={remembered:?}: preview failed on look-ahead error: {e}"));
            assert_eq!(at, 1_500, "remembered={remembered:?}");

            // Good audio before the error still decodes, then the read error surfaces in its turn.
            let mut out = Vec::new();
            let mut total_frames = 0usize;
            let mut err = None;
            for _ in 0..32 {
                match dec.read(&mut out) {
                    Ok(0) => break,
                    Ok(n) => total_frames += n,
                    Err(e) => {
                        err = Some(e);
                        break;
                    }
                }
            }
            assert!(total_frames > 0, "remembered={remembered:?}: lost good audio before error");
            assert!(err.is_some(), "remembered={remembered:?}: error must still surface in its turn");
        }
    }
}
