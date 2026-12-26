//! The cover stack's controller. One object holds motion, gesture and
//! the reduced-motion ghost; the root only forwards events and paints its pose.

use std::time::{Duration, Instant};

use phlow_theme::builtin_glass;
use phlow_ui::layout::frame;
use phlow_ui::stack::{CoverStack, MotionStyle, ScrollPhase, StackPose, spot_rects};

const OMEGA: f64 = 20.0;
const FRAME: Duration = Duration::from_micros(6250);

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// A stack of `n` records at `front`, with the pose the window last painted.
fn stack(n: usize, front: usize, t: Instant) -> CoverStack {
    let mut s = CoverStack::default();
    s.sync(1, n, front, front, t);
    repaint(&mut s);
    s
}

fn repaint(s: &mut CoverStack) {
    let theme = builtin_glass();
    let f = frame(840., 1400.);
    s.pose = StackPose::at(&f, s.len(), s.pos(), theme.flow(true));
}

/// Steps frames from `t` until the stack rests; returns when it did.
fn settle(s: &mut CoverStack, style: MotionStyle, mut t: Instant) -> Instant {
    for _ in 0..400 {
        t += FRAME;
        if !s.step(style, OMEGA, t) {
            return t;
        }
    }
    panic!("the stack never rested");
}

#[test]
fn a_wheel_notch_travels_one_record_and_then_asks_for_no_frames() {
    let t = Instant::now();
    let mut s = stack(20, 5, t);
    assert!(!s.step(MotionStyle::Full, OMEGA, t), "at rest");
    assert!(s.lines(0., -3., MotionStyle::Full, t));
    assert!(s.step(MotionStyle::Full, OMEGA, t + FRAME));
    assert!(s.pos() > 5. && s.pos() < 6., "the first frame already moves: {}", s.pos());
    let end = settle(&mut s, MotionStyle::Full, t);
    assert_eq!((s.pos(), s.nearest()), (6., Some(6)));
    assert!(!s.step(MotionStyle::Full, OMEGA, end + ms(500)));
    // A second notch counts from the destination, not from where the covers are.
    s.lines(0., -3., MotionStyle::Full, end);
    s.step(MotionStyle::Full, OMEGA, end + FRAME);
    s.lines(0., -3., MotionStyle::Full, end + FRAME);
    assert_eq!(s.target(), 8);
}

#[test]
fn a_fresh_motion_after_a_long_rest_does_not_jump() {
    let t = Instant::now();
    let mut s = stack(20, 5, t);
    let later = t + Duration::from_secs(60);
    s.go_to(6, MotionStyle::Full, later);
    s.step(MotionStyle::Full, OMEGA, later + ms(1));
    assert!(s.pos() < 5.01, "the rest is not part of the first step: {}", s.pos());
}

#[test]
fn a_glide_that_reduced_motion_cuts_short_fades_too() {
    for (style, fades) in [(MotionStyle::Reduced, true), (MotionStyle::Off, false)] {
        let t = Instant::now();
        let mut s = stack(10, 3, t);
        s.go_to(8, MotionStyle::Full, t);
        assert!(s.step(MotionStyle::Full, OMEGA, t + ms(40)));
        let from = s.pos();
        assert!(from > 3. && from < 8.);
        assert_eq!(s.step(style, OMEGA, t + ms(50)), fades, "{style:?}");
        assert_eq!(s.pos(), 8.);
        assert_eq!(s.ghost(t + ms(50)), fades.then_some((from, 0.0)), "{style:?}");
        assert!(!s.step(style, OMEGA, t + ms(150)) && s.at_rest());
    }
}

#[test]
fn reduced_motion_holds_the_old_pose_and_fades_in_the_new_one() {
    let t = Instant::now();
    let mut s = stack(20, 5, t);
    s.go_to(8, MotionStyle::Reduced, t);
    assert_eq!(s.pos(), 8., "no travel");
    let (old, alpha) = s.ghost(t + ms(50)).expect("the old pose is held");
    assert_eq!(old, 5.);
    assert!((alpha - 0.5).abs() < 0.01);
    assert!(s.step(MotionStyle::Reduced, OMEGA, t + ms(50)));
    assert!(!s.step(MotionStyle::Reduced, OMEGA, t + ms(100)));
    assert_eq!(s.ghost(t + ms(100)), None);

    // A theme with motion off skips even the fade.
    s.go_to(3, MotionStyle::Off, t + ms(200));
    assert_eq!((s.pos(), s.ghost(t + ms(200))), (3., None));
    assert!(!s.step(MotionStyle::Off, OMEGA, t + ms(201)));
}

#[test]
fn a_drag_follows_the_pointer_and_its_flick_carries_on() {
    let t = Instant::now();
    let mut s = stack(50, 10, t);
    s.press(420., 286., t);
    assert!(!s.drag_to(417., t + ms(8)), "within the tap threshold");
    // One drag unit (.47 of the cover) is one record.
    let x = 420. - 0.47 * 420.;
    assert!(s.drag_to(x, t + ms(50)));
    assert!((s.pos() - 11.).abs() < 1e-4, "{}", s.pos());
    assert_eq!(s.release(x, 286., MotionStyle::Full, t + ms(50)), None, "a drag never plays");
    assert!(s.target() > 11);
    settle(&mut s, MotionStyle::Full, t + ms(50));
    assert_eq!(s.pos(), s.target() as f64);
}

#[test]
fn a_tap_plays_only_the_front_record_and_centres_the_others() {
    let t = Instant::now();
    let mut s = stack(20, 5, t);
    s.press(420., 286., t);
    assert_eq!(s.release(422., 286., MotionStyle::Full, t + ms(60)), Some(5));

    s.press(660., 286., t + ms(100));
    assert_eq!(s.release(660., 286., MotionStyle::Full, t + ms(150)), None);
    assert_eq!(s.target(), 6);
}

#[test]
fn an_interrupted_flight_and_an_outside_release_never_play() {
    let t = Instant::now();
    let mut s = stack(20, 5, t);
    s.go_to(6, MotionStyle::Full, t);
    for k in 1..=8 {
        s.step(MotionStyle::Full, OMEGA, t + FRAME * k);
    }
    let caught = s.pos();
    assert!(caught > 5.2 && caught < 5.8, "in flight: {caught}");
    repaint(&mut s);
    s.press(420., 286., t + ms(50));
    assert!(!s.step(MotionStyle::Full, OMEGA, t + ms(60)), "a press holds the stack still");
    assert_eq!(s.pos(), caught);
    assert_eq!(s.release(420., 286., MotionStyle::Full, t + ms(70)), None, "caught, not played");

    let mut s = stack(20, 5, t);
    s.press(420., 286., t);
    assert_eq!(s.release(420., 900., MotionStyle::Full, t + ms(60)), None, "released outside");
    assert_eq!(s.target(), 5);
    assert!(!s.pressed());
}

#[test]
fn losing_the_window_or_the_order_ends_the_gesture() {
    let t = Instant::now();
    let mut s = stack(20, 5, t);
    s.press(420., 286., t);
    s.cancel(MotionStyle::Full, t + ms(10));
    assert!(!s.pressed());
    assert_eq!(s.release(420., 286., MotionStyle::Full, t + ms(20)), None);

    // A new order under a pressed pointer: the release belongs to nothing.
    s.press(420., 286., t + ms(30));
    s.sync(2, 8, 3, 3, t + ms(40));
    assert!(!s.pressed());
    assert_eq!((s.pos(), s.len()), (3., 8));
    assert_eq!(s.release(420., 286., MotionStyle::Full, t + ms(50)), None);
}

#[test]
fn a_new_snapshot_with_the_same_order_leaves_the_flight_alone() {
    let t = Instant::now();
    let mut s = stack(20, 5, t);
    s.go_to(7, MotionStyle::Full, t);
    s.step(MotionStyle::Full, OMEGA, t + ms(20));
    let at = s.pos();
    s.sync(1, 20, 5, 7, t + ms(21));
    assert_eq!((s.pos(), s.target()), (at, 7));

    // An album inserted before the front: the same record stays in front.
    s.sync(2, 21, 6, 8, t + ms(22));
    assert_eq!((s.nearest(), s.target()), (Some(6), 8));
    // Nothing left to show.
    s.sync(3, 0, 0, 0, t + ms(23));
    assert_eq!((s.nearest(), s.len()), (None, 0));
    assert!(!s.step(MotionStyle::Full, OMEGA, t + ms(30)));
}

#[test]
fn half_a_notch_before_a_library_change_still_counts() {
    let t = Instant::now();
    let mut s = stack(20, 5, t);
    assert!(!s.lines(0., -1.5, MotionStyle::Full, t), "half a notch moves nothing yet");
    s.sync(2, 21, 6, 6, t + ms(20));
    assert!(s.lines(0., -1.5, MotionStyle::Full, t + ms(40)), "the other half completes it");
    assert_eq!(s.target(), 7);
}

#[test]
fn the_destination_counts_as_in_front_once_it_is_called_for() {
    let t = Instant::now();
    let mut s = stack(20, 5, t);
    s.go_to(9, MotionStyle::Full, t);
    s.step(MotionStyle::Full, OMEGA, t + FRAME);
    assert_eq!(s.front(), Some(5));
    s.arrive();
    assert_eq!((s.front(), s.nearest()), (Some(9), Some(5)), "the covers still travel");
    let at = s.pos();
    // An album inserted before both: the same record is called for, and the
    // covers stay where they are beside it.
    s.sync(2, 21, 10, 10, t + FRAME);
    assert_eq!((s.front(), s.target()), (Some(10), 10));
    assert!((s.pos() - (at + 1.)).abs() < 1e-9, "{}", s.pos());
    settle(&mut s, MotionStyle::Full, t + FRAME);
    assert_eq!((s.pos(), s.front()), (10., Some(10)));

    // Any new movement ends it.
    s.go_to(14, MotionStyle::Full, t + ms(900));
    s.arrive();
    s.go_to(8, MotionStyle::Full, t + ms(901));
    assert_eq!(s.front(), Some(10));
}

#[test]
fn a_touchpad_stream_without_an_end_settles_after_100_ms() {
    let t = Instant::now();
    let mut s = stack(20, 5, t);
    assert!(s.pixels(0., -48., ScrollPhase::Moved, false, MotionStyle::Full, t));
    assert!((s.pos() - 5.6).abs() < 1e-9);
    assert_eq!(s.next_wake(), Some(t + ms(100)));
    assert!(!s.step(MotionStyle::Full, OMEGA, t + ms(50)), "the finger holds it");
    assert!(s.step(MotionStyle::Full, OMEGA, t + ms(100)), "then it settles");
    assert_eq!(s.next_wake(), None);
    settle(&mut s, MotionStyle::Full, t + ms(100));
    assert_eq!(s.pos(), 6.);
}

#[test]
fn the_wheel_is_ignored_while_the_pointer_holds_the_stack() {
    let t = Instant::now();
    let mut s = stack(20, 5, t);
    s.press(420., 286., t);
    assert!(!s.lines(0., -3., MotionStyle::Full, t));
    assert!(!s.pixels(0., -80., ScrollPhase::Moved, false, MotionStyle::Full, t));
    assert_eq!(s.pos(), 5.);
}

#[test]
fn the_travel_direction_follows_the_last_movement() {
    let t = Instant::now();
    let mut s = stack(20, 5, t);
    s.go_to(6, MotionStyle::Full, t);
    assert_eq!(s.travel(), 1);
    s.go_to(2, MotionStyle::Full, t + ms(5));
    assert_eq!(s.travel(), -1);
    s.go_to(2, MotionStyle::Full, t + ms(6));
    assert_eq!(s.travel(), -1, "staying put keeps it");
}

#[test]
fn the_spotlight_hangs_over_the_front_record() {
    // From `#spot`: 1.7 C wide when compact, art top + 1.22 C high; beam centre
    // (50%, 6%) with radii 42% / 58%, pool .10 C above the bottom, 34% / 7%.
    let (beam, pool) = spot_rects(&frame(840., 1400.));
    // The Mac window reserves space for the traffic lights above the covers.
    let top = if cfg!(target_os = "macos") { 96. } else { 76. };
    let (w, h) = (1.7 * 420., top + 1.22 * 420.);
    assert!((beam.x + beam.w / 2. - 420.).abs() < 0.01);
    assert!((beam.y + beam.h / 2. - 0.06 * h).abs() < 0.01);
    assert!((beam.w / 2. - 0.42 * w).abs() < 0.01 && (beam.h / 2. - 0.58 * h).abs() < 0.01);
    assert!((pool.y + pool.h / 2. - (h - 42.)).abs() < 0.01);
    assert!((pool.w / 2. - 0.34 * w).abs() < 0.01 && (pool.h / 2. - 0.07 * h).abs() < 0.01);
    let (beam, _) = spot_rects(&frame(1600., 1000.));
    assert!((beam.w / 2. - 0.42 * 2.1 * 440.).abs() < 0.01);
}
