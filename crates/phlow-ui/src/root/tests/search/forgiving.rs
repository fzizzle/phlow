//! The forgiving search in the window, and a bit of a song that is heard from it.

use phlow_library::{LibraryCmd, find};

use super::*;
use crate::experiments::{Experiment, Experiments};
use crate::search::{BEST_ROW_HEIGHT, HIT_ROW_HEIGHT, MAX_BEST};

const NAMES: [(&str, &str, usize); 5] =
    [("Amber Light", "Nils", 3), ("Blue", "Ola", 3), ("Half Light", "Mona", 3), ("Night", "Ola", 3), ("Zebra", "Nils", 3)];

fn forgiving(cx: &mut TestAppContext) -> App<'_> {
    let mut app = ready(cx, records(&NAMES, 1));
    app.forgives(true);
    app.root.update(app.cx, |r, _| {
        r.search.aside.there = true;
        // The songs are no files, which it would say.
        r.search.aside.make = || Some((phlow_audio::spawn(Box::new(NullSink::new()), true).0, crossbeam_channel::never()));
    });
    app
}

impl App<'_> {
    fn forgives(&mut self, on: bool) {
        let root = self.root.clone();
        let next = Experiments::with(on.then_some(Experiment::Search));
        self.cx.update(|window, cx| root.update(cx, |r, cx| r.set_experiments(next, window, cx)));
        self.cx.run_until_parked();
    }

    /// The library answers what is typed now, in the way it was asked.
    fn guesses(&mut self) {
        self.root.update(self.cx, |r, cx| {
            let (stamp, query) = r.search.asked.last().cloned().expect("nothing was asked");
            let (hits, albums) = find(&r.snap, &query, 40);
            let order = Arc::new(Order::from_rows(albums, &r.snap));
            r.inbox.lock().unwrap().push(UiEvent::Library(LibraryEvent::SearchResults { stamp, hits, order }));
            r.drain(cx);
        });
        self.cx.run_until_parked();
        self.rest_search();
    }

    fn seeks(&mut self, query: &str) {
        self.keys("/");
        self.types(query);
        self.guesses();
    }

    fn names(&mut self) -> Vec<String> {
        self.read(|r| r.search.rows.iter().map(|row| row.name.to_string()).collect())
    }

    /// The song of which a bit is heard, by its title.
    fn bit_heard(&mut self) -> Option<String> {
        self.read(|r| {
            let t = r.snap.track_by_id(r.search.aside.heard()?)?;
            Some(r.snap.tracks[t as usize].title.to_string())
        })
    }

    fn looks(&mut self, later: Duration) {
        self.root.update(self.cx, |r, cx| {
            r.look_aside(Instant::now() + later, cx);
        });
    }

    fn words(&mut self) -> String {
        self.read(|r| r.hear_words())
    }

    /// A song that plays, as the player is told.
    fn with_music(&mut self) {
        let t = self.read(|r| r.snap.tracks[0].id);
        self.playback(Some(t), true, 1_000);
        let _ = self.sent();
    }
}

#[gpui::test]
fn a_misspelled_name_is_the_first_row_and_is_corrected(cx: &mut TestAppContext) {
    let mut app = forgiving(cx);
    app.seeks("amber lihgt");
    let names = app.names();
    assert_eq!(names[0], "Amber Light, album by Nils", "{names:?}");
    assert_eq!(app.read(|r| r.search.rows[0].corrected.len()), 1, "a letter is not where it belongs");
    app.keys("escape");
    app.types("anber light");
    app.guesses();
    assert_eq!(app.names()[0], "Amber Light, album by Nils");
    assert_eq!(app.read(|r| r.search.rows[0].corrected.len()), 1);
    assert_eq!(app.read(|r| r.search.rows[0].beneath.clone()), "Album · Nils");
}

#[gpui::test]
fn the_switch_asks_again_and_keeps_what_is_typed(cx: &mut TestAppContext) {
    let mut app = forgiving(cx);
    app.seeks("nihgt");
    assert!(app.hits() > 0);
    app.forgives(false);
    assert_eq!((app.searching(), app.typed()), (OPEN, "nihgt".to_owned()));
    app.answer();
    app.rest_search();
    assert_eq!(app.hits(), 0, "the plain search needs every letter");
    assert!(app.read(|r| r.search.none.is_some()));
    app.forgives(true);
    app.guesses();
    assert_eq!(app.names()[0], "Night, album by Ola");
}

#[gpui::test]
fn the_covers_go_with_the_row_that_is_chosen(cx: &mut TestAppContext) {
    let mut app = forgiving(cx);
    app.bring("Blue");
    app.seeks("half light");
    assert_eq!(app.front(), "Half Light");
    app.keys("escape");
    assert_eq!(app.front(), "Blue", "the place from before");
    app.types("light");
    app.guesses();
    let names = app.names();
    assert!(names[0].contains("Light, album"), "{names:?}");
    let first = app.front();
    app.keys("down");
    app.settle();
    assert_ne!(app.front(), first, "{names:?}");
    app.keys("enter");
    assert_eq!(app.searching(), CLOSED);
    assert_eq!(app.sent(), Vec::<String>::new(), "a record is shown and not played");
}

#[gpui::test]
fn the_rows_and_their_presses_agree_on_where_they_are(cx: &mut TestAppContext) {
    let mut app = forgiving(cx);
    app.seeks("ola");
    let f = frame(840.0, 1400.0);
    let (rows, list) = app.read(|r| {
        let rows = r.hit_layout();
        (rows, rows.list(rows.panel(&f)))
    });
    assert!(rows.ranked && rows.count == 3, "{rows:?}: {:?}", app.names());
    let at = (list.x + 200.0, list.y + BEST_ROW_HEIGHT + HIT_ROW_HEIGHT * 1.5);
    app.cx.simulate_event(MouseMoveEvent { position: point(px(at.0), px(at.1)), pressed_button: None, modifiers: Modifiers::default() });
    assert_eq!(app.read(|r| r.search.session.selected()), Some(2));
    app.click(at);
    app.cx.run_until_parked();
    assert_eq!((app.searching(), app.front()), (CLOSED, "Night".to_owned()));
}

#[gpui::test]
fn a_bit_is_heard_and_the_player_goes_on(cx: &mut TestAppContext) {
    let mut app = forgiving(cx);
    app.with_music();
    app.seeks("zebra 2");
    assert_eq!(app.names()[0], "Zebra 2, song from Zebra by Nils");
    assert_eq!(app.words(), "Ctrl+Enter Preview");
    app.keys("ctrl-enter");
    assert_eq!(app.bit_heard().as_deref(), Some("Zebra 2"));
    assert_eq!(app.sent(), ["pause"], "the queue is left alone");
    assert!(app.words().starts_with("Preview “Zebra 2”  →  “"), "{}", app.words());
    let t = app.read(|r| r.snap.tracks[0].id);
    app.playback(Some(t), false, 1_000);
    app.looks(Duration::from_secs(5));
    assert!(app.bit_heard().is_some());
    app.looks(Duration::from_secs(13));
    assert_eq!((app.bit_heard(), app.sent()), (None, vec!["play".to_owned()]));
    assert_eq!(app.searching(), OPEN);
}

#[gpui::test]
fn a_bit_does_not_have_every_refresh_drawn(cx: &mut TestAppContext) {
    let mut app = forgiving(cx);
    app.with_music();
    app.seeks("zebra 2");
    app.keys("ctrl-enter");
    let t = app.read(|r| r.snap.tracks[0].id);
    app.playback(Some(t), false, 1_000);
    app.rest_search();
    let on = app.root.update(app.cx, |r, cx| {
        let f = frame(r.last_size.0, r.last_size.1);
        assert!(r.look_aside(Instant::now(), cx), "it looks again, and draws the line each time");
        r.advance_search(&f, Instant::now(), cx)
    });
    assert!(app.bit_heard().is_some() && !on);
}

#[gpui::test]
fn escape_ends_the_bit_before_anything_else(cx: &mut TestAppContext) {
    let mut app = forgiving(cx);
    app.seeks("zebra 2");
    app.keys("ctrl-enter");
    assert_eq!(app.sent(), Vec::<String>::new(), "nothing played that could pause");
    app.keys("escape");
    assert_eq!((app.bit_heard(), app.typed()), (None, "zebra 2".to_owned()));
    assert_eq!(app.sent(), Vec::<String>::new(), "and nothing starts");
    app.keys("ctrl-enter ctrl-enter");
    assert_eq!(app.bit_heard(), None, "the same key ends it");
}

#[gpui::test]
fn what_is_asked_to_play_counts_more_than_going_back(cx: &mut TestAppContext) {
    let mut app = forgiving(cx);
    app.with_music();
    let t = app.read(|r| r.snap.tracks[0].id);
    app.seeks("zebra 2");
    app.keys("ctrl-enter");
    app.playback(Some(t), false, 1_000);
    app.looks(Duration::ZERO);
    let _ = app.sent();
    // A media key.
    app.playback(Some(t), true, 1_000);
    app.looks(Duration::ZERO);
    assert_eq!((app.bit_heard(), app.sent()), (None, vec![]));

    app.keys("ctrl-enter");
    app.playback(Some(t), false, 1_000);
    let _ = app.sent();
    app.keys("enter");
    let sent = app.sent();
    assert_eq!(app.bit_heard(), None);
    assert!(sent.iter().all(|c| c != "play" && c != "toggle") && !sent.is_empty(), "the song itself plays: {sent:?}");
}

#[gpui::test]
fn a_song_that_cannot_be_heard_says_so_and_the_music_goes_on(cx: &mut TestAppContext) {
    let mut app = forgiving(cx);
    app.root.update(app.cx, |r, _| {
        r.search.aside.make = || Some(phlow_audio::spawn(Box::new(NullSink::new()), true));
    });
    app.with_music();
    app.seeks("zebra 2");
    app.keys("ctrl-enter");
    for _ in 0..200 {
        std::thread::sleep(Duration::from_millis(5));
        app.looks(Duration::ZERO);
        if app.bit_heard().is_none() {
            break;
        }
    }
    assert_eq!((app.bit_heard(), app.sent()), (None, vec!["pause".to_owned(), "play".to_owned()]));
}

#[gpui::test]
fn closing_search_returns_to_the_music(cx: &mut TestAppContext) {
    let mut app = forgiving(cx);
    app.with_music();
    let t = app.read(|r| r.snap.tracks[0].id);
    app.seeks("zebra 2");
    app.keys("ctrl-enter");
    app.playback(Some(t), false, 1_000);
    app.looks(Duration::ZERO);
    let _ = app.sent();
    let close = field_parts(&frame(840.0, 1400.0), field_rect(&frame(840.0, 1400.0), true)).close;
    app.click(middle(close));
    app.cx.run_until_parked();
    assert_eq!((app.searching(), app.bit_heard()), (CLOSED, None));
    app.looks(Duration::from_secs(1));
    assert_eq!(app.sent(), ["play"]);
}

#[gpui::test]
fn it_is_the_forgiving_search_that_is_asked(cx: &mut TestAppContext) {
    let mut app = forgiving(cx);
    app.keys("/");
    app.root.update(app.cx, |r, _| {
        let ask = r.search.session.set_query("x".into(), &mut r.browse, &r.snap);
        assert!(matches!(ask, Some(LibraryCmd::Find { .. })), "{ask:?}");
    });
    app.keys("escape escape");
    app.forgives(false);
    app.keys("/");
    app.root.update(app.cx, |r, _| {
        let ask = r.search.session.set_query("x".into(), &mut r.browse, &r.snap);
        assert!(matches!(ask, Some(LibraryCmd::Search { .. })), "{ask:?}");
    });
}

#[gpui::test]
fn a_long_answer_fits_small_windows_and_shows_the_row_it_goes_to(cx: &mut TestAppContext) {
    let albums: Vec<(String, usize)> = (0..40).map(|i| (format!("Light {i}"), 1)).collect();
    let albums: Vec<_> = albums.iter().map(|(t, n)| (t.as_str(), "Nils", *n)).collect();
    let mut app = ready(cx, records(&albums, 1));
    app.forgives(true);
    app.cx.simulate_resize(size(px(420.0), px(700.0)));
    app.seeks("light");
    assert_eq!(app.hits(), MAX_BEST);
    for _ in 0..12 {
        app.keys("down");
    }
    app.rest_search();
    let f = frame(420.0, 700.0);
    app.read(|r| {
        let rows = r.hit_layout();
        let (list, i, pos) = (rows.list(rows.panel(&f)), r.search.session.selected().unwrap(), r.search.scroll.exact());
        assert_eq!(i, 12);
        assert!(rows.top(i) >= pos - 0.5 && rows.top(i + 1) <= pos + f64::from(list.h) + 0.5, "{pos} {list:?}");
    });
}
