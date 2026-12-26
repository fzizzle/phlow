//! A rail of the deck held near the end of a song whose file says that it is
//! longer: the deck's own rules and the real engine, on a clock of the test's.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::Receiver;
use phlow_audio::testing::{StepControl, StepSink};
use phlow_audio::{AudioCmd, AudioEvent, AudioHandle, QueueKey, Timing, spawn_with};
use phlow_library::TrackId;
use phlow_ui::player::{Seek, SeekTo};

const WAIT: Duration = Duration::from_secs(5);
const RATE: u64 = 8_000;
/// One step of the test's clock.
const STEP: u64 = 10;

/// Writes a mono WAV with `real` milliseconds of sound whose header says
/// `stated`.
fn wav(path: &Path, real: u64, stated: u64) {
    let bytes = |ms: u64| ms * RATE / 1_000 * 2;
    let (data, said) = (bytes(real), bytes(stated) as u32);
    let mut b = Vec::with_capacity(44 + data as usize);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + said).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&(RATE as u32).to_le_bytes());
    b.extend_from_slice(&(RATE as u32 * 2).to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&said.to_le_bytes());
    for i in 0..data / 2 {
        b.extend_from_slice(&(((i as f32 * 0.3).sin() * 9_000.0) as i16).to_le_bytes());
    }
    std::fs::write(path, b).unwrap();
}

/// The engine, what the deck does with a held rail, and the time.
struct Rig {
    engine: AudioHandle,
    events: Receiver<AudioEvent>,
    sink: StepControl,
    seek: Seek,
    now: Instant,
    keys: Vec<QueueKey>,
    /// The engine's last word: the song, whether it plays, and its length.
    key: Option<QueueKey>,
    playing: bool,
    stated: u64,
    /// Seeks that went out.
    sent: usize,
}

impl Rig {
    fn new(paths: &[PathBuf]) -> Self {
        let (sink, control) = StepSink::new();
        let timing = Timing { status_every: Duration::ZERO, ..Timing::default() };
        let (engine, events) = spawn_with(Box::new(sink), true, timing);
        let items: Vec<_> =
            paths.iter().enumerate().map(|(i, p)| engine.keys().item(TrackId(i as i64 + 1), Arc::from(p.as_path()))).collect();
        let keys = items.iter().map(|i| i.key).collect();
        engine.send(AudioCmd::Replace { items, start: 0, play: true });
        let mut rig = Rig {
            engine,
            events,
            sink: control,
            seek: Seek::default(),
            // Far ahead of the real clock: what the engine says of the moment it
            // speaks in is older than anything the test has done.
            now: Instant::now() + Duration::from_secs(600),
            keys,
            key: None,
            playing: false,
            stated: 0,
            sent: 0,
        };
        rig.hear();
        rig
    }

    fn hear(&mut self) {
        assert!(self.engine.sync(WAIT), "the engine answers");
        while let Ok(e) = self.events.try_recv() {
            if let AudioEvent::Status(s) = e {
                self.seek.heard(&s);
                (self.key, self.playing, self.stated) = (s.key, s.playing, s.duration_ms);
            }
        }
    }

    fn send(&mut self, to: Option<SeekTo>) {
        if let Some(SeekTo { key, ms, last }) = to {
            self.engine.send(AudioCmd::SeekTo { key, ms, final_seek: last });
            self.sent += 1;
            self.hear();
        }
    }

    /// `ms` go by. Returns whether the first song played on through all of it.
    fn pass(&mut self, ms: u64) -> Result<(), String> {
        for at in (0..ms).step_by(STEP as usize) {
            self.sink.consume_block_at(RATE * STEP / 1_000, self.now, WAIT)?;
            self.now += Duration::from_millis(STEP);
            self.hear();
            if (self.key, self.playing) != (Some(self.keys[0]), true) {
                return Err(format!("after {at} ms: {:?}, playing {}", self.key, self.playing));
            }
            if self.seek.next_wake().is_some_and(|wake| wake <= self.now) {
                let due = self.seek.tick(self.now);
                self.send(due);
            }
        }
        Ok(())
    }
}

#[test]
fn a_rail_held_near_the_real_end_keeps_the_song() {
    let dir = tempfile::tempdir().unwrap();
    let after = dir.path().join("after.wav");
    wav(&after, 3_000, 3_000);
    let mut lost = Vec::new();
    // Where it is held, of how long the song is and how long its file says.
    for (held, real, stated) in [
        (19_000, 15_000, 20_000),
        // So close to the end that it would be over in a moment.
        (14_500, 15_000, 20_000),
        // More than a second before it, which is over as surely.
        (13_500, 15_000, 20_000),
        // A file that is only a little wrong, held at its end.
        (15_500, 15_000, 15_500),
        (15_900, 15_000, 15_900),
        // And one that is right.
        (15_000, 15_000, 15_000),
    ] {
        let song = dir.path().join("song.wav");
        wav(&song, real, stated);
        for queue in [vec![song.clone(), after.clone()], vec![song.clone()]] {
            let of = format!("held at {held} of {real}, stated {stated}, {} songs", queue.len());
            let mut rig = Rig::new(&queue);
            rig.pass(500).unwrap();
            assert_eq!(rig.stated, stated, "{of}");
            rig.seek.press(rig.keys[0], held, 500, rig.stated, true, rig.now);
            let sent = rig.sent;
            if let Err(how) = rig.pass(5_000) {
                lost.push(format!("{of}: {how}"));
                continue;
            }
            assert!(rig.sent - sent <= 12, "{of}: {} seeks in five seconds", rig.sent - sent);
            assert_eq!(rig.seek.shown(rig.keys[0]), Some(held), "{of}: the bar stays in the hand");
        }
    }
    assert!(lost.is_empty(), "{lost:#?}");
}
