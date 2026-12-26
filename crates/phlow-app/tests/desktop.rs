#![cfg(target_os = "linux")]

//! The services around the app, when every bus hangs.
use crate::common;

use std::os::unix::net::UnixListener;
use std::time::{Duration, Instant};

use common::*;
use phlow_app::desktop::Desktop;
use phlow_audio::AudioCmd;
use phlow_library::TrackId;

/// Each service may take two seconds to give up, but all of them at the same time.
#[test]
fn buses_that_hang_do_not_add_up_at_the_quit() {
    const TEST: &str = "buses_that_hang_do_not_add_up_at_the_quit";
    if is_child() {
        // SAFETY: no other thread of this child reads or writes the environment yet.
        unsafe { std::env::set_var("DBUS_SYSTEM_BUS_ADDRESS", std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap()) };
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("a.wav");
        write_silent_wav(&wav, 20_000);
        let audio = spawn_null_audio();
        let (desktop, _heard) = Desktop::start(&audio, phlow_ui::empty_shared_snapshot(), dir.path().join("data"));
        queue(&audio, &[(TrackId(1), &wav)], 0, false);
        // Plays while the quit waits for the media keys: a sleep lock is not worth
        // another wait then.
        let late = audio.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(1500));
            late.send(AudioCmd::Play);
        });
        let asked = Instant::now();
        drop(desktop);
        let took = asked.elapsed();
        assert!(took > Duration::from_millis(1500), "nothing hung: {took:?}");
        assert!(took < Duration::from_millis(2600), "quitting took {took:?}");
        return;
    }
    let runtime = tempfile::tempdir().unwrap();
    let socket = runtime.path().join("silent");
    let listener = UnixListener::bind(&socket).unwrap();
    std::thread::spawn(move || {
        let mut kept = Vec::new();
        while let Ok((stream, _)) = listener.accept() {
            kept.push(stream);
        }
    });
    let mut launcher = without_bus(runtime.path());
    launcher.env("DBUS_SESSION_BUS_ADDRESS", format!("unix:path={}", socket.display()));
    child(launcher, TEST);
}
