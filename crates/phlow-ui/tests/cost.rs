//! The clock of the frame probe.

use std::time::{Duration, Instant};

use phlow_ui::cost::{Cost, start, take, thread_time};

#[test]
fn waiting_is_not_work() {
    let (clock, cpu) = (Instant::now(), thread_time());
    std::thread::sleep(Duration::from_millis(60));
    let waited = thread_time() - cpu;
    assert!(clock.elapsed() >= Duration::from_millis(60) && waited < Duration::from_millis(30), "{waited:?}");

    let (cpu, mut n) = (thread_time(), 0u64);
    while thread_time() - cpu < Duration::from_millis(5) {
        n = std::hint::black_box(n.wrapping_mul(31) + 1);
        assert!(clock.elapsed() < Duration::from_secs(20), "the time of the thread stands still");
    }
}

#[test]
fn nothing_is_counted_until_it_is_asked_for() {
    assert_eq!(take(), Cost::default());
    start();
    assert_eq!(take(), Cost::default());
}
