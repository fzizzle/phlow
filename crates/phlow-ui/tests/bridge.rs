//! The event inbox between the engine threads and the GPUI thread.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crossbeam_channel::{never, unbounded};
use phlow_audio::{AudioCmd, AudioEvent, PlaybackStatus, QueueKey};
use phlow_library::{CoverKey, LibraryEvent, ScanProgress, Snapshot, TrackId, VariantSize};
use phlow_theme::ThemeError;
use phlow_ui::bridge::{Inbox, UiEvent, spawn_bridge};

fn progress(done: usize) -> UiEvent {
    UiEvent::Library(LibraryEvent::ScanProgress(ScanProgress { done, total: 100 }))
}

fn status(ms: u64) -> UiEvent {
    UiEvent::Audio(AudioEvent::Status(PlaybackStatus {
        key: None,
        track: None,
        playing: false,
        position_ms: ms,
        at: Instant::now(),
        duration_ms: 0,
        end_ms: None,
        volume: 1.0,
        muted: false,
        delay: Duration::ZERO,
    }))
}

fn started(k: u64) -> UiEvent {
    UiEvent::Audio(AudioEvent::TrackStarted { key: QueueKey(k), track: TrackId(k as i64), first_frame: 0 })
}

fn snapshot(g: u64) -> UiEvent {
    UiEvent::Library(LibraryEvent::Snapshot(Arc::new(Snapshot::from_parts(vec![], vec![], vec![], g))))
}

fn lib_error(s: &str) -> UiEvent {
    UiEvent::Library(LibraryEvent::Error(s.into()))
}

fn describe(e: &UiEvent) -> String {
    match e {
        UiEvent::Library(LibraryEvent::ScanProgress(p)) => format!("progress {}", p.done),
        UiEvent::Library(LibraryEvent::Snapshot(s)) => format!("snapshot {}", s.generation),
        UiEvent::Library(LibraryEvent::Error(s)) => format!("lib error {s}"),
        UiEvent::Library(LibraryEvent::Cover { key, .. }) => format!("cover {}", key.0),
        UiEvent::Library(LibraryEvent::CoverFailed { key, .. }) => format!("cover failed {}", key.0),
        UiEvent::Audio(AudioEvent::Status(s)) => format!("status {}", s.position_ms),
        UiEvent::Audio(AudioEvent::TrackStarted { key, .. }) => format!("started {}", key.0),
        UiEvent::Audio(AudioEvent::Error { key, message }) => format!("audio error {} {message}", key.0),
        UiEvent::Theme(Ok(t)) => format!("theme {}", t.name),
        UiEvent::Theme(Err(e)) => format!("theme error {}", e.line),
        UiEvent::Media(cmd) => format!("media {cmd:?}"),
        _ => "other".into(),
    }
}

fn drain(inbox: &mut Inbox) -> Vec<String> {
    inbox.take(usize::MAX).iter().map(describe).collect()
}

#[test]
fn progress_and_status_keep_only_the_latest() {
    let mut inbox = Inbox::new();
    for e in [progress(1), status(1), progress(2), status(2), progress(3)] {
        inbox.push(e);
    }
    assert_eq!(drain(&mut inbox), ["progress 3", "status 2"]);
}

#[test]
fn ordered_transitions_split_coalescing() {
    let mut inbox = Inbox::new();
    for e in [progress(1), snapshot(7), progress(2), status(1), started(4), status(2)] {
        inbox.push(e);
    }
    assert_eq!(
        drain(&mut inbox),
        ["progress 1", "snapshot 7", "progress 2", "status 1", "started 4", "status 2"]
    );
}

#[test]
fn errors_are_never_merged_or_reordered() {
    let mut inbox = Inbox::new();
    let theme_err = |line| {
        UiEvent::Theme(Err(ThemeError { file: "t.toml".into(), line, column: 1, message: "bad".into() }))
    };
    inbox.push(lib_error("a"));
    inbox.push(theme_err(3));
    inbox.push(UiEvent::Audio(AudioEvent::Error { key: QueueKey(9), message: "gone".into() }));
    inbox.push(lib_error("a"));
    inbox.push(theme_err(4));
    assert_eq!(
        drain(&mut inbox),
        ["lib error a", "theme error 3", "audio error 9 gone", "lib error a", "theme error 4"]
    );
}

#[test]
fn good_themes_coalesce_but_not_across_an_error() {
    let mut inbox = Inbox::new();
    let mut a = phlow_theme::builtin_glass();
    a.name = "a".into();
    let mut b = a.clone();
    b.name = "b".into();
    let mut c = a.clone();
    c.name = "c".into();
    inbox.push(UiEvent::Theme(Ok(Arc::new(a))));
    inbox.push(UiEvent::Theme(Ok(Arc::new(b))));
    inbox.push(UiEvent::Theme(Err(ThemeError { file: "t".into(), line: 2, column: 5, message: "x".into() })));
    inbox.push(UiEvent::Theme(Ok(Arc::new(c))));
    assert_eq!(drain(&mut inbox), ["theme b", "theme error 2", "theme c"]);
}

#[test]
fn duplicate_cover_answers_merge() {
    let mut inbox = Inbox::new();
    let img = Arc::new(image::RgbaImage::new(2, 2));
    let cover = |k: u128| {
        UiEvent::Library(LibraryEvent::Cover { key: CoverKey(k), size: VariantSize::S256, image: img.clone() })
    };
    inbox.push(cover(1));
    inbox.push(cover(2));
    inbox.push(UiEvent::Library(LibraryEvent::CoverFailed { key: CoverKey(1), size: VariantSize::S256 }));
    inbox.push(cover(2));
    assert_eq!(drain(&mut inbox), ["cover failed 1", "cover 2"]);
}

#[test]
fn batches_are_bounded_and_coalescing_never_touches_taken_events() {
    let mut inbox = Inbox::new();
    for i in 0..100 {
        inbox.push(lib_error(&i.to_string()));
    }
    assert_eq!(inbox.take(64).len(), 64);
    assert_eq!(inbox.len(), 36);
    inbox.take(64);
    assert!(inbox.is_empty());

    inbox.push(progress(1));
    inbox.push(lib_error("x"));
    assert_eq!(inbox.take(1).iter().map(describe).collect::<Vec<_>>(), ["progress 1"]);
    inbox.push(progress(2));
    assert_eq!(drain(&mut inbox), ["lib error x", "progress 2"]);
}

#[test]
fn the_bridge_thread_coalesces_wakes_once_and_stops_on_drop() {
    use futures::StreamExt;
    let (lib_tx, lib_rx) = unbounded();
    let (audio_tx, audio_rx) = unbounded();
    let inbox = Arc::new(Mutex::new(Inbox::new()));
    let (wake_tx, mut wake_rx) = futures::channel::mpsc::channel(1);
    let bridge = spawn_bridge(lib_rx, audio_rx, never(), never(), never(), never(), inbox.clone(), wake_tx);
    for d in 1..=3 {
        lib_tx.send(LibraryEvent::ScanProgress(ScanProgress { done: d, total: 3 })).unwrap();
    }
    audio_tx
        .send(AudioEvent::Error { key: QueueKey(1), message: "m".into() })
        .unwrap();
    let woke = futures::executor::block_on(async {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if wake_rx.next().await.is_none() {
                return false;
            }
            if inbox.lock().unwrap().len() >= 2 || Instant::now() > deadline {
                return true;
            }
        }
    });
    assert!(woke);
    // Let the thread settle the last progress values before reading.
    std::thread::sleep(Duration::from_millis(50));
    let got: Vec<String> = inbox.lock().unwrap().take(usize::MAX).iter().map(describe).collect();
    assert!(got.contains(&"audio error 1 m".to_string()));
    assert_eq!(got.iter().filter(|s| s.starts_with("progress")).count(), 1, "{got:?}");
    drop(bridge);
    // The thread has exited, so the wake sender is gone.
    assert!(futures::executor::block_on(async {
        while let Some(()) = wake_rx.next().await {}
        true
    }));
}

#[test]
fn only_events_that_change_the_window_ask_for_a_frame() {
    let key = CoverKey(1);
    let cover_failed = UiEvent::Library(LibraryEvent::CoverFailed { key, size: VariantSize::S256 });
    let cover = UiEvent::Library(LibraryEvent::Cover {
        key,
        size: VariantSize::S256,
        image: Arc::new(image::RgbaImage::new(1, 1)),
    });
    let finished = UiEvent::Library(LibraryEvent::ScanFinished(Default::default()));
    let audio_error = UiEvent::Audio(AudioEvent::Error { key: QueueKey(1), message: "x".into() });

    for empty in [true, false] {
        for e in [snapshot(1), lib_error("x"), audio_error.clone()] {
            assert!(e.redraws(empty), "{}", describe(&e));
        }
        // The deck knows itself what it shows already, and covers show once baked.
        for e in [status(5), started(1), cover.clone(), cover_failed.clone()] {
            assert!(!e.redraws(empty), "{}", describe(&e));
        }
    }
    // Scan state shows only while there is no music.
    for e in [progress(3), finished] {
        assert!(e.redraws(true));
        assert!(!e.redraws(false));
    }
}

#[test]
fn progress_never_jumps_back_over_an_error() {
    let mut inbox = Inbox::new();
    for e in [progress(1), lib_error("scan failed"), progress(2)] {
        inbox.push(e);
    }
    assert_eq!(drain(&mut inbox), ["progress 1", "lib error scan failed", "progress 2"]);
}

#[test]
fn what_the_desktop_says_about_motion_keeps_its_last_word() {
    let mut inbox = Inbox::new();
    for says in [None, Some(true), Some(false), Some(true)] {
        inbox.push(UiEvent::ReducedMotion(says));
    }
    let said = inbox.take(64);
    assert!(matches!(said[..], [UiEvent::ReducedMotion(Some(true))]), "{said:?}");
    assert!(said[0].redraws(false));
}

/// Each press of a media key means something, also the second of two alike.
#[test]
fn media_keys_never_fold_and_keep_their_place() {
    let mut inbox = Inbox::new();
    for cmd in [AudioCmd::Next, AudioCmd::Next, AudioCmd::Toggle] {
        inbox.push(status(1));
        inbox.push(UiEvent::Media(cmd));
    }
    let took = inbox.take(64);
    let keys: Vec<_> = took.iter().filter_map(|e| if let UiEvent::Media(c) = e { Some(format!("{c:?}")) } else { None }).collect();
    assert_eq!(keys, ["Next", "Next", "Toggle"]);
}

/// A Play clears what had failed before. Coming after the failure it caused, it
/// would clear that one too.
#[test]
fn a_media_key_comes_before_what_it_has_caused() {
    for _ in 0..40 {
        let (audio_tx, audio_rx) = unbounded();
        let (media_tx, media_rx) = unbounded();
        media_tx.send(AudioCmd::Play).unwrap();
        audio_tx.send(AudioEvent::Error { key: QueueKey(1), message: "gone".into() }).unwrap();
        let inbox = Arc::new(Mutex::new(Inbox::new()));
        let (wake, _woken) = futures::channel::mpsc::channel(1);
        let bridge = spawn_bridge(never(), audio_rx, never(), never(), never(), media_rx, inbox.clone(), wake);
        let deadline = Instant::now() + Duration::from_secs(5);
        while inbox.lock().unwrap().len() < 2 {
            assert!(Instant::now() < deadline, "only {} came", inbox.lock().unwrap().len());
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(drain(&mut inbox.lock().unwrap()), ["media Play", "audio error 1 gone"]);
        drop(bridge);
    }
}
