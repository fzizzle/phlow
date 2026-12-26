#![cfg(target_os = "linux")]

//! `phlow` as a process. It gets no display server at all, so nothing can appear
//! on the desktop, and it runs muted on an empty library in a temporary folder.
//! Its session bus is a socket of the test, which counts who comes, and it has no
//! system bus: GPUI would ask that one about the power profile. What it remembers
//! is a pipe, which tells whether anybody reads it.

use std::os::unix::net::UnixListener;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// A bus that hangs up on everybody, and how many that were.
fn bus(socket: &Path) -> Arc<AtomicUsize> {
    let listener = UnixListener::bind(socket).unwrap();
    let callers = Arc::new(AtomicUsize::new(0));
    let count = callers.clone();
    std::thread::spawn(move || {
        while let Ok((stream, _)) = listener.accept() {
            count.fetch_add(1, Ordering::SeqCst);
            drop(stream);
        }
    });
    callers
}

/// A state file that says nothing, and whether somebody has read it.
fn state(file: &Path) -> Arc<AtomicBool> {
    assert!(Command::new("mkfifo").arg(file).status().unwrap().success());
    let read = Arc::new(AtomicBool::new(false));
    let (file, opened) = (file.to_path_buf(), read.clone());
    std::thread::spawn(move || {
        // Opens once there is a reader.
        if std::fs::OpenOptions::new().write(true).open(file).is_ok() {
            opened.store(true, Ordering::SeqCst);
        }
    });
    read
}

/// What a run came to: its output, how many called on its session bus, whether it
/// asked what the last one left, and whether it made a config.
struct Ran {
    out: Output,
    callers: usize,
    remembers: bool,
    config: bool,
}

/// Runs `phlow` with `flags` until it ends.
fn run(flags: &[&str]) -> Ran {
    let dir = tempfile::tempdir().unwrap();
    let sub = |n: &str| {
        let p = dir.path().join(n);
        std::fs::create_dir_all(&p).unwrap();
        p
    };
    // Without an address it is looked for there.
    let socket = sub("run").join("bus");
    let callers = bus(&socket);
    let remembers = state(&sub("data").join("state.toml"));
    let mut child = Command::new(env!("CARGO_BIN_EXE_phlow"))
        .args(["--mute", "--library"])
        .arg(sub("lib"))
        .arg("--data")
        .arg(sub("data"))
        .args(flags)
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("HOME", sub("home"))
        .env("XDG_CONFIG_HOME", sub("config"))
        .env("XDG_RUNTIME_DIR", sub("run"))
        .env("DBUS_SESSION_BUS_ADDRESS", format!("unix:path={}", socket.display()))
        .env("DBUS_SYSTEM_BUS_ADDRESS", "unix:path=/nonexistent/phlow-test")
        .env("PHLOW_MUTE", "1")
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    let deadline = Instant::now() + Duration::from_secs(20);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() > deadline {
            child.kill().unwrap();
            let out = child.wait_with_output().unwrap();
            panic!("still running without a window; stderr: {}", String::from_utf8_lossy(&out.stderr));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let out = child.wait_with_output().unwrap();
    Ran {
        out,
        callers: callers.load(Ordering::SeqCst),
        remembers: remembers.load(Ordering::SeqCst),
        config: dir.path().join("config/phlow/config.toml").exists(),
    }
}

#[test]
fn a_window_that_cannot_open_ends_the_process_with_a_message_and_a_failure_code() {
    let Ran { out, callers, remembers, config } = run(&[]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "stderr: {stderr}");
    assert!(stderr.contains("phlow: could not open the window"), "stderr: {stderr}");
    assert!(callers > 0, "nobody asked for the media keys; stderr: {stderr}");
    assert!(remembers, "it did not look for what the last run left");
    assert!(config, "there is no file to put settings in");
}

#[test]
fn a_pose_and_a_bench_have_nothing_to_do_with_the_desktop_and_leave_no_trace() {
    for flags in [&["--pose", "rest"][..], &["--bench"]] {
        let Ran { out, callers, remembers, config } = run(flags);
        assert_eq!(out.status.code(), Some(1));
        assert_eq!(callers, 0, "{flags:?}: {}", String::from_utf8_lossy(&out.stderr));
        assert!(!remembers, "{flags:?} has to do with the state of the real player");
        assert!(!config, "{flags:?} made a config");
    }
}
