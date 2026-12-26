use phlow_audio::{Decoder, open};
use std::path::{Path, PathBuf};
use std::process::Command;

fn fx(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../phlow-library/tests/fixtures/lib").join(rel)
}

fn read_all_frames(d: &mut dyn Decoder) -> usize {
    read_all(d).0
}

/// Returns (frames, samples).
fn read_all(d: &mut dyn Decoder) -> (usize, Vec<f32>) {
    let ch = d.spec().channels as usize;
    let mut buf = Vec::new();
    let mut frames = 0;
    loop {
        let n = d.read(&mut buf).unwrap();
        if n == 0 {
            break;
        }
        frames += n;
    }
    assert_eq!(buf.len(), frames * ch);
    (frames, buf)
}

#[test]
fn mp3_with_lame_header_decodes_to_exact_length() {
    let mut d = open(&fx("Alpha/Fixture One/01.mp3")).unwrap();
    assert_eq!(d.spec().rate, 44_100);
    assert_eq!(d.duration_ms(), Some(1000));
    assert_eq!(read_all_frames(&mut *d), 44_100);
}

#[test]
fn flac_decodes() {
    let mut d = open(&fx("Beta/Two CD1/01.flac")).unwrap();
    assert_eq!(read_all_frames(&mut *d), 48_000);
    assert_eq!(d.duration_ms(), Some(1000));
}

#[test]
fn probe_is_by_content() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("misnamed.flac");
    std::fs::copy(fx("Alpha/Fixture One/01.mp3"), &p).unwrap();
    assert_eq!(open(&p).unwrap().spec().rate, 44_100);
}

#[test]
fn broken_file_errors() {
    assert!(open(&fx("Loose/broken.mp3")).is_err());
}

#[test]
fn missing_file_errors() {
    assert!(open(&fx("Loose/does-not-exist.mp3")).is_err());
}

#[test]
fn seek_lands_near_target() {
    let mut d = open(&fx("Beta/Two CD1/01.flac")).unwrap();
    let at = d.seek(500).unwrap();
    assert!((480..=520).contains(&at), "landed at {at}");
}

#[test]
fn seek_reports_truthfully() {
    let mut d = open(&fx("Beta/Two CD1/01.flac")).unwrap();
    let at = d.seek(500).unwrap();
    let frames = read_all_frames(&mut *d) as i64;
    let expect = 48_000 - (at as i64) * 48;
    assert!((frames - expect).abs() <= 48, "read {frames} frames, expected {expect} after landing at {at} ms");
}

#[test]
fn seek_on_mp3_reports_truthfully() {
    let mut d = open(&fx("Alpha/Fixture One/01.mp3")).unwrap();
    let at = d.seek(500).unwrap();
    let frames = read_all_frames(&mut *d) as i64;
    let expect = 44_100 - (at as i64) * 44_100 / 1000;
    assert!((frames - expect).abs() <= 44, "read {frames} frames, expected {expect} after landing at {at} ms");
}

/// Encode a 30,000-sample sine to MP3 with ffmpeg (LAME + Xing header). None if ffmpeg is absent.
fn synth_mp3(dir: &Path, samples: u32) -> Option<PathBuf> {
    let out = dir.join("synth.mp3");
    let src = format!("sine=frequency=1000:sample_rate=44100,atrim=end_sample={samples}");
    let status = Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", &src])
        .args(["-ac", "1", "-c:a", "libmp3lame", "-b:a", "128k", "-write_xing", "1"])
        .arg(&out)
        .status()
        .ok()?;
    status.success().then_some(out)
}

#[test]
fn synthetic_mp3_trims_delay_and_padding() {
    let tmp = tempfile::tempdir().unwrap();
    let Some(p) = synth_mp3(tmp.path(), 30_000) else {
        if std::env::var("PHLOW_SKIP_FFMPEG").as_deref() == Ok("1") {
            eprintln!("skipped: PHLOW_SKIP_FFMPEG=1 and ffmpeg is absent or cannot encode with libmp3lame");
            return;
        }
        panic!("ffmpeg with libmp3lame is required for the gapless test; set PHLOW_SKIP_FFMPEG=1 to skip it");
    };
    let mut d = open(&p).unwrap();
    let (frames, samples) = read_all(&mut *d);
    assert_eq!(frames, 30_000);
    // A sine at phase 0 is near zero for its first samples but must be audible within one period
    // (44.1 kHz / 1 kHz = 44 frames) plus a small allowance for the MP3 filterbank ramp.
    let ch = d.spec().channels as usize;
    let first = (0..frames).find(|i| samples[i * ch].abs() > 0.05).expect("silent file");
    assert!(first < 64, "first audible frame at {first}: encoder delay was not trimmed");
    let tail_start = (frames - 64) * ch;
    assert!(samples[tail_start..].iter().any(|s| s.abs() > 0.01), "last 64 frames are silent: tail was not kept");
}

#[test]
fn undecodable_audio_is_an_error_not_end_of_stream() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("corrupt.mp3");
    let mut bytes = std::fs::read(fx("Alpha/Fixture One/01.mp3")).unwrap();
    for (i, b) in bytes.iter_mut().enumerate().skip(3400) {
        *b = (i as u32).wrapping_mul(2654435761).to_le_bytes()[3];
    }
    std::fs::write(&p, bytes).unwrap();
    let mut d = match open(&p) {
        Ok(d) => d,
        Err(e) => panic!("open should succeed with a valid header: {e}"),
    };
    let mut buf = Vec::new();
    let mut result = Ok(0);
    for _ in 0..10_000 {
        result = d.read(&mut buf);
        match result {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
    }
    assert!(result.is_err(), "corrupt audio ended as a normal end of stream: {result:?}");
}

#[test]
fn seek_past_end_lands_at_end() {
    for rel in ["Beta/Two CD1/01.flac", "Alpha/Fixture One/01.mp3"] {
        let mut d = open(&fx(rel)).unwrap();
        let dur = d.duration_ms().unwrap();
        let at = d.seek(dur + 60_000).unwrap();
        assert!(at <= dur && at + 100 >= dur, "{rel}: landed at {at} of {dur}");
        let mut buf = Vec::new();
        assert_eq!(d.read(&mut buf).unwrap(), 0, "{rel}: read after end seek");
        // and the decoder still works after seeking back
        d.seek(0).unwrap();
        assert!(d.read(&mut buf).unwrap() > 0);
    }
}

#[test]
fn seek_preview_forgets_a_stale_remembered_end_and_remeasures_once() {
    let dir = tempfile::tempdir().unwrap();
    // 1. Cut WAV: header claims 60 s, file actually holds 5,760 ms (40 * 144 ms at 8 kHz).
    let wav = dir.path().join("cut.wav");
    {
        let rate = 8_000u32;
        let stated_frames = rate * 60;
        let data_len = stated_frames * 2;
        let mut b = Vec::with_capacity(44 + 16 * 5_760);
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + data_len).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&rate.to_le_bytes());
        b.extend_from_slice(&(rate * 2).to_le_bytes());
        b.extend_from_slice(&2u16.to_le_bytes());
        b.extend_from_slice(&16u16.to_le_bytes());
        b.extend_from_slice(b"data");
        b.extend_from_slice(&data_len.to_le_bytes());
        for i in 0..(8 * 5_760) {
            let v = (0.5 * (i as f32 * 0.3).sin() * 32_000.0) as i16;
            b.extend_from_slice(&v.to_le_bytes());
        }
        std::fs::write(&wav, &b).unwrap();
    }
    let mut d = open(&wav).unwrap();
    let at = d.seek_preview(50_000, Some(60_000)).unwrap();
    assert_eq!(at, 4_760, "stale remembered end must not leave seek past EOF");
    assert_eq!(d.end_ms(), Some(5_760));
    let mut buf = Vec::new();
    assert!(d.read(&mut buf).unwrap() > 0, "must decode audio after remeasuring");

    // 2. Normal 1 s FLAC with a stale remembered end of 60 s (OutOfRange seek).
    let mut d = open(&fx("Beta/Two CD1/01.flac")).unwrap();
    let at = d.seek_preview(50_000, Some(60_000)).unwrap();
    assert_eq!(at, 0);
    assert_eq!(d.end_ms(), Some(1_000));
    buf.clear();
    assert!(d.read(&mut buf).unwrap() > 0);

    // 3. Header-only WAV (0 audio frames): forgets stale end, measures once to 0, does not loop.
    let empty = dir.path().join("empty.wav");
    let full = std::fs::read(&wav).unwrap();
    std::fs::write(&empty, &full[..44]).unwrap();
    let mut d = open(&empty).unwrap();
    let at = d.seek_preview(50_000, Some(60_000)).unwrap();
    assert_eq!(at, 0);
    assert_eq!(d.end_ms(), Some(0));
}

/// An ID3v2.4 tag that says it holds `body`, with the footer that the flag announces.
fn id3(body: &[u8], footer: bool) -> Vec<u8> {
    let n = body.len() as u32;
    let size = [n >> 21 & 0x7f, n >> 14 & 0x7f, n >> 7 & 0x7f, n & 0x7f].map(|b| b as u8);
    let mut tag = Vec::with_capacity(body.len() + 20);
    for mark in [b"ID3", b"3DI"].into_iter().take(1 + footer as usize) {
        if mark == b"3DI" {
            tag.extend_from_slice(body);
        }
        tag.extend_from_slice(mark);
        tag.extend_from_slice(&[4, 0, if footer { 0x10 } else { 0 }]);
        tag.extend_from_slice(&size);
    }
    if !footer {
        tag.extend_from_slice(body);
    }
    tag
}

/// `song` as raw MPEG frames, without the tag that its file begins with.
fn without_tag(song: &Path) -> Vec<u8> {
    let bytes = std::fs::read(song).unwrap();
    if !bytes.starts_with(b"ID3") {
        return bytes;
    }
    let size = bytes[6..10].iter().fold(0usize, |n, b| n << 7 | *b as usize);
    bytes[10 + size..].to_vec()
}

#[test]
fn an_mp3_plays_whatever_the_size_of_its_tags() {
    let tmp = tempfile::tempdir().unwrap();
    let frames = without_tag(&fx("Alpha/Fixture One/01.mp3"));
    let other = without_tag(&fx("Alpha/Fixture One/02.mp3"));
    let plain = tmp.path().join("plain.mp3");
    std::fs::write(&plain, &frames).unwrap();
    let (_, want) = read_all(&mut *open(&plain).unwrap());
    assert_eq!(want.len(), 44_100);

    let big = vec![0x55; 3 << 20];
    for (name, tags) in [
        ("over 1 MiB", id3(&big, false)),
        ("over 1 MiB with a footer", id3(&big, true)),
        ("two of them", [id3(&big, false), id3(&big, true)].concat()),
        ("a cover that looks like a song", id3(&other, false)),
        ("an empty one", id3(&[], false)),
    ] {
        let p = tmp.path().join("tagged.mp3");
        std::fs::write(&p, [&tags[..], &frames[..]].concat()).unwrap();
        let mut d = open(&p).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(d.duration_ms(), Some(1000), "{name}");
        assert!(read_all(&mut *d).1 == want, "{name}: other audio than without the tag");
        assert_eq!(d.seek(500).unwrap(), 500, "{name}");
        assert_eq!(read_all_frames(&mut *d), 22_050, "{name}");
    }
}

#[test]
fn an_mp3_with_a_damaged_tag_plays_as_before() {
    let tmp = tempfile::tempdir().unwrap();
    let frames = without_tag(&fx("Alpha/Fixture One/01.mp3"));
    let whole = id3(&[0x55; 300], false);
    let mut endless = whole.clone();
    endless[6..10].copy_from_slice(&[0x7f; 4]);
    let mut no_size = whole.clone();
    no_size[6..10].copy_from_slice(&[0, 0, 0x81, 0xff]);
    for (name, tag) in [("longer than the file", endless), ("a size that is none", no_size)] {
        let p = tmp.path().join("damaged.mp3");
        std::fs::write(&p, [&tag[..], &frames[..]].concat()).unwrap();
        let mut d = open(&p).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(read_all_frames(&mut *d), 44_100, "{name}");
    }
    // A file that is a tag and nothing more, or the start of one, is an error and no panic.
    for (name, bytes) in [("only a tag", whole.clone()), ("half a header", whole[..6].to_vec())] {
        let p = tmp.path().join("no-song.mp3");
        std::fs::write(&p, bytes).unwrap();
        assert!(open(&p).is_err(), "{name}");
    }
}

/// Two seconds of a tone in Vorbis, in an Ogg file, and whether libvorbis made it. None if
/// ffmpeg cannot do it.
fn synth_ogg(dir: &Path, name: &str) -> Option<(PathBuf, bool)> {
    // The ffmpeg of Homebrew has no libvorbis, only an encoder of its own.
    let own = || synth_ogg_with(dir, name, "vorbis").map(|p| (p, false));
    synth_ogg_with(dir, name, "libvorbis").map(|p| (p, true)).or_else(own)
}

fn synth_ogg_with(dir: &Path, name: &str, codec: &str) -> Option<PathBuf> {
    let out = dir.join(name);
    let status = Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", "sine=frequency=1000:sample_rate=48000:duration=2"])
        .args(["-ac", "2", "-c:a", codec, "-strict", "experimental", "-f", "ogg"])
        .arg(&out)
        .status()
        .ok()?;
    status.success().then_some(out)
}

#[test]
fn ogg_vorbis_plays_and_seeks() {
    let tmp = tempfile::tempdir().unwrap();
    let Some((p, libvorbis)) = synth_ogg(tmp.path(), "tone.ogg") else {
        if std::env::var("PHLOW_SKIP_FFMPEG").as_deref() == Ok("1") {
            eprintln!("skipped: PHLOW_SKIP_FFMPEG=1 and ffmpeg is absent or cannot encode Vorbis");
            return;
        }
        panic!("ffmpeg that encodes Vorbis is required; set PHLOW_SKIP_FFMPEG=1 to skip");
    };
    let mut d = open(&p).unwrap();
    assert_eq!((d.spec().rate, d.spec().channels), (48_000, 2));
    assert_eq!(d.duration_ms(), Some(2000));
    let (frames, samples) = read_all(&mut *d);
    assert_eq!(frames, 96_000);
    // The tone and not noise: 1 kHz goes through zero 2,000 times a second.
    let left: Vec<f32> = samples.iter().step_by(2).copied().collect();
    let crossings = left[24_000..72_000].windows(2).filter(|w| (w[0] < 0.0) != (w[1] < 0.0)).count();
    assert!((1990..=2010).contains(&crossings), "{crossings} in a second");
    assert!(left.iter().fold(0.0f32, |m, s| m.max(s.abs())) > 0.05, "silence");
    // What plays after a seek is what the whole song has there.
    // Not so in the first 21 ms of a file from the other encoder: symphonia starts at a packet
    // that gives nothing, and 16 ms are missing after a seek to 5.
    for ms in [1500, 1001, 250, 5, 0].into_iter().filter(|ms| libvorbis || *ms != 5) {
        assert_eq!(d.seek(ms).unwrap(), ms);
        let (frames, rest) = read_all(&mut *d);
        assert_eq!(frames, 96_000 - ms as usize * 48, "after {ms} ms");
        let apart = rest.iter().zip(&samples[ms as usize * 96..]).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(apart < 1e-4, "after {ms} ms: {apart} apart");
    }
}

#[test]
fn a_wav_that_declares_no_rate_is_an_error() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("zero.wav");
    std::fs::write(&p, zero_hz_wav()).unwrap();
    assert!(open(&p).is_err());
}

/// 1,000 frames of 16-bit mono at 0 Hz, says the header.
fn zero_hz_wav() -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&2036u32.to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&[1, 0, 1, 0]);
    b.extend_from_slice(&[0; 8]);
    b.extend_from_slice(&[2, 0, 16, 0]);
    b.extend_from_slice(b"data");
    b.extend_from_slice(&2000u32.to_le_bytes());
    b.extend_from_slice(&[7; 2000]);
    b
}
