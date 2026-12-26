//! What the desktop says about reduced motion, while the window is open.

use super::super::player::Part;
use super::*;
use crate::stack::MotionStyle;

impl App<'_> {
    /// The desktop's settings say this now.
    fn desktop(&mut self, reduced: Option<bool>) {
        self.root.update(self.cx, |r, cx| {
            r.inbox.lock().unwrap().push(UiEvent::ReducedMotion(reduced));
            r.drain(cx);
        });
        self.cx.run_until_parked();
    }

    fn style(&mut self) -> MotionStyle {
        self.read(|r| r.motion_style())
    }

    /// Whether the covers are where they go to as soon as a key asks.
    fn jumps(&mut self) -> bool {
        let start = self.read(|r| r.stack.pos());
        self.cx.simulate_keystrokes(if start > 4.0 { "left" } else { "right" });
        let there = self.read(|r| (r.stack.pos() - start).abs() == 1.0);
        self.settle();
        there
    }
}

#[gpui::test]
fn the_desktop_has_its_say_about_motion_at_once(cx: &mut TestAppContext) {
    let mut app = open_with(cx, library(&TITLES, 1, |_| None), MotionPref::System);
    app.settle();
    assert_eq!(app.style(), MotionStyle::Full, "it has said nothing");
    assert!(!app.jumps());
    app.desktop(Some(true));
    assert_eq!(app.style(), MotionStyle::Reduced);
    assert!(app.jumps(), "there in the next frame, under what fades");
    // Panels, the sheets and search are there without a way.
    app.tap("?");
    app.frame();
    assert!(app.read(|r| r.browse.help_open) && app.read(|r| r.help_shows(Instant::now())) == 1.0);
    app.tap("escape");
    app.tap("/");
    assert!(app.read(|r| !r.search.sample(Instant::now()).active));
    app.tap("escape");
    app.desktop(Some(false));
    assert_eq!(app.style(), MotionStyle::Full);
    assert!(!app.jumps());
    app.desktop(Some(true));
    app.desktop(None);
    assert_eq!(app.style(), MotionStyle::Full, "its settings are gone");
}

#[gpui::test]
fn a_change_ends_what_is_under_way(cx: &mut TestAppContext) {
    let mut app = open_with(cx, library(&TITLES, 1, |_| None), MotionPref::System);
    app.settle();
    app.cx.simulate_keystrokes("home");
    app.frame();
    assert!(!app.read(|r| r.stack.at_rest()));
    app.desktop(Some(true));
    app.frame();
    assert_eq!(app.read(|r| r.stack.pos()), 0.0);
}

/// What is on its way somewhere: how it got started, and whether it still moves.
type Moves = (&'static str, fn(&mut App), fn(&PhlowRoot, Instant) -> bool);

fn opens(app: &mut App, keys: &[&str]) {
    for key in keys {
        app.cx.simulate_keystrokes(key);
        app.cx.run_until_parked();
    }
}

const MOVES: &[Moves] = &[
    ("the songs of a record", |app| opens(app, &["down", "end"]), |r, _| r.inlay.scroll.is_moving()),
    ("the artists", |app| opens(app, &["2", "end"]), |r, _| r.names.scroll.is_moving()),
    ("the songs", |app| opens(app, &["3", "end"]), |r, _| r.songs.scroll.is_moving()),
    ("the queue", |app| opens(app, &["q", "end"]), |r, _| r.queue.scroll.is_moving()),
    (
        "the shortcuts",
        |app| {
            app.cx.simulate_resize(size(px(480.0), px(440.0)));
            opens(app, &["?"]);
            app.frame();
            opens(app, &["end"]);
        },
        |r, _| r.help.scroll.is_moving(),
    ),
    (
        "what was found",
        |app| {
            app.cx.simulate_resize(size(px(480.0), px(440.0)));
            opens(app, &["/"]);
            app.types("r");
            app.answer();
            app.frame();
            opens(app, &["down", "down", "down", "down", "down", "down", "down", "down"]);
        },
        |r, _| r.search.scroll.is_moving(),
    ),
    (
        "a flick of the list",
        |app| {
            opens(app, &["3", "home"]);
            app.frame();
            let by = |y: f32| scrolled(700.0, ScrollDelta::Pixels(point(px(0.0), px(y))), Modifiers::default());
            // No frame in between: on a slow machine it would take longer than a finger may rest.
            app.cx.update(|window, cx| {
                for _ in 0..3 {
                    window.dispatch_event(by(-60.0).to_platform_input(), cx);
                    std::thread::sleep(Duration::from_millis(4));
                }
                window.dispatch_event(ScrollEvent { touch_phase: TouchPhase::Ended, ..by(0.0) }.to_platform_input(), cx);
            });
            app.cx.run_until_parked();
        },
        |r, _| r.songs.scroll.is_moving(),
    ),
    ("the search field", |app| opens(app, &["/"]), |r, now| r.search.sample(now).active),
    (
        "the search field on its way back",
        |app| opens(app, &["/", "escape"]),
        |r, now| r.search.sample(now).active,
    ),
    (
        "a rail under the pointer",
        |app| {
            let (x, y) = app.middle_of(Part::Seek);
            app.press(x, y);
        },
        |r, now| r.player.swelling(now),
    ),
    (
        "the colours of a theme",
        |app| {
            let mut theme = builtin_glass();
            theme.tokens.text_primary = theme.tokens.surface_base;
            app.root.update(app.cx, |r, _| r.set_theme(Arc::new(theme), Instant::now()));
        },
        |r, now| r.fade.at(now) != *r.fade.target(),
    ),
    (
        "the covers",
        |app| {
            opens(app, &["right", "right", "right"]);
            app.frame();
        },
        |r, _| r.stack.travelling(),
    ),
];

/// The desktop says it, or a theme comes that has no motion: then nothing is on
/// its way any more, and nothing goes on once there is motion again.
#[gpui::test]
fn whatever_is_under_way_ends_at_once(cx: &mut TestAppContext) {
    let names: Vec<(String, String)> = (0..40).map(|i| (format!("Record {i:02}"), format!("Artist {i:02}"))).collect();
    let all: Vec<_> = names.iter().map(|(t, a)| (t.as_str(), a.as_str(), 40)).collect();
    let mut left = Vec::new();
    for (what, start, moving) in MOVES {
        for by_theme in [false, true] {
            let mut app = open_with(cx, records(&all, 1), MotionPref::System);
            let titles: Vec<String> = (1..=40).map(|n| format!("Record 07 {n}")).collect();
            app.queue_is(&titles.iter().map(String::as_str).collect::<Vec<_>>(), 0);
            app.plays(1, &titles[0], true, 0);
            app.settle();
            let before = Instant::now();
            start(&mut app);
            let now = Instant::now();
            // Seen from before it began: a slow machine may already be through with it.
            assert!(app.read(|r| moving(r, before)), "{what} never moved");
            let mut still = builtin_glass();
            still.motion.enabled = false;
            if by_theme {
                app.root.update(app.cx, |r, cx| {
                    r.inbox.lock().unwrap().push(UiEvent::Theme(Ok(Arc::new(still))));
                    r.drain(cx);
                });
                app.cx.run_until_parked();
            } else {
                app.desktop(Some(true));
            }
            app.frame();
            let how = if by_theme { "a theme" } else { "the desktop" };
            if app.read(|r| moving(r, now)) {
                left.push(format!("{what} goes on after {how}"));
            }
            if !by_theme {
                app.desktop(Some(false));
                if app.read(|r| moving(r, now)) {
                    left.push(format!("{what} starts again"));
                }
            }
        }
    }
    assert!(left.is_empty(), "{}", left.join("\n"));
}

/// The records that were still to pass are not shown, and not missed either:
/// the new pose fades in over the old one, as after a key.
#[gpui::test]
fn a_flight_that_is_cut_short_fades(cx: &mut TestAppContext) {
    let mut app = open_with(cx, library(&TITLES, 1, |_| None), MotionPref::System);
    app.settle();
    app.cx.simulate_keystrokes("home");
    app.frame();
    let from = app.read(|r| r.stack.pos());
    assert!(from > 0.0);
    app.desktop(Some(true));
    app.frame();
    let (pos, ghost) = app.read(|r| (r.stack.pos(), r.stack.ghost(Instant::now())));
    assert_eq!(pos, 0.0);
    assert!(ghost.is_some_and(|(at, shown)| at > 0.0 && at <= from && shown < 1.0), "{ghost:?}");
    std::thread::sleep(Duration::from_millis(105));
    app.frame();
    assert!(app.read(|r| r.stack.at_rest()));
}

#[gpui::test]
fn the_config_and_the_theme_go_before_the_desktop(cx: &mut TestAppContext) {
    for (pref, says, style) in [
        (MotionPref::Full, Some(true), MotionStyle::Full),
        (MotionPref::Reduced, Some(false), MotionStyle::Reduced),
    ] {
        let mut app = open_with(cx, library(&TITLES, 1, |_| None), pref);
        app.desktop(says);
        assert_eq!(app.style(), style, "{pref:?}");
        // A theme without motion has none, whoever asks for it.
        let mut theme = builtin_glass();
        theme.motion.enabled = false;
        app.root.update(app.cx, |r, _| r.set_theme(Arc::new(theme), Instant::now()));
        assert_eq!(app.style(), MotionStyle::Off, "{pref:?}");
        app.desktop(Some(false));
        assert_eq!(app.style(), MotionStyle::Off, "{pref:?}");
        app.root.update(app.cx, |r, _| r.set_theme(Arc::new(builtin_glass()), Instant::now()));
        assert_eq!(app.style(), style, "{pref:?}");
    }
}

#[gpui::test]
fn fingers_still_move_the_covers_and_the_lists(cx: &mut TestAppContext) {
    let titles: Vec<String> = (0..60).map(|i| format!("Album {i:02}")).collect();
    let titles: Vec<&str> = titles.iter().map(|t| t.as_str()).collect();
    let mut app = open_with(cx, library(&titles, 1, |_| None), MotionPref::System);
    app.desktop(Some(true));
    app.settle();
    let start = app.read(|r| r.stack.pos());
    for _ in 0..3 {
        app.scroll(MIDDLE, ScrollDelta::Pixels(point(px(-40.0), px(0.0))), Modifiers::default());
        app.frame();
    }
    let moved = app.read(|r| r.stack.pos()) - start;
    assert!(moved > 0.0 && moved.fract() != 0.0, "with the fingers, between two records: {moved}");
    let off = ScrollDelta::Pixels(point(px(0.0), px(0.0)));
    app.cx.simulate_event(ScrollEvent { touch_phase: TouchPhase::Ended, ..scrolled(MIDDLE, off, Modifiers::default()) });
    app.settle();
    app.tap("3");
    app.frame();
    app.scroll(700.0, ScrollDelta::Pixels(point(px(0.0), px(-33.0))), Modifiers::default());
    assert_eq!(app.read(|r| r.songs.scroll.pos()), 33.0);
}
