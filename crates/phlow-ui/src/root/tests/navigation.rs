//! Keeping one's place: what a view is about goes along to the next, and the
//! period and the playing cover lead to the playing record and back.

use super::songs::many;
use super::*;
use crate::experiments::Experiment;
use crate::root::navigation::header::labelled;
use crate::state::View;
use phlow_audio::AudioCmd;

/// A window that keeps one's place, on `n` records of three songs.
fn keeping(cx: &mut TestAppContext, n: usize) -> App<'_> {
    let mut app = open(cx, many(n, 1));
    app.keep(true);
    app
}

/// All there is to a place.
#[derive(Debug, PartialEq)]
struct Stand {
    view: View,
    front: Option<AlbumId>,
    selected: Option<TrackId>,
    artist: Option<ArtistId>,
    walked: Option<TrackId>,
    /// Where the songs, the names and the list under the cover are, in tenths of a pixel.
    scrolls: [i64; 3],
}

impl App<'_> {
    fn keep(&mut self, on: bool) {
        let root = self.root.clone();
        let next = if on { Experiments::with([Experiment::Navigation]) } else { Experiments::default() };
        self.cx.update(|window, cx| root.update(cx, |r, cx| r.set_experiments(next, window, cx)));
        self.cx.run_until_parked();
    }

    fn stand(&mut self) -> Stand {
        self.read(|r| {
            let at = |v: f64| (v * 10.0).round() as i64;
            Stand {
                view: r.browse.view().clone(),
                front: r.browse.album_id,
                selected: r.browse.songs.selected,
                artist: r.browse.artist_focus_id,
                walked: r.browse.track_focus_id,
                scrolls: [at(r.songs.scroll.target()), at(r.names.scroll.target()), at(r.inlay.scroll.target())],
            }
        })
    }

    fn song(&mut self, title: &str) -> TrackId {
        self.read(|r| r.snap.tracks.iter().find(|t| &*t.title == title).unwrap().id)
    }

    fn selected(&mut self) -> String {
        self.read(|r| r.snap.tracks[r.snap.track_by_id(r.browse.songs.selected.unwrap()).unwrap() as usize].title.to_string())
    }

    fn focused_artist(&mut self) -> String {
        self.read(|r| r.snap.artists[r.browse.artist_focus as usize].name.to_string())
    }

    /// Whether the selected song is in view in the table.
    fn selected_shows(&mut self) -> bool {
        self.read(|r| {
            let s = r.sheet_in(&frame(r.last_size.0, r.last_size.1));
            let (top, bottom) = s.span(r.browse.songs.selected_row().unwrap());
            let pos = r.songs.scroll.target();
            top >= pos && bottom <= pos + f64::from(s.list.h)
        })
    }
}

#[gpui::test]
fn every_view_is_about_the_record_of_the_last(cx: &mut TestAppContext) {
    let mut app = keeping(cx, 60);
    app.bring("A20");
    app.tap("3");
    assert_eq!(app.selected(), "A20 1");
    assert!(app.selected_shows());
    // Two songs on is the last of the record, and three on the next record.
    app.cx.simulate_keystrokes("down down down");
    let song = app.selected();
    let album = song.split(' ').next().unwrap().to_owned();
    assert_ne!(album, "A20");
    app.tap("2");
    let artist = app.focused_artist();
    app.tap("1");
    app.settle();
    assert_eq!(app.front(), album);
    assert_eq!(app.read(|r| r.snap.albums[r.browse.front(&r.snap).unwrap() as usize].artist.to_string()), artist);
    app.tap("3");
    assert_eq!(app.selected(), song, "the same song, not the first of the record");
    app.tap("escape");
    assert_eq!((app.view(), app.front()), (View::Albums { scope: None }, album));
    assert!(app.on_covers());
}

#[gpui::test]
fn another_name_leads_to_its_record_and_its_song(cx: &mut TestAppContext) {
    let mut app = keeping(cx, 60);
    app.bring("A20");
    app.tap("2");
    app.cx.simulate_keystrokes("down down");
    let artist = app.focused_artist();
    app.tap("3");
    let id = app.read(|r| r.browse.songs.selected.unwrap());
    let theirs = app.read(|r| {
        let t = &r.snap.tracks[r.snap.track_by_id(id).unwrap() as usize];
        r.snap.albums[t.album as usize].artist.to_string()
    });
    assert_eq!(theirs, artist);
    app.tap("2");
    assert_eq!(app.focused_artist(), artist);
}

#[gpui::test]
fn a_table_that_was_scrolled_away_stays_there_for_the_same_song(cx: &mut TestAppContext) {
    let mut app = keeping(cx, 60);
    app.bring("A20");
    app.tap("3");
    app.scroll(700.0, notch(8.0), Modifiers::default());
    app.frame();
    app.read(|r| assert!(r.songs.scroll.target() > 0.0));
    let before = app.read(|r| r.songs.scroll.target());
    app.tap("1");
    app.tap("3");
    app.frame();
    assert_eq!(app.read(|r| r.songs.scroll.target()), before);
}

/// Goes to a place, away from it by `there` and back by `back`.
fn round(app: &mut App<'_>, there: impl Fn(&mut App<'_>), back: impl Fn(&mut App<'_>)) {
    app.settle();
    let before = app.stand();
    there(app);
    app.settle();
    assert_eq!((app.view(), app.front()), (View::Albums { scope: None }, "A05".into()));
    back(app);
    app.settle();
    app.wait(200);
    app.frame();
    assert_eq!(app.stand(), before);
}

#[gpui::test]
fn the_period_goes_to_the_playing_record_and_back_from_every_view(cx: &mut TestAppContext) {
    let mut app = keeping(cx, 60);
    let playing = app.song("A05 2");
    app.status(Some(playing), 0);
    let dot = |app: &mut App<'_>| app.tap(".");
    app.bring("A20");
    round(&mut app, dot, dot);
    assert!(app.on_covers());

    // On a song under the cover.
    app.cx.simulate_keystrokes("down down");
    assert_eq!(app.focused_song(), Some(1));
    round(&mut app, dot, dot);
    assert_eq!(app.focused_song(), Some(1), "the keyboard is on the song again");

    app.tap("3");
    app.scroll(700.0, notch(4.0), Modifiers::default());
    for _ in 0..200 {
        app.frame();
        std::thread::sleep(Duration::from_millis(2));
    }
    round(&mut app, dot, dot);

    app.tap("2");
    app.cx.simulate_keystrokes("down down down");
    round(&mut app, dot, dot);

    // One artist's records, with a way back of their own.
    app.tap("enter");
    let scoped = app.view();
    assert!(matches!(scoped, View::Albums { scope: Some(_) }));
    round(&mut app, dot, dot);
    app.tap("escape");
    assert_eq!(app.view(), View::Artists);
}

#[gpui::test]
fn the_playing_cover_does_the_same_and_says_so(cx: &mut TestAppContext) {
    let mut app = keeping(cx, 60);
    app.plays(1, "A05 2", true, 0);
    app.bring("A20");
    assert_eq!(app.tip(Part::Thumb), "Show playing album");
    let press = |app: &mut App<'_>| app.press_part(Part::Thumb);
    round(&mut app, press, |app| {
        assert_eq!(app.tip(Part::Thumb), "Back to A20");
        app.press_part(Part::Thumb);
    });
    app.tap("3");
    round(&mut app, press, |app| app.tap("."));
    // The name beside it is where the keyboard finds this. It keeps the keyboard.
    let title = app.read(|r| r.handle(Tip::Deck(Part::Title)));
    app.focus(&title);
    round(&mut app, |app| app.tap("enter"), |app| app.tap("enter"));
    assert!(app.cx.update(|window, _| title.is_focused(window)));
}

#[gpui::test]
fn it_leaves_the_music_alone(cx: &mut TestAppContext) {
    let mut app = keeping(cx, 30);
    app.plays(1, "A05 2", true, 0);
    app.read(|r| r.sent.borrow_mut().clear());
    app.bring("A20");
    for key in [".", ".", "3", ".", ".", "2", ".", "."] {
        app.tap(key);
        app.settle();
    }
    assert!(app.read(|r| r.sent.borrow().iter().all(|c| matches!(c, AudioCmd::SetVolume(_)))));
}

#[gpui::test]
fn wandering_on_makes_a_new_trail_and_another_song_does_not(cx: &mut TestAppContext) {
    let mut app = keeping(cx, 60);
    app.plays(1, "A05 2", true, 0);
    app.bring("A20");
    app.tap(".");
    app.settle();
    // The next record starts, and nobody has moved: the first place still counts.
    app.plays(2, "A07 1", true, 0);
    app.tap(".");
    app.settle();
    assert_eq!(app.front(), "A07");
    app.tap(".");
    app.settle();
    assert_eq!(app.front(), "A20");
    app.tap(".");
    app.settle();
    app.tap("right");
    app.settle();
    assert_eq!(app.front(), "A08");
    app.tap(".");
    app.settle();
    app.tap(".");
    app.settle();
    assert_eq!(app.front(), "A08");
}

#[gpui::test]
fn the_way_back_outlives_a_new_library_and_the_song(cx: &mut TestAppContext) {
    let mut app = keeping(cx, 30);
    app.plays(1, "A05 2", true, 0);
    app.bring("A20");
    app.tap("3");
    let song = app.selected();
    app.tap(".");
    app.settle();
    // More records come, and those of before have other places.
    app.adopt(many(50, 2));
    app.status(None, 0);
    app.tap(".");
    app.settle();
    assert_eq!((app.view(), app.selected()), (View::Songs, song));
}

#[gpui::test]
fn it_goes_back_to_listening(cx: &mut TestAppContext) {
    let mut app = keeping(cx, 30);
    app.plays(1, "A05 2", true, 0);
    app.bring("A20");
    app.tap("f");
    let listening = app.view();
    assert!(app.read(|r| r.listening()));
    app.tap(".");
    app.settle();
    assert_eq!((app.view(), app.front()), (View::Albums { scope: None }, "A05".into()));
    app.tap(".");
    assert_eq!(app.view(), listening);
    app.tap("escape");
    app.settle();
    assert_eq!(app.front(), "A20");
}

#[gpui::test]
fn without_it_nothing_is_different(cx: &mut TestAppContext) {
    let mut app = open(cx, many(60, 1));
    app.plays(1, "A05 2", true, 0);
    app.bring("A20");
    app.tap(".");
    app.settle();
    assert_eq!(app.front(), "A20");
    app.tap("3");
    assert_eq!(app.selected(), "A05 2", "it opens on what plays");
    app.tap("1");
    assert_eq!(app.front(), "A20");
    // Turned off on the way, there is no way back.
    app.keep(true);
    app.tap(".");
    app.settle();
    app.keep(false);
    app.press_part(Part::Thumb);
    app.settle();
    assert_eq!(app.front(), "A05");
    assert_eq!(app.tip(Part::Thumb), "Show playing album");
}

#[gpui::test]
fn it_goes_at_once_with_little_motion(cx: &mut TestAppContext) {
    let mut app = open_with(cx, many(60, 1), MotionPref::Reduced);
    app.keep(true);
    app.plays(1, "A05 2", true, 0);
    app.bring("A20");
    app.tap(".");
    assert_eq!(app.front(), "A05");
    app.tap(".");
    assert_eq!(app.front(), "A20");
}

#[gpui::test]
fn the_views_have_their_names_in_a_wide_window(cx: &mut TestAppContext) {
    let mut app = keeping(cx, 30);
    app.resize(1280.0, 800.0);
    app.bring("A20");
    let tip = |app: &mut App<'_>, c| app.read(|r| r.tip_text(Tip::Header(c)).unwrap().to_string());
    assert_eq!(tip(&mut app, Control::Albums), "Albums · A20");
    assert_eq!(tip(&mut app, Control::Artists), "Artists · Z10");
    assert_eq!(tip(&mut app, Control::Songs), "Songs · A20 1");
    let hl = labelled(&frame(1280.0, 800.0), false).unwrap();
    for (c, view) in [(Control::Songs, View::Songs), (Control::Artists, View::Artists), (Control::Albums, View::Albums { scope: None })] {
        let at = hl.controls.iter().find(|(k, _)| *k == c).unwrap().1;
        app.click((at.x + at.w - 6.0, at.y + at.h / 2.0));
        app.cx.run_until_parked();
        assert_eq!(app.view(), view);
    }
    // Tab goes along them as they stand.
    let albums = app.read(|r| r.handle(Tip::Header(Control::Albums)));
    app.focus(&albums);
    for c in [Control::Artists, Control::Songs] {
        app.tap("tab");
        let next = app.read(|r| r.handle(Tip::Header(c)));
        assert!(app.cx.update(|window, _| next.is_focused(window)), "{c:?}");
    }
    app.resize(700.0, 800.0);
    assert_eq!(tip(&mut app, Control::Albums), "Albums");
}

#[test]
fn the_named_views_keep_clear_of_the_open_search() {
    for w in [900.0, 1000.0, 1280.0, 1920.0, 3840.0] {
        let f = frame(w, 900.0);
        let (plain, back) = (labelled(&f, false).unwrap(), labelled(&f, true).unwrap());
        assert!(back.left.x + back.left.w <= crate::search::field_rect(&f, true).x, "{w}");
        let of = |hl: &crate::header::HeaderLayout, c| hl.controls.iter().find(|(k, _)| *k == c).unwrap().1;
        assert!(of(&plain, Control::Albums).w >= 96.0, "{w}: a name fits");
        assert_eq!(of(&plain, Control::Songs).w, of(&back, Control::Songs).w, "Back changes no width");
        // Nothing lies on anything else, and all of it is on its glass.
        for hl in [&plain, &back] {
            for (i, (_, a)) in hl.controls.iter().enumerate() {
                for (_, b) in &hl.controls[i + 1..] {
                    assert!(a.x + a.w <= b.x || b.x + b.w <= a.x, "{w}: {a:?} {b:?}");
                }
            }
            assert_eq!(hl.search, header_layout(&f, false).search);
        }
    }
    assert!(labelled(&frame(899.0, 900.0), false).is_none());
}
