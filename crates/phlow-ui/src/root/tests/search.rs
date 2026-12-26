//! Search in a window: who has the keyboard, what the covers show while it is
//! open and after, and that a press is only ever about what it was made on.

use gpui::{EntityInputHandler, InputEvent, KeyDownEvent, Keystroke, MouseMoveEvent};
use phlow_library::{Order, SearchStamp, matching_album_order, search};

use super::super::player::Part;
use super::*;
use crate::search::{Hit, MAX_TRACK_HITS, field_parts, field_rect, results_bounds, results_list};
use crate::state::View;

mod forgiving;

/// Two artists, and words that albums, artists and songs share.
const SHELF: [(&str, &str, usize); 6] =
    [("Amber", "Nils", 3), ("Blue", "Ola", 3), ("Coral", "Nils", 3), ("Dune", "Ola", 4), ("Ember", "Nils", 3), ("Night", "Ola", 3)];

/// A window in use: the covers have the keyboard, and what was cued at the
/// start is out of the way.
fn ready(cx: &mut TestAppContext, snap: Arc<Snapshot>) -> App<'_> {
    let mut app = open(cx, snap);
    let covers = app.read(|r| r.rail_focus.clone());
    app.focus(&covers);
    let _ = (app.sent(), app.queue());
    app
}

impl App<'_> {
    /// Types `text`, letter by letter, as a keyboard does.
    pub(super) fn types(&mut self, text: &str) {
        self.cx.simulate_input(text);
        self.cx.run_until_parked();
    }

    /// What the library found for `query`, under `stamp`.
    fn found(&mut self, stamp: SearchStamp, query: &str) {
        self.root.update(self.cx, |r, cx| {
            let order = Arc::new(Order::from_rows(matching_album_order(&r.snap, query), &r.snap));
            let hits = search(&r.snap, query, MAX_TRACK_HITS);
            r.inbox.lock().unwrap().push(UiEvent::Library(LibraryEvent::SearchResults { stamp, hits, order }));
            r.drain(cx);
        });
        self.cx.run_until_parked();
    }

    /// The library answers what it was asked last.
    pub(super) fn answer(&mut self) {
        let (stamp, query) = self.read(|r| r.search.asked.last().cloned()).expect("nothing was asked");
        self.found(stamp, &query);
    }

    /// `before`, the arrival of `snap` with its answer, and `after`, with no
    /// frame in between.
    fn answer_between(&mut self, before: &[gpui::PlatformInput], snap: Arc<Snapshot>, after: &[gpui::PlatformInput]) {
        let root = self.root.clone();
        self.cx.update(|window, cx| {
            for e in before {
                window.dispatch_event(e.clone(), cx);
            }
            root.update(cx, |r, cx| {
                r.set_snapshot(snap, Instant::now(), cx);
                let (stamp, query) = r.search.asked.last().cloned().expect("nothing was asked");
                let order = Arc::new(Order::from_rows(matching_album_order(&r.snap, &query), &r.snap));
                r.search_answered(stamp, &search(&r.snap, &query, MAX_TRACK_HITS), order, cx);
                cx.notify();
            });
            for e in after {
                window.dispatch_event(e.clone(), cx);
            }
        });
        self.cx.run_until_parked();
    }

    /// Opens search, types `query` and waits for what it finds.
    fn finds(&mut self, query: &str) {
        self.keys("/");
        self.types(query);
        self.answer();
        self.rest_search();
    }

    /// The field and the results are where they belong.
    pub(super) fn rest_search(&mut self) {
        for _ in 0..90 {
            std::thread::sleep(Duration::from_millis(7));
            self.frame();
        }
    }

    /// Tab as the window binds it.
    fn tabs(&mut self, back: bool) {
        self.cx.update(|window, cx| {
            let action: Box<dyn gpui::Action> =
                if back { Box::new(super::super::FocusPrev) } else { Box::new(super::super::FocusNext) };
            window.dispatch_action(action, cx);
        });
        self.cx.run_until_parked();
    }

    /// Whether search is open, and has the keyboard.
    fn searching(&mut self) -> (bool, bool) {
        let (open, field) = self.read(|r| (r.search.session.is_open(), r.search.focus.clone()));
        assert_eq!(self.read(|r| r.browse.search_open), open);
        (open, self.cx.update(|window, _| field.is_focused(window)))
    }

    fn typed(&mut self) -> String {
        self.root.read_with(self.cx, |r, cx| r.search.field.read(cx).text().to_owned())
    }

    /// The records the covers stand for.
    fn shelf(&mut self) -> Vec<String> {
        self.read(|r| {
            let order = r.browse.order(&r.snap);
            (0..order.len()).map(|i| r.snap.albums[order.album(i).unwrap() as usize].title.to_string()).collect()
        })
    }

    fn hits(&mut self) -> usize {
        self.read(|r| r.search.session.hits().len())
    }

    /// The middle of the `i`th row of what was found.
    fn hit(&mut self, i: usize) -> (f32, f32) {
        let (w, h) = self.read(|r| r.last_size);
        let list = results_list(results_bounds(&frame(w, h), self.hits()));
        (list.x + list.w / 2.0, list.y + 48.0 * i as f32 + 24.0)
    }
}

const OPEN: (bool, bool) = (true, true);
const CLOSED: (bool, bool) = (false, false);
const ALL: View = View::Albums { scope: None };

/// Where the cover in front is.
const COVER: (f32, f32) = (420.0, 600.0);

#[gpui::test]
fn slash_opens_a_field_that_gets_every_letter(cx: &mut TestAppContext) {
    let mut app = ready(cx, records(&SHELF, 1));
    app.plays_album("Coral");
    app.keys("/");
    assert_eq!(app.searching(), OPEN);
    assert_eq!(app.typed(), "", "the slash is not a part of it");
    // Letters, digits and signs that lead elsewhere when nothing is typed.
    app.types("q f2/?m ");
    assert_eq!(app.typed(), "q f2/?m ");
    assert_eq!(app.read(|r| r.search.session.query().to_owned()), "q f2/?m ");
    assert_eq!((app.view(), app.read(|r| r.browse.queue_open)), (ALL, false));
    assert_eq!(app.sent(), Vec::<String>::new());
    let asked = app.read(|r| r.search.asked.clone());
    assert!(asked.windows(2).all(|two| two[0].0.query < two[1].0.query), "{asked:?}");
    assert_eq!(asked.last().unwrap().1, "q f2/?m ", "every change asks at once");
}

#[gpui::test]
fn the_button_opens_search_and_grows_into_it(cx: &mut TestAppContext) {
    let mut app = ready(cx, records(&SHELF, 1));
    let f = frame(840.0, 1400.0);
    app.click(middle(field_rect(&f, false)));
    app.cx.run_until_parked();
    assert_eq!(app.searching(), OPEN);
    app.rest_search();
    // A press on the magnifier or beside the letters is still the field's.
    let parts = field_parts(&f, field_rect(&f, true));
    for at in [middle(parts.glyph), middle(parts.text)] {
        app.click(at);
        app.frame();
        assert_eq!(app.searching(), OPEN);
    }
    app.click(middle(parts.close));
    app.cx.run_until_parked();
    assert_eq!(app.searching(), CLOSED);
    assert!(app.on_covers());
    // While it folds up, the button opens it again.
    std::thread::sleep(Duration::from_millis(200));
    app.frame();
    let folding = app.read(|r| r.search.rect(&f, Instant::now()));
    assert!(folding.w > field_rect(&f, false).w);
    app.click(middle(field_parts(&f, folding).glyph));
    app.cx.run_until_parked();
    assert_eq!(app.searching(), OPEN);
}

#[gpui::test]
fn the_covers_are_what_was_found_until_escape(cx: &mut TestAppContext) {
    let mut app = ready(cx, records(&SHELF, 1));
    app.bring("Dune");
    app.keys("/");
    app.types("mber");
    assert_eq!(app.shelf().len(), 6, "nothing changes before the answer");
    app.answer();
    app.frame();
    assert_eq!(app.shelf(), ["Amber", "Ember"]);
    assert_eq!(app.front(), "Amber");
    assert_eq!(app.searching(), OPEN);

    app.keys("escape");
    assert_eq!((app.typed(), app.shelf().len(), app.front()), (String::new(), 6, "Dune".into()));
    assert_eq!(app.searching(), OPEN, "the first one only empties it");
    app.keys("escape");
    assert_eq!(app.searching(), CLOSED);
    assert!(app.on_covers());
    app.settle();
    assert_eq!(app.front(), "Dune");
    assert_eq!(app.sent(), Vec::<String>::new(), "searching plays nothing");
}

#[gpui::test]
fn an_answer_to_what_was_typed_before_changes_nothing(cx: &mut TestAppContext) {
    let mut app = ready(cx, records(&SHELF, 1));
    app.keys("/");
    app.types("a");
    let (early, _) = app.read(|r| r.search.asked.last().cloned()).unwrap();
    app.types("mber");
    app.found(early, "a");
    assert_eq!((app.hits(), app.shelf().len()), (0, 6));
    app.answer();
    assert_eq!(app.shelf(), ["Amber"]);
    app.found(early, "a");
    assert_eq!(app.shelf(), ["Amber"]);
    app.keys("escape escape");
    app.found(early, "a");
    assert_eq!((app.hits(), app.shelf().len()), (0, 6));
}

#[gpui::test]
fn a_press_beside_it_closes_search_and_touches_no_record(cx: &mut TestAppContext) {
    let mut app = ready(cx, records(&SHELF, 1));
    app.bring("Dune");
    app.finds("night");
    let f = frame(840.0, 1400.0);
    // Between the rows and the edge of the panel it is still inside.
    let panel = results_bounds(&f, app.hits());
    app.click((panel.x + 2.0, panel.y + 2.0));
    app.frame();
    assert_eq!(app.searching(), OPEN);
    app.press(COVER.0, COVER.1);
    assert_eq!(app.searching(), CLOSED, "with the press");
    app.release(COVER.0, COVER.1);
    assert_eq!(app.sent(), Vec::<String>::new());
    assert!(app.on_covers());
    app.settle();
    assert_eq!((app.front(), app.shelf().len()), ("Dune".into(), 6));
    app.click(COVER);
    app.cx.run_until_parked();
    assert_eq!(app.sent().len(), 1, "the next one is the record's");
}

/// The names are in the same place before and after, unlike the covers.
#[gpui::test]
fn a_press_under_the_results_opens_no_artist(cx: &mut TestAppContext) {
    let all: Vec<_> = ["Ada", "Bea", "Cleo", "Dora", "Edda", "Fay", "Gia", "Hedy", "Ines", "Judy"].map(|a| (a, a, 3)).into();
    let mut app = ready(cx, records(&all, 1));
    app.keys("2");
    let f = frame(840.0, 1400.0);
    app.finds("ada");
    let name = app.read(|r| middle(r.name_rect(9, &f)));
    let panel = results_bounds(&f, app.hits());
    assert!(!panel.contains(name.0, name.1), "{name:?} in {panel:?}");
    app.click(name);
    app.cx.run_until_parked();
    assert_eq!((app.searching(), app.view()), (CLOSED, View::Artists));
    app.rest_search();
    app.click(name);
    app.cx.run_until_parked();
    assert_eq!(app.shelf(), ["Judy"]);
}

#[gpui::test]
fn the_deck_and_the_header_take_the_press_that_closes_search(cx: &mut TestAppContext) {
    let mut app = ready(cx, records(&SHELF, 1));
    app.plays_album("Coral");
    app.finds("night");
    app.press_part(Part::Play);
    assert_eq!(app.sent(), ["toggle"]);
    assert_eq!((app.searching(), app.shelf().len()), (CLOSED, 6));
    // Where the views stand beside the open field.
    app.resize(1440.0, 960.0);
    app.settle();
    app.finds("night");
    let songs = header_layout(&frame(1440.0, 960.0), false).controls.iter().find(|(c, _)| *c == Control::Songs).unwrap().1;
    app.click(middle(songs));
    app.frame();
    assert_eq!((app.searching(), app.view()), (CLOSED, View::Songs));
    let table = app.read(|r| r.songs.focus.clone());
    assert!(app.cx.update(|window, _| table.is_focused(window)));
}

#[gpui::test]
fn search_goes_back_to_the_listening_view_it_was_opened_from(cx: &mut TestAppContext) {
    let mut app = ready(cx, records(&SHELF, 1));
    app.plays_album("Coral");
    app.keys("f");
    let there = app.view();
    assert!(matches!(there, View::Listening { .. }));
    app.keys("/");
    assert_eq!((app.view(), app.searching()), (ALL, OPEN), "the records are what is searched");
    app.types("blue");
    app.answer();
    assert_eq!(app.shelf(), ["Blue"]);
    app.keys("escape");
    assert_eq!(app.view(), ALL);
    app.keys("escape");
    assert_eq!((app.view(), app.searching()), (there, CLOSED));
    app.keys("escape");
    assert_eq!((app.view(), app.shelf().len()), (ALL, 6));
}

#[gpui::test]
fn escape_that_is_held_is_one_press(cx: &mut TestAppContext) {
    let mut app = ready(cx, records(&SHELF, 1));
    app.keys("3 /");
    app.types("night");
    app.keys("escape");
    let held = || KeyDownEvent { keystroke: Keystroke::parse("escape").unwrap(), is_held: true, prefer_character_input: false };
    for _ in 0..3 {
        app.cx.simulate_event(held());
    }
    assert_eq!((app.searching(), app.view()), (OPEN, View::Songs));
    app.keys("escape");
    for _ in 0..3 {
        app.cx.simulate_event(held());
    }
    assert_eq!((app.searching(), app.view()), (CLOSED, View::Songs));
}

#[gpui::test]
fn a_song_that_was_found_plays_from_its_place_in_the_album(cx: &mut TestAppContext) {
    let mut app = ready(cx, records(&SHELF, 1));
    app.finds("dune 3");
    assert_eq!(app.sent(), Vec::<String>::new());
    app.keys("enter");
    assert_eq!(app.queue(), Some((["Dune 1", "Dune 2", "Dune 3", "Dune 4"].map(String::from).into(), 2)));
    assert_eq!((app.searching(), app.view(), app.shelf().len()), (CLOSED, ALL, 6));
    assert!(app.on_covers());
    app.frame();
    assert_eq!(app.front(), "Dune", "it is there at once");
    assert_eq!(app.typed(), "");
}

#[gpui::test]
fn an_album_and_an_artist_that_were_found_are_shown_and_not_played(cx: &mut TestAppContext) {
    let mut app = ready(cx, records(&SHELF, 1));
    app.keys("3");
    app.finds("ember");
    assert_eq!(app.shelf().len(), 6, "the songs are not filtered");
    let first = app.hit(0);
    app.click(first);
    app.cx.run_until_parked();
    assert_eq!((app.view(), app.front(), app.searching()), (ALL, "Ember".into(), CLOSED));
    assert!(app.on_covers());

    app.finds("ola");
    let at = app.read(|r| r.search.session.hits().iter().position(|h| matches!(h, Hit::Artist(_)))).unwrap();
    let at = app.hit(at);
    app.click(at);
    app.cx.run_until_parked();
    assert!(matches!(app.view(), View::Albums { scope: Some(_) }));
    assert_eq!(app.shelf(), ["Blue", "Dune", "Night"]);
    assert_eq!(app.sent(), Vec::<String>::new());
}

#[gpui::test]
fn rows_wait_for_the_answer_to_what_is_typed_now(cx: &mut TestAppContext) {
    let mut app = ready(cx, records(&SHELF, 1));
    app.finds("blue");
    let row = app.hit(1);
    app.types(" 2");
    app.frame();
    assert_eq!(app.hits(), 4, "the last ones stay until then");
    app.click(row);
    app.keys("enter down");
    assert_eq!((app.searching(), app.sent()), (OPEN, vec![]));
    app.answer();
    app.frame();
    app.keys("enter");
    assert_eq!(app.queue().unwrap().1, 1);
}

/// A row was painted, and before the next frame the library found more above
/// it. A press, its release and a move are about what the row said.
#[gpui::test]
fn a_press_is_about_the_row_that_was_painted(cx: &mut TestAppContext) {
    let few = [("Amber", "Ola", 3), ("Blue", "Ola", 3)];
    let more = [few[0], few[1], ("Abel", "Nils", 3), ("Ember", "Nils", 3)];
    let mut app = ready(cx, records(&few, 1));
    for (i, case) in ["press and release", "release", "move"].into_iter().enumerate() {
        app.adopt(records(&few, 2 * i as u64 + 2));
        app.finds("e");
        assert_eq!(app.read(|r| r.search.rows[1].name.to_string()), "Blue, album by Ola");
        let (x, y) = app.hit(1);
        let position = point(px(x), px(y));
        let (button, modifiers) = (MouseButton::Left, Modifiers::default());
        let moved = MouseMoveEvent { position, pressed_button: None, modifiers }.to_platform_input();
        let down = MouseDownEvent { button, position, modifiers, click_count: 1, first_mouse: false }.to_platform_input();
        let up = MouseUpEvent { button, position, modifiers, click_count: 1 }.to_platform_input();
        let (before, after) = match case {
            "press and release" => (vec![], vec![moved, down, up]),
            "release" => (vec![moved, down], vec![up]),
            _ => (vec![], vec![moved]),
        };
        app.answer_between(&before, records(&more, 2 * i as u64 + 3), &after);
        if case == "move" {
            let chosen = app.read(|r| r.search.rows[r.search.session.selected().unwrap()].name.to_string());
            assert_eq!(chosen, "Blue, album by Ola");
            continue;
        }
        app.settle();
        assert_eq!((app.front(), app.searching()), ("Blue".into(), CLOSED), "{case}");
        assert_eq!(app.sent(), Vec::<String>::new());
    }
}

#[gpui::test]
fn enter_before_the_answer_takes_what_it_finds(cx: &mut TestAppContext) {
    let mut app = ready(cx, records(&SHELF, 1));
    app.keys("/");
    app.types("dune 3");
    app.keys("enter");
    assert_eq!((app.searching(), app.sent()), (OPEN, vec![]), "there is nothing to take yet");
    app.answer();
    assert_eq!(app.queue(), Some((["Dune 1", "Dune 2", "Dune 3", "Dune 4"].map(String::from).into(), 2)));
    assert_eq!((app.searching(), app.typed()), (CLOSED, String::new()));
    assert!(app.on_covers());

    // Composed text ends with the same key.
    app.keys("/");
    let field = app.read(|r| r.search.field.clone());
    app.cx.update(|window, cx| field.update(cx, |f, cx| f.replace_and_mark_text_in_range(None, "nigh", None, window, cx)));
    app.cx.update(|window, cx| field.update(cx, |f, cx| f.replace_text_in_range(None, "night 2", window, cx)));
    app.keys("enter");
    app.answer();
    assert_eq!(app.queue(), Some((["Night 1", "Night 2", "Night 3"].map(String::from).into(), 1)));
}

#[gpui::test]
fn enter_before_the_answer_is_forgotten_with_what_it_was_about(cx: &mut TestAppContext) {
    let mut app = ready(cx, records(&SHELF, 1));
    for what in ["typing on", "an arrow", "escape", "closing", "another library", "an answer that finds nothing"] {
        app.keys("/");
        app.types("dun");
        app.keys("enter");
        match what {
            "typing on" => app.types("e"),
            "an arrow" => app.keys("down"),
            "escape" => {
                app.keys("escape");
                app.types("dune");
            }
            "closing" => {
                app.keys("escape escape /");
                app.types("dune");
            }
            "another library" => app.adopt(records(&SHELF, 2)),
            _ => {
                app.types("x");
                app.keys("enter");
                app.answer();
                assert_eq!(app.hits(), 0);
                app.keys("backspace");
            }
        }
        app.answer();
        app.frame();
        assert_eq!((app.searching(), app.sent()), (OPEN, vec![]), "after {what}");
        assert!(app.hits() > 0, "after {what}");
        app.keys("escape escape");
    }
}

#[gpui::test]
fn the_pointer_and_the_arrows_choose_the_same_row(cx: &mut TestAppContext) {
    let mut app = ready(cx, records(&SHELF, 1));
    app.finds("n");
    let chosen = |app: &mut App| app.read(|r| r.search.session.selected());
    assert_eq!(chosen(&mut app), Some(0));
    app.keys("down down");
    assert_eq!(chosen(&mut app), Some(2));
    let (x, y) = app.hit(1);
    app.cx.simulate_event(MouseMoveEvent { position: point(px(x), px(y)), pressed_button: None, modifiers: Modifiers::default() });
    assert_eq!(chosen(&mut app), Some(1));
    app.keys("up up up");
    assert_eq!(chosen(&mut app), Some(0));
    assert_eq!(app.searching(), OPEN);
    // Text that is being selected, over the rows.
    app.drag(x, y);
    assert_eq!(chosen(&mut app), Some(0));
}

#[gpui::test]
fn a_row_the_arrows_go_to_is_all_in_view(cx: &mut TestAppContext) {
    let mut app = ready(cx, records(&SHELF, 1));
    app.resize(420.0, 700.0);
    app.finds("n");
    let (n, list) = (app.hits(), results_list(results_bounds(&frame(420.0, 700.0), app.hits())));
    assert!(n as f32 * 48.0 > list.h, "{n} rows fit into {}", list.h);
    for _ in 0..n {
        app.keys("down");
    }
    app.rest_search();
    let (pos, below) = app.read(|r| (r.search.scroll.pos(), r.search.scroll.below()));
    assert_eq!((pos + list.h, below), (n as f32 * 48.0, 0.0));
    // Another question starts at the top again.
    app.types("i");
    app.answer();
    assert_eq!(app.read(|r| r.search.scroll.pos()), 0.0);
}

/// The albums among the rows, and what is under each.
fn under(app: &mut App) -> Vec<(String, bool)> {
    let rows = app.read(|r| r.search.rows.iter().map(|r| (r.name.to_string(), r.under.is_some())).collect::<Vec<_>>());
    rows.into_iter().filter(|(name, _)| name.contains(", album by ")).collect()
}

#[gpui::test]
fn albums_that_look_the_same_say_whose_they_are(cx: &mut TestAppContext) {
    let long = "The Very Best of the Greatest Hits of a Long, Long and Winding Career on the Road and at Home, Volume";
    let (one, two) = (format!("{long} 1"), format!("{long} 2"));
    let shelf = [("Salt", "Ola", 3), ("Salt", "Nils", 3), ("Salt Lake", "Ola", 3), (&*one, "Nils", 3), (&*two, "Nils", 3)];
    let mut app = ready(cx, records(&shelf, 1));
    app.finds("salt");
    let rows = under(&mut app);
    assert_eq!(rows.iter().filter(|(_, under)| *under).count(), 2, "{rows:?}");
    assert!(rows.iter().all(|(name, under)| *under == name.starts_with("Salt, ")), "{rows:?}");
    // They differ only where they are cut.
    app.keys("escape");
    app.types("very best");
    app.answer();
    app.frame();
    assert!(under(&mut app).iter().all(|(_, under)| *under), "{:?}", under(&mut app));
    // One of its name.
    app.keys("escape");
    app.types("lake");
    app.answer();
    app.frame();
    assert_eq!(under(&mut app), [("Salt Lake, album by Ola".into(), false)]);
}

/// The songs among the rows, and what is written under each.
fn beneath(app: &mut App) -> Vec<(String, String)> {
    let row = |r: &Rc<super::super::search::Row>| (r.name.to_string(), r.beneath.to_string());
    let rows = app.read(|r| r.search.rows.iter().map(row).collect::<Vec<_>>());
    rows.into_iter().filter(|(name, _)| name.contains(", song from ")).collect()
}

#[gpui::test]
fn songs_that_look_the_same_say_whose_they_are(cx: &mut TestAppContext) {
    let long = "The Very Best of the Greatest Hits of a Long, Long and Winding Career on the Road and at Home, Volume";
    let (one, two) = (format!("{long} 1"), format!("{long} 2"));
    let shelf = [("Salt", "Ola", 1), ("Salt", "Nils", 1), ("Salt Lake", "Ola", 1), (&*one, "Nils", 1), (&*two, "Ola", 1)];
    let mut app = ready(cx, records(&shelf, 1));
    app.finds("salt");
    let mut rows = beneath(&mut app);
    rows.sort();
    let row = |name: &str, under: &str| (name.to_string(), under.to_string());
    assert_eq!(
        rows,
        [
            row("Salt 1, song from Salt by Nils", "Nils — Salt"),
            row("Salt 1, song from Salt by Ola", "Ola — Salt"),
            row("Salt Lake 1, song from Salt Lake by Ola", "Salt Lake"),
        ]
    );
    // These differ only where they are cut.
    app.keys("escape");
    app.types("very best");
    app.answer();
    app.frame();
    let rows = beneath(&mut app);
    assert_eq!(rows.len(), 2);
    for (name, under) in rows {
        let artist = name.rsplit(" by ").next().unwrap();
        assert!(under.starts_with(&format!("{artist} — The Very")) && under.ends_with('…'), "{under}");
    }
}

#[gpui::test]
fn nothing_found_is_said_in_words(cx: &mut TestAppContext) {
    let mut app = ready(cx, records(&SHELF, 1));
    app.keys("/");
    app.types("zz");
    app.frame();
    assert!(app.read(|r| r.search.none.is_none()), "not before the answer is there");
    app.answer();
    app.frame();
    assert!(app.read(|r| r.search.none.is_some()));
    app.keys("backspace backspace");
    app.types("blue");
    app.answer();
    app.frame();
    assert!(app.hits() > 0 && app.read(|r| r.search.none.is_none()));
}

#[gpui::test]
fn tab_stays_between_the_text_and_the_button_that_closes_it(cx: &mut TestAppContext) {
    let mut app = ready(cx, records(&SHELF, 1));
    app.keys("3 /");
    app.types("blue");
    let close = app.read(|r| r.handle(Tip::CloseSearch));
    for back in [false, true] {
        app.tabs(back);
        assert!(app.cx.update(|window, _| close.is_focused(window)), "back: {back}");
        assert_eq!(app.hint().as_deref(), Some("Close search"));
        app.tabs(back);
        assert_eq!(app.searching(), OPEN, "back: {back}");
    }
    // Escape is the search's there too, and other keys are nobody's.
    app.tabs(false);
    app.keys("1 q");
    app.keys("escape");
    assert_eq!((app.searching().0, app.typed(), app.view()), (true, String::new(), View::Songs));
    app.focus(&close);
    app.tap("enter");
    assert_eq!(app.searching(), CLOSED);
    let table = app.read(|r| r.songs.focus.clone());
    assert!(app.cx.update(|window, _| table.is_focused(window)));
}

#[gpui::test]
fn what_is_being_composed_is_not_a_query_nor_a_shortcut(cx: &mut TestAppContext) {
    let mut app = ready(cx, records(&SHELF, 1));
    app.keys("/");
    let field = app.read(|r| r.search.field.clone());
    app.cx.update(|window, cx| field.update(cx, |f, cx| f.replace_and_mark_text_in_range(None, "にほ", None, window, cx)));
    app.cx.run_until_parked();
    app.keys("escape tab enter down");
    assert_eq!(app.searching(), OPEN);
    assert_eq!(app.read(|r| r.search.asked.len()), 0);
    app.cx.update(|window, cx| field.update(cx, |f, cx| f.replace_text_in_range(None, "日本", window, cx)));
    app.cx.run_until_parked();
    assert_eq!(app.read(|r| r.search.asked.last().unwrap().1.clone()), "日本");
}

/// The controller's scenario, through the window: a search from before there
/// was any music, and songs that play on through all that comes after.
#[gpui::test]
fn a_search_through_the_first_import_never_stops_the_music(cx: &mut TestAppContext) {
    let mut app = start(cx, Arc::new(Snapshot::from_parts(vec![], vec![], vec![], 0)), MotionPref::Full);
    app.keys("/");
    app.types("mber");
    assert_eq!(app.searching(), OPEN);
    app.adopt(records(&SHELF, 1));
    let _ = app.sent();
    app.answer();
    assert_eq!(app.shelf(), ["Amber", "Ember"], "asked again of the new library");
    app.keys("escape escape");
    assert_eq!((app.searching(), app.shelf().len()), (CLOSED, 6));
    app.bring("Coral");
    app.keys("enter");
    assert_eq!(app.sent().iter().filter(|c| c.starts_with("replace")).count(), 1);
    app.adopt(records(&SHELF, 2));
    app.frame();
    assert_eq!(app.sent(), Vec::<String>::new(), "nothing replaces what plays");
    assert_eq!(app.front(), "Coral");
}

#[gpui::test]
fn a_library_that_changes_keeps_the_search_and_its_row(cx: &mut TestAppContext) {
    let mut app = ready(cx, records(&SHELF, 1));
    app.finds("n");
    app.keys("down down");
    let name = |app: &mut App| app.read(|r| r.search.rows[r.search.session.selected().unwrap()].name.clone());
    let chosen = name(&mut app);
    let mut more = vec![("Any", "Nino", 2)];
    more.extend(SHELF);
    app.adopt(records(&more, 2));
    app.frame();
    assert_eq!((app.typed(), app.searching()), ("n".into(), OPEN));
    assert!(app.shelf().len() < 7, "the covers stay with what was found");
    app.answer();
    app.frame();
    assert_eq!(name(&mut app), chosen);
    app.keys("escape escape");
    assert_eq!(app.shelf().len(), 7);
}

#[gpui::test]
fn the_song_that_had_the_keyboard_gets_it_back(cx: &mut TestAppContext) {
    let mut app = ready(cx, records(&[("Amber", "Nils", 40), ("Blue", "Ola", 3)], 1));
    app.rest();
    app.keys("down end");
    app.settle();
    let was = (app.focused_song(), app.read(|r| r.inlay.scroll.pos()));
    assert!(was.1 > 0.0);
    app.finds("blue");
    assert_eq!(app.front(), "Blue");
    app.keys("escape escape");
    app.settle();
    let list = app.read(|r| r.inlay.focus.clone());
    assert!(app.cx.update(|window, _| list.is_focused(window)));
    assert_eq!((app.focused_song(), app.read(|r| r.inlay.scroll.pos())), was);
}

#[gpui::test]
fn the_room_keeps_its_light_while_nothing_is_found(cx: &mut TestAppContext) {
    let key = |t: &str| Some(CoverKey(t.as_bytes()[0] as u128));
    let mut app = ready(cx, library(&TITLES, 1, key));
    let light = app.read(|r| r.room.waiting());
    assert_eq!(light, key(&app.front()));
    app.keys("/");
    app.types("zzzz");
    app.answer();
    app.rest_search();
    assert_eq!((app.hits(), app.shelf().len()), (0, 0));
    assert_eq!(app.read(|r| r.room.waiting()), light);
    assert!(app.spoken().contains("No matches"));
    app.keys("enter down");
    assert_eq!((app.searching(), app.sent()), (OPEN, vec![]));
    // The music still has its deck, and the covers come back.
    app.keys("backspace backspace backspace backspace");
    assert_eq!(app.shelf().len(), TITLES.len());
    assert!(!app.read(|r| r.search.session.show_results_panel()));
}

#[gpui::test]
fn a_song_far_down_its_album_is_in_sight_when_it_plays(cx: &mut TestAppContext) {
    let mut app = ready(cx, records(&[("Amber", "Nils", 3), ("Blue", "Ola", 40)], 1));
    app.finds("blue 39");
    app.keys("enter");
    app.settle();
    assert_eq!((app.front().as_str(), app.queue().unwrap().1), ("Blue", 38));
    assert!(app.read(|r| r.inlay.scroll.pos()) > 0.0);
}

/// A test window never has the pointer in it, so this asks what the lists ask
/// before they light a row.
#[gpui::test]
fn the_lists_are_out_of_reach_under_the_queue_and_a_search(cx: &mut TestAppContext) {
    let mut app = ready(cx, records(&SHELF, 1));
    app.plays_album("Amber");
    for view in [Control::Artists, Control::Songs, Control::Albums] {
        app.header(view);
        assert!(app.read(|r| r.in_reach()), "{view:?}");
        app.press_part(Part::Queue);
        assert!(!app.read(|r| r.in_reach()), "{view:?}");
        app.press_part(Part::Queue);
        assert!(app.read(|r| r.in_reach()), "{view:?}");
        app.header(Control::Search);
        assert_eq!((app.searching(), app.read(|r| r.in_reach())), (OPEN, false), "{view:?}");
        app.keys("escape");
        app.rest_search();
    }
}

#[gpui::test]
fn a_screen_reader_hears_the_row_that_enter_takes(cx: &mut TestAppContext) {
    let mut app = ready(cx, records(&SHELF, 1));
    app.finds("dune");
    let told = app.spoken();
    assert!(told.contains("Dune, album by Ola"), "{told}");
    app.keys("down");
    app.frame();
    let option = app.root.read_with(app.cx, |r, cx| r.search.field.read(cx).active_option().cloned()).unwrap();
    assert_eq!((option.label.as_ref(), option.index, option.count), ("Dune 1, song from Dune by Ola", 1, 5));
}

#[gpui::test]
fn the_field_is_open_at_once_with_reduced_motion(cx: &mut TestAppContext) {
    let mut app = open_with(cx, records(&SHELF, 1), MotionPref::Reduced);
    let f = frame(840.0, 1400.0);
    app.keys("/");
    assert_eq!(app.read(|r| r.search.rect(&f, Instant::now())), field_rect(&f, true));
    app.keys("escape");
    assert_eq!(app.read(|r| r.search.rect(&f, Instant::now())), field_rect(&f, false));
}

/// The glass of the field is made for its two sizes, and for none between.
#[gpui::test]
fn growing_bakes_no_glass(cx: &mut TestAppContext) {
    let mut app = ready(cx, records(&SHELF, 1));
    app.rest();
    let made = app.read(|r| r.overlays.images().count());
    app.keys("/");
    for _ in 0..30 {
        std::thread::sleep(Duration::from_millis(9));
        app.frame();
        assert_eq!(app.read(|r| r.overlays.images().count()), made);
    }
}
