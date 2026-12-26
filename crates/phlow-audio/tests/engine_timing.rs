//! End-to-end timing tests proving the sleeping engine thread wakes without any command
//! for a natural end, a sample-rate change, a delayed read error and a sink failure.
//! Exact wake-interval math is covered on a controlled clock in `engine::tests`.

use crate::common;

use common::*;
use phlow_audio::{AudioCmd, AudioEvent, StreamSpec, Timing};
use std::time::{Duration, Instant};

/// Long status interval so periodic statuses cannot mask a missed event wakeup.
fn quiet_timing() -> Timing {
    Timing { status_every: Duration::from_secs(5), ..Timing::default() }
}

/// Wide enough to stay green on a busy machine, while still far below the 5 s status timer.
const PROMPT: Duration = Duration::from_millis(400);

#[test]
fn silent_preview_follows_the_sample_rate_across_streams() {
    use phlow_audio::{NullSink, Sink, StreamClock};
    use std::sync::Arc;

    let mut sink = NullSink::realtime();
    for (epoch, rate) in [(1, 44_100), (2, 48_000)] {
        let spec = StreamSpec { rate, channels: 2 };
        let clock = Arc::new(StreamClock::new(epoch, spec));
        let frames = rate as usize / 5; // 200 ms, already buffered.
        let (mut writer, reader) = rtrb::RingBuffer::new(frames * 2);
        writer.push_entire_slice(&vec![0.0; frames * 2]).unwrap();
        let start = Instant::now();
        sink.start(spec, reader, clock.clone()).unwrap();
        while clock.snapshot().consumed < frames as u64 {
            assert!(start.elapsed() < WAIT, "silent output stalled at {rate} Hz");
            std::thread::sleep(Duration::from_millis(2));
        }
        sink.stop();
        let last = clock.snapshot();
        assert_eq!(last.consumed, frames as u64);
        assert!(last.anchor.duration_since(start) >= Duration::from_millis(180));
    }
}

#[test]
fn natural_end_wakes_the_sleeping_engine() {
    let dir = tempfile::tempdir().unwrap();
    let song = dir.path().join("short.wav");
    // 800 frames at 8 kHz = 100 ms.
    write_wav(&song, 8_000, 1, 800, |i, _| 0.4 * (i as f32 * 0.2).sin());

    let mut r = rig_with(true, quiet_timing());
    r.queue(&[song], 0, true);
    // Leave one 96-frame (12 ms) block and let the engine learn ep.end and go to sleep.
    let t0 = Instant::now();
    r.ctl.consume_block_at(704, t0, WAIT).unwrap();
    r.sync();
    assert!(r.last_status().playing);

    // Consume the final block without calling sync(): the engine must wake on its own.
    std::thread::sleep(Duration::from_millis(12));
    let finished = Instant::now();
    r.ctl.consume_block_at(96, finished, WAIT).unwrap();

    let told = loop {
        match r.rx.recv_timeout(WAIT).expect("natural end status did not arrive") {
            AudioEvent::Status(s) if !s.playing => break Instant::now(),
            _ => {}
        }
    };
    let late = told.saturating_duration_since(finished);
    r.h.send(AudioCmd::Shutdown);
    assert!(late < PROMPT, "natural end was reported {late:?} after the last block");
}

#[test]
fn rate_change_wakes_the_sleeping_engine() {
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("first_8k.wav");
    let second = dir.path().join("second_16k.wav");
    // Four 480-frame (60 ms) blocks at 8 kHz, then 0.5 s at 16 kHz.
    write_wav(&first, 8_000, 1, 1_920, |i, _| 0.4 * (i as f32 * 0.2).sin());
    write_wav(&second, 16_000, 1, 8_000, |i, _| 0.4 * (i as f32 * 0.1).sin());

    let mut r = rig_with(true, quiet_timing());
    r.queue(&[first, second], 0, true);
    let k1 = r.keys[1];

    // Consume three 480-frame blocks so block_len = 480 (60 ms) and one block remains.
    let block_dur = Duration::from_millis(60);
    let base = Instant::now();
    r.ctl.consume_block_at(480, base - block_dur * 2, WAIT).unwrap();
    r.ctl.consume_block_at(480, base - block_dur, WAIT).unwrap();
    r.ctl.consume_block_at(480, base, WAIT).unwrap();
    r.sync();
    assert_eq!(r.ctl.specs(), vec![StreamSpec { rate: 8_000, channels: 1 }]);

    // Consume the final block of the 8 kHz epoch without sync(); the sleeping engine must
    // wake and open the 16 kHz stream on its own.
    std::thread::sleep(block_dur);
    let drained = Instant::now();
    r.ctl.consume_block_at(480, drained, WAIT).unwrap();

    let deadline = Instant::now() + WAIT;
    let switched = loop {
        if r.ctl.specs().len() == 2 {
            break Instant::now();
        }
        assert!(Instant::now() < deadline, "new stream never opened after rate change");
        std::thread::sleep(Duration::from_millis(2));
    };
    let switch_late = switched.saturating_duration_since(drained);
    assert_eq!(
        r.ctl.specs(),
        vec![StreamSpec { rate: 8_000, channels: 1 }, StreamSpec { rate: 16_000, channels: 1 }]
    );
    assert!(switch_late < PROMPT, "16 kHz stream opened {switch_late:?} after old epoch drained");

    // First frame of the new stream announces the second track without sync().
    r.ctl.consume(1, WAIT).unwrap();
    let started = loop {
        match r.rx.recv_timeout(WAIT).expect("second track never started") {
            AudioEvent::TrackStarted { key, .. } if key == k1 => break Instant::now(),
            _ => {}
        }
    };
    let start_late = started.saturating_duration_since(switched);
    r.h.send(AudioCmd::Shutdown);
    assert!(start_late < PROMPT, "second track started {start_late:?} after stream opened");
}

#[test]
fn delayed_read_error_wakes_the_sleeping_engine() {
    let dir = tempfile::tempdir().unwrap();
    // 8_820 frames at 44.1 kHz = 200 ms; header_only_wav is also 44.1 kHz mono so its read
    // failure is queued at frame 8_820 in the same epoch.
    let a = short_wav(dir.path(), "a.wav", 8_820);
    let bad = header_only_wav(dir.path(), "bad.wav");
    let c = short_wav(dir.path(), "c.wav", 8_820);

    let mut r = rig_with(true, quiet_timing());
    r.queue(&[a, bad, c], 0, true);
    let bad_key = r.keys[1];

    // Advance close to the boundary so the worker decodes past `bad` and queues its error.
    let t0 = Instant::now();
    r.ctl.consume_block_at(7_938, t0, WAIT).unwrap();
    assert!(r.ctl.wait_buffered(8_820 + 100, WAIT), "worker did not decode past the bad item");
    r.sync();
    assert!(r.errors().is_empty(), "error fired before its frame was reached");

    // Cross frame 8_820 without calling sync(): the sleeping engine must wake and report it.
    std::thread::sleep(Duration::from_millis(20));
    let reached = Instant::now();
    r.ctl.consume_block_at(882, reached, WAIT).unwrap();

    let told = loop {
        match r.rx.recv_timeout(WAIT).expect("delayed read error did not arrive") {
            AudioEvent::Error { key, .. } if key == bad_key => break Instant::now(),
            _ => {}
        }
    };
    let late = told.saturating_duration_since(reached);
    r.h.send(AudioCmd::Shutdown);
    assert!(late < PROMPT, "delayed read error arrived {late:?} after its frame was reached");
}

#[test]
fn sink_failure_wakes_the_sleeping_engine() {
    let dir = tempfile::tempdir().unwrap();
    let song = long_wav(dir.path(), "song.wav", 440.0, 3);

    let mut r = rig_with(true, quiet_timing());
    r.queue(&[song], 0, true);
    let k0 = r.keys[0];
    r.consume(96);
    assert!(r.last_status().playing);

    // Report a sink failure without sending any command: LOOK_AGAIN (100 ms) must catch it.
    let failed_at = Instant::now();
    assert!(r.ctl.fail("device lost"), "no running stream to fail");

    let mut saw_error = false;
    let mut saw_stopped = false;
    while !saw_error || !saw_stopped {
        match r.rx.recv_timeout(WAIT).expect("sink failure events did not arrive") {
            AudioEvent::Error { key, message } if key == k0 && message == "device lost" => saw_error = true,
            AudioEvent::Status(s) if !s.playing => saw_stopped = true,
            _ => {}
        }
    }
    let late = Instant::now().saturating_duration_since(failed_at);
    r.h.send(AudioCmd::Shutdown);
    assert!(late < PROMPT, "sink failure was handled {late:?} after it occurred");
}
