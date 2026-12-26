//! The records of an artist, open among the names: the way in and back, the
//! keys, and what stays where it is meanwhile.

use super::*;
use crate::artists::Directory;
use crate::discography::Band;
use crate::experiments::{Experiment, Experiments};
use crate::state::View;
use phlow_library::{ArtistPhoto, ArtistPhotos, PhotoCredit, PhotoSearch};

/// Artists "A00" to "A59" with one to five records each, and "A10" with forty.
fn library_from(first: usize, generation: u64) -> Arc<Snapshot> {
    let mut all = Vec::new();
    for a in first..60 {
        for r in 0..if a == 10 { 40 } else { 1 + a % 5 } {
            all.push((format!("R{a:02}-{r:02}"), format!("A{a:02}"), 3, Some(1960 + r as i32)));
        }
    }
    let all: Vec<_> = all.iter().map(|(t, a, n, y)| (t.as_str(), a.as_str(), *n, *y)).collect();
    dated(&all, generation)
}

impl App<'_> {
    fn try_artists(&mut self, on: bool) {
        self.root.update_in(self.cx, |r, window, cx| {
            let next = if on { Experiments::with([Experiment::Artists]) } else { Experiments::default() };
            r.set_experiments(next, window, cx);
        });
        self.cx.run_until_parked();
    }

    /// Draws frames until the names stand still.
    fn names_rest(&mut self) {
        for _ in 0..400 {
            self.frame();
            if !self.read(|r| r.names.scroll.is_moving() || r.names.records.moving()) {
                return;
            }
            std::thread::sleep(Duration::from_millis(4));
        }
        panic!("the names never rested");
    }

    fn names_at(&mut self) -> f32 {
        self.read(|r| r.names.scroll.pos())
    }

    fn unfolded(&mut self) -> Option<String> {
        self.read(|r| r.names.records.row().map(|i| r.snap.artists[i].name.to_string()))
    }

    /// The title of the chosen record.
    fn chosen_title(&mut self) -> String {
        self.read(|r| r.snap.albums[r.chosen_record().unwrap() as usize].title.to_string())
    }

    fn name_rect_at(&mut self, i: usize) -> Rect {
        self.read(|r| r.name_rect(i, &r.last_frame()))
    }

    /// The middle of the record at `i` of those that are open.
    fn cover_at(&mut self, i: usize) -> (f32, f32) {
        self.read(|r| middle(r.record_rect(i).unwrap()))
    }
}

/// The directory with the experiment on, scrolled to where row 20 is in view.
fn directory(cx: &mut TestAppContext) -> App<'_> {
    let mut app = open(cx, library_from(0, 1));
    app.try_artists(true);
    app.cx.simulate_resize(size(px(1280.0), px(800.0)));
    app.tap("2");
    app.root.update(app.cx, |r, cx| {
        r.pick_name(20, cx);
        r.names.scroll.place(1450.0);
    });
    app.names_rest();
    app
}

#[gpui::test]
fn a_name_opens_in_place_and_escape_puts_the_names_back(cx: &mut TestAppContext) {
    let mut app = directory(cx);
    let (place, before) = (app.names_at(), app.name_rect_at(22));
    app.click(middle(before));
    app.names_rest();
    assert_eq!((app.view(), app.unfolded()), (View::Artists, Some("A22".into())));
    assert_eq!(app.chosen_title(), "R22-00");
    // All of it is in the list, and the names after it have made room.
    let (list, gap) = app.read(|r| {
        let d = Directory::new(&r.last_frame());
        (d.list, Band::new(&d).h)
    });
    let (row, next) = (app.name_rect_at(22), app.name_rect_at(23));
    assert!(row.y >= list.y - 0.1 && row.y + row.h + gap <= list.y + list.h + 0.1, "{row:?} in {list:?}");
    assert!((next.y - row.y - row.h - gap).abs() < 0.1);
    app.tap("escape");
    app.names_rest();
    assert_eq!((app.view(), app.unfolded(), app.names_at()), (View::Artists, None, place));
    assert_eq!(app.name_rect_at(22), before);
    // The next one leaves the directory, as ever.
    app.tap("escape");
    assert_eq!(app.view(), View::Albums { scope: None });
}

#[gpui::test]
fn the_name_closes_what_it_opened(cx: &mut TestAppContext) {
    let mut app = directory(cx);
    let place = app.names_at();
    for _ in 0..2 {
        let at = app.name_rect_at(21);
        app.click(middle(at));
        app.names_rest();
    }
    assert_eq!((app.unfolded(), app.names_at()), (None, place));
}

#[gpui::test]
fn keys_walk_the_records_and_enter_leads_into_one_and_back(cx: &mut TestAppContext) {
    let mut app = directory(cx);
    let start = app.names_at();
    app.tap("enter");
    app.names_rest();
    assert_eq!(app.unfolded(), Some("A20".into()));
    app.tap("left");
    assert_eq!(app.chosen_title(), "R20-00", "A20 has only this one");
    app.tap("escape");
    app.names_rest();
    assert_eq!(app.names_at(), start);
    app.root.update(app.cx, |r, cx| r.pick_name(24, cx));
    app.names_rest();
    let start = app.names_at();
    app.tap("right");
    app.names_rest();
    app.cx.simulate_keystrokes("right right right");
    app.names_rest();
    assert_eq!(app.chosen_title(), "R24-03");
    let place = app.names_at();
    app.tap("enter");
    app.settle();
    assert_eq!(app.front(), "R24-03");
    assert!(app.on_covers() && app.read(|r| r.browse.active_scope().is_some()));
    assert_eq!(app.queue().map(|q| q.1), Some(1), "nothing plays: only the cue at the start");
    // Another one is in front by the time one goes back, and is the chosen one there.
    app.tap("right");
    app.settle();
    app.tap("escape");
    app.names_rest();
    assert_eq!((app.view(), app.unfolded(), app.names_at()), (View::Artists, Some("A24".into()), place));
    assert_eq!(app.chosen_title(), "R24-04");
    app.tap("home");
    assert_eq!(app.chosen_title(), "R24-00");
    app.tap("escape");
    app.names_rest();
    assert_eq!((app.unfolded(), app.names_at()), (None, start));
}

#[gpui::test]
fn a_cover_opens_among_the_others_and_then_with_its_songs(cx: &mut TestAppContext) {
    let mut app = directory(cx);
    app.root.update(app.cx, |r, cx| r.pick_name(10, cx));
    app.names_rest();
    app.tap("enter");
    app.names_rest();
    // It may have opened on the record that was in front.
    app.tap("home");
    app.names_rest();
    let at = app.cover_at(3);
    app.click(at);
    app.names_rest();
    assert_eq!((app.view(), app.chosen_title()), (View::Artists, "R10-03".into()));
    // The last of forty comes into the room when it is chosen.
    assert!(app.read(|r| r.record_rect(39).is_none()));
    app.tap("end");
    app.names_rest();
    assert_eq!(app.chosen_title(), "R10-39");
    let at = app.cover_at(39);
    app.click(at);
    app.settle();
    assert_eq!(app.front(), "R10-39");
}

#[gpui::test]
fn another_name_takes_over_and_the_arrows_close_the_records(cx: &mut TestAppContext) {
    let mut app = directory(cx);
    let place = app.names_at();
    let at = app.name_rect_at(21);
    app.click(middle(at));
    app.frame();
    // While it opens, and a third one while those two are on their way.
    for row in [22, 20] {
        // Not by the pointer: on a slow machine the names move on under it.
        app.root.update_in(app.cx, |r, window, cx| r.press_name(r.snap.artists[row].id, window, cx));
        app.frame();
    }
    app.names_rest();
    assert_eq!(app.unfolded(), Some("A20".into()));
    app.tap("escape");
    app.names_rest();
    assert_eq!(app.names_at(), place);
    app.tap("enter");
    app.names_rest();
    app.tap("down");
    assert_eq!((app.unfolded(), app.name()), (None, "A21".into()));
    app.cx.simulate_keystrokes("down down");
    app.names_rest();
    assert_eq!(app.name(), "A23");
    let d = app.read(|r| Directory::new(&r.last_frame()));
    assert!((app.names_at() - d.centre(23)).abs() < 0.1);
    // Far away the records are gone at once.
    app.tap("enter");
    app.names_rest();
    app.root.update(app.cx, |r, cx| r.pick_name(59, cx));
    app.names_rest();
    assert_eq!((app.unfolded(), app.name()), (None, "A59".into()));
}

#[gpui::test]
fn who_scrolls_while_records_are_open_stays_there(cx: &mut TestAppContext) {
    let mut app = directory(cx);
    app.tap("enter");
    app.names_rest();
    app.scroll(400.0, notch(-2.0), Modifiers::default());
    app.names_rest();
    let before = app.name_rect_at(20);
    app.tap("escape");
    app.names_rest();
    assert!((app.name_rect_at(20).y - before.y).abs() < 0.1, "the name stays under the eyes");
}

#[gpui::test]
fn records_stay_open_through_a_scan_and_another_size(cx: &mut TestAppContext) {
    let mut app = directory(cx);
    app.root.update(app.cx, |r, cx| r.pick_name(24, cx));
    app.names_rest();
    app.tap("enter");
    app.names_rest();
    app.cx.simulate_keystrokes("right right");
    app.names_rest();
    let before = app.name_rect_at(24);
    app.adopt(library_from(5, 2));
    app.frame();
    assert_eq!((app.unfolded(), app.chosen_title()), (Some("A24".into()), "R24-02".into()));
    assert!((app.name_rect_at(19).y - before.y).abs() < 0.1);
    for (w, h) in [(420.0, 740.0), (2560.0, 1440.0), (900.0, 620.0), (360.0, 560.0), (1280.0, 800.0)] {
        app.cx.simulate_resize(size(px(w), px(h)));
        app.frame();
        let list = app.read(|r| Directory::new(&r.last_frame()).list);
        let row = app.name_rect_at(19);
        assert_eq!(app.unfolded(), Some("A24".into()));
        assert!(row.y >= list.y - 0.1 && row.y + row.h <= list.y + list.h, "{w}x{h}: {row:?} in {list:?}");
    }
    // The artist is gone, and with them the records.
    app.adopt(library_from(30, 3));
    app.names_rest();
    assert_eq!(app.unfolded(), None);
    app.adopt(Arc::new(Snapshot::from_parts(vec![], vec![], vec![], 4)));
    app.frame();
    app.cx.simulate_keystrokes("enter right left");
    assert_eq!(app.view(), View::Artists);
}

#[gpui::test]
fn turned_off_the_directory_is_as_it_was(cx: &mut TestAppContext) {
    let mut app = directory(cx);
    let place = app.names_at();
    app.tap("enter");
    app.names_rest();
    app.try_artists(false);
    app.frame();
    assert_eq!((app.view(), app.unfolded(), app.names_at()), (View::Artists, None, place));
    app.tap("enter");
    app.settle();
    assert_eq!(app.front(), "R20-00");
    // Turned off elsewhere, nothing is open on the way back either.
    app.tap("escape");
    app.try_artists(true);
    app.tap("enter");
    app.tap("enter");
    assert!(app.read(|r| r.browse.active_scope().is_some()));
    app.try_artists(false);
    app.tap("escape");
    app.names_rest();
    assert_eq!((app.view(), app.unfolded()), (View::Artists, None));
}

#[gpui::test]
fn little_motion_opens_and_closes_at_once(cx: &mut TestAppContext) {
    let mut app = open_with(cx, library_from(0, 1), MotionPref::Reduced);
    app.try_artists(true);
    app.tap("2");
    app.frame();
    let place = app.names_at();
    app.tap("enter");
    assert!(app.read(|r| !r.names.records.moving() && r.names.records.shown() == 1.0));
    app.tap("escape");
    assert!(app.read(|r| !r.names.records.moving() && r.names.records.shown() == 0.0));
    assert_eq!(app.names_at(), place);
}

#[gpui::test]
fn the_open_covers_are_asked_for_and_the_chosen_one_lights_the_room(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |t| Some(CoverKey(t.bytes().map(u128::from).sum()))));
    app.try_artists(true);
    app.tap("2");
    app.tap("enter");
    app.tap("home");
    app.names_rest();
    let of = |t: &str| CoverKey(t.bytes().map(u128::from).sum());
    let queued: Vec<CoverKey> = app.read(|r| r.covers.queued().iter().map(|q| q.key).collect());
    assert_eq!(queued.first(), Some(&of("Alpha")));
    assert!(TITLES.iter().all(|t| queued.contains(&of(t))), "{queued:?}");
    app.tap("right");
    assert_eq!(app.read(|r| r.room_art().map(|a| a.key)), Some(of("Bravo")));
}

/// Gives the artist in `row` a photo that `author` made.
fn credit(app: &mut App<'_>, row: usize, author: &str) {
    let credit = PhotoCredit { author: author.into(), licence: "CC BY-SA 4.0".into(), page: "https://example.org/p".into() };
    let id = app.read(|r| r.snap.artists[row].id);
    let photos = [(id, ArtistPhoto { cover: CoverKey(77), credit: Some(credit) })];
    let photos = Arc::new(ArtistPhotos { photos: photos.into_iter().collect(), search: PhotoSearch::Done });
    app.root.update(app.cx, |r, cx| r.on_library(LibraryEvent::ArtistPhotos(photos), Instant::now(), cx));
    app.cx.run_until_parked();
}

#[gpui::test]
fn the_credit_of_a_photo_keeps_off_the_words_of_the_record(cx: &mut TestAppContext) {
    let long = "The Photographic Archive of the Municipal Concert Halls of Northern Rotterdam";
    let mut app = directory(cx);
    for (author, w) in [("A. Painter", 840.0), (long, 840.0), ("A. Painter", 420.0), (long, 420.0), (long, 320.0), (long, 1440.0)] {
        app.cx.simulate_resize(size(px(w), px(900.0)));
        credit(&mut app, 10, author);
        app.root.update(app.cx, |r, cx| r.pick_name(10, cx));
        app.names_rest();
        app.tap("enter");
        app.names_rest();
        // The first of forty records, some in the middle, and the last.
        for key in ["home", "right", "right", "right", "end", "left"] {
            app.tap(key);
            app.names_rest();
            let (said, link, room) = app.read(|r| {
                let (d, name) = (r.directory(), r.name_rect(10, &r.last_frame()));
                (r.names.records.said, r.credit_rect(), (name.x + d.inset.0, name.x + name.w - d.inset.1))
            });
            let link = link.unwrap_or_else(|| panic!("no credit for {author} at {w}, {key}: {said:?} in {room:?}"));
            for at in said {
                let apart = link.x >= at.x + at.w || at.x >= link.x + link.w || link.y >= at.y + at.h || at.y >= link.y + link.h;
                assert!(apart, "{author} at {w}, {key}: {link:?} over {at:?}");
            }
            assert!(link.x >= said[1].x + said[1].w + 15.5 || link.x + link.w <= said[1].x - 15.5, "{w}, {key}");
            assert!(link.y == said[1].y && link.h <= said[1].h + 4.0);
            assert!(link.x >= room.0 - 0.1 && link.x + link.w <= room.1 + 0.1, "{w}, {key}: {link:?} in {room:?}");
        }
        app.tap("escape");
        app.names_rest();
    }
}

#[gpui::test]
fn the_facts_open_the_record_and_the_credit_its_page(cx: &mut TestAppContext) {
    let mut app = directory(cx);
    credit(&mut app, 20, "A. Painter");
    app.tap("enter");
    app.names_rest();
    let link = app.read(|r| r.credit_rect().unwrap());
    app.click(middle(link));
    assert_eq!((app.view(), app.cx.opened_url().as_deref()), (View::Artists, Some("https://example.org/p")));
    // With the keys: Tab leads to it from the names, and Enter opens it.
    app.root.update_in(app.cx, |_, _, cx| cx.open_url("nothing"));
    app.root.update_in(app.cx, |r, window, cx| window.focus(&r.handle(Tip::Credit), cx));
    app.frame();
    app.tap("enter");
    assert_eq!((app.view(), app.cx.opened_url().as_deref()), (View::Artists, Some("https://example.org/p")));
    app.root.update_in(app.cx, |_, _, cx| cx.open_url("nothing"));
    let facts = app.read(|r| r.names.records.said[1]);
    app.click((facts.x + facts.w - 1.0, facts.y + facts.h - 1.0));
    assert_eq!(app.cx.opened_url().as_deref(), Some("nothing"));
    assert!(matches!(app.view(), View::Albums { scope: Some(_) }), "the record opens");
    assert!(app.read(|r| r.credit_rect().is_none()));
}
