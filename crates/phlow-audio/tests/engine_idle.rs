#![cfg(target_os = "linux")]

//! While a song plays the engine's thread sleeps until something is due, and is
//! still there when the next song starts. A file of its own, as it reads the
//! threads of the whole process.

mod common;

use common::*;
use phlow_audio::{AudioCmd, AudioEvent};
use std::time::{Duration, Instant};

/// How often the engine's thread has gone to sleep.
fn engine_slept() -> u64 {
    let slept = std::fs::read_dir("/proc/self/task").unwrap().flatten().find_map(|task| {
        let read = |name| std::fs::read_to_string(task.path().join(name)).ok();
        let ours = read("comm")?.trim_end() == "phlow-audio";
        let status = ours.then(|| read("status"))??;
        status.lines().find_map(|l| l.strip_prefix("voluntary_ctxt_switches:"))?.trim().parse().ok()
    });
    slept.expect("the engine's thread runs")
}

/// Two songs of three seconds, heard as a sound card would: a block every 12 ms.
#[test]
fn it_sleeps_while_a_song_plays_and_still_meets_the_next() {
    let dir = tempfile::tempdir().unwrap();
    let songs = [long_wav(dir.path(), "a.wav", 440.0, 3), long_wav(dir.path(), "b.wav", 550.0, 3)];
    let mut r = rig(false);
    r.queue(&songs, 0, true);
    let (rx, mut ctl) = (r.rx, r.ctl);
    let card = std::thread::spawn(move || {
        const BLOCK: u64 = 96;
        let begun = Instant::now();
        let mut second = None;
        for block in 0..300 {
            let at = begun + Duration::from_millis(12) * block;
            std::thread::sleep(at.saturating_duration_since(Instant::now()));
            ctl.consume(BLOCK, WAIT).unwrap();
            if BLOCK * (u64::from(block) + 1) > 24_000 {
                second.get_or_insert_with(Instant::now);
            }
        }
        second.unwrap()
    });
    std::thread::sleep(Duration::from_millis(500));
    let before = engine_slept();
    let measured = Instant::now();
    std::thread::sleep(Duration::from_secs(1));
    let dt = measured.elapsed();
    let slept = engine_slept() - before;
    let wakes_per_sec = slept as f64 / dt.as_secs_f64();
    let mut starts = 0;
    let told = loop {
        if let AudioEvent::TrackStarted { .. } = rx.recv_timeout(WAIT).expect("a song starts") {
            starts += 1;
            if starts == 2 {
                break Instant::now();
            }
        }
    };
    let late = told.saturating_duration_since(card.join().unwrap());
    r.h.send(AudioCmd::Shutdown);
    // Steady playback wakes ~12-14 times/s (100 ms sink-check ceiling + 4 Hz status),
    // versus ~98 times/s for a 10 ms polling loop. Wide bounds keep this stable on a
    // busy machine; exact scheduling math is tested on a controlled clock in engine.rs.
    assert!(wakes_per_sec <= 45.0, "it woke {slept} times in {dt:?} ({wakes_per_sec:.1}/s)");
    assert!(late < Duration::from_millis(150), "the next song was announced {late:?} after it was heard");
}
