//! Hints show after 360 ms of hover, at once on keyboard focus.

use std::time::{Duration, Instant};

use phlow_ui::tooltip::{HOVER_DELAY, HintClock};

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

#[test]
fn hover_waits_360_ms_and_leaving_cancels() {
    let t = Instant::now();
    let mut h = HintClock::new();
    assert_eq!(HOVER_DELAY, ms(360));
    h.hover(1, t);
    assert_eq!(h.visible(t + ms(359)), None);
    assert_eq!(h.next_wake(), Some(t + ms(360)));
    assert_eq!(h.visible(t + ms(360)), Some(1));
    h.leave(1);
    assert_eq!(h.visible(t + ms(400)), None);
    h.hover(2, t + ms(500));
    h.leave(2);
    assert_eq!(h.visible(t + ms(900)), None);
    assert_eq!(h.next_wake(), None);
}

#[test]
fn moving_between_controls_restarts_the_delay() {
    let t = Instant::now();
    let mut h = HintClock::new();
    h.hover(1, t);
    assert_eq!(h.visible(t + ms(400)), Some(1));
    h.hover(2, t + ms(410));
    assert_eq!(h.visible(t + ms(500)), None);
    assert_eq!(h.visible(t + ms(770)), Some(2));
    // Re-entering the same control does not restart it.
    h.hover(2, t + ms(780));
    assert_eq!(h.visible(t + ms(781)), Some(2));
}

#[test]
fn keyboard_focus_shows_at_once_and_pointer_down_hides() {
    let t = Instant::now();
    let mut h = HintClock::new();
    h.focus(3, true, t);
    assert_eq!(h.visible(t), Some(3));
    h.leave(3);
    assert_eq!(h.visible(t + ms(1)), Some(3), "a pointer leaving does not hide a keyboard hint");
    h.pointer_down();
    assert_eq!(h.visible(t + ms(2)), None);
    h.focus(4, false, t + ms(3));
    assert_eq!(h.visible(t + ms(1000)), None, "pointer focus shows nothing by itself");
    h.focus(5, true, t + ms(4));
    h.blur(5);
    assert_eq!(h.visible(t + ms(5)), None);
}
