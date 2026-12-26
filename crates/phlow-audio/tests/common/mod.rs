//! Test support: a stepped memory sink driven frame by frame, fixtures and reference PCM.
//! Nothing here opens an output device.
#![allow(dead_code)]

use crossbeam_channel::Receiver;
use phlow_audio::testing::{StepControl, StepSink};
use phlow_audio::{AudioCmd, AudioEvent, AudioHandle, PlaybackStatus, QueueItem, QueueKey, StreamSpec, Timing, open, spawn_with};
use phlow_library::TrackId;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const WAIT: Duration = Duration::from_secs(10);
pub const ALPHA: [&str; 3] = ["Alpha/Fixture One/01.mp3", "Alpha/Fixture One/02.mp3", "Alpha/Fixture One/03.mp3"];
pub const ALPHA_FRAMES: u64 = 44_100;

pub fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

pub fn fx(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../phlow-library/tests/fixtures/lib").join(rel)
}

/// Decodes a whole file to interleaved f32, exactly as the engine's decoder delivers it.
pub fn decode_all(path: &Path) -> (StreamSpec, Vec<f32>) {
    let mut d = open(path).unwrap();
    let mut out = Vec::new();
    while d.read(&mut out).unwrap() > 0 {}
    (d.spec(), out)
}

/// The three Alpha fixtures, each decoded on its own, concatenated.
pub fn reference() -> Vec<f32> {
    reference_of(&ALPHA.map(fx))
}

pub fn reference_of(paths: &[PathBuf]) -> Vec<f32> {
    paths.iter().flat_map(|p| decode_all(p).1).collect()
}

/// Writes a 16-bit PCM WAV whose sample for (frame, channel) comes from `f`.
pub fn write_wav(path: &Path, rate: u32, channels: u16, frames: u32, f: impl Fn(u32, u16) -> f32) {
    let data_len = frames * channels as u32 * 2;
    let mut b = Vec::with_capacity(44 + data_len as usize);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&channels.to_le_bytes());
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * channels as u32 * 2).to_le_bytes());
    b.extend_from_slice(&(channels * 2).to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    for i in 0..frames {
        for c in 0..channels {
            let v = (f(i, c).clamp(-1.0, 1.0) * 32_000.0) as i16;
            b.extend_from_slice(&v.to_le_bytes());
        }
    }
    std::fs::write(path, b).unwrap();
}

/// A 44.1 kHz mono WAV whose header declares one second of audio but which carries none: it
/// opens, then its first read fails.
pub fn header_only_wav(dir: &Path, name: &str) -> PathBuf {
    let p = dir.join(name);
    write_wav(&p, 44_100, 1, 44_100, |_, _| 0.0);
    let bytes = std::fs::read(&p).unwrap();
    std::fs::write(&p, &bytes[..44]).unwrap();
    p
}

/// A short 44.1 kHz mono sine WAV of `frames` frames.
pub fn short_wav(dir: &Path, name: &str, frames: u32) -> PathBuf {
    let p = dir.join(name);
    write_wav(&p, 44_100, 1, frames, |i, _| 0.3 * (i as f32 * 0.05).sin());
    p
}

/// A mono sine WAV of `secs` seconds at 8 kHz.
pub fn long_wav(dir: &Path, name: &str, hz: f32, secs: u32) -> PathBuf {
    let p = dir.join(name);
    write_wav(&p, 8_000, 1, 8_000 * secs, |i, _| 0.5 * (i as f32 * hz * std::f32::consts::TAU / 8_000.0).sin());
    p
}

/// Encodes a sine to MP3 without a Xing/LAME header, so the decoder cannot trim its delay and
/// padding. None if ffmpeg with libmp3lame is unavailable.
pub fn untrimmed_mp3(dir: &Path, name: &str, hz: u32) -> Option<PathBuf> {
    let out = dir.join(name);
    let src = format!("sine=frequency={hz}:sample_rate=44100,atrim=end_sample=22050");
    let status = Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", &src])
        .args(["-ac", "1", "-c:a", "libmp3lame", "-b:a", "128k", "-write_xing", "0"])
        .arg(&out)
        .status()
        .ok()?;
    status.success().then_some(out)
}

/// An MP3 of changing bit rate without a Xing header: three seconds, then three
/// at twice the rate. The decoder guesses the length from the first frames: nine seconds.
pub fn overstated_mp3(dir: &Path, name: &str) -> Option<PathBuf> {
    let mut whole = Vec::new();
    for rate in ["96k", "192k"] {
        let part = dir.join(format!("{rate}-{name}"));
        let status = Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=44100:duration=3"])
            .args(["-ac", "1", "-c:a", "libmp3lame", "-b:a", rate, "-write_xing", "0", "-id3v2_version", "0"])
            .arg(&part)
            .status()
            .ok()?;
        if !status.success() {
            return None;
        }
        whole.extend(std::fs::read(&part).unwrap());
    }
    let out = dir.join(name);
    std::fs::write(&out, whole).unwrap();
    Some(out)
}

/// A mono sine WAV of `real` milliseconds at 8 kHz whose header says `stated`, like a file
/// that was cut off.
pub fn overstated_wav(dir: &Path, name: &str, real: u32, stated: u32) -> PathBuf {
    let p = dir.join(name);
    write_wav(&p, 8_000, 1, 8 * stated, |i, _| 0.5 * (i as f32 * 0.3).sin());
    let bytes = std::fs::read(&p).unwrap();
    std::fs::write(&p, &bytes[..44 + 16 * real as usize]).unwrap();
    p
}

pub fn ffmpeg_or_skip<T>(v: Option<T>) -> Option<T> {
    if v.is_none() {
        if std::env::var("PHLOW_SKIP_FFMPEG").as_deref() == Ok("1") {
            eprintln!("skipped: PHLOW_SKIP_FFMPEG=1 and ffmpeg is absent or cannot encode with libmp3lame");
            return None;
        }
        panic!("ffmpeg with libmp3lame is required; set PHLOW_SKIP_FFMPEG=1 to skip");
    }
    v
}

pub fn frames_to_duration(frames: u64, rate: u32) -> Duration {
    Duration::from_nanos((frames as u128 * 1_000_000_000 / rate as u128) as u64)
}

/// The engine on a stepped memory sink at unity gain. Occurrence numbers are the order in
/// which the rig handed out queue keys, starting at zero.
pub struct Rig {
    pub h: AudioHandle,
    pub rx: Receiver<AudioEvent>,
    pub ctl: StepControl,
    pub keys: Vec<QueueKey>,
    pub events: Vec<AudioEvent>,
}

pub fn rig(force_mute: bool) -> Rig {
    rig_with(force_mute, Timing::default())
}

/// A rig with shortened pause-hold or status timings.
pub fn rig_with(force_mute: bool, timing: Timing) -> Rig {
    let (sink, ctl) = StepSink::new();
    let (h, rx) = spawn_with(Box::new(sink), force_mute, timing);
    let mut r = Rig { h, rx, ctl, keys: Vec::new(), events: Vec::new() };
    r.send(AudioCmd::SetVolume(1.0));
    r.send(AudioCmd::SetMuted(false));
    r
}

impl Rig {
    pub fn items(&mut self, paths: &[PathBuf]) -> Vec<QueueItem> {
        paths
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let it = self.h.keys().item(TrackId(i as i64 + 1), Arc::from(p.as_path()));
                self.keys.push(it.key);
                it
            })
            .collect()
    }

    pub fn queue(&mut self, paths: &[PathBuf], start: usize, play: bool) {
        let items = self.items(paths);
        self.send(AudioCmd::Replace { items, start, play });
    }

    pub fn play_alpha(&mut self) {
        self.queue(&ALPHA.map(fx), 0, true);
    }

    /// Lets the sink consume exactly `n` media frames, then waits for the engine to see them.
    pub fn consume(&mut self, n: u64) {
        self.ctl.consume(n, WAIT).unwrap();
        self.sync();
    }

    pub fn send(&mut self, c: AudioCmd) {
        self.h.send(c);
        self.sync();
    }

    /// Waits until the engine has handled every command sent so far and the clock as it stands.
    pub fn sync(&mut self) {
        assert!(self.h.sync(WAIT), "engine did not acknowledge in time");
        self.drain();
    }

    pub fn drain(&mut self) {
        while let Ok(e) = self.rx.try_recv() {
            self.events.push(e);
        }
    }

    pub fn occurrence(&self, k: QueueKey) -> usize {
        self.keys.iter().position(|x| *x == k).expect("unknown key")
    }

    pub fn starts(&self) -> Vec<(usize, u64)> {
        self.events
            .iter()
            .filter_map(|e| match e {
                AudioEvent::TrackStarted { key, first_frame, .. } => Some((self.occurrence(*key), *first_frame)),
                _ => None,
            })
            .collect()
    }

    pub fn errors(&self) -> Vec<usize> {
        self.events
            .iter()
            .filter_map(|e| match e {
                AudioEvent::Error { key, .. } => Some(self.occurrence(*key)),
                _ => None,
            })
            .collect()
    }

    pub fn statuses(&self) -> Vec<PlaybackStatus> {
        self.events
            .iter()
            .filter_map(|e| match e {
                AudioEvent::Status(s) => Some(s.clone()),
                _ => None,
            })
            .collect()
    }

    pub fn last_status(&self) -> PlaybackStatus {
        self.statuses().pop().expect("no status yet")
    }

    pub fn samples(&self) -> Vec<f32> {
        self.ctl.samples().to_vec()
    }

    /// Waits for the engine to report that playback stopped.
    pub fn wait_stopped(&mut self) -> PlaybackStatus {
        self.sync();
        let deadline = Instant::now() + WAIT;
        loop {
            let s = self.last_status();
            if !s.playing {
                return s;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            match self.rx.recv_timeout(left) {
                Ok(e) => self.events.push(e),
                Err(_) => panic!("playback did not stop; last status {s:?}"),
            }
        }
    }

    /// Waits until the ring holds audio from occurrence `n` of the Alpha album.
    pub fn wait_staged(&mut self, n: u64) {
        assert!(self.ctl.wait_buffered(n * ALPHA_FRAMES + 1, WAIT), "occurrence {n} was never buffered");
        self.sync();
    }

    pub fn remove_and_wait(&mut self, occurrence: usize) {
        let k = self.keys[occurrence];
        self.send(AudioCmd::Remove(k));
    }

    /// Waits for an event matching `f`, searching what arrived already first.
    pub fn wait_for(&mut self, f: impl Fn(&AudioEvent) -> bool) -> AudioEvent {
        self.drain();
        if let Some(e) = self.events.iter().find(|e| f(e)) {
            return e.clone();
        }
        let deadline = Instant::now() + WAIT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let e = self.rx.recv_timeout(left).expect("event did not arrive");
            self.events.push(e.clone());
            if f(&e) {
                return e;
            }
        }
    }
}

/// Collects events from `rx` until `f` matches or the wait runs out.
pub fn wait_event(rx: &Receiver<AudioEvent>, wait: Duration, f: impl Fn(&AudioEvent) -> bool) -> Vec<AudioEvent> {
    let deadline = Instant::now() + wait;
    let mut seen = Vec::new();
    while let Ok(e) = rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        let hit = f(&e);
        seen.push(e);
        if hit {
            break;
        }
    }
    seen
}
