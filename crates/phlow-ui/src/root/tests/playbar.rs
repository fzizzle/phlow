//! The drawn playbar in a window: what a pull, its keys and its wheel send, and that the
//! deck is the same as ever without it.

use phlow_audio::QueueKey;

use super::super::player::Part;
use super::*;
use crate::experiments::{Experiment, Experiments};
use crate::player::parts;
use crate::groove;
use crate::layout::{INDEX_HEIGHT, frame_apart};
use crate::ribbon::{foot, place};
use crate::root::player::key::rest;

/// The song of these tests is 200 seconds long.
fn drawn(cx: &mut TestAppContext) -> App<'_> {
    TRIED.set(Experiments::with([Experiment::Playbar]));
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.plays_album("Alpha");
    app.plays(2, "Alpha 2", false, 50_000);
    let _ = app.sent();
    app
}

impl App<'_> {
    fn bar(&mut self, on: bool) {
        let root = self.root.clone();
        let tried = if on { Experiments::with([Experiment::Playbar]) } else { Experiments::default() };
        self.cx.update(|window, cx| root.update(cx, |r, cx| r.set_experiments(tried, window, cx)));
        self.cx.run_until_parked();
    }

    fn ribbon(&mut self) -> Rect {
        self.read(|r| r.player.rect(Part::Seek)).unwrap()
    }

    /// Frames for as long as the ribbon needs to open.
    fn open_up(&mut self) {
        for _ in 0..12 {
            std::thread::sleep(Duration::from_millis(60));
            self.frame();
        }
    }

    fn glides_to(&mut self, (x, y): (f32, f32)) {
        self.cx.simulate_mouse_move(point(px(x), px(y)), None, Modifiers::default());
        self.cx.run_until_parked();
        self.frame();
    }

    fn wheel(&mut self, at: (f32, f32), delta: ScrollDelta) {
        let e = ScrollEvent { position: point(px(at.0), px(at.1)), ..scrolled(0.0, delta, Modifiers::default()) };
        self.cx.simulate_event(e);
        self.cx.run_until_parked();
    }
}

#[gpui::test]
fn the_drawn_bar_stands_clear_of_the_edge(cx: &mut TestAppContext) {
    let mut app = drawn(cx);
    let root = app.root.clone();
    for (finish, key) in [(Finish::Glass, false), (Finish::Glass, true), (Finish::Flat, false), (Finish::Flat, true)] {
        let tried = Experiments::with([Experiment::Playbar, Experiment::Listening].into_iter().chain(key.then_some(Experiment::Controls)));
        app.cx.update(|window, cx| {
            root.update(cx, |r, cx| {
                r.set_finish(finish, cx);
                r.set_experiments(tried, window, cx);
            })
        });
        app.frame();
        let (ground, ink) = app.read(|r| r.ribbon_bubble_colours());
        assert!(ground.a == 1.0 && ink.a == 1.0, "{finish:?}: what lies under the time shows through");
        for w in [320.0, 390.0, 720.0, 899.0, 900.0, 1440.0, 3840.0] {
            for h in [400.0, 640.0, 900.0, 2160.0] {
                app.resize(w, h);
                let (f, bar, band) = app.read(|r| {
                    let f = r.frame_now(w, h);
                    (f, r.bar_place(&f).unwrap(), r.band_top(&f))
                });
                let (p, compact) = (bar.parts, w < 900.0);
                // Glass has no band. There the letters stay clear of the cover.
                let band = if finish == Finish::Flat || !compact { band } else { p.thumb.y - 8.0 };
                let rest = key.then(|| rest(&p));
                let all = [Some(p.thumb), p.previous, Some(p.play), Some(p.next), p.speaker, p.volume, Some(p.queue), Some(p.expand)];
                let all = all.into_iter().chain([rest, bar.elapsed, Some(bar.total)]).flatten();
                let low = all.map(|r| r.y + r.h).fold(0.0, f32::max);
                assert!(h - low >= 16.0, "{finish:?} {key} {w}x{h}: {} px are left", h - low);
                assert!(h - low <= 24.0, "{finish:?} {key} {w}x{h}: it floats at {}", h - low);
                let top = band.min(p.thumb.y);
                assert!(f.index_top + INDEX_HEIGHT <= top, "{w}x{h}: the index reaches the bar");
                // The line under the letter ends 2 px over that. The band of flat has an edge.
                assert!(finish == Finish::Glass || top - f.index_top - INDEX_HEIGHT >= 8.0, "{w}x{h}: the letters stick to the band");
                // Without a band they are about as far from the cover as the lists are, where the
                // window has the height, and the large cover gives nothing for it.
                assert!(finish == Finish::Flat || !compact || f.cover == frame_apart(w, h, foot(f.class), 0.0, f.apart).cover, "{w}x{h}");
                assert!(!compact || h < 900.0 || p.thumb.y - f.index_top - INDEX_HEIGHT >= 14.0, "{finish:?} {w}x{h}: the letters stick to the cover");
                assert!(finish == Finish::Glass || !compact || p.thumb.y - band == 8.0 + f.apart, "{w}x{h}");
                assert_eq!(f.apart, if compact && h >= 640.0 { 8.0 } else { 0.0 }, "{w}x{h}");
                // What ends over the bar leaves the cover as much room as the side of the window,
                // and never lies under the band.
                let ends = app.read(|r| {
                    let panel = r.sheet_in(&f).panel;
                    [panel.y + panel.h, f.song_top + f.song_h_for_records(1)]
                });
                if compact && h >= 640.0 {
                    assert_eq!(ends, [p.thumb.y - 16.0; 2], "{finish:?} {w}x{h}");
                }
                assert!(!compact || ends[0] <= p.thumb.y - 8.0 - f.apart, "{finish:?} {w}x{h}: {ends:?}");
                assert!(f.content_scrolls() || f.song_top + f.song_h <= f.index_top, "{w}x{h}");
                let stage = groove::stage(&f);
                for r in [stage.art, stage.list] {
                    assert!(r.y + r.h <= top || h < 500.0, "{w}x{h}: Listening reaches the bar with {r:?}");
                }
                assert!(rest.is_none_or(|r| r.y - band >= 8.0), "{w}x{h}: the tray hangs from the band");
                // What a hand finds is where the picture has it.
                assert_eq!(app.ribbon(), p.seek, "{w}x{h}");
            }
        }
    }
}

#[gpui::test]
fn the_bar_changes_while_the_song_goes_on(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.plays_album("Alpha");
    let f = frame(840.0, 1400.0);
    assert_eq!(app.ribbon(), parts(&f).seek);
    app.bar(true);
    let up = app.read(|r| r.frame_now(840.0, 1400.0));
    assert_eq!(app.ribbon(), place(&up).parts.seek);
    assert_eq!(app.sent(), [""; 0], "nothing is said to the engine");
    for part in [Part::Play, Part::Next, Part::Previous] {
        app.press_part(part);
    }
    assert_eq!(app.sent(), ["toggle", "next", "previous"]);
    for (w, h) in [(320.0, 400.0), (900.0, 700.0), (1600.0, 1000.0)] {
        app.resize(w, h);
        let f = app.read(|r| r.frame_now(w, h));
        assert_eq!(app.ribbon(), place(&f).parts.seek, "{w}");
    }
    // Some compositors make a window smaller than it asked to be.
    for w in [90.0, 60.0, 20.0, 1.0] {
        app.resize(w, 400.0);
        app.frame();
    }
    app.resize(840.0, 1400.0);
    app.bar(false);
    assert_eq!(app.ribbon(), parts(&f).seek);
}

#[gpui::test]
fn a_press_goes_there_and_a_high_pull_goes_finer(cx: &mut TestAppContext) {
    let mut app = drawn(cx);
    let r = app.ribbon();
    let (x, y) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
    app.click((x, y));
    assert_eq!(app.sent(), ["seek 2 100000"]);

    app.press(x, y);
    app.drag(x, y - 140.0);
    app.open_up();
    app.drag(x + r.w / 10.0, y - 140.0);
    app.release(x + r.w / 10.0, y - 140.0);
    let sent = app.sent();
    // A tenth of the ribbon is 20 seconds, and an eighth of that is two and a half.
    let last: u64 = sent.last().unwrap().strip_prefix("seek 2 ").expect("a precise one").parse().unwrap();
    assert!(last.abs_diff(102_500) < 60, "{sent:?}");
    assert!(!app.read(|r| r.player.held()));
}

/// In a narrow window the time under the pointer stands over it, in place of the hint, and not
/// where the playing time is.
#[gpui::test]
fn pointing_says_the_time_there_and_nothing_twice(cx: &mut TestAppContext) {
    let mut app = drawn(cx);
    let pointed = |app: &mut App, w: f32| app.read(|r| r.ribbon_points(&r.frame_now(w, 900.0)));
    for (w, over_it) in [(840.0, true), (420.0, true), (1440.0, false)] {
        app.resize(w, 900.0);
        let r = app.ribbon();
        app.glides_to((r.x + r.w / 2.0, r.y - 300.0));
        assert!(!pointed(&mut app, w), "{w}");
        app.glides_to((r.x + r.w / 2.0, r.y + 5.0));
        assert_eq!(pointed(&mut app, w), over_it, "{w}");
        app.press(r.x + r.w / 2.0, r.y + 5.0);
        assert!(!pointed(&mut app, w), "{w}: a hand is told more");
        app.release(r.x + r.w / 2.0, r.y + 5.0);
        app.frame();
        assert_eq!(pointed(&mut app, w), over_it, "{w}: the pointer is still there");
    }
}

/// The hint about seeking finer stands over the pointer that asked for it, over the playing place
/// for the keyboard, and not at all once a hand has let go.
#[gpui::test]
fn the_hint_is_where_it_was_asked_for_and_not_after_a_pull(cx: &mut TestAppContext) {
    let mut app = drawn(cx);
    app.resize(1440.0, 900.0);
    let r = app.ribbon();
    let over = |app: &mut App| middle(app.read(|r| r.deck_tip_rect(Part::Seek, Instant::now())).unwrap()).0;
    for part in [0.6, 0.9] {
        app.glides_to((r.x + r.w * part, r.y + 5.0));
        app.wait(400);
        assert!(app.hint().is_some());
        assert!((over(&mut app) - (r.x + r.w * part)).abs() < 1.0, "{part}");
    }
    app.press(r.x + r.w * 0.6, r.y + 5.0);
    app.drag(r.x + r.w * 0.6, r.y - 140.0);
    app.release(r.x + r.w * 0.6, r.y - 140.0);
    app.frame();
    assert_eq!(app.hint(), None, "the hand has just done it");

    let handle = app.read(|r| r.handle(Tip::Deck(Part::Seek)));
    app.focus(&handle);
    app.cx.simulate_keystrokes("right");
    app.frame();
    assert!(app.hint().is_some());
    let at = app.read(|r| r.player.position(Instant::now())).unwrap() as f32 / 200_000.0;
    assert!((over(&mut app) - (r.x + r.w * at)).abs() < 1.0);
}

#[gpui::test]
fn the_lines_go_back_to_their_places_after_a_fine_pull(cx: &mut TestAppContext) {
    let mut app = drawn(cx);
    let r = app.ribbon();
    app.press(r.x + r.w * 0.5, r.y + 5.0);
    app.drag(r.x + r.w * 0.5, r.y - 140.0);
    app.open_up();
    app.drag(r.x + r.w * 0.6, r.y - 140.0);
    app.frame();
    // The place that the hand has is under it, which is not where it is at rest.
    let beside = app.read(|r| r.player.slipped());
    assert!((beside - r.w * 0.1 * 7.0 / 8.0).abs() < 1.0, "{beside}");
    app.release(r.x + r.w * 0.6, r.y - 140.0);
    app.frame();
    assert!(app.read(|r| r.player.slipped()) > 0.0, "they do not jump");
    app.open_up();
    assert_eq!(app.read(|r| r.player.slipped()), 0.0);
}

#[gpui::test]
fn lines_at_rest_are_pictures_which_a_resize_does_without(cx: &mut TestAppContext) {
    let mut app = drawn(cx);
    app.wait(400);
    assert!(app.read(|r| r.player.pictured()));
    app.resize(700.0, 900.0);
    assert!(!app.read(|r| r.player.pictured()));
    app.wait(400);
    assert!(app.read(|r| r.player.pictured()));
}

#[gpui::test]
fn escape_puts_the_song_back(cx: &mut TestAppContext) {
    let mut app = drawn(cx);
    let r = app.ribbon();
    app.press(r.x + r.w * 0.25, r.y + 5.0);
    app.drag(r.x + r.w * 0.75, r.y - 100.0);
    app.wait(100);
    app.cx.simulate_keystrokes("escape");
    let sent = app.sent();
    assert!(sent.iter().any(|s| s.starts_with("coarse")), "{sent:?}");
    assert_eq!(sent.last().unwrap(), "seek 2 50000");
    app.release(r.x, r.y);
    assert_eq!(app.sent(), [""; 0], "the hand has nothing any more");
}

#[gpui::test]
fn turning_it_off_lets_go_of_a_pull(cx: &mut TestAppContext) {
    let mut app = drawn(cx);
    let r = app.ribbon();
    app.press(r.x + r.w * 0.25, r.y + 5.0);
    app.drag(r.x + r.w * 0.75, r.y + 5.0);
    app.wait(100);
    app.bar(false);
    assert_eq!(app.sent().last().unwrap(), "seek 2 50000");
    assert!(!app.read(|r| r.player.held()));
}

#[gpui::test]
fn its_keys_go_by_seconds_and_by_half_minutes(cx: &mut TestAppContext) {
    let mut app = drawn(cx);
    let handle = app.read(|r| r.handle(Tip::Deck(Part::Seek)));
    app.cx.update(|window, cx| window.focus(&handle, cx));
    let mut at = |key: &str| {
        app.wait(100);
        app.cx.simulate_keystrokes(key);
        let sent = app.sent();
        app.read(|r| r.player.position(Instant::now())).map(|ms| (sent.len(), ms)).unwrap()
    };
    assert_eq!(at("up"), (1, 51_000));
    assert_eq!(at("down"), (1, 50_000));
    assert_eq!(at("right"), (1, 55_000));
    assert_eq!(at("pageup"), (1, 85_000));
    assert_eq!(at("pagedown"), (1, 55_000));
    assert_eq!(at("home"), (1, 0));
}

#[gpui::test]
fn a_wheel_turns_the_volume_only_on_the_volume(cx: &mut TestAppContext) {
    let mut app = drawn(cx);
    let r = app.ribbon();
    app.wheel((r.x + 50.0, r.y + 5.0), ScrollDelta::Lines(point(0.0, 1.0)));
    assert_eq!(app.sent(), [""; 0]);
    let at = app.middle_of(Part::Volume);
    app.wheel(at, ScrollDelta::Lines(point(0.0, 1.0)));
    assert_eq!(app.sent(), ["volume 0.72"]);
    // A trackpad's small steps add up.
    for _ in 0..4 {
        app.wheel(at, ScrollDelta::Pixels(point(px(0.0), px(-2.5))));
    }
    assert_eq!(app.sent(), ["volume 0.71", "volume 0.70"]);
}

#[gpui::test]
fn the_ribbon_is_of_what_plays_and_not_of_what_is_looked_at(cx: &mut TestAppContext) {
    let key = |t: &str| Some(CoverKey(t.as_bytes()[0] as u128));
    TRIED.set(Experiments::with([Experiment::Playbar]));
    let mut app = open(cx, library(&TITLES, 1, key));
    app.plays_album("Alpha");
    app.settle();
    let of = |app: &mut App| app.read(|r| r.player.ribbon_of());
    let before = of(&mut app).expect("there is a ribbon");
    app.bring("Echo");
    app.settle();
    assert_eq!(of(&mut app), Some(before));
    assert!(app.read(|r| r.player.key()) == Some(QueueKey(2)));
}

/// Two songs in a row may be the same one, with other audio by then.
#[gpui::test]
fn the_ribbon_is_drawn_again_when_the_song_was_replaced(cx: &mut TestAppContext) {
    let mut app = drawn(cx);
    let root = app.root.clone();
    let track = app.read(|r| r.playing.unwrap());
    app.cx.update(|_, cx| root.update(cx, |r, _| r.save_measurement(track, measured(false))));
    app.settle();
    let before = app.read(|r| r.player.ribbon_heights());
    let mut snap = Arc::into_inner(library(&TITLES, 2, |_| None)).unwrap();
    snap.tracks.iter_mut().for_each(|t| t.file.size += 1);
    app.adopt(Arc::new(snap));
    app.settle();
    assert_eq!(app.read(|r| r.player.ribbon_heights()), before, "not while it plays");
    app.cx.update(|_, cx| {
        root.update(cx, |r, cx| {
            let status = PlaybackStatus {
                key: Some(QueueKey(99)),
                track: Some(track),
                playing: false,
                position_ms: 50_000,
                at: Instant::now(),
                duration_ms: 200_000,
                end_ms: None,
                volume: 0.68,
                muted: false,
                delay: Duration::ZERO,
            };
            r.on_status(status, Instant::now(), cx);
            r.save_measurement(track, measured(true));
            cx.notify();
        })
    });
    app.settle();
    assert_ne!(app.read(|r| r.player.ribbon_heights()), before);
}

/// A song in ten steps from quiet to loud, or the other way round, as measured.
fn measured(falling: bool) -> Option<crate::root::player::Measurement> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("song.wav");
    let samples: Vec<i16> = (0..320_000i32).map(|i| if falling { 319_999 - i } else { i }).map(|i| ((i / 400 * 7919 % 100 + i / 3200) * 100 * (1 - i % 2 * 2)) as i16).collect();
    let bytes = samples.len() as u32 * 2;
    let mut out = b"RIFF".to_vec();
    out.extend((36 + bytes).to_le_bytes());
    out.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data");
    out.extend(bytes.to_le_bytes());
    out.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
    std::fs::write(&path, out).unwrap();
    let mut song = phlow_audio::Loudness::open(&path).unwrap();
    while !song.step(Duration::from_secs(1)).unwrap() {}
    crate::root::player::Measurement::new(song)
}

/// Prints how long a whole frame of a 3840 px wide window takes while a song plays, with the
/// drawn bar and with the original one.
#[gpui::test]
#[ignore = "a timing, for a release build with nothing beside it"]
fn a_frame_of_the_widest_bar(cx: &mut TestAppContext) {
    let mut app = drawn(cx);
    app.resize(3840.0, 2160.0);
    let root = app.root.clone();
    let track = app.read(|r| r.playing.unwrap());
    app.cx.update(|_, cx| root.update(cx, |r, _| r.save_measurement(track, measured(false))));
    app.plays(2, "Alpha 2", true, 100_000);
    app.settle();
    app.wait(600);
    assert!(app.read(|r| r.player.pictured()), "a frame at rest paints pictures");
    let median = |app: &mut App| {
        app.frame();
        let mut took: Vec<Duration> = (0..1500)
            .map(|_| {
                let since = Instant::now();
                app.cx.update(|_, cx| root.update(cx, |_, cx| cx.notify()));
                since.elapsed()
            })
            .collect();
        took.sort_unstable();
        took[took.len() / 2]
    };
    for _ in 0..3 {
        let with = median(&mut app);
        let r = app.ribbon();
        app.press(r.x + r.w / 2.0, r.y + 5.0);
        app.drag(r.x + r.w / 2.0, r.y - 140.0);
        app.open_up();
        let pulled = median(&mut app);
        app.release(r.x + r.w / 2.0, r.y - 140.0);
        app.open_up();
        app.bar(false);
        app.settle();
        let without = median(&mut app);
        app.bar(true);
        app.settle();
        app.wait(400);
        println!("drawn bar {with:?}, pulled up {pulled:?}, original {without:?}");
    }
}
