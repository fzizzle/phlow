//! The experiment `Help` in a window: keys on the controls while Alt is down,
//! what a click teaches, and the keyboard that can be tried.

use gpui::{Capslock, ModifiersChangedEvent};

use super::help::{at, keystrokes};
use super::*;
use crate::experiments::Experiment;
use crate::help::{SHORTCUTS, Under, useful};
use crate::root::board::Face;
use crate::root::keys::{HOLD, LESSON};
use crate::state::View;

const WAIT: Duration = Duration::from_millis(20);

impl App<'_> {
    /// Turns the experiment on or off, as the panel does.
    fn try_help(&mut self, on: bool) {
        let root = self.root.clone();
        let next = Experiments::with(on.then_some(Experiment::Help));
        self.cx.update(|window, cx| {
            window.activate_window();
            root.update(cx, |r, cx| r.set_experiments(next, window, cx));
        });
        self.cx.run_until_parked();
        self.frame();
    }

    fn modifiers(&mut self, modifiers: Modifiers) {
        self.cx.simulate_event(ModifiersChangedEvent { modifiers, capslock: Capslock { on: false } });
        self.cx.run_until_parked();
    }

    fn hold_alt(&mut self) {
        self.modifiers(Modifiers::alt());
        std::thread::sleep(HOLD + WAIT);
        self.frame();
    }

    fn revealed(&mut self) -> bool {
        self.read(|r| r.help.keys.revealed(Instant::now()))
    }

    /// The keys that the controls would hold up now.
    fn tags(&mut self) -> Vec<String> {
        let root = self.root.clone();
        self.cx.update(|window, cx| {
            let r = root.read(cx);
            let f = r.file_frame(frame(r.last_size.0, r.last_size.1));
            let mut hl = r.header_plan(&f, r.browse.active_scope().is_some());
            if r.listening() {
                hl.controls.clear();
            }
            r.key_tags(&f, &hl, window).iter().map(|t| t.caps.join(" ")).collect()
        })
    }

    fn board(&mut self) -> bool {
        self.read(|r| r.help.board.is_open())
    }

    fn cap(&mut self, key: &str) -> (f32, f32) {
        let rect = self.read(|r| r.help.board.rect_of(key));
        middle(rect.unwrap_or_else(|| panic!("there is no {key}")))
    }
}


#[gpui::test]
fn alt_shows_the_keys_after_a_moment_and_only_while_it_is_down(cx: &mut TestAppContext) {
    let mut app = at(cx, "covers");
    app.hold_alt();
    assert!(!app.revealed(), "not without the experiment");
    app.modifiers(Modifiers::default());
    app.try_help(true);
    app.modifiers(Modifiers::alt());
    assert!(!app.revealed(), "Alt alone for a moment is nothing");
    std::thread::sleep(HOLD + WAIT);
    app.frame();
    assert!(app.revealed());
    app.modifiers(Modifiers::default());
    assert!(!app.revealed());
    // Alt with another one is a shortcut of somebody else.
    app.modifiers(Modifiers { control: true, ..Modifiers::alt() });
    std::thread::sleep(HOLD + WAIT);
    app.frame();
    assert!(!app.revealed());
    app.modifiers(Modifiers::default());
    // Another window takes the keyboard, and Alt comes up there.
    app.hold_alt();
    assert!(app.revealed());
    app.cx.deactivate_window();
    app.cx.run_until_parked();
    assert!(!app.revealed(), "nothing is left behind");
    app.cx.update(|window, _| window.activate_window());
    app.modifiers(Modifiers::default());
    app.hold_alt();
    app.try_help(false);
    assert!(!app.revealed(), "it was turned off meanwhile");
}

#[gpui::test]
fn the_keys_work_while_alt_shows_them(cx: &mut TestAppContext) {
    let mut app = at(cx, "covers");
    app.try_help(true);
    app.modifiers(Modifiers::alt());
    app.cx.simulate_keystrokes("alt-3");
    assert_eq!(app.view(), View::Albums { scope: None }, "they do not show yet");
    std::thread::sleep(HOLD + WAIT);
    app.frame();
    app.cx.simulate_keystrokes("alt-3");
    assert_eq!(app.view(), View::Songs);
    assert!(app.revealed(), "and the next one can follow");
    app.cx.simulate_keystrokes("alt-1");
    assert_eq!(app.view(), View::Albums { scope: None });
    let _ = app.sent();
    app.cx.simulate_keystrokes("alt-m");
    assert_eq!(app.sent().len(), 1);
}

#[gpui::test]
fn the_controls_show_the_keys_that_work_there(cx: &mut TestAppContext) {
    for (place, has, hasnt) in [
        ("covers", &["1", "2", "3", "/", "?", "Space", "Shift ←", "Shift →", "Q", "F", "Enter", "←", "→", "Shift A–Z"][..], &["Esc", "Del"][..]),
        ("album", &["1", "Space", "Enter"], &["←", "→", "Del"]),
        ("artists", &["1", "Space", "Enter"], &["Shift A–Z", "→"]),
        ("songs", &["2", "Space", "Enter"], &["Shift A–Z", "→"]),
        ("queue", &["Esc", "Space", "Q", "?", "Del"], &["1", "/", "F", "Shift A–Z", "→"]),
        ("listening", &["Space", "F", "Q", "Del"], &["1", "/", "Shift A–Z"]),
        ("sheet", &["Esc"], &["1", "Space"]),
        ("seek", &["← →", "Space"], &["→", "Enter"]),
        // Its button takes Enter and Space.
        ("header", &["Enter", "1"], &["Space"]),
    ] {
        let mut app = at(cx, place);
        app.try_help(true);
        let tags = app.tags();
        for key in has {
            assert!(tags.iter().any(|t| t == key), "{place}: {key} is not in {tags:?}");
        }
        for key in hasnt {
            assert!(tags.iter().all(|t| t != key), "{place}: {key} is in {tags:?}");
        }
        // And they are drawn.
        app.hold_alt();
        assert!(app.revealed(), "{place}");
        app.close();
    }
    let mut app = at(cx, "covers");
    app.try_help(true);
    app.tap("/");
    app.frame();
    assert_eq!(app.tags(), ["Esc"], "the other keys are letters there");
}

#[gpui::test]
fn a_click_teaches_the_key_until_it_is_known(cx: &mut TestAppContext) {
    let mut app = at(cx, "covers");
    let f = frame(840.0, 1400.0);
    let spot = |app: &mut App, tip| {
        let at = app.read(|r| r.tip_rect(tip, &f, &r.header_plan(&f, false)));
        middle(at.unwrap())
    };
    let songs = spot(&mut app, Tip::Header(Control::Songs));
    app.click(songs);
    assert!(app.read(|r| r.help.keys.lesson_caps().is_empty()), "not without the experiment");
    app.try_help(true);
    app.tap("1");
    app.frame();
    let play = spot(&mut app, Tip::Deck(Part::Play));
    for times in 1..=4 {
        app.click(play);
        app.frame();
        let shown = app.read(|r| r.help.keys.lesson_caps());
        assert_eq!(shown, if times <= 3 { vec!["Space".to_string()] } else { vec![] }, "{times}");
    }
    // One that was used needs no lesson.
    app.tap("2");
    app.frame();
    app.tap("1");
    app.frame();
    let artists = spot(&mut app, Tip::Header(Control::Artists));
    app.click(artists);
    app.frame();
    assert!(app.read(|r| r.help.keys.lesson_caps()).is_empty());
    app.tap("1");
    app.settle();
    // A record beside the one in front, and then the lesson is over.
    let near = app.read(|r| {
        let at = r.stack.nearest().unwrap() + 1;
        let s = r.stack.pose.sleeves.iter().find(|s| s.slot == at).unwrap();
        (s.x + s.size - 8.0, s.y + s.size / 2.0)
    });
    app.click(near);
    app.frame();
    app.frame();
    assert_eq!(app.read(|r| r.help.keys.lesson_caps()), ["→"]);
    std::thread::sleep(LESSON + WAIT);
    app.frame();
    assert!(app.read(|r| r.help.keys.lesson_caps()).is_empty());
}

#[gpui::test]
fn every_letter_of_the_keyboard_goes_to_the_record_it_wears(cx: &mut TestAppContext) {
    let titles = ["Abba", "Älv", "Blue", "Freak", "Frozen", "Fun", "Moon", "Queen", "Zen"];
    let all: Vec<_> = titles.iter().map(|t| (*t, "Tester", 2)).collect();
    let mut app = open_with(cx, records(&all, 1), MotionPref::Reduced);
    app.try_help(true);
    app.tap("?");
    app.frame();
    assert!(app.help() && !app.board());
    app.tap("f1");
    app.frame();
    assert_eq!((app.board(), app.help(), app.on_covers()), (true, false, true));
    let says = |app: &mut App, key: &'static str, shift| {
        app.root.update(app.cx, |r, _| {
            let m = r.means(key, shift, Instant::now());
            (m.works, m.says.to_string(), matches!(m.face, Face::Record { .. }))
        })
    };
    let letters: Vec<&'static str> = (0..26).map(|i| &"abcdefghijklmnopqrstuvwxyz"[i..=i]).collect();
    for typed in ["", "f", "fr", "q"] {
        for letter in &letters {
            app.tap("home");
            for c in typed.chars() {
                app.tap(&if c == 'a' || c == 'z' { c.to_string() } else { format!("shift-{c}") });
            }
            let before = app.read(|r| r.browse.album_target);
            let (works, says, record) = says(&mut app, letter, true);
            app.tap(&format!("shift-{letter}"));
            let now = app.read(|r| r.snap.albums[r.browse.order(&r.snap).album(r.browse.album_target as usize).unwrap() as usize].title.to_string());
            assert_eq!(works, record);
            if works {
                assert!(says.ends_with(&format!("goes to {now}")), "{typed}+{letter}: {says}, {now}");
            } else {
                assert_eq!(app.read(|r| r.browse.album_target), before, "{typed}+{letter} leads nowhere");
            }
            assert!(app.board());
        }
    }
    // M, Q and F stay what they are, alone and first.
    app.tap("home");
    for key in ["m", "q", "f"] {
        assert!(!says(&mut app, key, false).2 && says(&mut app, key, true).2, "{key}");
    }
    app.tap("a");
    assert!(!says(&mut app, "m", false).0, "no title begins with AM");
}

#[gpui::test]
fn the_keyboard_leaves_the_keys_alone_and_goes_when_they_lead_away(cx: &mut TestAppContext) {
    let mut app = at(cx, "covers");
    app.try_help(true);
    let open = |app: &mut App| {
        app.tap("f1");
        app.frame();
        assert_eq!((app.board(), app.on_covers()), (true, true));
    };
    open(&mut app);
    let front = app.front();
    for key in ["right", "pagedown", "home", "t", "space", "m", "shift-right", "1"] {
        app.tap(key);
        app.frame();
        assert!(app.board(), "{key}");
    }
    app.settle();
    assert_ne!(app.front(), front);
    assert!(app.sent().len() >= 3, "it plays, is muted and skips");
    // These put it away: itself, Esc, and what shows something else.
    for key in ["?", "escape", "down", "2", "3", "q", "f", "/", "tab"] {
        if !app.board() {
            open(&mut app);
        }
        app.tap(key);
        app.frame();
        assert!(!app.board() && !app.help(), "{key}");
        if key == "down" {
            assert_eq!(app.focused_song(), Some(0));
        }
        match key {
            "2" | "3" => assert_ne!(app.view(), View::Albums { scope: None }),
            "q" => assert!(app.read(|r| r.browse.queue_open)),
            "f" => assert!(app.read(|r| r.listening())),
            "/" => assert!(app.read(|r| r.searching())),
            _ => assert_eq!(app.view(), View::Albums { scope: None }),
        }
        if matches!(key, "q" | "f" | "/") {
            app.tap("escape");
        }
        app.tap("1");
        app.frame();
    }
    // Held, it is there for a look.
    let held = |app: &mut App, is_held| {
        let keystroke = gpui::Keystroke { key: "f1".into(), key_char: None, ..Default::default() };
        app.cx.simulate_event(gpui::KeyDownEvent { keystroke, is_held, prefer_character_input: false });
        app.cx.run_until_parked();
    };
    held(&mut app, false);
    held(&mut app, true);
    held(&mut app, true);
    assert!(app.board());
    app.cx.simulate_event(gpui::KeyUpEvent { keystroke: gpui::Keystroke { key: "f1".into(), ..Default::default() } });
    app.cx.run_until_parked();
    assert!(!app.board(), "released F1");
    // Where it has no room the sheet comes.
    open(&mut app);
    app.resize(480.0, 440.0);
    app.frame();
    assert!(!app.board());
    app.tap("?");
    app.frame();
    assert!(app.help() && !app.board());
    app.tap("escape");
    app.resize(840.0, 1400.0);
    open(&mut app);
    let mut place = app.seen();
    // The only change to the snapshot should be the switch itself.
    place.trying.1 = Experiments::default();
    app.try_help(false);
    assert!(!app.board());
    assert_eq!(app.seen(), place, "switching off preserves the listener's place");
    app.tap("?");
    assert!(app.help());
}

#[gpui::test]
fn a_press_on_the_picture_is_a_press_on_the_key(cx: &mut TestAppContext) {
    let mut app = at(cx, "covers");
    app.try_help(true);
    app.tap("f1");
    app.frame();
    let r = app.cap("r");
    app.click(r);
    app.settle();
    assert_eq!(app.front(), "r 1");
    // Letters that follow at once would spell on.
    std::thread::sleep(Duration::from_millis(1050));
    app.frame();
    // Shift is for the next key.
    let (shift, m) = (app.cap("shift"), app.cap("m"));
    let _ = app.sent();
    app.click(shift);
    app.frame();
    app.click(m);
    app.settle();
    assert_eq!((app.front().as_str(), app.sent().len()), ("m 1", 0));
    std::thread::sleep(Duration::from_millis(1050));
    app.frame();
    app.click(m);
    app.frame();
    assert_eq!(app.sent().len(), 1, "alone it is mute");
    // Between the keys there is nothing.
    let panel = app.read(|r| r.help.board.panel().unwrap());
    app.click((panel.x + 4.0, panel.y + 4.0));
    app.frame();
    assert!(app.board() && app.on_covers());
    let close = app.read(|r| r.close_board_rect().unwrap());
    app.click(middle(close));
    app.cx.run_until_parked();
    assert!(!app.board() && app.on_covers());
}

/// The rows that the sheet shows quietly do nothing there.
#[gpui::test]
fn the_quiet_rows_of_the_sheet_do_nothing_there(cx: &mut TestAppContext) {
    let places = [
        ("covers", Under::Albums),
        ("artists", Under::Artists),
        ("songs", Under::Songs),
        ("listening", Under::Listening),
        ("queue", Under::Queue),
    ];
    for (place, under) in places {
        let mut app = at(cx, place);
        app.try_help(true);
        let before = app.seen();
        for (keys, words) in SHORTCUTS.iter().filter(|(keys, _)| !useful(keys, under)) {
            for key in keystrokes(keys).iter().take(3) {
                app.tap(key);
                assert_eq!(app.seen(), before, "{place}: {key} ({words})");
            }
        }
        app.close();
    }
}

#[gpui::test]
fn a_key_can_be_tried_right_from_the_sheet(cx: &mut TestAppContext) {
    let mut app = at(cx, "songs");
    app.try_help(true);
    app.tap("?");
    assert!(app.help() && !app.board(), "there are no letters here");
    app.tap("m");
    assert!(!app.help());
    assert_eq!(app.sent().len(), 1);
    app.tap("?");
    app.tap("2");
    assert!(!app.help());
    assert_eq!(app.view(), View::Artists);
}
