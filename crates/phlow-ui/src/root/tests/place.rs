//! The place in the library that the next run opens at.

use super::*;
use crate::state::{SavedView, View};

/// How long a place stands before it is written.
const STANDS: u64 = 1_000;

fn empty() -> Arc<Snapshot> {
    Arc::new(Snapshot::from_parts(vec![], vec![], vec![], 0))
}

/// Forty artists with two records each: more names than fit in the window.
fn crowd(generation: u64) -> Arc<Snapshot> {
    let names: Vec<(String, String)> =
        (0..80).map(|i| (format!("Record {i:02}"), format!("Artist {:02}", i / 2))).collect();
    records(&names.iter().map(|(t, a)| (t.as_str(), a.as_str(), 3)).collect::<Vec<_>>(), generation)
}

fn place(snap: &Snapshot, view: SavedView, title: &str, artist: Option<&str>) -> SavedBrowse {
    let album = snap.albums.iter().find(|a| &*a.title == title).unwrap().id;
    let artist = artist.map(|name| snap.artists.iter().find(|a| &*a.name == name).unwrap().id);
    SavedBrowse { view, album_id: Some(album), artist_id: artist }
}

impl App<'_> {
    /// The places handed over to be remembered since the last call.
    fn places(&mut self) -> Vec<SavedBrowse> {
        self.places.try_iter().collect()
    }

    /// Lets `ms` pass for timers.
    fn pass(&mut self, ms: u64) {
        self.cx.executor().advance_clock(Duration::from_millis(ms));
        self.cx.run_until_parked();
    }
}

#[gpui::test]
fn a_change_of_place_is_remembered_once_it_stands(cx: &mut TestAppContext) {
    let snap = crowd(1);
    let left = place(&snap, SavedView::Albums, "Record 08", None);
    let mut app = start_again(cx, left);
    app.pass(STANDS + 50);
    assert_eq!(app.places(), [], "there is no library yet");
    app.adopt(snap.clone());
    app.settle();
    assert_eq!(app.front(), "Record 08");
    app.pass(STANDS + 50);
    assert_eq!(app.places(), [], "nothing is different");

    // Another view, and then another record in it.
    app.cx.simulate_keystrokes("2");
    app.frame();
    app.pass(STANDS - 100);
    app.cx.simulate_keystrokes("1 right");
    app.settle();
    app.pass(STANDS - 100);
    assert_eq!(app.places(), [], "it has not stood yet");
    app.pass(150);
    assert_eq!(app.places(), [place(&snap, SavedView::Albums, "Record 09", None)]);
    app.cx.simulate_keystrokes("3");
    app.frame();
    app.pass(STANDS + 50);
    assert_eq!(app.places(), [place(&snap, SavedView::Songs, "Record 09", None)]);
    // There and back is nothing to write.
    app.cx.simulate_keystrokes("2");
    app.frame();
    app.cx.simulate_keystrokes("3");
    app.frame();
    app.pass(STANDS + 50);
    assert_eq!(app.places(), []);
    app.quit();
    assert_eq!(app.places(), []);
}

#[gpui::test]
fn leaving_the_app_remembers_the_place_at_once(cx: &mut TestAppContext) {
    let snap = crowd(1);
    let mut app = open(cx, snap.clone());
    app.settle();
    app.bring("Record 11");
    app.cx.simulate_keystrokes("2");
    app.frame();
    app.places();
    app.cx.simulate_keystrokes("down");
    app.quit();
    assert_eq!(app.places(), [place(&snap, SavedView::Artists, "Record 11", Some("Artist 06"))]);
}

/// The drive with the music may be out: the place is for when it is back.
#[gpui::test]
fn a_library_without_music_forgets_nothing(cx: &mut TestAppContext) {
    let snap = crowd(1);
    let mut app = start_again(cx, place(&snap, SavedView::Artists, "Record 08", Some("Artist 20")));
    app.adopt(empty());
    app.cx.simulate_keystrokes("1");
    app.pass(STANDS + 50);
    app.quit();
    assert_eq!(app.places(), []);
}

#[gpui::test]
fn what_stands_over_a_view_is_not_remembered(cx: &mut TestAppContext) {
    let snap = crowd(1);
    let mut app = start_again(cx, place(&snap, SavedView::Albums, "Record 08", None));
    app.adopt(snap.clone());
    app.settle();
    app.cx.simulate_keystrokes("2");
    app.frame();
    let names = place(&snap, SavedView::Artists, "Record 08", Some("Artist 04"));
    app.pass(STANDS + 50);
    assert_eq!(app.places(), [names]);
    app.plays_album("Record 08");
    for key in ["f", "q", "?"] {
        app.tap(key);
        app.frame();
        let over = |r: &PhlowRoot| r.browse.queue_open || r.browse.help_open || *r.browse.view() != View::Artists;
        assert!(app.read(over), "{key}");
        app.pass(STANDS + 50);
        assert_eq!(app.places(), [], "{key}");
        app.tap("escape");
        app.frame();
        assert!(!app.read(over), "{key}");
    }
    // A search shows other records, and Esc goes back to these.
    app.cx.simulate_keystrokes("1");
    app.settle();
    app.pass(STANDS + 50);
    assert_eq!(app.places(), [place(&snap, SavedView::Albums, "Record 08", None)]);
    app.tap("/");
    app.root.update(app.cx, |r, cx| {
        let order = Arc::new(phlow_library::Order::from_rows(vec![40, 41], &r.snap));
        r.browse.set_search_order(order, &r.snap);
        cx.notify();
    });
    app.settle();
    assert_eq!(app.front(), "Record 40");
    app.pass(STANDS + 50);
    app.quit();
    assert_eq!(app.places(), []);
}

/// The window shows the view before the library is there, and then the name.
#[gpui::test]
fn the_directory_opens_on_the_name_it_was_left_at(cx: &mut TestAppContext) {
    let snap = crowd(1);
    let mut app = start_again(cx, place(&snap, SavedView::Artists, "Record 08", Some("Artist 30")));
    app.frame();
    assert_eq!(app.view(), View::Artists);
    app.adopt(snap);
    app.frame();
    let (w, h) = app.read(|r| r.last_size);
    let f = frame(w, h);
    let row = app.read(|r| r.name_rect(30, &f));
    assert!((row.y + row.h / 2.0 - h / 2.0).abs() < h / 5.0, "it stands in the middle: {row:?}");
    assert!(!app.read(|r| r.names.scroll.is_moving()), "and is there without a way");
    // The keyboard is on it, though nobody has pressed a key yet.
    app.cx.simulate_keystrokes("down");
    assert_eq!(app.read(|r| r.browse.artist_focus), 31);
    app.cx.simulate_keystrokes("1");
    app.settle();
    assert_eq!(app.front(), "Record 08");
}

#[gpui::test]
fn one_artists_records_open_on_the_one_in_front(cx: &mut TestAppContext) {
    let snap = crowd(1);
    let mut app = start_again(cx, place(&snap, SavedView::Albums, "Record 61", Some("Artist 30")));
    app.adopt(snap);
    app.frame();
    assert!(app.read(|r| r.stack.at_rest()), "the covers do not travel there");
    assert_eq!(app.read(|r| (r.stack.pos(), r.browse.order(&r.snap).len())), (1.0, 2));
    assert_eq!(app.front(), "Record 61");
}

#[gpui::test]
fn the_songs_open_as_the_songs(cx: &mut TestAppContext) {
    let snap = crowd(1);
    let mut app = start_again(cx, place(&snap, SavedView::Songs, "Record 08", None));
    app.adopt(snap);
    app.frame();
    assert_eq!(app.view(), View::Songs);
    app.cx.simulate_keystrokes("down");
    assert_eq!(app.read(|r| r.browse.songs.selected_row()), Some(1));
}

/// The record in front is cued, as at any other start, and nobody has played it.
#[gpui::test]
fn a_place_that_opens_again_plays_nothing(cx: &mut TestAppContext) {
    let snap = crowd(1);
    let mut app = start_again(cx, place(&snap, SavedView::Albums, "Record 08", None));
    app.adopt(snap);
    app.settle();
    assert!(!app.read(|r| r.browse.explicit_playback()));
    let sent = app.sent();
    assert!(sent.iter().any(|s| s.starts_with("replace") || s.starts_with("cue")), "{sent:?}");
    assert!(!sent.iter().any(|s| s.contains("play")), "{sent:?}");
    assert_eq!(app.queued(), Some(("Record 08 1".into(), 1)));
}

/// On a Mac the process ends right after it.
#[gpui::test]
fn what_is_done_at_the_end_is_done_once(cx: &mut TestAppContext) {
    let times = std::rc::Rc::new(Cell::new(0));
    let count = times.clone();
    AT_QUIT.set(Some(Box::new(move || count.set(count.get() + 1))));
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.settle();
    assert_eq!(times.get(), 0);
    app.quit();
    app.quit();
    app.close();
    assert_eq!(times.get(), 1);
}
