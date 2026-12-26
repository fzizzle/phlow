#![cfg(target_os = "linux")]

//! A bus that stops answering holds up neither the launch, the quit nor the memory.
use crate::common;

use std::os::unix::net::UnixListener;
use std::time::{Duration, Instant};

use common::*;
use crossbeam_channel::{RecvTimeoutError, bounded, unbounded};
use phlow_app::inhibit::{Logind, SystemLogind};
use phlow_app::mpris::{MprisHandle, spawn_mpris_handle};
use phlow_audio::{AudioCmd, AudioEvent, AudioHandle};
use phlow_library::TrackId;

/// Stops the service and says how long that took; a stop that hangs fails the test.
fn timed_stop(handle: MprisHandle) -> Duration {
    let (tx, rx) = bounded(1);
    let asked = Instant::now();
    std::thread::spawn(move || {
        handle.stop();
        let _ = tx.send(());
    });
    rx.recv_timeout(Duration::from_secs(8)).expect("stopping does not hang");
    asked.elapsed()
}

#[test]
fn a_bus_that_never_answers_delays_neither_launch_nor_quit() {
    const TEST: &str = "a_bus_that_never_answers_delays_neither_launch_nor_quit";
    if is_child() {
        let dir = tempfile::tempdir().unwrap();
        let start = || {
            let (tx, rx) = bounded(1);
            let dir = dir.path().to_path_buf();
            std::thread::spawn(move || {
                let audio = spawn_null_audio();
                let h = spawn_mpris_handle(audio, phlow_ui::empty_shared_snapshot(), dir, unbounded().0);
                let _ = tx.send(h.unwrap());
            });
            rx.recv_timeout(Duration::from_millis(500)).expect("the window does not wait for the bus")
        };
        let quick = start();
        let took = timed_stop(quick);
        assert!(took < Duration::from_secs(3), "quitting took {took:?}");

        let left = start();
        let asked = Instant::now();
        eventually("the service has given up", || !left.is_running());
        assert!(asked.elapsed() < Duration::from_secs(3));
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
    let out = child(launcher, TEST);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("MPRIS unavailable"), "nothing was logged:\n{stderr}");
}

#[test]
fn a_bus_that_stalls_later_is_given_up() {
    isolated("a_bus_that_stalls_later_is_given_up", Some("rt"), || {
        let dir = tempfile::tempdir().unwrap();
        let audio = spawn_null_audio();
        let handle = spawn_mpris_handle(
            audio.clone(),
            phlow_ui::empty_shared_snapshot(),
            dir.path().to_path_buf(),
            unbounded().0,
        )
        .unwrap();
        assert!(handle.bus_name(Duration::from_secs(5)).is_some());
        let _stopped = Stopped::bus();
        wear_out(&handle, &audio);
        let took = timed_stop(handle);
        assert!(took < Duration::from_secs(1), "quitting took {took:?}");
    });
}

/// Each change is a signal, until the socket is full and the service gives the bus up. It then
/// drops its event channel, so nothing piles up behind a bus that is gone.
fn wear_out(handle: &MprisHandle, audio: &AudioHandle) {
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut step = 0u32;
    while handle.is_running() && Instant::now() < deadline {
        step += 1;
        audio.send(AudioCmd::SetVolume((step % 100) as f32 / 100.0));
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(!handle.is_running(), "still behind the stalled bus after {step} changes");
}

/// Media keys are off from then on, also for the presses that were on their way.
#[test]
fn a_key_pressed_on_a_bus_that_was_given_up_does_nothing() {
    isolated("a_key_pressed_on_a_bus_that_was_given_up_does_nothing", Some("rt"), || {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("a.wav");
        write_silent_wav(&wav, 20_000);
        let songs = vec![(TrackId(1), &*wav, "One", "A", "A", 20_000, None), (TrackId(2), &*wav, "Two", "A", "A", 20_000, None)];
        let audio = spawn_null_audio();
        let (tx, commands) = unbounded();
        let handle = spawn_mpris_handle(audio.clone(), build_snapshot(songs), dir.path().join("data"), tx).unwrap();
        let remote = Remote::new(&handle.bus_name(Duration::from_secs(5)).unwrap());
        queue(&audio, &[(TrackId(1), &wav), (TrackId(2), &wav)], 0, false);
        eventually("the song is cued", || remote.get::<String>("PlaybackStatus") == "Paused");
        let heard = audio.subscribe();

        let stopped = Stopped::bus();
        for method in ["Next", "Play", "PlayPause", "Play"] {
            remote.ask(method);
        }
        wear_out(&handle, &audio);
        drop(stopped);
        // The bus delivers what it has, to whoever is still there.
        std::thread::sleep(Duration::from_millis(700));
        assert_eq!(commands.try_iter().count(), 0, "the window heard of a key");
        assert!(matches!(commands.recv_timeout(Duration::from_secs(2)), Err(RecvTimeoutError::Disconnected)));
        assert!(audio.sync(Duration::from_secs(3)));
        let acted = |e| matches!(e, AudioEvent::Status(s) if s.playing || s.track != Some(TrackId(1)));
        assert!(!heard.try_iter().any(acted), "the engine heard of a key");
        handle.stop();
    });
}

/// The connection and the question share the two seconds that a Play waits at most.
#[test]
fn logind_gets_two_seconds_in_all() {
    isolated("logind_gets_two_seconds_in_all", Some("rt"), || {
        // SAFETY: no other thread of this child reads or writes the environment yet.
        unsafe { std::env::set_var("DBUS_SYSTEM_BUS_ADDRESS", std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap()) };
        // A logind that hears the question and says nothing, on a bus that takes 1.5 s to connect.
        let _silent = futures::executor::block_on(async {
            let conn = zbus::Connection::system().await.unwrap();
            conn.request_name("org.freedesktop.login1").await.unwrap();
            conn
        });
        let stopped = Stopped::bus();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(1500));
            drop(stopped);
        });
        let asked = Instant::now();
        let answer = SystemLogind::new().inhibit_sleep("Phlow", "Playing audio");
        let took = asked.elapsed();
        let why = answer.err().expect("nobody answers");
        assert_eq!(why, "logind does not answer");
        assert!(took > Duration::from_millis(1900) && took < Duration::from_millis(2600), "it took {took:?}");
    });
}
