use super::*;
use crate::experiments::Experiment::{Controls, Navigation, Playbar, Pulse};
use crate::ribbon::place;
use crate::root::controls::{Slide, centred};
use crate::state::View;

#[test]
fn the_starting_set_has_one_key_and_the_drawn_lines_but_not_the_pulse() {
    let ordinary = Experiments::recommended();
    assert!(ordinary.active(Playbar) && ordinary.active(Navigation));
    assert!(ordinary.active(Controls) && !ordinary.chosen(Pulse));
    let just_keys = Experiments::parse("playbar,controls").unwrap();
    assert!(just_keys.active(Controls) && !just_keys.active(Pulse));
    assert!(Experiments::parse("pulse").unwrap().active(Pulse));
}

#[test]
fn centres_and_targets_stay_clear_at_every_breakpoint() {
    for w in 320..=1600 {
        let w = w as f32;
        let f = frame(w, 800.0);
        for back in [false, true] {
            let hl = centred(&f, back);
            let mut end = 0.0;
            for (c, a) in hl.controls {
                assert!(a.x >= end && a.x + a.w <= w && a.w >= 40.0 && a.h >= 40.0, "{w}: {c:?} {a:?}");
                if c == Control::Artists {
                    assert_eq!(a.x + a.w / 2.0, w / 2.0);
                }
                end = a.x + a.w;
            }
        }
        let mut p = place(&f).parts;
        super::super::player::key::fit(&f, &mut p);
        assert_eq!(p.play.x + p.play.w / 2.0, w / 2.0);
        assert_eq!(p.seek, place(&f).parts.seek);
        let all = [p.previous, Some(p.play), Some(p.next), p.speaker, p.volume, Some(p.queue), Some(p.expand)];
        for (i, a) in all.iter().enumerate() {
            let Some(a) = a else { continue };
            assert!(a.x >= 0.0 && a.x + a.w <= w && a.w >= 44.0 && a.h >= 44.0, "{w}: {a:?}");
            for b in all[i + 1..].iter().flatten() {
                assert!(a.x + a.w <= b.x || b.x + b.w <= a.x, "{w}: {a:?} {b:?}");
            }
        }
    }
}

#[test]
fn the_key_can_reverse_and_stops_asking_for_frames() {
    let mut slide = Slide::default();
    let a = Rect { x: 40.0, y: 200.0, w: 60.0, h: 44.0 };
    let b = Rect { x: 105.0, w: 44.0, ..a };
    let start = Instant::now();
    assert!(!slide.go(a, start, false));
    assert!(slide.go(b, start, false));
    let halfway = start + Duration::from_millis(75);
    assert!(slide.go(b, halfway, false));
    let shown = slide.face;
    assert!(shown.x > a.x && shown.x < b.x);
    assert!(slide.go(a, halfway, false));
    assert_eq!(slide.face, shown);
    assert!(!slide.go(a, start + Duration::from_millis(400), false));
    assert_eq!(slide.face, a);
    assert!(!slide.go(b, start + Duration::from_millis(401), true));
    assert_eq!(slide.face, b);
}

#[gpui::test]
fn buttons_follow_the_view_and_the_same_deck_reaches_listening(cx: &mut TestAppContext) {
    TRIED.set(Experiments::with([Playbar, Navigation, Controls, Pulse]));
    let mut app = open_with(cx, library(&TITLES, 1, |_| None), MotionPref::Reduced);
    app.plays_album("Alpha");
    app.plays(2, "Alpha 2", false, 50_000);
    for w in [1440.0, 700.0, 320.0] {
        app.resize(w, 900.0);
        let f = app.read(|r| r.frame_now(w, 900.0));
        let deck = app.read(|r| r.deck_parts(&f));
        let button = |c| middle(centred(&f, false).controls.into_iter().find(|&(key, _)| key == c).unwrap().1);
        for c in [Control::Artists, Control::Songs, Control::Albums] {
            app.click(button(c));
            app.frame();
            assert!(app.read(|r| r.pressed(c)), "{w}: {c:?}");
            assert_eq!(app.read(|r| r.deck_parts(&f)), deck);
        }
        app.click(button(Control::Search));
        app.frame();
        let close = app.read(|r| r.close_search_rect(&f)).unwrap();
        app.click(middle(close));
        app.frame();
        assert!(!app.read(|r| r.searching()));
        app.tap("f");
        app.frame();
        assert!(app.read(|r| matches!(r.browse.view(), View::Listening { .. })));
        assert_eq!(app.read(|r| r.deck_parts(&f)), deck);
        app.press_part(Part::Play);
        app.press_part(Part::Next);
        app.press_part(Part::Previous);
        assert_eq!(app.sent(), ["toggle", "next", "previous"]);
        app.tap("escape");
    }
    app.tap("f9");
    app.frame();
    assert!(!app.read(|r| r.one_key()));
    app.tap("f9");
    app.frame();
    assert!(app.read(|r| r.one_key()));
    assert_eq!(app.sent(), [""; 0]);
}

#[gpui::test]
fn the_queue_highlight_crosses_the_gaps_without_returning_to_play(cx: &mut TestAppContext) {
    TRIED.set(Experiments::with([Playbar, Controls]));
    let mut app = open_with(cx, library(&TITLES, 1, |_| None), MotionPref::Reduced);
    app.plays_album("Alpha");
    app.plays(2, "Alpha 2", false, 50_000);
    app.resize(1440.0, 900.0);
    // The bar stands a little higher than the other decks.
    let p = app.read(|r| r.deck_parts(&r.frame_now(1440.0, 900.0)));
    let volume = p.volume.unwrap();
    let mut over = |(x, y): (f32, f32)| {
        app.cx.simulate_mouse_move(point(px(x), px(y)), None, Modifiers::default());
        app.frame();
        app.read(|r| r.keys.transport.face)
    };
    for (a, b) in [(volume, p.queue), (p.expand, p.queue), (p.queue, volume), (p.queue, p.expand)] {
        let start = over(middle(a));
        assert_ne!(start, p.play);
        let x = (a.x.min(b.x) + if a.x < b.x { a.w } else { b.w } + a.x.max(b.x)) / 2.0;
        assert_eq!(over((x, middle(a).1)), start, "crossing {a:?} to {b:?}");
        let end = over(middle(b));
        assert_ne!(end, start);
        assert!(end.x >= b.x - 4.0 && end.x < b.x + b.w + 4.0);
    }
    assert_eq!(over((50.0, 200.0)), p.play);
    assert_eq!(app.sent(), [""; 0]);
}

/// The sizes the starting set was looked at in: wide, narrow and short.
const SIZES: [(f32, f32); 6] = [(1707.0, 960.0), (840.0, 1400.0), (420.0, 860.0), (360.0, 780.0), (320.0, 700.0), (672.0, 560.0)];

#[gpui::test]
fn in_the_starting_set_each_view_takes_its_clicks_and_the_key_keeps_off_the_lines(cx: &mut TestAppContext) {
    TRIED.set(Experiments::recommended());
    let mut app = open_with(cx, library(&TITLES, 1, |_| None), MotionPref::Reduced);
    app.plays_album("Alpha");
    app.plays(2, "Alpha 2", false, 50_000);
    for (w, h) in SIZES {
        app.resize(w, h);
        app.frame();
        let f = app.read(|r| r.frame_now(w, h));
        let header = app.read(|r| r.header_plan(&f, false));
        assert_eq!(header, centred(&f, false), "{w}: the header of One Key");
        for &(c, at) in header.controls.iter().filter(|(c, _)| [Control::Albums, Control::Artists, Control::Songs].contains(c)) {
            for (x, y) in [(at.x + 3.0, at.y + at.h / 2.0), (at.x + at.w - 3.0, at.y + at.h / 2.0), (at.x + at.w / 2.0, at.y + at.h - 3.0)] {
                app.tap(if c == Control::Albums { "2" } else { "1" });
                app.click((x, y));
                app.frame();
                assert!(app.read(|r| r.pressed(c)), "{w}: {c:?} at {x} {y}");
            }
        }
        app.tap("1");
        // The buttons stand clear of the song and of the window's edge, and so does what
        // lies under the three in the middle.
        let p = app.read(|r| r.deck_parts(&f));
        let rest = crate::root::player::key::rest(&p);
        let all = [p.previous, Some(p.play), Some(p.next), p.speaker, p.volume, Some(p.queue), Some(p.expand), Some(rest)];
        for a in all.into_iter().flatten() {
            assert!(a.x >= 0.0 && a.x + a.w <= w && a.y + a.h <= h - 8.0, "{w}: {a:?}");
            let apart = a.y + a.h <= p.seek.y || p.seek.y + p.seek.h <= a.y || a.x + a.w <= p.seek.x || p.seek.x + p.seek.w <= a.x;
            assert!(apart, "{w}: {a:?} over the song {:?}", p.seek);
        }
    }
}

#[gpui::test]
fn in_the_starting_set_tab_goes_along_the_header_as_it_stands(cx: &mut TestAppContext) {
    let stops = |cx: &mut TestAppContext, tried: Experiments, first: &str| {
        TRIED.set(tried);
        let mut app = open_with(cx, library(&TITLES, 1, |_| None), MotionPref::Reduced);
        app.plays_album("Alpha");
        SIZES.map(|(w, h)| {
            app.resize(w, h);
            app.frame();
            ["1", "2", "3"].map(|view| {
                app.tap(view);
                app.frame();
                app.stops(first)
            })
        })
    };
    let mut without = Experiments::recommended();
    without.set(Controls, false);
    let before = stops(cx, without, "Header(Albums)");
    let now = stops(cx, Experiments::recommended(), "Header(Search)");
    let header = ["Search", "Albums", "Artists", "Songs", "Keyboard", "Settings"].map(|c| format!("Header({c})"));
    for (before, now) in before.iter().flatten().zip(now.iter().flatten()) {
        assert_eq!(now[..6], header);
        assert_eq!(now[6..], before[6..], "below the header nothing moved");
    }
}

#[gpui::test]
fn in_the_starting_set_the_warning_stays_off_the_view_buttons_and_the_cover(cx: &mut TestAppContext) {
    TRIED.set(Experiments::recommended());
    let mut app = open_with(cx, library(&TITLES, 1, |_| None), MotionPref::Reduced);
    let failed = vec![("/nowhere/broken.mp3".into(), "no song".into())];
    let report = phlow_library::ScanReport { added: 3, failed, ..Default::default() };
    app.root.update(app.cx, |r, cx| r.on_library(LibraryEvent::ScanFinished(report), Instant::now(), cx));
    for (w, h) in SIZES {
        app.resize(w, h);
        app.frame();
        let note = app.cx.debug_bounds("import-note").expect("the warning");
        let (top, foot) = (f32::from(note.origin.y), f32::from(note.origin.y + note.size.height));
        let f = app.read(|r| r.frame_now(w, h));
        let header = app.read(|r| r.header_plan(&f, false));
        let (from, to) = (f32::from(note.origin.x), f32::from(note.origin.x + note.size.width));
        // Where it has room of its own between the groups it is beside them.
        if from >= header.left.x + header.left.w && to <= header.tools.x {
            continue;
        }
        // The words are the middle 12 of the line's 20.
        let buttons = header.left.y + header.left.h;
        assert!(top + 4.0 >= buttons, "{w}x{h}: {top} over the buttons, which end at {buttons}");
        assert!(foot - 4.0 <= f.art_top, "{w}x{h}: {foot} over the cover at {}", f.art_top);
    }
}
