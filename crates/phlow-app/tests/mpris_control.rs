#![cfg(target_os = "linux")]

//! What media keys and players on the bus can do, and what they are told.
use crate::common;

use std::path::Path;
use std::time::{Duration, Instant};

use common::*;
use crossbeam_channel::{Receiver, bounded, unbounded};
use phlow_app::mpris::{MprisHandle, spawn_mpris_handle};
use phlow_audio::{AudioCmd, AudioEvent, AudioHandle};
use phlow_library::TrackId;
use phlow_ui::SharedSnapshot;

const NAME: &str = "org.mpris.MediaPlayer2.phlow";
const QUIET: Duration = Duration::from_millis(600);
/// The null sink plays several times faster than real time: this outlasts every test.
const LONG: u32 = 120_000;

struct Rig {
    audio: AudioHandle,
    commands: Receiver<AudioCmd>,
    remote: Remote,
    _mpris: MprisHandle,
}

fn rig(snap: SharedSnapshot, dir: &Path) -> Rig {
    let audio = spawn_null_audio();
    let (tx, commands) = unbounded();
    let mpris = spawn_mpris_handle(audio.clone(), snap, dir.join("data"), tx).unwrap();
    assert_eq!(mpris.bus_name(Duration::from_secs(5)).as_deref(), Some(NAME));
    Rig { audio, commands, remote: Remote::new(NAME), _mpris: mpris }
}

impl Rig {
    fn heard(&self) -> Vec<String> {
        self.commands.try_iter().map(|c| format!("{c:?}")).collect()
    }

    fn status(&self) -> String {
        self.remote.get("PlaybackStatus")
    }

    fn position_ms(&self) -> i64 {
        self.remote.get::<i64>("Position") / 1000
    }

    fn until_status(&self, status: &str) {
        eventually(&format!("the player is {status}"), || self.status() == status);
    }
}

#[test]
fn next_on_the_last_song_leaves_it_playing() {
    isolated("next_on_the_last_song_leaves_it_playing", Some("rt"), || {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("a.wav");
        write_silent_wav(&wav, LONG);
        let snap = build_snapshot(vec![
            (TrackId(1), &wav, "One", "A", "A", LONG.into(), None),
            (TrackId(2), &wav, "Two", "A", "B", LONG.into(), None),
        ]);
        let r = rig(snap, dir.path());
        queue(&r.audio, &[(TrackId(1), &wav), (TrackId(2), &wav)], 0, true);
        eventually("the first song is told", || r.remote.title().as_deref() == Some("One"));
        assert!(r.remote.get::<bool>("CanGoNext"));

        r.remote.call("Next");
        eventually("the second song is told", || r.remote.title().as_deref() == Some("Two"));
        eventually("there is no next song", || !r.remote.get::<bool>("CanGoNext"));

        r.remote.seek_ms(5_000);
        eventually("the seek is done", || r.position_ms() >= 4_900);
        r.heard();
        r.remote.call("Next");
        assert!(r.audio.sync(Duration::from_secs(3)));
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(r.status(), "Playing");
        assert!(r.position_ms() >= 4_900, "the last song was rewound to {}", r.position_ms());
        assert_eq!(r.heard(), [""; 0], "a Next that did nothing is not an accepted command");
    });
}

#[test]
fn previous_that_restarts_the_song_says_seeked_to_zero() {
    isolated("previous_that_restarts_the_song_says_seeked_to_zero", Some("rt"), || {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("a.wav");
        write_silent_wav(&wav, LONG);
        let r = rig(build_snapshot(vec![(TrackId(1), &wav, "One", "A", "A", LONG.into(), None)]), dir.path());
        queue(&r.audio, &[(TrackId(1), &wav)], 0, true);
        r.until_status("Playing");
        r.remote.seek_ms(8_000);
        eventually("the seek is done", || r.position_ms() >= 7_900);

        let signals = signals();
        signals.settle(QUIET);
        r.remote.call("Previous");
        assert_eq!(signals.seeks_once_told(QUIET), [0]);
    });
}

#[test]
fn a_song_first_started_after_a_seek_is_announced_where_it_starts() {
    isolated("a_song_first_started_after_a_seek_is_announced_where_it_starts", Some("rt"), || {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("a.wav");
        write_silent_wav(&wav, LONG);
        let r = rig(build_snapshot(vec![(TrackId(1), &wav, "One", "A", "A", LONG.into(), None)]), dir.path());
        queue(&r.audio, &[(TrackId(1), &wav)], 0, false);
        r.until_status("Paused");
        r.remote.seek_ms(8_000);
        eventually("the seek is done", || r.position_ms() == 8_000);
        let signals = signals();
        signals.settle(QUIET);
        r.remote.call("Play");
        assert!(signals.seeks(QUIET).iter().all(|ms| *ms == 8_000), "a player was sent back to the start");
    });
}

#[test]
fn accepted_commands_reach_the_ui_and_others_do_not() {
    isolated("accepted_commands_reach_the_ui_and_others_do_not", Some("rt"), || {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("a.wav");
        write_silent_wav(&wav, LONG);
        let snap = build_snapshot(vec![
            (TrackId(1), &wav, "One", "A", "A", LONG.into(), None),
            (TrackId(2), &wav, "Two", "A", "B", LONG.into(), None),
        ]);
        let r = rig(snap, dir.path());
        let all = ["Play", "Pause", "PlayPause", "Stop", "Next", "Previous"];
        for method in all {
            r.remote.call(method);
        }
        r.remote.seek_ms(1_000);
        assert_eq!(r.heard(), [""; 0], "nothing is queued, so nothing is accepted");

        let items = queue(&r.audio, &[(TrackId(1), &wav), (TrackId(2), &wav)], 0, false);
        r.until_status("Paused");
        eventually("the song is seekable", || r.remote.get("CanSeek"));
        r.remote.seek_ms(1_000);
        let id = r.remote.track_id();
        r.remote.set_position_ms(&id, 2_000);
        for method in all {
            r.remote.call(method);
        }
        let key = items[0].key;
        assert_eq!(
            r.heard(),
            [
                format!("SeekTo {{ key: {key:?}, ms: 1000, final_seek: true }}"),
                format!("SeekTo {{ key: {key:?}, ms: 2000, final_seek: true }}"),
                "Play".into(),
                "Pause".into(),
                "Toggle".into(),
                "Pause".into(),
                "Next".into(),
                "Previous".into(),
            ]
        );
    });
}

#[test]
fn a_full_or_closed_channel_does_not_hold_a_command_up() {
    isolated("a_full_or_closed_channel_does_not_hold_a_command_up", Some("rt"), || {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("a.wav");
        write_silent_wav(&wav, LONG);
        for closed in [false, true] {
            let snap = build_snapshot(vec![(TrackId(1), &wav, "One", "A", "A", LONG.into(), None)]);
            let audio = spawn_null_audio();
            let (tx, rx) = bounded(1);
            tx.send(AudioCmd::Pause).unwrap();
            let rx = (!closed).then_some(rx);
            let mpris = spawn_mpris_handle(audio.clone(), snap, dir.path().join("data"), tx).unwrap();
            assert!(mpris.bus_name(Duration::from_secs(5)).is_some());
            let remote = Remote::new(NAME);
            queue(&audio, &[(TrackId(1), &wav)], 0, false);
            eventually("the song is cued", || remote.get::<String>("PlaybackStatus") == "Paused");
            let asked = Instant::now();
            remote.call("Play");
            assert!(asked.elapsed() < Duration::from_secs(1));
            eventually("it plays", || remote.get::<String>("PlaybackStatus") == "Playing");
            drop(rx);
            mpris.stop();
            eventually("the name is free", || !remote.owned(NAME));
        }
    });
}

#[test]
fn volume_is_told_but_not_taken() {
    isolated("volume_is_told_but_not_taken", Some("rt"), || {
        let dir = tempfile::tempdir().unwrap();
        let r = rig(phlow_ui::empty_shared_snapshot(), dir.path());
        let events = r.audio.subscribe();
        r.audio.send(AudioCmd::SetVolume(0.5));
        eventually("the volume is told", || r.remote.get::<f64>("Volume") == 0.5);
        r.remote.set_volume(0.9);
        assert!(r.audio.sync(Duration::from_secs(3)));
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(r.remote.get::<f64>("Volume"), 0.5);
        let heard: Vec<f32> = events
            .try_iter()
            .filter_map(|e| if let AudioEvent::Status(s) = e { Some(s.volume) } else { None })
            .collect();
        assert!(!heard.is_empty() && heard.iter().all(|v| *v == 0.5), "the engine was given {heard:?}");
    });
}

#[test]
fn seeks_stay_in_the_song_or_go_to_the_next() {
    isolated("seeks_stay_in_the_song_or_go_to_the_next", Some("rt"), || {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("a.wav");
        write_silent_wav(&wav, 20_000);
        let snap = build_snapshot(vec![
            (TrackId(1), &wav, "One", "A", "A", 20_000, None),
            (TrackId(2), &wav, "Two", "A", "B", 20_000, None),
        ]);
        let r = rig(snap, dir.path());
        let items = queue(&r.audio, &[(TrackId(1), &wav), (TrackId(2), &wav)], 0, false);
        r.until_status("Paused");
        r.remote.seek_ms(6_000);
        eventually("it is at 6 s", || r.position_ms() == 6_000);
        r.remote.seek_ms(-9_000);
        eventually("it is at the start", || r.position_ms() == 0);
        r.heard();

        // SetPosition past the end is ignored; Seek past the end is Next.
        let first = r.remote.track_id();
        r.remote.set_position_ms(&first, 20_001);
        assert_eq!(r.heard(), [""; 0]);
        r.remote.seek_ms(60_000);
        assert_eq!(r.heard(), ["Next"]);
        eventually("the second song is told", || r.remote.title().as_deref() == Some("Two"));
        eventually("there is no next song", || !r.remote.get::<bool>("CanGoNext"));

        r.remote.seek_ms(3_000);
        eventually("it is at 3 s", || r.position_ms() == 3_000);
        assert_eq!(r.heard(), [format!("SeekTo {{ key: {:?}, ms: 3000, final_seek: true }}", items[1].key)]);
        r.remote.seek_ms(i64::MAX / 1000);
        r.remote.set_position_ms(&first, 1_000);
        assert!(r.audio.sync(Duration::from_secs(3)));
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(r.heard(), [""; 0], "past the end of the last song, or aimed at another one");
        assert_eq!((r.position_ms(), r.remote.title().as_deref()), (3_000, Some("Two")));
    });
}

#[test]
fn only_a_final_seek_is_announced() {
    isolated("only_a_final_seek_is_announced", Some("rt"), || {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("a.wav");
        write_silent_wav(&wav, 20_000);
        let r = rig(build_snapshot(vec![(TrackId(1), &wav, "One", "A", "A", 20_000, None)]), dir.path());
        let key = queue(&r.audio, &[(TrackId(1), &wav)], 0, false)[0].key;
        r.until_status("Paused");
        let signals = signals();
        signals.settle(QUIET);
        for ms in [2_000, 4_000, 6_000] {
            r.audio.send(AudioCmd::SeekTo { key, ms, final_seek: false });
            assert!(r.audio.sync(Duration::from_secs(3)));
        }
        eventually("the preview is told on request", || r.position_ms() == 6_000);
        assert_eq!(signals.seeks(QUIET), [0i64; 0]);
        r.audio.send(AudioCmd::SeekTo { key, ms: 7_000, final_seek: true });
        assert_eq!(signals.seeks_once_told(QUIET), [7_000]);
    });
}

#[test]
fn the_length_is_what_the_engine_finds() {
    isolated("the_length_is_what_the_engine_finds", Some("rt"), || {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("a.wav");
        write_silent_wav(&wav, 4_000);
        let r = rig(build_snapshot(vec![(TrackId(1), &wav, "One", "A", "A", 9_000, None)]), dir.path());
        let signals = signals();
        queue(&r.audio, &[(TrackId(1), &wav)], 0, false);
        eventually("the length is corrected", || {
            metadata_i64(&r.remote.metadata(), "mpris:length") == Some(4_000_000)
        });
        let told: Vec<_> = signals
            .settle(QUIET)
            .iter()
            .filter_map(|(_, c)| std::collections::HashMap::try_from(c.get("Metadata")?.try_clone().ok()?).ok())
            .map(|m| metadata_i64(&m, "mpris:length"))
            .collect();
        assert_eq!(told, [Some(4_000_000)], "one signal, with the right length");
    });
}

#[test]
fn a_queued_song_the_library_dropped_keeps_its_name() {
    isolated("a_queued_song_the_library_dropped_keeps_its_name", Some("rt"), || {
        let dir = tempfile::tempdir().unwrap();
        let (a, b, c) =
            (dir.path().join("a.wav"), dir.path().join("b.wav"), dir.path().join("secret folder/07 Lost.wav"));
        for wav in [&a, &b, &c] {
            write_silent_wav(wav, 5_000);
        }
        let snap = build_snapshot(vec![
            (TrackId(1), &a, "One", "Artist One", "A", 5_000, None),
            (TrackId(2), &b, "Two", "Artist Two", "B", 5_000, None),
        ]);
        let r = rig(snap.clone(), dir.path());
        queue(&r.audio, &[(TrackId(1), &a), (TrackId(2), &b), (TrackId(3), &c)], 0, false);
        eventually("the first song is told", || r.remote.title().as_deref() == Some("One"));

        let rescanned = build_snapshot(vec![(TrackId(1), &a, "One", "Artist One", "A", 5_000, None)]);
        *snap.write().unwrap() = rescanned.read().unwrap().clone();
        r.remote.call("Next");
        eventually("the next song is told", || r.remote.title().as_deref() != Some("One"));
        let meta = r.remote.metadata();
        assert_eq!(metadata_str(&meta, "xesam:title").as_deref(), Some("Two"));
        assert_eq!(metadata_strs(&meta, "xesam:artist"), Some(vec!["Artist Two".to_owned()]));

        r.remote.call("Next");
        eventually("the last song is told", || r.remote.title().as_deref() != Some("Two"));
        assert_eq!(r.remote.title().as_deref(), Some("07 Lost"));
        assert!(!format!("{:?}", r.remote.metadata()).contains("secret"));
    });
}
