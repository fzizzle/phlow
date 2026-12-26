//! The deck's geometry, its clock, and what a held rail sends.

use crate::common;

use std::time::{Duration, Instant};

use common::status;
use phlow_audio::{PlaybackStatus, QueueKey};
use phlow_ui::header::Rect;
use phlow_ui::player::{
    COARSE_EVERY, Pixel, Seek, SeekTo, Tick, Ticker, Volume, band, band_parts, beat, deck, extrapolate,
    fault_words, heard, links, next_beat, next_pixel, next_redraw, next_second, parts, rail_level, seek_ms,
};
use phlow_ui::{SizeClass, frame};

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

#[test]
fn the_primary_deck_has_a_full_width_rail() {
    let a = deck(&frame(840., 1400.));
    assert_eq!((a.left, a.top, a.width, a.height), (120., 1292., 600., 96.));
    assert_eq!((a.thumb, a.radius, a.seek_width), (40., 16., 576.));
    assert!(!a.speaker && !a.volume && a.previous);
    let b = deck(&frame(420., 880.));
    assert_eq!((b.width, b.labels_width), (396., 76.));
    assert!(!deck(&frame(379., 880.)).previous);
    let c = deck(&frame(900., 1000.));
    assert!(c.speaker && !c.volume);
    assert!(deck(&frame(980., 1000.)).volume);
    let d = deck(&frame(1600., 1000.));
    assert_eq!((d.left, d.top, d.thumb, d.seek_width), (192., 896., 52., 420.));
}

#[test]
fn wide_album_link_survives_partial_fit() {
    let a = links(SizeClass::Wide, 200., 80., 20., 180., 14.);
    assert_eq!((a.artist, a.album), (80., Some(100.)));
    let b = links(SizeClass::Wide, 200., 170., 20., 180., 14.);
    assert_eq!((b.artist, b.album), (124., Some(56.)));
    assert_eq!(links(SizeClass::Compact, 76., 90., 20., 60., 13.).album, None);
}

#[test]
fn position_is_clamped_and_the_timer_can_sleep() {
    let t = Instant::now();
    for (playing, expected) in [(true, 10_000), (false, 9_750)] {
        let s = status(playing, 9_750, t, 10_000);
        assert_eq!(extrapolate(&s, t + ms(500)), expected);
        assert_eq!(extrapolate(&s, t - ms(10)), 9_750);
    }
    assert_eq!(next_redraw(240_000, 480.), Some(ms(500)));
    assert_eq!(next_redraw(1_000, 10_000.), Some(Duration::from_micros(6250)));
    assert_eq!(next_redraw(0, 480.), None);
    assert_eq!(next_redraw(1000, 0.), None);
    assert_eq!(seek_ms(50., 100., 400., 9000), Some(0));
    assert_eq!(seek_ms(300., 100., 400., 9000), Some(4500));
    assert_eq!(seek_ms(800., 100., 400., 9000), Some(9000));
    assert_eq!(seek_ms(300., 100., 0., 9000), None);
    // Without a known end the seconds still pass, and no bar grows.
    let s = status(true, 9_750, t, 0);
    assert_eq!(extrapolate(&s, t + ms(500)), 10_250);
    assert_eq!(next_second(&s, t), Some((9, t + ms(250))));
    assert_eq!(next_second(&status(false, 9_750, t, 0), t), None);
    assert_eq!(next_second(&status(true, 10_000, t, 10_000), t), None);
}

#[test]
fn the_picture_waits_for_the_sound() {
    let t = Instant::now();
    let late = |playing, position_ms| PlaybackStatus { delay: ms(200), ..status(playing, position_ms, t, 60_000) };
    let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-6, "{a}, not {b}");
    near(heard(&late(true, 10_000), None, t + ms(500)), 10.3);
    near(heard(&late(false, 10_000), None, t + ms(500)), 9.8);
    near(heard(&late(true, 100), None, t), 0.0);
    near(heard(&late(true, 10_000), Some(50_000), t + ms(500)), 49.8);
    near(heard(&late(true, 59_900), None, t + ms(5000)), 59.8);
    // Without a known end the seconds still pass.
    near(heard(&PlaybackStatus { duration_ms: 0, ..late(true, 59_900) }, None, t + ms(5000)), 64.7);
    assert_eq!(extrapolate(&late(true, 10_000), t + ms(500)), 10_500);
}

// -------------------------------------------------------------------- geometry

fn centre(r: Rect) -> (f32, f32) {
    (r.x + r.w / 2.0, r.y + r.h / 2.0)
}

/// Every control of the deck, the links aside.
fn controls(w: f32, h: f32) -> Vec<Rect> {
    let p = parts(&frame(w, h));
    [p.previous, Some(p.play), Some(p.next), p.speaker, p.volume, Some(p.queue), Some(p.expand), Some(p.seek)]
        .into_iter()
        .flatten()
        .collect()
}

#[test]
fn the_deck_stands_where_the_design_puts_it() {
    let p = parts(&frame(1600., 1000.));
    assert_eq!((p.thumb.x, p.thumb.y, p.thumb.w), (208., 910., 52.));
    assert_eq!((p.title.x, p.title.y, p.title.h), (272., 915., 22.));
    assert_eq!(p.subtitle.map(|r| (r.y, r.h)), Some((937., 20.)));
    let previous = p.previous.map(centre);
    assert_eq!((previous, centre(p.play), centre(p.next)), (Some((748., 924.)), (800., 924.), (852., 924.)));
    assert_eq!((p.seek.x, p.seek.w, centre(p.seek).1, p.seek.h), (590., 420., 958., 24.));
    let volume = p.volume.unwrap();
    assert_eq!((p.speaker.map(centre), volume.x, volume.w, volume.h), (Some((1166., 936.)), 1192., 96., 24.));
    assert_eq!((centre(p.queue), centre(p.expand)), ((1322., 936.), (1370., 936.)));

    let p = parts(&frame(420., 880.));
    assert_eq!((p.thumb.x, p.thumb.y, p.thumb.w), (24., 786., 40.));
    assert_eq!((p.title.x, p.title.y, p.title.w, p.title.h), (72., 787., 76., 20.));
    assert_eq!(p.subtitle.map(|r| (r.y, r.h)), Some((807., 18.)));
    let previous = p.previous.map(centre);
    assert_eq!((previous, centre(p.play), centre(p.next)), (Some((182., 806.)), (226., 806.), (270., 806.)));
    assert_eq!((centre(p.queue), centre(p.expand)), ((322., 806.), (374., 806.)));
    assert_eq!((p.seek.x, p.seek.w, centre(p.seek).1), (24., 372., 844.));
    assert!(p.speaker.is_none() && p.volume.is_none());
}

#[test]
fn controls_keep_their_targets_and_never_touch_at_any_width() {
    for w in (320..=2600).step_by(7) {
        let w = w as f32;
        let (f, all) = (frame(w, 1000.), controls(w, 1000.));
        let (d, p) = (deck(&f), parts(&f));
        for r in &all {
            let button = r.h != 24.0;
            assert!(!button || (r.w, r.h) == (44., 44.), "{w}: {r:?}");
            assert!(r.x >= d.left && r.x + r.w <= d.left + d.width + 0.01, "{w}: {r:?} inside the deck");
            assert!(r.y >= d.top && r.y + r.h <= d.top + d.height + 0.01, "{w}: {r:?} inside the deck");
        }
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                let apart = a.x + a.w <= b.x + 0.01 || b.x + b.w <= a.x + 0.01 || a.y + a.h <= b.y || b.y + b.h <= a.y;
                assert!(apart, "{w}: {a:?} over {b:?}");
            }
        }
        let first = p.previous.unwrap_or(p.play);
        assert!(p.title.w >= 0.0 && p.title.x + p.title.w <= first.x, "{w}: the title ends before the buttons");
        assert_eq!(p.subtitle.is_some(), w >= 380.);
    }
}

#[test]
fn links_use_the_room_there_is() {
    // Everything fits as it is.
    let a = links(SizeClass::Wide, 300., 80., 20., 100., 14.);
    assert_eq!((a.artist, a.album), (80., Some(100.)));
    // A short album leaves its room to a long artist.
    let b = links(SizeClass::Wide, 200., 170., 20., 40., 14.);
    assert_eq!((b.artist, b.album), (140., Some(40.)));
    // Not even a letter and a half of the album: it goes, with the dash.
    let c = links(SizeClass::Wide, 60., 170., 20., 180., 14.);
    assert_eq!((c.artist, c.album), (60., None));
    assert_eq!(links(SizeClass::Compact, 76., 90., 20., 60., 13.).artist, 76.);
    assert_eq!(links(SizeClass::Wide, -5., 90., 20., 60., 13.).artist, 0.);
}

// -------------------------------------------------------------------- the clock

#[test]
fn a_pixel_ends_at_the_same_moment_however_often_it_is_asked_for() {
    let t = Instant::now();
    let s = status(true, 0, t, 240_000);
    for at in [0, 1, 120, 499] {
        assert_eq!(next_pixel(&s, 480, t + ms(at)), Some((0, t + ms(500))), "asked after {at} ms");
    }
    assert_eq!(next_pixel(&s, 480, t + ms(500)), Some((1, t + ms(1000))));
    // Paused, at the end, of unknown length, or without a rail: nothing to wait for.
    assert_eq!(next_pixel(&status(false, 0, t, 240_000), 480, t), None);
    assert_eq!(next_pixel(&s, 480, t + ms(240_000)), None);
    assert_eq!(next_pixel(&status(true, 0, t, 0), 480, t), None);
    assert_eq!(next_pixel(&s, 0, t), None);
    // Never more often than a frame comes.
    let fast = status(true, 0, t, 1000);
    assert_eq!(next_pixel(&fast, 10_000, t).map(|(_, at)| at), Some(t + Duration::from_micros(6250)));
}

#[test]
fn a_bar_as_wide_as_the_window_goes_on_by_beats() {
    // Four minutes over a window as wide as a 4K screen at one and a half.
    assert_eq!(beat(240_000, 892), Some(500));
    assert_eq!(beat(600_000, 892), Some(1000));
    assert_eq!(beat(120_000, 892), Some(250));
    assert_eq!(beat(240_000, 2452), Some(200));
    for duration in (20_000..1_200_000).step_by(1_000) {
        for rail in [700, 1172, 1812, 2452, 3700] {
            let pixel = duration as f64 / rail as f64;
            match beat(duration, rail) {
                Some(beat) => {
                    assert_eq!(1000 % beat, 0, "its figures change with a beat");
                    assert!(beat as f64 / pixel <= 2.5, "{duration} over {rail}: it does not jump");
                    let (was, is) = (1000.0 / pixel + 1.0, 1000.0 / beat as f64);
                    assert!(is <= was + 0.1, "{duration} over {rail}: {is} a second, and not {was}");
                }
                None => assert!(pixel >= 333.0 || pixel < 20.0, "{duration} over {rail}"),
            }
        }
    }
    assert_eq!((beat(0, 2452), beat(240_000, 0)), (None, None));
    let t = Instant::now();
    let s = status(true, 130, t, 240_000);
    assert_eq!(next_beat(&s, 200, t), Some((0, t + ms(70))));
    assert_eq!(next_beat(&s, 200, t + ms(70)), Some((1, t + ms(270))));
    assert_eq!(next_beat(&status(false, 0, t, 240_000), 200, t), None);
}

#[test]
fn repeated_statuses_neither_starve_nor_double_the_ticks() {
    // A pixel lasts 500 ms and a status comes every 125. The timer runs on.
    let t = Instant::now();
    let mut ticker = Ticker::default();
    let key = QueueKey(1);
    let (mut armed, mut fired) = (Vec::new(), 0);
    let mut due: Option<Instant> = None;
    for step in 0..=80u64 {
        let now = t + ms(step * 25);
        if due.is_some_and(|at| now >= at) {
            fired += 1;
            due = None;
        }
        // The anchor moves with each status; what it says is the same.
        let at = t + ms(step / 5 * 125);
        let s = status(true, step / 5 * 125, at, 240_000);
        let Some((pixel, end)) = next_pixel(&s, 480, now) else { panic!("playing") };
        match ticker.next(Some((Pixel { key, rail: 480, pixel, second: None }, end)), now) {
            Tick::Arm(at) => {
                assert!(due.is_none(), "the last timer had fired");
                armed.push(at);
                due = Some(at);
            }
            Tick::Keep => assert!(due.is_some(), "a running timer is kept"),
            Tick::Stop => panic!("playing"),
        }
    }
    assert_eq!(armed, (1..=5).map(|n| t + ms(500 * n)).collect::<Vec<_>>());
    assert_eq!(fired, 4);
    assert_eq!(ticker.next(None, t), Tick::Stop);
}

#[test]
fn a_new_song_size_or_place_starts_a_new_timer() {
    let t = Instant::now();
    let mut ticker = Ticker::default();
    let first = Pixel { key: QueueKey(1), rail: 480, pixel: 3, second: None };
    let at = t + ms(500);
    assert_eq!(ticker.next(Some((first, at)), t), Tick::Arm(at));
    assert_eq!(ticker.next(Some((first, at)), t), Tick::Keep);
    let others = [
        Pixel { key: QueueKey(2), ..first },
        Pixel { rail: 900, ..first },
        Pixel { pixel: 90, ..first },
        Pixel { second: Some(4), ..first },
    ];
    for other in others {
        assert_eq!(ticker.next(Some((other, at)), t), Tick::Arm(at), "{other:?}");
    }
    // A timer that has run out does not count as running.
    assert_eq!(ticker.next(Some((others[3], at + ms(1))), at), Tick::Arm(at + ms(1)));
}

// -------------------------------------------------------------------- seeking

const A: QueueKey = QueueKey(1);
const B: QueueKey = QueueKey(2);
/// Three minutes and twenty seconds.
const LONG: u64 = 200_000;

fn coarse(ms: u64) -> Option<SeekTo> {
    Some(SeekTo { key: A, ms, last: false })
}

fn last(ms: u64) -> Option<SeekTo> {
    Some(SeekTo { key: A, ms, last: true })
}

#[test]
fn a_click_on_the_rail_is_one_precise_seek() {
    let t = Instant::now();
    let mut seek = Seek::default();
    seek.press(A, 60_000, 1_000, LONG, true, t);
    assert_eq!(seek.shown(A), Some(60_000), "shown at once");
    assert_eq!(seek.tick(t + ms(40)), None);
    assert_eq!(seek.release(60_000, t + ms(60)), last(60_000));
    assert!(!seek.held());
    assert_eq!(seek.shown(A), Some(60_000), "until the engine confirms it");
    assert_eq!(seek.shown(B), None);
}

#[test]
fn a_drag_sends_at_most_one_coarse_seek_in_80_ms_then_the_precise_one() {
    let t = Instant::now();
    let mut seek = Seek::default();
    seek.press(A, 0, 0, LONG, true, t);
    let mut sent: Vec<(u64, u64)> = Vec::new();
    for at in 1..=400u64 {
        let now = t + ms(at);
        if let Some(to) = seek.drag(at * 100, now) {
            assert!(!to.last);
            assert_eq!(to.ms, at * 100, "the newest place, not an older one");
            sent.push((at, to.ms));
        }
    }
    assert_eq!(sent.iter().map(|(at, _)| *at).collect::<Vec<_>>(), [80, 160, 240, 320, 400]);
    assert_eq!(seek.release(40_123, t + ms(410)), last(40_123));
    assert_eq!(seek.tick(t + ms(900)), None, "nothing follows the precise one");
}

#[test]
fn a_pointer_that_rests_still_hears_where_it_is() {
    let t = Instant::now();
    let mut seek = Seek::default();
    seek.press(A, 5_000, 0, LONG, true, t);
    assert_eq!(seek.next_wake(), Some(t + COARSE_EVERY));
    assert_eq!(seek.tick(t + ms(80)), coarse(5_000));
    assert!(seek.next_wake().unwrap() > t + ms(190_000), "nothing new to say before the song runs out");
    assert_eq!(seek.drag(7_000, t + ms(100)), None, "too soon");
    assert_eq!(seek.next_wake(), Some(t + ms(160)));
    assert_eq!(seek.tick(t + ms(160)), coarse(7_000));
}

#[test]
fn a_release_after_next_seeks_nothing() {
    let t = Instant::now();
    let mut seek = Seek::default();
    seek.press(A, 5_000, 0, LONG, true, t);
    assert_eq!(seek.tick(t + ms(80)), coarse(5_000));
    seek.current(Some(B));
    assert!(!seek.held());
    assert_eq!(seek.drag(6_000, t + ms(200)), None);
    assert_eq!(seek.release(6_000, t + ms(210)), None);
    assert_eq!(seek.cancel(t + ms(220)), None, "nor does it go back in a song that has passed");
    assert_eq!((seek.shown(A), seek.shown(B)), (None, None));
    assert_eq!(seek.next_wake(), None);
    // The same song again is another occurrence.
    seek.press(B, 5_000, 0, LONG, true, t);
    seek.current(Some(QueueKey(3)));
    assert_eq!(seek.release(5_000, t), None);
}

#[test]
fn a_cancelled_drag_goes_back_to_where_the_song_was() {
    let t = Instant::now();
    let mut seek = Seek::default();
    // Nothing had been sent: the song played on and nothing needs undoing.
    seek.press(A, 90_000, 10_000, LONG, true, t);
    assert_eq!(seek.cancel(t + ms(50)), None);
    assert_eq!(seek.shown(A), None);
    // The engine had followed: one precise seek ends the preview.
    seek.press(A, 90_000, 10_000, LONG, true, t);
    assert_eq!(seek.tick(t + ms(80)), coarse(90_000));
    assert_eq!(seek.cancel(t + ms(120)), last(10_000));
    assert!(!seek.held());
    assert_eq!(seek.shown(A), Some(10_000));
    assert_eq!(seek.release(90_000, t + ms(130)), None, "its button comes up later");
}

/// A rail held at its end is still being held: the song must not run out under it.
#[test]
fn a_coarse_seek_stays_clear_of_the_end_and_comes_back_before_it() {
    let t = Instant::now();
    for (end, goal) in [(LONG, LONG - 1_000), (1_500, 500), (1_000, 0), (300, 0)] {
        let mut seek = Seek::default();
        seek.press(A, 0, 0, end, true, t);
        assert_eq!(seek.drag(end, t + ms(80)), coarse(goal), "{end}");
        assert_eq!(seek.shown(A), Some(end), "the bar goes all the way");
        // However long it is held, the song is sent back before it is over.
        let (mut now, mut began) = (t + ms(80), t + ms(80));
        for _ in 0..20 {
            let next = seek.next_wake().expect("it is watched as long as it is held");
            assert!(next > now && next - now >= COARSE_EVERY, "{end}: no flood");
            assert!(end - goal < 1_000 || next - began <= ms(end - goal - 250), "{end}: {:?}", next - began);
            (now, began) = (next, next);
            assert_eq!(seek.tick(now), coarse(goal), "{end}");
        }
        // Another place past the same limit is the same place.
        assert_eq!(seek.drag(end - 1, now + ms(40)), None);
        // Only letting go there ends the song.
        assert_eq!(seek.release(end, now + ms(90)), last(end));
    }
}

/// A song that stands still does not run out under the rail.
#[test]
fn a_rail_held_at_the_end_of_a_paused_song_is_left_alone() {
    let t = Instant::now();
    let said = |playing: bool, position: u64, at: u64| status(playing, position, t + ms(at), LONG);
    let mut seek = Seek::default();
    seek.press(A, 0, 0, LONG, false, t);
    assert_eq!(seek.drag(LONG, t + ms(80)), coarse(LONG - 1_000));
    assert_eq!(seek.next_wake(), None);
    assert_eq!(seek.tick(t + ms(60_000)), None);
    // Space makes it play on from there, and stops it again.
    seek.heard(&said(true, LONG - 1_000, 70_000));
    assert_eq!(seek.next_wake(), Some(t + ms(70_600)));
    seek.heard(&said(true, LONG - 700, 70_300));
    assert_eq!(seek.next_wake(), Some(t + ms(70_600)), "the same moment, from later on");
    seek.heard(&said(false, LONG - 600, 70_400));
    assert_eq!(seek.next_wake(), None);
    // What is new still goes out.
    assert_eq!(seek.drag(5_000, t + ms(71_000)), coarse(5_000));
}

/// The engine keeps clear of the real end of a song that is shorter than its
/// file says, and tells where that is.
#[test]
fn a_rail_held_past_the_real_end_is_sent_back_before_that() {
    let t = Instant::now();
    let said = |position: u64, at: u64, end_ms| PlaybackStatus { end_ms, ..status(true, position, t + ms(at), LONG) };
    let mut seek = Seek::default();
    seek.press(A, 0, 0, LONG, true, t);
    assert_eq!(seek.drag(150_000, t + ms(80)), coarse(150_000));
    assert!(seek.next_wake().unwrap() > t + ms(40_000));
    // Said before the engine heard of it.
    seek.heard(&said(1_000, 70, None));
    assert!(seek.next_wake().unwrap() > t + ms(40_000));
    // It went to one second before the end. However often it says so, and however
    // far the song has come meanwhile, the moment stays the same.
    let mut sent = 100;
    for _ in 0..8 {
        for later in [0, 250, 500] {
            seek.heard(&said(99_000 + later, sent + later, Some(100_000)));
            assert_eq!(seek.next_wake(), Some(t + ms(sent + 600)), "{later} ms after {sent}");
        }
        sent += 600;
        assert_eq!(seek.tick(t + ms(sent)), coarse(99_000), "to the last place there is");
        assert_eq!(seek.shown(A), Some(150_000), "the bar stays in the hand");
    }
    // The song keeps that end, also for another hold of the rail.
    assert_eq!(seek.release(50_000, t + ms(sent + 10)), last(50_000));
    seek.heard(&said(50_000, sent + 20, None));
    seek.press(A, 150_000, 50_000, LONG, true, t + ms(10_000));
    assert_eq!(seek.tick(t + ms(10_080)), coarse(99_000));
    // Nor does another song's place count, and it has an end of its own.
    seek.heard(&PlaybackStatus { key: Some(B), ..said(0, 10_100, None) });
    assert_eq!(seek.next_wake(), None);
    seek.press(B, 150_000, 0, LONG, true, t + ms(11_000));
    assert_eq!(seek.tick(t + ms(11_080)), Some(SeekTo { key: B, ms: 150_000, last: false }));
}

/// The end may show only while the song plays on from where it was sent.
#[test]
fn an_end_that_shows_late_counts_from_where_the_song_is() {
    let t = Instant::now();
    let said = |position: u64, at: u64, end_ms| PlaybackStatus { end_ms, ..status(true, position, t + ms(at), LONG) };
    let mut seek = Seek::default();
    seek.press(A, 0, 0, LONG, true, t);
    assert_eq!(seek.drag(98_500, t + ms(80)), coarse(98_500));
    seek.heard(&said(98_500, 100, None));
    assert!(seek.next_wake().unwrap() > t + ms(40_000));
    seek.heard(&said(98_800, 400, Some(100_000)));
    assert_eq!(seek.next_wake(), Some(t + ms(1_200)));
    assert_eq!(seek.tick(t + ms(1_200)), coarse(98_500));
    // Statuses that come quickly do not put off what is due.
    for at in (1_210..1_290).step_by(10) {
        seek.heard(&said(99_900, at, Some(100_000)));
        assert_eq!(seek.next_wake(), Some(t + ms(1_280)), "no closer to the last one, and no later");
    }
}

#[test]
fn the_preview_stays_until_its_own_seek_is_confirmed() {
    let t = Instant::now();
    let mut seek = Seek::default();
    seek.press(A, 60_000, 0, LONG, true, t);
    let _ = seek.release(60_000, t);
    seek.confirmed(B, 60_000);
    seek.confirmed(A, 20_000);
    assert_eq!(seek.shown(A), Some(60_000), "another seek's answer");
    seek.confirmed(A, 59_980);
    assert_eq!(seek.shown(A), None);
    // An answer that never comes does not hold the bar for ever.
    seek.press(A, 60_000, 0, LONG, true, t);
    let _ = seek.release(60_000, t);
    let wake = seek.next_wake().expect("a way out");
    assert_eq!(seek.tick(wake), None);
    assert_eq!(seek.shown(A), None);
    // Nor does one for a song that failed.
    seek.press(A, 60_000, 0, LONG, true, t);
    let _ = seek.release(60_000, t);
    seek.drop_key(A);
    assert_eq!(seek.shown(A), None);
}

#[test]
fn keys_seek_by_steps_and_a_held_key_does_not_flood_the_engine() {
    let t = Instant::now();
    let mut seek = Seek::default();
    assert_eq!(seek.step(A, 15_000, t), last(15_000), "the first at once");
    let mut sent = Vec::new();
    for n in 1..=10u64 {
        let at = t + ms(n * 25);
        let to = seek.shown(A).unwrap() + 5_000;
        sent.extend(seek.step(A, to, at).map(|s| (n * 25, s.ms, s.last)));
    }
    assert_eq!(seek.shown(A), Some(65_000), "every press counts");
    assert_eq!(sent, [(100, 35_000, true), (200, 55_000, true)]);
    let wake = seek.next_wake().unwrap();
    assert_eq!(wake, t + ms(280));
    assert_eq!(seek.tick(wake), last(65_000), "and the last one is sent");
    seek.confirmed(A, 55_000);
    assert_eq!(seek.shown(A), Some(65_000));
    seek.confirmed(A, 65_000);
    assert_eq!(seek.shown(A), None);
}

// -------------------------------------------------------------------- volume

#[test]
fn volume_goes_to_zero_and_comes_back() {
    let mut v = Volume::default();
    assert_eq!((v.level(), v.muted(), v.silent(), v.percent()), (0.68, false, false, 68));
    v.toggle();
    assert_eq!((v.level(), v.muted(), v.silent()), (0.68, true, true), "muting keeps the level");
    v.toggle();
    assert_eq!((v.level(), v.muted()), (0.68, false));
    // Turning it is meant to be heard.
    v.toggle();
    v.set(0.3);
    assert_eq!((v.level(), v.muted()), (0.3, false));
    v.settle();
    // Zero is silent without being muted, and the button brings the sound back:
    // what was set before the slide to zero, not the last bit passed on the way.
    for level in [0.2, 0.1, 0.01, 0.0] {
        v.set(level);
    }
    v.settle();
    assert_eq!((v.muted(), v.silent()), (false, true));
    v.toggle();
    assert_eq!((v.level(), v.muted(), v.silent()), (0.3, false, false));
    // Zero while muted: one press is enough as well.
    v.set(0.0);
    v.settle();
    v.mute(true);
    v.toggle();
    assert_eq!((v.level(), v.silent()), (0.3, false));
}

#[test]
fn volume_keys_step_by_one_percent_and_stop_at_the_ends() {
    let mut v = Volume::default();
    v.step(1);
    assert_eq!(v.percent(), 69);
    for _ in 0..40 {
        v.step(1);
    }
    assert_eq!((v.level(), v.percent()), (1.0, 100));
    for _ in 0..140 {
        v.step(-1);
    }
    assert_eq!((v.level(), v.percent()), (0.0, 0));
    v.toggle();
    assert_eq!(v.percent(), 68, "where it was left before the keys");
    // Left so low that nobody hears it, it comes back where somebody does.
    for left in [0.0, 0.01, 0.1] {
        v.set(0.3);
        v.settle();
        v.set(left);
        v.settle();
        v.set(0.0);
        v.toggle();
        assert_eq!(v.percent(), if left == 0.0 { 30 } else { 15 }, "{left}");
    }
    v.set(0.555);
    v.step(1);
    assert!((v.level() - 0.57).abs() < 1e-6, "steps land on whole percents");
    v.set(7.0);
    assert_eq!(v.level(), 1.0);
    v.set(f32::NAN);
    assert_eq!(v.level(), 1.0, "nonsense changes nothing");
    assert_eq!(rail_level(50., 100., 400.), Some(0.0));
    assert_eq!(rail_level(200., 100., 400.), Some(0.25));
    assert_eq!(rail_level(900., 100., 400.), Some(1.0));
    assert_eq!(rail_level(200., 100., 0.), None);
    assert_eq!(rail_level(f32::NAN, 100., 400.), None);
}

// -------------------------------------------------------------------- failures

/// In a few words, and in fewer where the deck has no room for a sentence.
#[test]
fn a_failure_says_whose_it_is() {
    let (missing, broken, silent) = (
        ("This file is missing.", "Missing"),
        ("Cannot play this song.", "Cannot play"),
        ("No sound output.", "No sound"),
    );
    assert_eq!(fault_words("i/o error: No such file or directory (os error 2)"), missing);
    assert_eq!(fault_words("i/o error: Permission denied (os error 13)"), broken);
    assert_eq!(fault_words("unsupported: no decoder"), broken);
    assert_eq!(fault_words("decode error: bad frame"), broken);
    assert_eq!(fault_words("audio device error: host is down"), silent);
    assert_eq!(fault_words("PipeWire: connection lost"), silent);
}

// ------------------------------------------------------------------------ flat

/// In flat the song is the whole upper edge and the cover the whole left end.
/// Nothing meets anything else, or leaves the window, however narrow that is.
#[test]
fn the_band_reaches_the_edges_and_its_parts_stay_apart() {
    for (w, h) in [(320., 400.), (360., 640.), (480., 700.), (640., 480.), (899., 600.), (900., 600.), (1160., 768.), (2560., 1440.)] {
        let f = frame(w, h);
        let (b, p) = (band(&f), band_parts(&f));
        assert_eq!((b.x, b.w, b.y + b.h, b.y), (0.0, w, h, deck(&f).top), "{w}x{h}");
        assert_eq!((p.seek.x, p.seek.w), (0.0, w));
        assert_eq!((p.thumb.x, p.thumb.y + p.thumb.h), (0.0, h));
        let row = [p.previous, Some(p.play), Some(p.next), p.speaker, p.volume, Some(p.queue), Some(p.expand)];
        let row: Vec<Rect> = row.into_iter().flatten().collect();
        assert!(row[0].x >= p.thumb.x + p.thumb.w - 12.0, "{w}x{h}: the first sign is beside the cover");
        for pair in row.windows(2) {
            assert!(pair[0].x + pair[0].w <= pair[1].x + 0.01, "{w}x{h}: {pair:?}");
        }
        let last = row.last().unwrap();
        assert!(last.x + last.w <= w && row.iter().all(|r| r.y >= b.y && r.y + r.h <= h), "{w}x{h}: {row:?}");
        let words = [Some(p.title), p.subtitle].into_iter().flatten();
        for r in words {
            assert!(r.w > 40.0 && r.x >= p.thumb.x + p.thumb.w && r.x + r.w <= w, "{w}x{h}: {r:?}");
        }
    }
}
