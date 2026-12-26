//! Which covers the room light asks for, and when it asks again.

use std::time::{Duration, Instant};

use phlow_library::CoverKey;
use phlow_ui::light::{Art, Dimmer, RoomKey, RoomLight};

fn art(n: u128) -> Option<Art> {
    Some(Art { key: CoverKey(n), bg: [1, 2, 3], light: false, tinge: None })
}

fn key(n: u128) -> RoomKey {
    art(n).unwrap().into()
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// Delivers cover `n` and its bake.
fn deliver(l: &mut RoomLight<&'static str>, n: u128, field: &'static str, now: Instant) {
    let bake = l.cover(CoverKey(n)).expect("the wanted cover starts a bake");
    assert!(l.baked(bake, field, now));
}

#[test]
fn a_cover_is_requested_once_while_in_flight() {
    let t = Instant::now();
    let mut l = RoomLight::new(false);
    assert_eq!(l.select(art(1), "flat", t), Some(CoverKey(1)));
    assert_eq!(l.select(art(1), "flat", t), None, "in flight");
    assert_eq!(l.cover(CoverKey(1)), Some(key(1)));
    assert_eq!(l.select(art(1), "flat", t), None, "baking");
    assert!(l.baked(key(1), "one", t));
    assert_eq!(l.select(art(1), "flat", t), None, "pinned");
}

#[test]
fn returning_to_a_cover_after_a_flat_album_requests_it_again() {
    let mut t = Instant::now();
    let mut l = RoomLight::new(false);
    let _ = l.select(art(1), "flat", t);
    deliver(&mut l, 1, "one", t);
    assert_eq!(l.select(None, "flat", t), None);
    t += ms(600);
    assert_eq!(l.sample(t).unwrap().to, "flat");
    // Cover 1 has been pruned by now: it must load again, not stay flat.
    t += ms(1);
    assert_eq!(l.select(art(1), "flat", t), Some(CoverKey(1)));
    deliver(&mut l, 1, "one", t);
    t += ms(600);
    assert_eq!(l.sample(t).unwrap().to, "one");
    assert!(l.steady(t));
}

#[test]
fn a_superseded_request_is_sent_again_on_return() {
    // The library drops queued requests when a new batch arrives, without an answer.
    let t = Instant::now();
    let mut l = RoomLight::<&str>::new(false);
    assert_eq!(l.select(art(1), "flat", t), Some(CoverKey(1)));
    assert_eq!(l.select(art(2), "flat", t), Some(CoverKey(2)));
    assert_eq!(l.select(art(1), "flat", t), Some(CoverKey(1)));
}

#[test]
fn a_cover_that_lands_while_unwanted_can_be_requested_again() {
    let t = Instant::now();
    let mut l = RoomLight::new(false);
    let _ = l.select(art(1), "flat", t);
    let _ = l.select(None, "flat", t);
    assert_eq!(l.cover(CoverKey(1)), None, "nothing to bake for an unwanted cover");
    assert_eq!(l.select(art(1), "flat", t), Some(CoverKey(1)));
}

#[test]
fn a_failed_load_settles_flat_without_a_request_loop_and_retries_after_a_snapshot() {
    let mut t = Instant::now();
    let mut l = RoomLight::new(false);
    let _ = l.select(art(1), "flat", t);
    l.cover_failed(CoverKey(1));
    for _ in 0..5 {
        assert_eq!(l.select(art(1), "flat", t), None, "no retry within one snapshot");
        t += ms(200);
    }
    assert_eq!(l.sample(t).unwrap().to, "flat");
    assert!(l.steady(t), "a failed cover must still settle, so pose-ready prints");

    l.allow_retries();
    assert_eq!(l.select(art(1), "flat", t), Some(CoverKey(1)), "a new snapshot retries");
    assert_eq!(l.select(art(1), "flat", t), None);
    deliver(&mut l, 1, "one", t);
    t += ms(600);
    assert_eq!(l.sample(t).unwrap().to, "one");
}

#[test]
fn a_failure_from_before_a_snapshot_leaves_the_snapshot_its_retry() {
    let t = Instant::now();
    let mut l = RoomLight::<&str>::new(false);
    // Still on its way when the library changes.
    assert_eq!(l.select(art(1), "flat", t), Some(CoverKey(1)));
    l.allow_retries();
    assert_eq!(l.select(art(1), "flat", t), None, "one request at a time");
    assert!(l.cover_failed(CoverKey(1)));
    assert_eq!(l.select(art(1), "flat", t), Some(CoverKey(1)), "the new library is asked");
    l.cover_failed(CoverKey(1));
    assert_eq!(l.select(art(1), "flat", t), None, "once");
    // Another cover was asked for meanwhile.
    l.allow_retries();
    assert_eq!(l.select(art(1), "flat", t), Some(CoverKey(1)));
    l.allow_retries();
    assert_eq!(l.select(art(2), "flat", t), Some(CoverKey(2)));
    assert!(!l.cover_failed(CoverKey(1)));
    assert_eq!(l.select(art(1), "flat", t), Some(CoverKey(1)));
}

#[test]
fn a_cover_failing_after_another_was_shown_fades_to_flat_and_settles() {
    let mut t = Instant::now();
    let mut l = RoomLight::new(false);
    let _ = l.select(art(1), "flat", t);
    deliver(&mut l, 1, "one", t);
    let _ = l.select(art(2), "flat", t);
    l.cover_failed(CoverKey(2));
    assert!(!l.steady(t));
    let _ = l.select(art(2), "flat", t);
    t += ms(600);
    assert_eq!(l.sample(t).unwrap().to, "flat");
    assert!(l.steady(t));
}

/// The directory changes the room at once when it opens, and waits for the
/// keyboard to rest on a name after that.
#[test]
fn a_view_says_how_long_the_room_waits() {
    let mut t = Instant::now();
    let mut l = RoomLight::new(false);
    let _ = l.select_after(art(1), "flat", t, ms(0));
    deliver(&mut l, 1, "one", t);
    t += ms(400);
    let _ = l.select_after(art(2), "flat", t, ms(0));
    deliver(&mut l, 2, "two", t);
    assert!(l.needs_frame(t), "no wait");
    t += ms(400);
    assert!(l.steady(t));
    // The keyboard passes a name and rests on the next.
    let _ = l.select_after(art(3), "flat", t, ms(140));
    deliver(&mut l, 3, "three", t);
    t += ms(100);
    assert!(!l.needs_frame(t));
    let _ = l.select_after(art(4), "flat", t, ms(140));
    deliver(&mut l, 4, "four", t);
    assert_eq!(l.next_wake(), Some(t + ms(140)));
    assert!(!l.needs_frame(t + ms(139)));
    assert!(l.needs_frame(t + ms(141)));
    assert_eq!(l.sample(t + ms(141)).unwrap().to, "four");
}

/// The covers rest on a record, and a view opens on the same one before their
/// 100 ms are over.
#[test]
fn a_view_that_opens_does_not_wait_out_what_the_covers_began() {
    let mut t = Instant::now();
    let mut l = RoomLight::new(false);
    let _ = l.select_after(art(1), "flat", t, ms(0));
    deliver(&mut l, 1, "one", t);
    let _ = l.select_after(art(2), "flat", t, ms(100));
    deliver(&mut l, 2, "two", t);
    t += ms(10);
    assert!(!l.needs_frame(t));
    assert_eq!(l.select_after(art(2), "flat", t, ms(0)), None, "its field is there");
    assert!(l.needs_frame(t), "at once");
    // The other way round nothing waits longer than it would have.
    t += ms(400);
    let _ = l.select_after(art(3), "flat", t, ms(100));
    deliver(&mut l, 3, "three", t);
    let _ = l.select_after(art(3), "flat", t + ms(50), ms(140));
    assert_eq!(l.next_wake(), Some(t + ms(100)));
}

#[test]
fn the_light_glides_to_the_strength_a_view_wants() {
    let t = Instant::now();
    let mut d = Dimmer::default();
    assert_eq!((d.at(t), d.moving(t)), (1.0, false));
    d.aim(0.62, true, t);
    assert_eq!(d.at(t), 1.0);
    assert!((d.at(t + ms(170)) - 0.81).abs() < 0.01, "as long as a change of cover takes");
    // Aimed at the same again by each frame: nothing starts over.
    d.aim(0.62, true, t + ms(170));
    assert!(d.moving(t + ms(339)));
    assert_eq!((d.at(t + ms(340)), d.moving(t + ms(340))), (0.62, false));
    // Back, from where it is.
    d.aim(1.0, true, t + ms(400));
    d.aim(0.62, true, t + ms(570));
    assert!((d.at(t + ms(570)) - 0.81).abs() < 0.01);
    // Without motion it is there at once.
    d.aim(1.0, false, t + ms(600));
    assert_eq!((d.at(t + ms(600)), d.moving(t + ms(600))), (1.0, false));
}
