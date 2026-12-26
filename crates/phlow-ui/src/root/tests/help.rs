//! The sheet of shortcuts in a window: that it is true, who has the keyboard
//! while it is open, and what it keeps out of reach.

use std::collections::BTreeSet;

use phlow_library::Column;

use super::*;
use crate::help::{SHORTCUTS, help_layout, keycaps};
use crate::state::View;

/// Every key that a keyboard brings, by the name GPUI gives it.
const KEYBOARD: &[&str] = &[
    "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m",
    "n", "o", "p", "q", "r", "s", "t", "u", "v", "w", "x", "y", "z", "`", "=", "[", "]", "\\", ";", "'", ",", ".",
    "/", "?", "!", "#", "+", "*", "<", ">", "up", "down", "left", "right", "shift-left", "shift-right", "shift-up",
    "shift-down", "pageup", "pagedown", "home", "end", "enter", "shift-enter", "space", "escape", "tab", "shift-tab",
    "delete", "backspace", "insert", "menu", "f1", "f2", "f3", "f4", "f5", "f6", "f7", "f8", "f9", "f10", "f11", "f12",
    "shift-a", "shift-b", "shift-c", "shift-d", "shift-e", "shift-f", "shift-g", "shift-h", "shift-i", "shift-j",
    "shift-k", "shift-l", "shift-m", "shift-n", "shift-o", "shift-p", "shift-q", "shift-r", "shift-s", "shift-t",
    "shift-u", "shift-v", "shift-w", "shift-x", "shift-y", "shift-z", if cfg!(target_os = "macos") { "cmd-," } else { "ctrl-," },
];

/// The keys of a row of the sheet as GPUI names them.
pub(super) fn keystrokes(row: &str) -> Vec<String> {
    let name = |cap: &str| match cap {
        "←" => "left".to_owned(),
        "→" => "right".into(),
        "↑" => "up".into(),
        "↓" => "down".into(),
        "PgUp" => "pageup".into(),
        "PgDn" => "pagedown".into(),
        "Esc" => "escape".into(),
        "Del" => "delete".into(),
        cap => cap.to_lowercase(),
    };
    let names = |cap: &str| match cap {
        "A–Z" => ('a'..='z').map(String::from).collect(),
        cap => vec![name(cap)],
    };
    let caps = keycaps(row).into_iter();
    caps.flat_map(|caps| match caps[..] {
        ["Shift", ref rest @ ..] => rest.iter().flat_map(|c| names(c)).map(|key| format!("shift-{key}")).collect(),
        ["Ctrl", key] => vec![format!("ctrl-{key}")],
        ["Cmd", key] => vec![format!("cmd-{key}")],
        [cap] => names(cap),
        _ => panic!("{row}: {caps:?}"),
    })
    .collect()
}

/// Where the keyboard can be when a key comes.
const PLACES: [&str; 12] = [
    "covers", "album", "artists", "records", "songs", "listening", "queue", "sheet", "letters", "seek", "volume", "header",
];

/// What a control does with a key while it has the keyboard, and what the sheet
/// says nothing of. The rails and a header of Songs say it in their own hints.
/// Any other key that does something needs a row.
const OWN_KEYS: &[(&str, &[&str])] = &[
    ("seek", &["left", "right", "up", "down", "home", "end"]),
    ("volume", &["left", "right", "up", "down", "home", "end"]),
    ("header", &["enter", "space", "shift-enter"]),
    ("letters", &["left", "right", "home", "end", "enter", "space"]),
    // The button that closes it.
    ("sheet", &["enter", "space"]),
];

/// A window with the keyboard in `place`, in the middle of two records for each
/// letter, with a song in the middle of a long queue playing.
pub(super) fn at<'a>(cx: &'a mut TestAppContext, place: &str) -> App<'a> {
    let all: Vec<(String, String)> = (b'a'..=b'z')
        .flat_map(|c| [1, 2].map(|n| (format!("{} {n}", char::from(c)), format!("Artist {}", char::from(c)))))
        .collect();
    let all: Vec<_> = all.iter().map(|(t, a)| (t.as_str(), a.as_str(), if *t == "m 1" { 90 } else { 3 })).collect();
    let mut app = open_with(cx, records(&all, 1), MotionPref::Reduced);
    let titles: Vec<String> = (1..=90).map(|n| format!("m 1 {n}")).collect();
    app.queue_is(&titles.iter().map(String::as_str).collect::<Vec<_>>(), 1);
    app.plays(2, "m 1 2", true, 60_000);
    let keys: &[&str] = match place {
        "album" => &["down", "down"],
        "artists" => &["2", "down", "down"],
        "records" => &["2", "down", "down", "enter"],
        "songs" | "header" => &["3", "home", "pagedown", "pagedown"],
        "listening" => &["f", "q", "pagedown", "pagedown"],
        "queue" => &["q", "pagedown", "pagedown"],
        "sheet" => &["?"],
        _ => &[],
    };
    for key in keys {
        app.tap(key);
    }
    if place == "volume" {
        app.resize(1600.0, 1000.0);
    }
    let control = match place {
        "seek" => Some(Tip::Deck(Part::Seek)),
        "volume" => Some(Tip::Deck(Part::Volume)),
        "header" => Some(Tip::Sort(Column::Artist)),
        _ => None,
    };
    app.frame();
    let on = app.read(|r| if place == "letters" { Some(r.ruler.focus.clone()) } else { control.map(|tip| r.handle(tip)) });
    if let Some(on) = on {
        app.focus(&on);
    }
    if place == "volume" {
        // Somewhere between its ends.
        (0..3).for_each(|_| app.tap("left"));
    }
    app.frame();
    let _ = app.sent();
    app
}

/// What a key may change.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Seen {
    view: View,
    help: bool,
    queue: bool,
    searching: bool,
    settings: bool,
    focused: String,
    /// The record that the covers go to, and how many there are.
    album: (usize, usize),
    /// How far down the keyboard is in what is listed: the songs of the record in
    /// front (from 1 on, with the cover at 0), the artists, the songs, or the
    /// queue. Then the last place there is.
    row: (usize, usize),
    letter: Option<u8>,
    level: i32,
    flat: bool,
    /// Whether the panel of the experiments is open, and what is on.
    pub(super) trying: (bool, crate::experiments::Experiments),
    sorted: String,
    /// What was asked of the engine.
    asked: Vec<String>,
}

impl Seen {
    fn listening(&self) -> bool {
        matches!(self.view, View::Listening { .. })
    }

    /// The place that a key goes through: the records, or the rows.
    fn place(&self) -> (usize, usize) {
        let covers = matches!(self.view, View::Albums { .. }) && !self.queue && self.row.0 == 0;
        if covers { self.album } else { self.row }
    }

    fn asks(&self, what: &str) -> bool {
        self.asked.iter().any(|a| a.starts_with(what))
    }
}

impl App<'_> {
    pub(super) fn seen(&mut self) -> Seen {
        let focused = self.cx.update(|window, cx| format!("{:?}", window.focused(cx)));
        let asked = self.sent();
        self.read(|r| {
            let b = &r.browse;
            let (items, cursor) = r.player.queue();
            let queued = || r.queue.on.visible_index(&items, cursor).unwrap_or(0);
            let row = match b.view() {
                _ if b.queue_open => (queued(), items.len() - 1 - cursor.unwrap()),
                View::Listening { .. } => (queued(), items.len() - 1 - cursor.unwrap()),
                View::Artists => (b.artist_focus as usize, r.snap.artists.len() - 1),
                View::Songs => (b.songs.selected_row().unwrap_or(0), r.snap.tracks.len() - 1),
                View::Albums { .. } => {
                    let songs = r.snap.albums[b.front(&r.snap).unwrap() as usize].tracks.len();
                    (b.song_focus.map_or(0, |i| i + 1), songs)
                }
            };
            Seen {
                view: b.view().clone(),
                help: b.help_open,
                queue: b.queue_open,
                searching: r.searching(),
                settings: r.settings.open,
                focused,
                album: (b.album_target as usize, b.order(&r.snap).len() - 1),
                row,
                letter: r.ruler.walked,
                level: r.player.volume.percent() as i32,
                flat: r.is_flat(),
                trying: r.experiments.state(),
                sorted: format!("{:?}", b.songs.keys),
                asked,
            }
        })
    }

    pub(super) fn help(&mut self) -> bool {
        self.read(|r| r.browse.help_open)
    }

    /// Whether the button that closes the sheet has the keyboard.
    fn on_close(&mut self) -> bool {
        let close = self.read(|r| r.handle(Tip::CloseHelp));
        self.cx.update(|window, _| close.is_focused(window))
    }
}

/// Whether `key` did what `words` of the sheet say. Words that are not here say
/// something that nothing checks.
fn did(words: &str, key: &str, before: &Seen, after: &Seen) -> bool {
    let up = matches!(key, "left" | "up" | "pageup" | "home" | "shift-left");
    // How far the place went in the direction of the key.
    let way = |from: usize, to: usize| if up { from as i64 - to as i64 } else { to as i64 - from as i64 };
    let went = way(before.place().0, after.place().0);
    let in_album = matches!(before.view, View::Albums { .. }) && !before.queue && before.row.0 > 0;
    let at_end = after.place().0 == if up { usize::from(in_album) } else { after.place().1 };
    match words {
        "Albums, Artists, Songs" => match key {
            "1" => after.view == View::Albums { scope: None },
            "2" => after.view == View::Artists,
            _ => after.view == View::Songs,
        },
        "Previous / next album" => way(before.album.0, after.album.0) == 1 && after.row == before.row,
        // Near an end there may be less to skip.
        "Skip ten, or a page" => went > 1 || at_end && after.place().1 < 10,
        "First or last" => at_end,
        // From a cover down is into the list of its songs.
        "Move through list" => after.album == before.album && way(before.row.0, after.row.0) == 1,
        "Open or play" => after.asks("replace") || after.asks("jump") || after.view != before.view,
        "Jump to album" => after.album != before.album && after.letter == before.letter,
        "Search" => after.searching && !before.searching,
        "Next control" => {
            // Only the letters forget which one the keyboard was on.
            let moved = Seen { focused: after.focused.clone(), letter: after.letter, ..before.clone() };
            after.focused != before.focused && *after == moved
        }
        "Play or pause" => after.asked == ["toggle"],
        "Previous / next song" => after.asked == [if up { "previous" } else { "next" }],
        "Mute or unmute" => after.asks("setmuted"),
        "Show or focus queue" => after.queue != before.queue || before.listening() && after.listening() && after.row.0 == 0,
        "Listening mode" => after.listening() != before.listening(),
        "Remove from queue" => after.asks("remove"),
        // With nothing to compare yet, both show what there is to pick.
        "Compare experiments" => after.trying.0 && !before.trying.0 && after.asked.is_empty(),
        "Glass or flat" => after.flat != before.flat && after.asked.is_empty(),
        "Settings" => after.settings && !before.settings && after.asked.is_empty(),
        "Keyboard shortcuts" => after.help != before.help,
        "Close or go back" => {
            let open = |s: &Seen| (s.help, s.queue, s.searching);
            open(before) != open(after) && after.view == before.view || after.view != before.view
        }
        _ => panic!("{words:?}: say here how to tell that it is so"),
    }
}

/// Presses every key in every place. What does something must be on the sheet
/// and do what its row says, or be a key of the control's own; and what is on
/// the sheet must do something.
#[gpui::test]
fn the_sheet_says_what_every_key_does(cx: &mut TestAppContext) {
    let listed: Vec<(String, &str)> =
        SHORTCUTS.iter().flat_map(|(keys, words)| keystrokes(keys).into_iter().map(move |key| (key, *words))).collect();
    // The same key by another name, or the other way round. A letter alone jumps
    // as it does with Shift.
    let alias = |key: &str| match key {
        "backspace" => "delete".to_owned(),
        "shift-tab" => "tab".into(),
        "shift-enter" => "enter".into(),
        key if key.len() == 1 && listed.iter().all(|(k, _)| k != key) => format!("shift-{key}"),
        key => key.to_owned(),
    };
    let (mut works, mut own): (BTreeSet<String>, BTreeSet<(&str, &str)>) = Default::default();
    let mut wrong = Vec::new();
    for place in PLACES {
        // Each letter from the covers, and elsewhere the three that do something
        // of their own and one of the others.
        let letter = |key: &str| key.strip_prefix("shift-").unwrap_or(key).len() == 1 && key.ends_with(char::is_alphabetic);
        let counts = |key: &str| place == "covers" || !letter(key) || key.ends_with(['b', 'f', 'm', 'q']);
        let keyboard: Vec<&str> = KEYBOARD.iter().copied().filter(|key| counts(key)).collect();
        let mut next = 0;
        while next < keyboard.len() {
            let mut app = at(cx, place);
            let before = app.seen();
            let mut after = None;
            // After one that did something, the next ones get a new window.
            let done = keyboard[next..].iter().position(|key| {
                app.tap(key);
                let now = app.seen();
                let moved = now != before;
                after = Some(now);
                moved
            });
            let front = app.front();
            app.close();
            let Some(i) = done else { break };
            let (pressed, after) = (keyboard[next + i], after.unwrap());
            next += i + 1;
            if OWN_KEYS.iter().any(|(at, keys)| *at == place && keys.contains(&pressed)) {
                own.insert((place, pressed));
                continue;
            }
            let key = alias(pressed);
            let Some((_, words)) = listed.iter().find(|(k, _)| *k == key) else {
                wrong.push(format!("{pressed} does something on the {place}, unlisted"));
                continue;
            };
            let letter = key.strip_prefix("shift-").filter(|rest| rest.len() == 1);
            if !did(words, &key, &before, &after) || letter.is_some_and(|l| !front.starts_with(l)) {
                wrong.push(format!("{pressed} on the {place} is not {words:?}: {before:?} -> {after:?}"));
            }
            works.insert(key);
        }
    }
    wrong.extend(listed.iter().filter(|(key, _)| !works.contains(key)).map(|(key, words)| {
        format!("{key} ({words}) is on the sheet and does nothing anywhere")
    }));
    for (place, keys) in OWN_KEYS {
        let idle = keys.iter().filter(|key| !own.contains(&(*place, **key)));
        wrong.extend(idle.map(|key| format!("{key} is none of the keys of the {place}")));
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[gpui::test]
fn the_hints_of_the_rails_show_their_keys(cx: &mut TestAppContext) {
    let mut app = at(cx, "seek");
    for part in [Part::Seek, Part::Volume] {
        assert_eq!(part.key().map(|(sign, _)| sign), Some("← →"), "{part:?}");
    }
    // A header says it once there is something to sort by as well.
    app.tap("3");
    app.read(|r| assert_eq!(r.sort_tip(Column::Year), "Sort by year"));
    let title = app.read(|r| r.handle(Tip::Sort(Column::Title)));
    app.focus(&title);
    app.tap("enter");
    app.read(|r| assert_eq!(r.sort_tip(Column::Year), "Sort by year, or with Shift as well"));
}

#[gpui::test]
fn the_sheet_opens_over_the_queue_and_gives_it_the_keyboard_back(cx: &mut TestAppContext) {
    let mut app = at(cx, "covers");
    let covers = app.seen();
    ["q", "pagedown", "pagedown"].iter().for_each(|key| app.tap(key));
    app.frame();
    let row = |app: &mut App| {
        let on = app.read(|r| r.queue.focus.clone());
        assert!(app.cx.update(|window, _| on.is_focused(window)), "the rows have the keyboard");
        app.read(|r| (r.browse.queue_open, r.browse.help_open, r.queue.on.key, r.queue.scroll.pos()))
    };
    let before = row(&mut app);
    assert!(before.0 && before.3 > 0.0);
    let panel = app.read(|r| help_layout(&frame(840.0, 1400.0), matches!(r.browse.view(), View::Albums { .. })).panel);
    for close in ["?", "escape", "enter", "press"] {
        app.tap("?");
        app.frame();
        assert!(app.help() && app.on_close(), "{close}");
        // Nothing reaches the queue under it.
        app.tap("down");
        app.tap("delete");
        app.tap("q");
        if close == "press" {
            // Beside the sheet, and also beside the queue.
            app.click((panel.x / 2.0, panel.y - 40.0));
            app.cx.run_until_parked();
        } else {
            app.tap(close);
        }
        app.frame();
        assert!(!app.help(), "{close}");
        assert_eq!(row(&mut app), before, "{close}");
        assert_eq!(app.sent(), Vec::<String>::new(), "{close}");
    }
    // And then the queue goes as ever.
    app.tap("escape");
    assert_eq!(app.seen(), covers);
}

/// Every row's keys end at one line, so that all the words begin right after
/// them.
#[gpui::test]
fn the_keys_stand_beside_their_words(cx: &mut TestAppContext) {
    let mut app = at(cx, "sheet");
    let ends = app.read(|r| r.help.keys_end(1.5));
    assert_eq!(ends.len(), SHORTCUTS.len());
    for (end, (keys, _)) in ends.iter().zip(SHORTCUTS) {
        assert!((end - crate::help::KEYS_WIDTH).abs() < 0.01, "{keys}: {end}");
    }
}

#[gpui::test]
fn the_hint_of_the_button_covers_no_row(cx: &mut TestAppContext) {
    let mut app = at(cx, "sheet");
    app.tap("tab");
    assert_eq!(app.read(|r| r.hints.visible(Instant::now())), Some(Tip::CloseHelp));
    for (w, h) in [(1600.0, 1000.0), (840.0, 1400.0), (420.0, 880.0)] {
        let f = frame(w, h);
        let (l, bubble) = (help_layout(&f, true), (150.0, 34.0));
        let (x, y) = spot(Tip::CloseHelp, l.close, bubble, &f, true);
        assert_eq!(x + bubble.0 + 8.0, l.close.x, "{w}");
        assert_eq!(y + bubble.1 / 2.0, l.close.y + l.close.h / 2.0, "{w}");
        assert!(y >= l.panel.y && y + bubble.1 <= l.body.y && x > l.panel.x, "{w}");
    }
}

#[gpui::test]
fn the_sheet_opens_from_its_key_and_its_icon_and_gives_the_keyboard_back(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.bring("Charlie");
    app.tap("down");
    assert_eq!(app.focused_song(), Some(0));
    app.tap("?");
    assert!(app.help() && app.on_close());
    assert_eq!(app.read(|r| r.hints.visible(Instant::now())), None, "nothing is asked about its button yet");
    // It keeps the keyboard, and everything else from it.
    app.tap("tab");
    app.tap("shift-tab");
    assert!(app.on_close());
    for key in ["left", "2", "q", "f", "/", "space", "m", "x", "right"] {
        app.cx.simulate_keystrokes(key);
        assert!(app.help(), "{key}");
    }
    assert_eq!((app.front(), app.view()), ("Charlie".into(), View::Albums { scope: None }));
    app.tap("escape");
    assert!(!app.help());
    assert_eq!(app.focused_song(), Some(0), "the song has it again");
    app.tap("?");
    app.tap("?");
    assert!(!app.help());
    app.tap("up");
    assert!(app.on_covers());

    // From the header, in every view that has one.
    for view in ["1", "2", "3"] {
        app.tap(view);
        let before = app.view();
        app.header(Control::Keyboard);
        assert!(app.help() && app.on_close(), "{view}");
        app.tap("enter");
        assert!(!app.help(), "{view}: its button closes it");
        assert_eq!(app.view(), before);
    }
    let icon = app.read(|r| r.handle(Tip::Header(Control::Keyboard)));
    app.focus(&icon);
    app.tap("enter");
    assert!(app.help() && app.on_close());
    app.tap("escape");
    assert!(app.cx.update(|window, _| icon.is_focused(window)), "back on the icon");
}

#[gpui::test]
fn a_press_beside_the_sheet_closes_it_and_is_for_nothing_else(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.plays_album("Alpha");
    let _ = app.sent();
    let f = frame(840.0, 1400.0);
    let l = help_layout(&f, true);
    app.tap("?");
    app.frame();
    app.click(middle(l.panel));
    assert!(app.help(), "on it");
    app.scroll(MIDDLE, notch(2.0), Modifiers::default());
    app.settle();
    let front = app.front();
    // On a cover, and on the button that plays.
    for at in [(660.0, MIDDLE), (420.0, f.player_top + 30.0)] {
        if !app.help() {
            app.tap("?");
            app.frame();
        }
        app.click(at);
        app.cx.run_until_parked();
        app.settle();
        assert!(!app.help(), "{at:?}");
        assert_eq!((app.front(), app.sent().len()), (front.clone(), 0), "{at:?}");
    }
    app.tap("?");
    app.frame();
    app.click(middle(l.close));
    app.cx.run_until_parked();
    assert!(!app.help());
}

#[gpui::test]
fn a_small_window_scrolls_the_sheet(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.cx.simulate_resize(size(px(480.0), px(440.0)));
    app.tap("?");
    app.frame();
    let end = |app: &mut App<'_>| app.read(|r| (r.help.scroll.pos(), r.help.scroll.below()));
    assert_eq!(end(&mut app).0, 0.0);
    let rest = |app: &mut App<'_>| {
        while app.read(|r| r.help.scroll.is_moving()) {
            std::thread::sleep(Duration::from_millis(4));
            app.frame();
        }
    };
    for (key, down) in [("down", true), ("pagedown", true), ("up", false), ("end", true), ("pageup", false), ("home", false)] {
        let before = end(&mut app).0;
        app.tap(key);
        rest(&mut app);
        assert_eq!(end(&mut app).0 > before, down, "{key}");
        assert!(app.help() && app.on_close());
    }
    app.scroll(250.0, notch(40.0), Modifiers::default());
    rest(&mut app);
    assert_eq!(end(&mut app).1, 0.0);
    // It opens at its top again.
    app.tap("escape");
    app.tap("?");
    app.frame();
    assert_eq!(end(&mut app).0, 0.0);
}

#[gpui::test]
fn the_first_songs_of_a_scan_leave_the_sheet_open(cx: &mut TestAppContext) {
    let mut app = start(cx, Arc::new(Snapshot::from_parts(vec![], vec![], vec![], 0)), MotionPref::Full);
    app.tap("?");
    assert!(app.help() && app.on_close());
    app.adopt(library(&TITLES[..3], 1, |_| None));
    app.frame();
    assert!(app.help() && app.on_close(), "somebody reads it");
    app.adopt(library(&TITLES, 2, |_| None));
    app.frame();
    assert!(app.help() && app.on_close());
    app.tap("escape");
    assert!(!app.help());
    let front = app.front();
    app.tap("right");
    app.settle();
    assert_ne!(app.front(), front, "the keys browse again");
}
