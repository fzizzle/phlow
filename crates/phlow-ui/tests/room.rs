use std::time::{Duration, Instant};

use phlow_ui::room::RoomClock;

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

#[test]
fn late_art_does_not_replace_the_new_selection() {
    let t = Instant::now();
    let mut r = RoomClock::new(1);
    r.select(2, t, ms(100));
    r.select(3, t + ms(50), ms(100));
    r.ready(2, t + ms(110));
    r.ready(3, t + ms(120));
    assert!(!r.needs_frame(t + ms(149)));
    assert_eq!(r.sample(t + ms(150)), (1, 3, 0.));
    assert_eq!(r.sample(t + ms(320)), (1, 3, 0.5));
    assert_eq!(r.sample(t + ms(490)), (3, 3, 1.));
    assert!(!r.needs_frame(t + ms(491)));
}

#[test]
fn first_ready_field_shows_immediately() {
    let t = Instant::now();
    let mut r = RoomClock::new(42);
    assert!(!r.needs_frame(t));
    assert_eq!(r.sample(t), (42, 42, 1.0));
}

#[test]
fn waits_for_readiness_after_stability_delay() {
    let t = Instant::now();
    let mut r = RoomClock::new(1);
    r.select(2, t, ms(100));
    // Past the 100 ms delay, but art is not ready yet.
    assert!(!r.needs_frame(t + ms(150)));
    assert_eq!(r.sample(t + ms(150)), (1, 1, 1.0));

    // Art arrives at t + 200 ms: fade begins immediately from 200 ms.
    r.ready(2, t + ms(200));
    assert!(r.needs_frame(t + ms(200)));
    assert_eq!(r.sample(t + ms(200)), (1, 2, 0.0));
    assert_eq!(r.sample(t + ms(370)), (1, 2, 0.5));
    assert_eq!(r.sample(t + ms(540)), (2, 2, 1.0));
    assert!(!r.needs_frame(t + ms(540)));
}

#[test]
fn only_latest_eligible_change_queues_during_fade() {
    let t = Instant::now();
    let mut r = RoomClock::new(1);
    // Start a fade 1 -> 2 at t + 100 ms (completes at t + 440 ms).
    r.select(2, t, ms(100));
    r.ready(2, t + ms(10));
    assert_eq!(r.sample(t + ms(100)), (1, 2, 0.0));

    // Mid-fade, select and ready 3, then select and ready 4.
    r.select(3, t + ms(120), ms(100));
    r.ready(3, t + ms(130));
    r.select(4, t + ms(200), ms(100));
    r.ready(4, t + ms(210));

    // First blend must complete undisturbed at t + 440 ms.
    assert_eq!(r.sample(t + ms(270)), (1, 2, 0.5));
    assert!(r.needs_frame(t + ms(439)));

    // At t + 440 ms, 1 -> 2 ends and queued 4 starts fading (3 was dropped).
    assert_eq!(r.sample(t + ms(440)), (2, 4, 0.0));
    assert!(r.needs_frame(t + ms(440)));
    assert_eq!(r.sample(t + ms(610)), (2, 4, 0.5));
    assert_eq!(r.sample(t + ms(780)), (4, 4, 1.0));
    assert!(!r.needs_frame(t + ms(780)));
}

#[test]
fn returning_to_current_field_cancels_pending_and_queued() {
    let t = Instant::now();
    let mut r = RoomClock::new(1);

    // Steady at 1: select 2, then return to 1 -> cancels 2.
    r.select(2, t, ms(100));
    r.select(1, t + ms(40), ms(100));
    r.ready(2, t + ms(60));
    assert!(!r.needs_frame(t + ms(200)));
    assert_eq!(r.sample(t + ms(200)), (1, 1, 1.0));

    // Start fade 1 -> 2 at t + 300 ms (ends at t + 640 ms).
    r.select(2, t + ms(200), ms(100));
    r.ready(2, t + ms(210));
    assert_eq!(r.sample(t + ms(300)), (1, 2, 0.0));

    // Queue 3, then return to current target 2 -> cancels 3.
    r.select(3, t + ms(350), ms(100));
    r.ready(3, t + ms(360));
    r.select(2, t + ms(400), ms(100));
    assert_eq!(r.sample(t + ms(640)), (2, 2, 1.0));
    assert!(!r.needs_frame(t + ms(640)));
}

#[test]
fn reduced_motion_swaps_immediately() {
    let t = Instant::now();
    let mut r = RoomClock::with_reduced_motion(1, true);

    // Selecting without readiness keeps the current field and requests no frames.
    r.select(2, t, ms(100));
    assert!(!r.needs_frame(t));
    assert_eq!(r.sample(t), (1, 1, 1.0));

    // As soon as 2 is ready, it swaps immediately without waiting 100 ms or fading 340 ms.
    r.ready(2, t + ms(10));
    assert!(!r.needs_frame(t + ms(10)));
    assert_eq!(r.sample(t + ms(10)), (2, 2, 1.0));

    // Enabling reduced motion mid-fade snaps straight to the destination.
    let mut r2 = RoomClock::new(10);
    r2.select(20, t, ms(100));
    r2.ready(20, t);
    assert_eq!(r2.sample(t + ms(270)), (10, 20, 0.5));
    r2.set_reduced_motion(true);
    assert!(!r2.needs_frame(t + ms(270)));
    assert_eq!(r2.sample(t + ms(270)), (20, 20, 1.0));
}

// ---- The Room wrapper pins only live fields around the clock ----

use phlow_ui::room::Room;

#[test]
fn room_shows_the_first_wanted_field_at_once_and_ignores_stale_art() {
    let t = Instant::now();
    let mut r: Room<u32, &'static str> = Room::new(false);
    assert!(r.sample(t).is_none());
    r.select(1, t);
    r.select(2, t + ms(10));
    assert!(!r.ready(1, "one", t + ms(20)));
    assert!(r.sample(t + ms(20)).is_none());
    assert!(r.ready(2, "two", t + ms(30)));
    let f = r.sample(t + ms(30)).unwrap();
    assert_eq!((f.from, f.to, f.mix), ("two", "two", 1.0));
    assert!(!r.needs_frame(t + ms(30)));
    assert_eq!(r.pinned(), 1);
}

#[test]
fn room_fades_then_unpins_the_old_field() {
    let t = Instant::now();
    let mut r: Room<u32, &'static str> = Room::new(false);
    r.select(1, t);
    r.ready(1, "one", t);
    r.select(2, t);
    r.select(3, t + ms(50));
    assert!(!r.ready(2, "two", t + ms(110)));
    assert!(r.ready(3, "three", t + ms(120)));
    assert_eq!(r.next_wake(), Some(t + ms(150)));
    assert!(!r.needs_frame(t + ms(149)));
    let f = r.sample(t + ms(320)).unwrap();
    assert_eq!((f.from_key, f.to_key), (1, 3));
    assert_eq!((f.from, f.to, f.mix), ("one", "three", 0.5));
    assert!(r.is_pinned(1) && r.is_pinned(3) && !r.is_pinned(2));
    let f = r.sample(t + ms(490)).unwrap();
    assert_eq!((f.from, f.to, f.mix), ("three", "three", 1.0));
    assert!(!r.is_pinned(1));
    assert_eq!(r.pinned(), 1);
}

#[test]
fn room_returning_to_the_current_field_cancels_demand() {
    let t = Instant::now();
    let mut r: Room<u32, &'static str> = Room::new(false);
    r.select(1, t);
    r.ready(1, "one", t);
    r.select(2, t + ms(5));
    assert!(r.needs_field(2));
    r.select(1, t + ms(20));
    assert_eq!(r.wanted(), Some(1));
    assert!(!r.needs_field(2));
    assert!(!r.ready(2, "two", t + ms(30)));
    assert_eq!(r.next_wake(), None);
    let f = r.sample(t + ms(400)).unwrap();
    assert_eq!((f.from, f.to, f.mix), ("one", "one", 1.0));
}

#[test]
fn reduced_room_swaps_without_animation_frames() {
    let t = Instant::now();
    let mut r: Room<u32, &'static str> = Room::new(true);
    r.select(1, t);
    r.ready(1, "one", t);
    r.select(2, t + ms(5));
    r.ready(2, "two", t + ms(6));
    assert!(!r.needs_frame(t + ms(6)));
    let f = r.sample(t + ms(6)).unwrap();
    assert_eq!((f.from, f.to, f.mix), ("two", "two", 1.0));
    assert_eq!(r.pinned(), 1);
}
