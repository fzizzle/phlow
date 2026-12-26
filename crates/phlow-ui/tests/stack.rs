use std::time::{Duration, Instant};

use phlow_theme::builtin_glass;
use phlow_ui::layout::{SizeClass, frame};
use phlow_ui::stack::{
    CoverMotion, Drag, PointerOutcome, Release, ScrollPhase, StackPose, TouchOutcome, TouchScroll,
    Wheel, drag_unit, hit, mounted_span, paint_order, place, veil,
};

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

#[test]
fn the_two_stacks_have_different_reach() {
    let t = builtin_glass();
    let f = frame(840., 1400.);
    let p = t.flow(true);
    for (d, x, scale) in [
        (0., 0., 1.),
        (0.5, 184.8, 0.87),
        (1., 252., 0.74),
        (2., 327.6, 0.705),
    ] {
        let (a, b) = place(d, f.cover, p);
        assert!((a - x).abs() < 0.001 && (b - scale).abs() < 0.0001);
    }
    assert_eq!(mounted_span(f.w, f.cover, p, f.class), 4);
    assert!((place(1., 440., t.flow(false)).0 - 299.2).abs() < 0.001);
    assert!((veil(4., p) - 0.93).abs() < 0.0001);
    let pose = StackPose::at(&f, 9, 4., p);
    assert_eq!(hit(&pose, 600., 286.), Some(4)); // overlap
    assert_eq!(hit(&pose, 660., 286.), Some(5)); // exposed neighbour
    assert_eq!(hit(&pose, 660., 80.), None);
    assert_eq!(paint_order(1, 6, 3.5).last(), Some(&4));
}

#[test]
fn retarget_preserves_velocity_but_cannot_cross_the_new_goal() {
    let mut m = CoverMotion::new(0, 100);
    m.retarget(5.);
    for _ in 0..6 {
        m.step(0.00625, 20.);
    }
    let v = m.vel;
    assert!(m.pos < 1. && v > 0.);
    m.retarget(1.);
    assert_eq!(m.vel, v);
    for _ in 0..240 {
        m.step(0.00625, 20.);
        assert!(m.pos <= 1.);
    }
    assert_eq!((m.pos, m.vel), (1., 0.));
    m.retarget(41.);
    assert_eq!((m.pos, m.vel), (41., 0.));
}

#[test]
fn large_indices_sleep_and_fractional_notches_accumulate() {
    let mut m = CoverMotion::new(180_000, 200_000);
    m.retarget(180_001.);
    assert!((0..240).any(|_| !m.step(0.00625, 20.)));
    assert_eq!(m.pos, 180_001.);
    let mut wheel = Wheel::default();
    let t = Instant::now();
    assert_eq!(wheel.lines(-1.5, t), 0);
    assert_eq!(wheel.lines(-1.5, t), 1);
    assert_eq!(wheel.lines(6., t), -2);
}

#[test]
fn flick_carries_speed_and_a_hold_cancels_it() {
    let t = Instant::now();
    for (wait, target, velocity) in [(0, 8., 18.), (91, 5., 0.)] {
        let mut d = Drag::default();
        d.down(500., 3., t);
        assert_eq!(d.moved(495., t, 200.), None);
        assert_eq!(d.moved(100., t + ms(50), 200.), Some(5.));
        let r = d.up(t + ms(50 + wait)).unwrap();
        assert_eq!((r.target, r.velocity), (target, velocity));
    }
}

#[test]
fn empty_stack_and_large_index_pose_are_safe_and_accurate() {
    let t = builtin_glass();
    let f = frame(840., 1400.);
    let p = t.flow(true);

    let empty = StackPose::at(&f, 0, 0., p);
    assert!(empty.sleeves.is_empty());
    assert_eq!(empty.nearest, None);
    assert_eq!(hit(&empty, 420., 286.), None);

    let big = StackPose::at(&f, 200_000, 180_000.25, p);
    assert_eq!(big.nearest, Some(180_000));
    assert_eq!(big.sleeves.last().map(|s| s.slot), Some(180_000));
    let front = big.sleeves.last().unwrap();
    assert_eq!(
        hit(&big, front.x + front.size * 0.5, front.y + front.size * 0.5),
        Some(180_000)
    );
}

#[test]
fn hit_excludes_rounded_corners_reflections_gaps_and_opaque_edges() {
    let t = builtin_glass();
    let f = frame(840., 1400.);
    let p = t.flow(true);
    let pose = StackPose::at(&f, 1, 0., p);
    let front = pose.sleeves[0];

    // Inside face hits.
    assert_eq!(hit(&pose, front.x + 20., front.y + 20.), Some(0));
    // Rounded corner cutout misses (corner radius is 8 px).
    assert_eq!(hit(&pose, front.x + 0.5, front.y + 0.5), None);
    assert_eq!(
        hit(&pose, front.x + front.size - 0.5, front.y + front.size - 0.5),
        None
    );
    // Reflection band below the face misses.
    assert_eq!(
        hit(&pose, front.x + front.size * 0.5, front.reflection_top + 4.),
        None
    );
    // Shadow / gap above and below misses.
    assert_eq!(hit(&pose, front.x + front.size * 0.5, front.y - 4.), None);

    // Opaque window edges never hit even when sleeves extend to the edge.
    let wide_pose = StackPose::at(&f, 9, 4., p);
    assert_eq!(hit(&wide_pose, 0., 286.), None);
    assert_eq!(hit(&wide_pose, f.w, 286.), None);
}

#[test]
fn mounted_span_respects_class_caps_and_paint_order_handles_ties() {
    let t = builtin_glass();
    let wide = t.flow(false);
    let compact = t.flow(true);
    assert_eq!(mounted_span(3840., 200., wide, SizeClass::Wide), 10);
    assert_eq!(mounted_span(3840., 200., compact, SizeClass::Compact), 4);
    assert!(paint_order(5, 3, 4.0).is_empty());
    assert_eq!(paint_order(2, 5, 3.5), vec![2, 5, 3, 4]);
}

#[test]
fn motion_clamps_ends_cancels_outward_velocity_and_continues_inward() {
    // Low end: outward (negative) velocity hits 0, cancels outward velocity, continues toward 2.
    let mut m = CoverMotion::new(1, 10);
    m.vel = -80.0;
    m.retarget(2.0);
    assert!(m.step(0.02, 20.0));
    assert_eq!(m.pos, 0.0);
    assert!(m.vel >= 0.0);
    for _ in 0..240 {
        m.step(0.00625, 20.0);
    }
    assert_eq!((m.pos, m.vel), (2.0, 0.0));

    // High end: outward (positive) velocity hits 9, cancels outward velocity, continues toward 7.
    let mut m = CoverMotion::new(8, 10);
    m.vel = 80.0;
    m.retarget(7.0);
    assert!(m.step(0.02, 20.0));
    assert_eq!(m.pos, 9.0);
    assert!(m.vel <= 0.0);
    for _ in 0..240 {
        m.step(0.00625, 20.0);
    }
    assert_eq!((m.pos, m.vel), (7.0, 0.0));

    // jump_to clamps and clears velocity.
    m.vel = 12.0;
    m.jump_to(50.0);
    assert_eq!((m.pos, m.target, m.vel), (9.0, 9.0, 0.0));
}

#[test]
fn wheel_handles_xy_reversal_timeout_and_step_cap() {
    let mut w = Wheel::default();
    let t = Instant::now();

    // Dominant axis chooses larger magnitude (x vs y).
    assert_eq!(w.lines_xy(-3.0, 1.0, t), 1);
    assert_eq!(w.lines_xy(1.0, -3.0, t), 1);

    // Reversal resets accumulated residue.
    assert_eq!(w.lines(-2.0, t), 0);
    assert_eq!(w.lines(2.0, t), 0); // reversed, residue reset to 0 then -2.0
    assert_eq!(w.lines(1.0, t), -1); // -2.0 + -1.0 = -3.0 -> -1

    // Timeout (>155 ms) resets accumulated residue.
    assert_eq!(w.lines(-2.0, t), 0);
    assert_eq!(w.lines(-1.5, t + ms(156)), 0); // residue cleared, only +1.5
    assert_eq!(w.lines(-1.5, t + ms(160)), 1);

    // Cap at 4 steps per event and discard excess whole steps while keeping fractional residue.
    assert_eq!(w.lines(-19.5, t + ms(170)), 4); // 6.5 notches -> returns 4, discards 6 whole notches, keeps +1.5 residue
    assert_eq!(w.lines(-1.5, t + ms(180)), 1); // +1.5 + +1.5 = +3.0 -> 1
}

#[test]
fn touch_scroll_moves_fractionally_projects_once_and_settles_on_idle_or_cancel() {
    let t = Instant::now();

    // Continuous movement by -delta/80 and single projection on explicit End (no double momentum).
    let mut ts = TouchScroll::default();
    let mut pos = 3.0;
    pos = ts
        .move_pixels(0.0, -80.0, false, pos, t)
        .expect("move updates position");
    assert!((pos - 4.0).abs() < 1e-9);
    pos = ts
        .move_pixels(-80.0, 10.0, false, pos, t + ms(50))
        .expect("dominant x moves position");
    assert!((pos - 5.0).abs() < 1e-9);

    let r = ts.end(pos, t + ms(50)).expect("explicit end projects once");
    assert!(r.velocity > 0.0);
    assert!(r.target >= 5.0);
    // Second End does not project again (no double momentum).
    assert_eq!(ts.end(pos, t + ms(60)), None);

    // Platform momentum events move fractionally without adding a second projection on End.
    let mut pm = TouchScroll::default();
    let p1 = pm.move_pixels(0.0, -40.0, true, 2.0, t).unwrap();
    assert!((p1 - 2.5).abs() < 1e-9);
    let r = pm.end(p1, t + ms(16)).unwrap();
    assert_eq!(r, Release { target: 3.0, velocity: 0.0 });

    // Wayland Moved-only stream settles to nearest after 100 ms idle.
    let mut wl = TouchScroll::default();
    let p = wl.move_pixels(0.0, -48.0, false, 4.0, t).unwrap();
    assert!((p - 4.6).abs() < 1e-9);
    assert_eq!(wl.poll_idle(p, t + ms(99)), None);
    assert_eq!(
        wl.poll_idle(p, t + ms(100)),
        Some(Release { target: 5.0, velocity: 0.0 })
    );

    // Cancel settles to nearest with zero velocity.
    let mut c = TouchScroll::default();
    let p = c.move_pixels(0.0, -32.0, false, 4.0, t).unwrap();
    assert_eq!(
        c.cancel(p),
        Some(Release { target: 4.0, velocity: 0.0 })
    );

    // Phased event stream with direction reversal resets velocity cleanly.
    let mut phased = TouchScroll::default();
    assert_eq!(
        phased.event(0.0, 0.0, ScrollPhase::Started, false, 5.0, t),
        TouchOutcome::None
    );
    let TouchOutcome::Move(p1) = phased.event(0.0, -80.0, ScrollPhase::Moved, false, 5.0, t + ms(20)) else {
        panic!("expected move");
    };
    let TouchOutcome::Move(p2) = phased.event(0.0, 80.0, ScrollPhase::Moved, false, p1, t + ms(40)) else {
        panic!("expected reversed move");
    };
    assert!((p2 - 5.0).abs() < 1e-9);
    let TouchOutcome::Release(r) = phased.event(0.0, 0.0, ScrollPhase::Ended, false, p2, t + ms(40)) else {
        panic!("expected release on end");
    };
    assert!(r.velocity < 0.0);
    assert_eq!(
        phased.event(0.0, 0.0, ScrollPhase::Cancelled, false, p2, t + ms(50)),
        TouchOutcome::None
    );
}

#[test]
fn pointer_release_rules_and_capture_loss() {
    let t = Instant::now();
    assert_eq!(drag_unit(100.), 96.);
    assert_eq!(drag_unit(400.), 188.);
    assert_eq!(drag_unit(700.), 260.);

    // Tap on front cover (|pos - slot| < 0.2) in same revision plays.
    let mut d = Drag::default();
    d.down_on(420., 4.1, t, Some(4), 7);
    assert_eq!(d.finish(t + ms(20), Some(4), 7, 4.1), PointerOutcome::Play(4));

    // Interrupted tap while mid-flight (|pos - slot| >= 0.2) centres instead of playing.
    d.down_on(420., 4.25, t, Some(4), 7);
    assert_eq!(d.finish(t + ms(20), Some(4), 7, 4.25), PointerOutcome::Focus(4));

    // Valid tap on neighbour centres that record.
    d.down_on(660., 4.0, t, Some(5), 7);
    assert_eq!(d.finish(t + ms(20), Some(5), 7, 4.0), PointerOutcome::Focus(5));

    // Outside release never plays.
    d.down_on(420., 4.0, t, Some(4), 7);
    assert_eq!(
        d.finish(t + ms(20), None, 7, 4.0),
        PointerOutcome::Settle(Release { target: 4.0, velocity: 0.0 })
    );

    // Revision change between press and release never plays.
    d.down_on(420., 4.0, t, Some(4), 7);
    assert_eq!(
        d.finish(t + ms(20), Some(4), 8, 4.0),
        PointerOutcome::Settle(Release { target: 4.0, velocity: 0.0 })
    );

    // Blank press never plays.
    d.down_on(660., 4.0, t, None, 7);
    assert_eq!(
        d.finish(t + ms(20), None, 7, 4.0),
        PointerOutcome::Settle(Release { target: 4.0, velocity: 0.0 })
    );

    // Capture loss via cancel clears active capture and never plays.
    d.down_on(420., 4.0, t, Some(4), 7);
    assert!(d.is_active());
    assert_eq!(d.cancel(), Some(Release { target: 4.0, velocity: 0.0 }));
    assert!(!d.is_active());
    assert_eq!(d.finish(t + ms(30), Some(4), 7, 4.0), PointerOutcome::None);
}

#[test]
fn touch_started_with_small_delta_does_not_fake_a_fling() {
    let t = Instant::now();
    let mut ts = TouchScroll::default();
    let TouchOutcome::Move(pos) = ts.event(0.0, -20.0, ScrollPhase::Started, false, 3.0, t) else {
        panic!("expected initial move on Started with delta");
    };
    assert!((pos - 3.25).abs() < 1e-9);
    let TouchOutcome::Release(r) = ts.event(0.0, 0.0, ScrollPhase::Ended, false, pos, t + ms(10)) else {
        panic!("expected release on Ended");
    };
    assert_eq!(r, Release { target: 3.0, velocity: 0.0 });
}

#[test]
fn touch_zero_delta_moves_do_not_defeat_hold_or_idle_timeout() {
    let t = Instant::now();

    // Zero-delta Moved events during a finger hold must not reset the >90 ms hold check.
    let mut held = TouchScroll::default();
    let p1 = held.move_pixels(0.0, -80.0, false, 3.0, t).unwrap();
    let p2 = held.move_pixels(0.0, -80.0, false, p1, t + ms(20)).unwrap();
    let p3 = held.move_pixels(0.0, 0.0, false, p2, t + ms(80)).unwrap();
    assert!((p3 - p2).abs() < 1e-9);
    let r = held.end(p3, t + ms(111)).unwrap(); // 91 ms after last non-zero move at t+20ms
    assert_eq!(r, Release { target: 5.0, velocity: 0.0 });

    // Zero-delta Moved events must not keep poll_idle alive past 100 ms.
    let mut idle = TouchScroll::default();
    let p = idle.move_pixels(0.0, -48.0, false, 4.0, t).unwrap();
    let _ = idle.move_pixels(0.0, 0.0, false, p, t + ms(60)).unwrap();
    assert_eq!(
        idle.poll_idle(p, t + ms(100)),
        Some(Release { target: 5.0, velocity: 0.0 })
    );
}

#[test]
fn set_count_clears_outward_velocity_at_clamped_ends() {
    // At high end (pos == new last): outward positive velocity clears, inward negative stays.
    let mut hi = CoverMotion::new(4, 10);
    hi.vel = 12.0;
    hi.set_count(5);
    assert_eq!((hi.pos, hi.vel), (4.0, 0.0));

    let mut hi_inward = CoverMotion::new(4, 10);
    hi_inward.vel = -12.0;
    hi_inward.set_count(5);
    assert_eq!((hi_inward.pos, hi_inward.vel), (4.0, -12.0));

    // At low end (pos == 0): outward negative velocity clears, inward positive stays.
    let mut lo = CoverMotion::new(0, 10);
    lo.vel = -12.0;
    lo.set_count(5);
    assert_eq!((lo.pos, lo.vel), (0.0, 0.0));

    let mut lo_inward = CoverMotion::new(0, 10);
    lo_inward.vel = 12.0;
    lo_inward.set_count(5);
    assert_eq!((lo_inward.pos, lo_inward.vel), (0.0, 12.0));
}

#[test]
fn the_spring_tail_never_wobbles_by_a_pixel() {
    // Device pixels at 1.5: as a move ends, no edge of any cover may step back.
    let t = builtin_glass();
    for (w, h) in [(840., 1400.), (420., 880.), (1600., 1000.)] {
        let f = frame(w, h);
        let p = t.flow(w < 900.);
        for to in [6., 4.] {
            let mut m = CoverMotion::new(5, 12);
            m.retarget(to);
            let mut last: Vec<(usize, [i32; 3], [i32; 3])> = Vec::new();
            while m.step(0.00625, 20.) {
                if (m.pos - to).abs() > 0.1 {
                    continue;
                }
                let pose = StackPose::at_scale(&f, 12, m.pos, p, 1.5, 8.);
                for s in &pose.sleeves {
                    let edges = [s.x, s.x + s.size, s.y].map(|v| (v * 1.5).round() as i32);
                    match last.iter_mut().find(|l| l.0 == s.slot) {
                        None => last.push((s.slot, edges, [0; 3])),
                        Some((_, old, way)) => {
                            for k in 0..3 {
                                let step = (edges[k] - old[k]).signum();
                                assert!(step == 0 || way[k] == 0 || step == way[k], "slot {} edge {k} at {w}: {}", s.slot, m.pos);
                                if step != 0 {
                                    way[k] = step;
                                }
                            }
                            *old = edges;
                        }
                    }
                }
            }
        }
    }
}
