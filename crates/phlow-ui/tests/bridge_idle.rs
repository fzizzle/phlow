#![cfg(target_os = "linux")]

//! The bridge thread sleeps whatever is gone: there may be no session bus, no
//! desktop portal and no engine. A file of its own, as it reads the threads of
//! the whole process.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use crossbeam_channel::{Sender, bounded, unbounded};
use phlow_audio::{AudioCmd, AudioEvent};
use phlow_library::LibraryEvent;
use phlow_ui::bridge::{Inbox, UiEvent, spawn_bridge};

/// How long the bridge thread has run.
fn bridge_ran() -> Duration {
    let ran = std::fs::read_dir("/proc/self/task").unwrap().flatten().find_map(|task| {
        let read = |name| std::fs::read_to_string(task.path().join(name)).ok();
        let ours = read("comm")?.trim_end() == "phlow-ui-bridge";
        ours.then(|| read("schedstat"))?.and_then(|s| s.split(' ').next()?.parse().ok())
    });
    Duration::from_nanos(ran.expect("the bridge thread runs"))
}

#[test]
fn a_sender_that_is_gone_costs_nothing() {
    let (library, library_rx) = unbounded::<LibraryEvent>();
    let (audio, audio_rx) = unbounded::<AudioEvent>();
    let (portal, portal_rx) = unbounded::<Option<bool>>();
    let (media, media_rx) = bounded::<AudioCmd>(64);
    let inbox = Arc::new(Mutex::new(Inbox::new()));
    let (wake, _woken) = futures::channel::mpsc::channel(1);
    let bridge = spawn_bridge(library_rx, audio_rx, crossbeam_channel::never(), crossbeam_channel::never(), portal_rx, media_rx, inbox.clone(), wake);
    let idles = |what: &str| {
        std::thread::sleep(Duration::from_millis(100));
        let before = bridge_ran();
        std::thread::sleep(Duration::from_millis(400));
        let ran = bridge_ran() - before;
        assert!(ran < Duration::from_millis(20), "without {what} it ran for {ran:?} of 400 ms");
    };
    idles("anything to do");
    // What was sent before the end still counts.
    media.send(AudioCmd::Next).unwrap();
    drop(media);
    idles("media keys");
    assert!(matches!(inbox.lock().unwrap().take(8)[..], [UiEvent::Media(AudioCmd::Next)]));
    drop(portal);
    idles("a desktop portal");
    // The others go on.
    audio.send(AudioEvent::Error { key: phlow_audio::QueueKey(1), message: "m".into() }).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    assert!(matches!(inbox.lock().unwrap().take(8)[..], [UiEvent::Audio(_)]));
    fn gone<T>(sender: Sender<T>) {
        drop(sender);
    }
    gone(audio);
    gone(library);
    idles("the engines");
    drop(bridge);
}
