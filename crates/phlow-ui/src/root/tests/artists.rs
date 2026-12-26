//! The artist directory in a test window: the way in and back, its keys, its
//! letters, and what a press there is about.

use super::*;
use crate::artists::{Directory, Picture, picture_of};
use crate::experiments::Experiment;
use crate::root::artists::FADES;
use phlow_library::{ArtistPhoto, ArtistPhotos, PhotoCredit, PhotoSearch};
use crate::state::View;

/// Artists of two letters each, "Aa" to "Zz" by `step`, with one record of three songs.
fn many(step: usize) -> Vec<(String, String)> {
    let letters = || (b'a'..=b'z').map(char::from);
    let names = letters().flat_map(|a| letters().map(move |b| format!("{}{b}", a.to_uppercase())));
    names.step_by(step).map(|n| (format!("Record of {n}"), n)).collect()
}

fn library_of(names: &[(String, String)], generation: u64) -> Arc<Snapshot> {
    let all: Vec<_> = names.iter().map(|(t, a)| (t.as_str(), a.as_str(), 3)).collect();
    records(&all, generation)
}

impl App<'_> {
    pub(super) fn view(&mut self) -> View {
        self.read(|r| r.browse.view().clone())
    }

    /// The name that the directory's keyboard is on.
    pub(super) fn name(&mut self) -> String {
        self.read(|r| r.snap.artists[r.browse.artist_focus as usize].name.to_string())
    }

    /// Where the row of `name` stands in the window.
    fn row_of(&mut self, name: &str) -> Rect {
        self.read(|r| {
            let i = r.snap.artists.iter().position(|a| &*a.name == name).unwrap();
            r.name_rect(i, &frame(r.last_size.0, r.last_size.1))
        })
    }

    pub(super) fn header(&mut self, c: Control) {
        let (f, back) = self.read(|r| (frame(r.last_size.0, r.last_size.1), r.shows_back()));
        let at = header_layout(&f, back).controls.into_iter().find(|(k, _)| *k == c).unwrap().1;
        self.click(middle(at));
        self.cx.run_until_parked();
    }

    fn glide(&mut self) {
        for _ in 0..400 {
            self.frame();
            if !self.read(|r| r.names.scroll.is_moving()) {
                return;
            }
            std::thread::sleep(Duration::from_millis(4));
        }
        panic!("the names never rested");
    }

    /// Whether the names have the keyboard.
    fn on_names(&mut self) -> bool {
        let names = self.read(|r| r.names.focus.clone());
        self.cx.update(|window, _| names.is_focused(window))
    }
}

/// The artist of the record in front is in the middle of the list.
fn centred(app: &mut App<'_>, name: &str) {
    let (f, row) = (app.read(|r| frame(r.last_size.0, r.last_size.1)), app.row_of(name));
    let list = Directory::new(&f).list;
    assert!((row.y + row.h / 2.0 - list.y - list.h / 2.0).abs() < 1.0, "{name}: {row:?} in {list:?}");
}

#[gpui::test]
fn keys_and_buttons_open_the_directory_and_the_albums(cx: &mut TestAppContext) {
    let mut app = open(cx, library_of(&many(10), 1));
    let artist = app.read(|r| r.snap.albums[r.browse.front(&r.snap).unwrap() as usize].artist.to_string());
    for by_key in [true, false] {
        if by_key { app.tap("2") } else { app.header(Control::Artists) }
        assert_eq!((app.view(), app.name()), (View::Artists, artist.clone()));
        assert!(app.on_names(), "the arrows walk the names");
        assert!(app.read(|r| r.pressed(Control::Artists) && !r.pressed(Control::Albums)));
        centred(&mut app, &artist);
        if by_key { app.tap("1") } else { app.header(Control::Albums) }
        assert_eq!(app.view(), View::Albums { scope: None });
        assert!(app.on_covers());
        assert!(app.read(|r| !r.pressed(Control::Artists) && r.pressed(Control::Albums)));
    }
    app.tap("2");
    app.tap("escape");
    assert_eq!(app.view(), View::Albums { scope: None });
    assert_eq!(app.queue().unwrap().1, 1, "only the cue at the start");
}

#[gpui::test]
fn the_directory_opens_where_the_covers_are_going(cx: &mut TestAppContext) {
    let mut app = open(cx, library_of(&many(10), 1));
    app.bring("Record of Aa");
    app.cx.simulate_keystrokes("right right right");
    app.frame();
    assert_ne!(app.front(), "Record of Be", "still on the way");
    app.tap("2");
    assert_eq!(app.name(), "Be");
    app.tap("1");
    app.settle();
    assert_eq!(app.front(), "Record of Be");
}

/// The first time in a run as much as later: the whole row with its frame, clear of the
/// fades, and something of the next name.
#[gpui::test]
fn the_directory_opens_with_its_artist_whole(cx: &mut TestAppContext) {
    let names = many(60);
    for at in 0..names.len() {
        TRIED.set(Experiments::with(Experiment::ALL));
        let mut app = open_with(cx, library_of(&names, 1), MotionPref::Reduced);
        app.resize(1440.0, 900.0);
        app.tap("home");
        for _ in 0..at {
            app.tap("right");
        }
        app.settle();
        app.tap("2");
        app.glide();
        assert_eq!(app.name(), names[at].1);
        let (d, pos, below) = app.read(|r| (r.directory(), r.names.scroll.pos(), r.names.scroll.below()));
        let (top, bottom) = (d.span(at).0 - pos, d.span(at).1 - pos);
        assert!(top >= pos.min(FADES.0) - 0.5, "{at}: its top is at {top}");
        assert!(bottom <= d.list.h - below.min(FADES.1) + 0.5, "{at}: its bottom is at {bottom} of {}", d.list.h);
        assert!(at + 1 == names.len() || d.list.h - bottom >= d.row / 2.0, "{at}: nothing of the next one shows");
        app.close();
    }
}

#[gpui::test]
fn a_name_opens_its_records_and_back_returns_to_the_same_place(cx: &mut TestAppContext) {
    let mut app = open(cx, library_of(&many(3), 1));
    app.tap("2");
    app.glide();
    app.scroll(700.0, notch(5.0), Modifiers::default());
    app.glide();
    let place = app.read(|r| r.names.scroll.pos());
    let f = frame(840.0, 1400.0);
    let d = Directory::new(&f);
    let i = d.visible(place, 1000).start + 4;
    let name = app.read(|r| r.snap.artists[i].name.to_string());
    for how in ["escape", "button"] {
        let at = app.row_of(&name);
        app.click(middle(at));
        app.settle();
        let id = app.read(|r| r.snap.artists[i].id);
        assert_eq!(app.view(), View::Albums { scope: Some(id) });
        assert_eq!((app.front(), app.on_covers()), (format!("Record of {name}"), true));
        assert!(app.read(|r| r.pressed(Control::Artists) && !r.pressed(Control::Albums)));
        if how == "escape" { app.tap("escape") } else { app.header(Control::Back) }
        assert_eq!((app.view(), app.name(), app.on_names()), (View::Artists, name.clone(), true));
        assert_eq!(app.read(|r| r.names.scroll.pos()), place, "{how}");
    }
    // By the keyboard, and back over the header's button for the directory.
    app.tap("down");
    app.glide();
    let (next, place) = (app.name(), app.read(|r| r.names.scroll.pos()));
    app.tap("enter");
    app.settle();
    assert_eq!(app.front(), format!("Record of {next}"));
    app.header(Control::Artists);
    assert_eq!((app.view(), app.name(), app.read(|r| r.names.scroll.pos())), (View::Artists, next, place));
    // All of the albums, from one artist's.
    app.tap("enter");
    app.header(Control::Albums);
    assert_eq!(app.view(), View::Albums { scope: None });
}

#[gpui::test]
fn the_keyboard_walks_the_names_in_the_middle_of_the_list(cx: &mut TestAppContext) {
    let mut app = open(cx, library_of(&many(3), 1));
    app.tap("2");
    app.tap("home");
    app.glide();
    assert_eq!((app.name(), app.read(|r| r.names.scroll.pos())), ("Aa".into(), 0.0));
    for _ in 0..30 {
        app.cx.simulate_keystrokes("down");
    }
    app.glide();
    let name = app.name();
    centred(&mut app, &name);
    app.cx.simulate_keystrokes("up pageup");
    assert_eq!(app.read(|r| r.browse.artist_focus), 19);
    // The last name stands clear of the letters and the deck.
    app.tap("end");
    app.glide();
    let (f, row) = (frame(840.0, 1400.0), app.row_of("Zz"));
    assert_eq!(app.name(), "Zz");
    assert!(row.y + row.h <= f.index_top - 16.0, "{row:?}");
    // The arrows come from a control too, and take the keyboard along.
    let deck = app.read(|r| r.handle(Tip::Header(Control::Search)));
    app.focus(&deck);
    app.cx.simulate_keystrokes("up");
    assert!(app.on_names());
    assert_eq!(app.name(), "Zw");
    // What the covers do with a key, they do not do from here.
    let front = app.front();
    app.cx.simulate_keystrokes("left right x");
    assert_eq!((app.front(), app.name()), (front, "Zw".into()));
}

#[gpui::test]
fn the_letters_lead_to_the_first_artist_under_them(cx: &mut TestAppContext) {
    let names: Vec<_> = many(1).into_iter().filter(|(_, a)| !a.starts_with('Q')).collect();
    let mut app = open(cx, library_of(&names, 1));
    app.cx.simulate_resize(size(px(1600.0), px(1000.0)));
    app.tap("2");
    app.frame();
    let f = frame(1600.0, 1000.0);
    let at = Rect { x: (f.w - f.reading) / 2.0, y: f.index_top + 22.0, w: f.reading, h: 30.0 };
    let row = LetterRow::new(at, f.class, 0);
    let letter = |c: char| (c as u8 - b'A') + 1;
    app.click(middle(row.rect(letter('R'))));
    app.glide();
    assert_eq!((app.name(), app.on_names()), ("Ra".into(), true));
    centred(&mut app, "Ra");
    assert_eq!(app.read(|r| r.tip_text(Tip::Letter(18)).unwrap()), "First artist under R");
    app.click(middle(row.rect(letter('Q'))));
    app.glide();
    assert_eq!(app.name(), "Ra", "nobody there");
    // The strip of records is not for artists, and takes no presses here.
    let front = app.front();
    app.click((f.w / 2.0, f.index_top + 9.0));
    app.settle();
    assert_eq!((app.front(), app.read(|r| r.shown_index())), (front, true));
    // Keys walk them as they do under the covers.
    let letters = app.read(|r| r.ruler.focus.clone());
    app.focus(&letters);
    app.cx.simulate_keystrokes("left");
    assert_eq!(app.read(|r| r.ruler.walked), Some(letter('P')));
    app.tap("enter");
    assert_eq!(app.name(), "Pa");
}

/// The letters say where one is in the list. The keyboard stays where it was.
#[gpui::test]
fn the_letters_follow_names_that_are_scrolled_away(cx: &mut TestAppContext) {
    let mut app = open(cx, library_of(&many(3), 1));
    app.cx.simulate_resize(size(px(420.0), px(880.0)));
    app.tap("2");
    app.tap("home");
    app.glide();
    let index = |app: &mut App<'_>| app.read(|r| (r.bucket_in_front().unwrap().glyph(), r.letters_shown()));
    let middle = |app: &mut App<'_>| {
        app.read(|r| {
            let d = Directory::new(&frame(r.last_size.0, r.last_size.1));
            let i = (r.names.scroll.pos() + d.list.h / 2.0 - d.span(0).0) / d.row;
            r.snap.artists[i as usize].bucket
        })
    };
    assert_eq!(index(&mut app).0, 'A');
    let to = |app: &mut App<'_>, y: f64| {
        app.root.update(app.cx, |r, cx| {
            r.names.scroll.place(y);
            cx.notify();
        });
        app.frame();
    };
    // The name is still in view, though not in the middle any more.
    to(&mut app, 30.0);
    assert_eq!(index(&mut app).0, 'A');
    to(&mut app, 9000.0);
    let (letter, shown) = index(&mut app);
    let in_middle = middle(&mut app);
    assert_eq!(letter, in_middle.glyph());
    assert!(letter > 'M' && shown.contains(&in_middle.0), "{letter}: {shown:?}");
    assert_eq!((app.name(), app.read(|r| r.room_art())), ("Aa".into(), None), "nothing else changes");
    // The arrows go on from the name that has the keyboard, and the letters with
    // them, at once and not through all that passes on the way.
    app.cx.simulate_keystrokes("down");
    assert_eq!(index(&mut app).0, 'A');
    app.glide();
    let (letter, shown) = index(&mut app);
    assert!(letter == 'A' && shown.contains(&1), "{letter}: {shown:?}");
}

#[gpui::test]
fn a_press_is_about_the_artist_that_was_pressed(cx: &mut TestAppContext) {
    let names = many(10);
    let mut app = open(cx, library_of(&names, 1));
    app.tap("2");
    app.tap("home");
    app.glide();
    let (x, y) = middle(app.row_of(&names[3].1));
    app.press(x, y);
    // The library loses the first two meanwhile: another name is under the pointer.
    app.adopt(library_of(&names[2..], 2));
    app.release(x, y);
    app.cx.run_until_parked();
    if let View::Albums { scope } = app.view() {
        let name = app.read(|r| r.snap.artists[r.snap.artist_by_id(scope.unwrap()).unwrap() as usize].name.to_string());
        assert_eq!(name, names[3].1);
    }
}

#[gpui::test]
fn names_that_come_above_do_not_move_the_list(cx: &mut TestAppContext) {
    let names = many(3);
    let mut app = open(cx, library_of(&names[5..], 1));
    app.tap("2");
    app.tap("home");
    for _ in 0..40 {
        app.cx.simulate_keystrokes("down");
    }
    app.glide();
    let name = app.name();
    let before = app.row_of(&name);
    app.adopt(library_of(&names, 2));
    app.frame();
    assert_eq!((app.name(), app.row_of(&name)), (name.clone(), before));
    app.adopt(library_of(&names[5..], 3));
    app.frame();
    assert_eq!((app.name(), app.row_of(&name)), (name.clone(), before));
    // At the top the list stays at the top: that is where new names show.
    app.tap("home");
    app.glide();
    app.adopt(library_of(&names, 4));
    app.frame();
    assert_eq!(app.read(|r| r.names.scroll.pos()), 0.0);
}

#[gpui::test]
fn another_size_keeps_the_names_in_view(cx: &mut TestAppContext) {
    let mut app = open(cx, library_of(&many(3), 1));
    app.tap("2");
    app.tap("home");
    for _ in 0..60 {
        app.cx.simulate_keystrokes("down");
    }
    app.glide();
    let name = app.name();
    for (w, h) in [(1600.0, 1000.0), (420.0, 880.0), (840.0, 1400.0)] {
        app.cx.simulate_resize(size(px(w), px(h)));
        app.frame();
        centred(&mut app, &name);
    }
}

/// Dragging an edge of the window is a resize in every frame.
#[gpui::test]
fn another_size_keeps_what_was_scrolled_to(cx: &mut TestAppContext) {
    let mut app = open(cx, library_of(&many(3), 1));
    app.tap("2");
    app.tap("home");
    app.scroll(700.0, notch(40.0), Modifiers::default());
    app.glide();
    let middle = |app: &mut App<'_>| {
        app.read(|r| {
            let d = Directory::new(&frame(r.last_size.0, r.last_size.1));
            (r.names.scroll.pos() + d.list.h / 2.0 - d.span(0).0) / d.row
        })
    };
    let before = middle(&mut app);
    assert!(before > 30.0, "far from the name that has the keyboard: {before}");
    // Taller and wider, over both row heights and back.
    let sizes = [(840.0, 1390.0), (841.0, 1200.0), (420.0, 880.0), (1600.0, 1000.0), (1600.0, 700.0), (840.0, 1400.0)];
    for (w, h) in sizes {
        app.cx.simulate_resize(size(px(w), px(h)));
        app.frame();
        let now = middle(&mut app);
        assert!((now - before).abs() < 0.05, "{w}x{h}: {now}, was {before}");
    }
    assert_eq!(app.name(), "Aa", "the keyboard stays where it was");
    // At its top the list stays at its top.
    app.root.update(app.cx, |r, _| r.names.scroll.reset());
    for h in [600.0, 1400.0, 900.0] {
        app.cx.simulate_resize(size(px(840.0), px(h)));
        app.frame();
        assert_eq!(app.read(|r| r.names.scroll.pos()), 0.0);
    }
}

#[gpui::test]
fn a_glide_goes_on_to_the_same_names_in_another_size(cx: &mut TestAppContext) {
    let mut app = open(cx, library_of(&many(3), 1));
    app.tap("2");
    app.tap("home");
    app.glide();
    let goal = |app: &mut App<'_>| {
        app.read(|r| {
            let d = Directory::new(&frame(r.last_size.0, r.last_size.1));
            (r.names.scroll.target() as f32 + d.list.h / 2.0 - d.span(0).0) / d.row
        })
    };
    app.scroll(700.0, notch(30.0), Modifiers::default());
    app.frame();
    let before = goal(&mut app);
    assert!(before > 25.0 && app.read(|r| r.names.scroll.is_moving()));
    for (w, h) in [(840.0, 1200.0), (420.0, 880.0)] {
        app.cx.simulate_resize(size(px(w), px(h)));
        app.frame();
        assert!(app.read(|r| r.names.scroll.is_moving()), "{w}x{h}: it goes on");
    }
    app.glide();
    let now = goal(&mut app);
    assert!((now - before).abs() < 0.05, "{now}, was {before}");
}

#[gpui::test]
fn a_name_in_view_stays_there_in_a_smaller_window(cx: &mut TestAppContext) {
    let mut app = open(cx, library_of(&many(3), 1));
    app.tap("2");
    app.tap("home");
    for _ in 0..60 {
        app.cx.simulate_keystrokes("down");
    }
    app.glide();
    let name = app.name();
    for low in [true, false] {
        app.cx.simulate_resize(size(px(840.0), px(1400.0)));
        app.frame();
        app.root.update(app.cx, |r, _| {
            let d = Directory::new(&frame(840.0, 1400.0));
            let (top, bottom) = d.span(60);
            r.names.scroll.place(if low { bottom + 30.0 - d.list.h } else { top - 14.0 });
        });
        for (w, h) in [(840.0, 1390.0), (840.0, 1100.0), (840.0, 700.0), (420.0, 560.0)] {
            app.cx.simulate_resize(size(px(w), px(h)));
            app.frame();
            let (list, row) = (Directory::new(&frame(w, h)).list, app.row_of(&name));
            assert!(row.y >= list.y - 0.1 && row.y + row.h <= list.y + list.h + 0.1, "{w}x{h}: {row:?} in {list:?}");
        }
    }
}

/// The window got another size and the library another song in another view.
#[gpui::test]
fn names_keep_their_place_through_a_resize_elsewhere(cx: &mut TestAppContext) {
    let names = many(3);
    let mut app = open(cx, library_of(&names[5..], 1));
    app.tap("2");
    app.tap("home");
    for _ in 0..60 {
        app.cx.simulate_keystrokes("down");
    }
    app.scroll(700.0, notch(2.0), Modifiers::default());
    app.glide();
    let (name, d) = (app.name(), Directory::new(&frame(840.0, 1400.0)));
    let off = |row: Rect, d: &Directory| (row.y + row.h / 2.0 - d.list.y - d.list.h / 2.0) / row.h;
    let before = off(app.row_of(&name), &d);
    assert!(before < -1.5, "over the middle: {before}");
    app.tap("enter");
    app.cx.simulate_resize(size(px(1600.0), px(1000.0)));
    app.frame();
    app.adopt(library_of(&names, 2));
    app.tap("escape");
    app.frame();
    let (d, row) = (Directory::new(&frame(1600.0, 1000.0)), app.row_of(&name));
    assert_eq!(app.name(), name);
    assert!((off(row, &d) - before).abs() < 0.05, "{} and {before}", off(row, &d));
}

#[gpui::test]
fn the_directory_dims_the_room_and_lights_it_with_the_artists_record(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |t| (t != "Alpha").then_some(CoverKey(t.len() as u128))));
    app.bring("Delta");
    let art = |r: &PhlowRoot| r.room_art().map(|a| a.key);
    assert_eq!(app.read(art), Some(CoverKey(5)));
    app.tap("2");
    // One artist has them all: "Bravo" is the first with a cover.
    assert_eq!(app.read(art), Some(CoverKey(5)));
    let strength = |r: &PhlowRoot| r.dimmer.at(Instant::now());
    std::thread::sleep(Duration::from_millis(360));
    app.frame();
    assert_eq!(app.read(strength), 0.62);
    app.tap("1");
    app.frame();
    assert!(app.read(strength) < 1.0, "it glides back");
    std::thread::sleep(Duration::from_millis(360));
    assert_eq!(app.read(strength), 1.0);
}

#[gpui::test]
fn artists_come_and_go_without_one(cx: &mut TestAppContext) {
    let mut app = open(cx, library_of(&many(10)[..1], 1));
    app.tap("2");
    app.frame();
    assert!(!app.read(|r| r.shown_index()), "one artist needs no letters");
    app.adopt(Arc::new(Snapshot::from_parts(vec![], vec![], vec![], 2)));
    app.frame();
    app.cx.simulate_keystrokes("down enter");
    assert_eq!(app.view(), View::Artists);
    app.keys_are_heard();
}

/// Records as (title, artist, year, cover), each with one song.
fn covered(albums: &[(&str, &str, Option<i32>, Option<u128>)]) -> Arc<Snapshot> {
    let id = |t: &str| t.bytes().fold(7i64, |h, b| h.wrapping_mul(31).wrapping_add(b as i64) % (1 << 40)).abs();
    let mut artists: Vec<RawArtist> = Vec::new();
    for (_, a, ..) in albums {
        if artists.iter().all(|r| &*r.name != *a) {
            artists.push(RawArtist { id: ArtistId(id(a)), name: (*a).into(), sort_name: a.to_lowercase().into() });
        }
    }
    let raw = albums.iter().map(|(t, a, year, cover)| RawAlbum {
        id: AlbumId(id(t)),
        title: (*t).into(),
        artist: ArtistId(id(a)),
        year: *year,
        cover: cover.map(CoverKey),
        palette: None,
    });
    let tracks = albums.iter().map(|(t, a, year, _)| RawTrack {
        id: TrackId(id(t) * 1000 + 1),
        path: std::path::Path::new("/nowhere/song.flac").into(),
        title: format!("{t} 1").into(),
        artist: (*a).into(),
        album: AlbumId(id(t)),
        track_no: Some(1),
        disc_no: None,
        year: *year,
        original_year: None,
        genre: None,
        duration_ms: 61_000,
        format: AudioFormat::Flac,
    });
    Arc::new(Snapshot::from_parts(tracks.collect(), raw.collect(), artists, 1))
}

/// A name, the key of its photo and, for one from the web, who made it and under what licence.
type Who<'a> = (&'a str, u128, Option<(&'a str, &'a str)>);

fn photos_of(snap: &Snapshot, who: &[Who<'_>]) -> Arc<ArtistPhotos> {
    let photos = who.iter().map(|(name, key, credit)| {
        let row = snap.artists.iter().find(|a| &*a.name == *name).unwrap();
        let credit = credit.map(|(author, licence)| PhotoCredit { author: author.into(), licence: licence.into(), page: "https://example.org/p".into() });
        (row.id, ArtistPhoto { cover: CoverKey(*key), credit })
    });
    Arc::new(ArtistPhotos { photos: photos.collect(), search: PhotoSearch::Done })
}

impl App<'_> {
    fn hear_photos(&mut self, photos: Arc<ArtistPhotos>) {
        self.root.update(self.cx, |r, cx| {
            r.on_library(LibraryEvent::ArtistPhotos(photos), Instant::now(), cx);
            cx.notify();
        });
        self.cx.run_until_parked();
    }
}

#[gpui::test]
fn an_artist_has_the_photo_else_the_newest_cover_else_the_sign(cx: &mut TestAppContext) {
    let snap = covered(&[
        ("Old", "Ann", Some(1990), Some(1)),
        ("New", "Ann", Some(2005), Some(2)),
        ("Newest, bare", "Ann", Some(2020), None),
        ("Undated", "Ann", None, Some(3)),
        ("Only", "Bo", Some(2001), None),
        ("Mine", "Cy", Some(1999), Some(4)),
    ]);
    let app = open(cx, snap.clone());
    drop(app);
    let row = |n: &str| snap.artists.iter().position(|a| &*a.name == n).unwrap();
    let none = ArtistPhotos::default();
    assert_eq!(picture_of(&snap, row("Ann"), &none, |_| false), Picture::Record(CoverKey(2)));
    assert_eq!(picture_of(&snap, row("Bo"), &none, |_| false), Picture::Sign);
    let photos = photos_of(&snap, &[("Ann", 9, None), ("Bo", 8, Some(("A", "CC0")))]);
    assert_eq!(picture_of(&snap, row("Ann"), &photos, |_| false), Picture::Photo(CoverKey(9)));
    assert_eq!(picture_of(&snap, row("Bo"), &photos, |_| false), Picture::Photo(CoverKey(8)));
    assert_eq!(picture_of(&snap, row("Cy"), &photos, |_| false), Picture::Record(CoverKey(4)));
    // A record without a year is the oldest, not the newest.
    let undated = covered(&[("Dated", "Di", Some(1980), Some(5)), ("Undated", "Di", None, Some(6))]);
    assert_eq!(picture_of(&undated, 0, &none, |_| false), Picture::Record(CoverKey(5)));
    assert_eq!(picture_of(&snap, 99, &none, |_| false), Picture::Sign);
    // What cannot be read makes way for the next one.
    let but = |gone: &'static [u128]| picture_of(&snap, row("Ann"), &photos, move |key| gone.contains(&key.0));
    assert_eq!(but(&[9]), Picture::Record(CoverKey(2)));
    assert_eq!(but(&[9, 2]), Picture::Record(CoverKey(1)));
    assert_eq!(but(&[9, 2, 1, 3]), Picture::Sign);
}

#[gpui::test]
fn only_pictures_near_the_screen_are_asked_for_and_only_in_the_directory(cx: &mut TestAppContext) {
    let names: Vec<_> = many(1).into_iter().collect();
    let all: Vec<_> = names.iter().enumerate().map(|(i, (t, a))| (t.as_str(), a.as_str(), Some(2000), Some(i as u128 + 1))).collect();
    let mut app = open(cx, covered(&all));
    assert!(app.read(|r| r.name_pictures(&r.last_frame())).is_empty(), "not while another view shows");
    app.tap("2");
    app.glide();
    let (asked, shown) = app.read(|r| {
        let f = r.last_frame();
        (r.name_pictures(&f).len(), r.directory().visible(r.names.scroll.pos(), r.snap.artists.len()).len())
    });
    assert!(asked >= shown && asked < 4 * shown + 8, "{asked} for {shown} rows");
    assert!(asked < 100, "of 676 names");
    app.tap("1");
    assert!(app.read(|r| r.name_pictures(&r.last_frame())).is_empty());
}

#[gpui::test]
fn a_message_of_photos_changes_the_picture_and_moves_nothing(cx: &mut TestAppContext) {
    let names = many(10);
    let all: Vec<_> = names.iter().enumerate().map(|(i, (t, a))| (t.as_str(), a.as_str(), Some(2000), Some(i as u128 + 1))).collect();
    let snap = covered(&all);
    let mut app = open(cx, snap.clone());
    app.tap("2");
    app.tap("down");
    app.tap("down");
    app.glide();
    let before = app.read(|r| (r.names.scroll.pos(), r.browse.artist_focus, r.name_pictures(&r.last_frame())));
    let who = app.name();
    let photos = photos_of(&snap, &[(&who, 900, None)]);
    app.hear_photos(photos);
    app.frame();
    let (pos, focus, now) = app.read(|r| (r.names.scroll.pos(), r.browse.artist_focus, r.name_pictures(&r.last_frame())));
    assert_eq!((pos, focus), (before.0, before.1));
    assert!(now.contains(&CoverKey(900)) && !before.2.contains(&CoverKey(900)));
    assert_eq!(now.len(), before.2.len(), "a photo takes the place of a cover");
    assert!(app.on_names(), "the keyboard stays");
}

#[gpui::test]
fn a_credit_is_there_for_a_photo_from_the_web_only(cx: &mut TestAppContext) {
    let snap = covered(&[("A1", "Ann", Some(2000), Some(1)), ("B1", "Bo", Some(2000), Some(2)), ("C1", "Cy", Some(2000), Some(3))]);
    let mut app = open(cx, snap.clone());
    app.hear_photos(photos_of(&snap, &[("Ann", 11, Some(("Jo <b>Fox</b>", "CC BY-SA 4.0"))), ("Bo", 12, None)]));
    let said = |app: &mut App<'_>, name: &str| {
        app.read(|r| {
            let row = r.snap.artists.iter().position(|a| &*a.name == name).unwrap();
            r.tip_text(Tip::Photo(row)).map(|t| t.to_string())
        })
    };
    assert_eq!(said(&mut app, "Ann").as_deref(), Some("Photo: Jo <b>Fox</b>, CC BY-SA 4.0"));
    assert_eq!(said(&mut app, "Bo"), None, "a picture from the music folders has none");
    assert_eq!(said(&mut app, "Cy"), None);
    assert!(app.read(|r| r.credit_of(0).is_some()));
    assert_eq!(app.read(|r| (r.credit_of(1).is_some(), r.credit_of(2).is_some())), (false, false));
}

#[gpui::test]
fn a_press_on_the_picture_is_a_press_on_the_name(cx: &mut TestAppContext) {
    let names = many(10);
    let mut app = open(cx, library_of(&names, 1));
    app.tap("2");
    app.tap("home");
    app.glide();
    let row = app.row_of(&names[3].1);
    let at = app.read(|r| r.directory().picture());
    app.click((row.x + at.x + at.w / 2.0, row.y + at.y + at.h / 2.0));
    app.cx.run_until_parked();
    let View::Albums { scope } = app.view() else { panic!("the records of the artist open") };
    let name = app.read(|r| r.snap.artists[r.snap.artist_by_id(scope.unwrap()).unwrap() as usize].name.to_string());
    assert_eq!(name, names[3].1);
}

impl App<'_> {
    /// The cover `key` comes from the library, or cannot be read.
    fn cover_comes(&mut self, key: u128, there: bool) {
        self.root.update(self.cx, |r, cx| {
            if there {
                let image = Arc::new(image::RgbaImage::from_pixel(128, 128, image::Rgba([200, 90, 40, 255])));
                r.cover_arrived(CoverKey(key), VariantSize::S128, image, cx);
            } else {
                r.cover_failed(CoverKey(key), VariantSize::S128, cx);
            }
        });
        for _ in 0..3 {
            self.cx.run_until_parked();
            self.frame();
        }
    }
}

/// Photos arrive one by one while somebody looks at the list.
#[gpui::test]
fn a_picture_stays_until_the_next_one_is_there(cx: &mut TestAppContext) {
    let snap = covered(&[("A1", "Ann", Some(2000), Some(1)), ("B1", "Bo", Some(2000), None)]);
    let mut app = open(cx, snap.clone());
    app.tap("2");
    app.frame();
    assert_eq!(app.read(|r| (r.shows(0), r.shows(1))), ((None, false, false), (None, true, false)), "a square place, and the sign");
    app.cover_comes(1, true);
    assert_eq!(app.read(|r| r.shows(0).0), Some(CoverKey(1)));
    app.hear_photos(photos_of(&snap, &[("Ann", 11, None), ("Bo", 12, None)]));
    app.frame();
    assert_eq!(app.read(|r| (r.shows(0).0, r.shows(0).1)), (Some(CoverKey(1)), false), "the sleeve waits with it");
    app.cover_comes(11, true);
    app.cover_comes(12, false);
    assert_eq!(app.read(|r| (r.shows(0).0, r.shows(0).1)), (Some(CoverKey(11)), true));
    std::thread::sleep(Duration::from_millis(200));
    app.frame();
    assert_eq!(app.read(|r| (r.shows(0).2, r.shows(1))), (false, (None, true, false)), "it is over, and the sign stayed");
    // A photo that cannot be read leaves the picture that there was.
    app.hear_photos(photos_of(&snap, &[("Ann", 13, Some(("A", "CC0")))]));
    app.frame();
    app.cover_comes(13, false);
    assert_eq!(app.read(|r| (r.shows(0).0, r.shows(0).1)), (Some(CoverKey(1)), false));
    assert!(app.read(|r| r.credit_of(0).is_none()), "nobody is thanked for what is not there");
}

#[gpui::test]
fn with_little_motion_a_photo_is_there_at_once(cx: &mut TestAppContext) {
    let snap = covered(&[("A1", "Ann", Some(2000), Some(1)), ("B1", "Bo", Some(2000), None)]);
    let mut app = open_with(cx, snap.clone(), MotionPref::Reduced);
    app.tap("2");
    app.frame();
    app.cover_comes(1, true);
    app.hear_photos(photos_of(&snap, &[("Ann", 11, None)]));
    app.frame();
    app.cover_comes(11, true);
    assert_eq!(app.read(|r| r.shows(0)), (Some(CoverKey(11)), true, false));
}

/// What a search found has the pictures of the directory.
#[gpui::test]
fn an_artist_that_was_found_has_the_picture_of_the_directory(cx: &mut TestAppContext) {
    let snap = covered(&[
        ("Xa", "Zann", Some(1990), Some(1)),
        ("Xb", "Zann", Some(2005), Some(2)),
        ("Xc", "Zbo", Some(2000), Some(3)),
        ("Xd", "Zcy", Some(2000), None),
    ]);
    let mut app = open(cx, snap.clone());
    app.hear_photos(photos_of(&snap, &[("Zbo", 12, None)]));
    app.keys("/");
    app.types("z");
    app.answer();
    app.rest_search();
    let shown = app.read(|r| {
        let of = |row: &std::rc::Rc<crate::root::search::Row>| Some((row.name.strip_suffix(", artist")?.to_string(), r.hit_picture(row)?));
        r.search.rows.iter().filter_map(of).collect::<std::collections::HashMap<_, _>>()
    });
    assert_eq!(shown["Zann"], Picture::Record(CoverKey(2)), "the newest");
    assert_eq!(shown["Zbo"], Picture::Photo(CoverKey(12)));
    assert_eq!(shown["Zcy"], Picture::Sign);
    assert!(app.read(|r| r.hit_covers().contains(&CoverKey(12))), "and it is fetched");
}

#[gpui::test]
fn a_row_says_nothing_that_can_be_read_in_it(cx: &mut TestAppContext) {
    let long = ["A name that is far longer than any window has room for"; 4].join(" ");
    let snap = covered(&[("A1", "Ann", Some(2000), Some(1)), ("B1", &long, Some(2000), Some(2))]);
    let mut app = open(cx, snap.clone());
    app.tap("2");
    app.glide();
    let says = |app: &mut App<'_>, tip| app.read(|r| r.tip_text(tip).map(|t| t.to_string()));
    let row = |name: &str| snap.artists.iter().position(|a| *a.name == *name).unwrap();
    assert_eq!(says(&mut app, Tip::Name(row("Ann"))), None);
    assert_eq!(says(&mut app, Tip::Name(row(&long))).as_deref(), Some(&*long), "a name that is cut");
}

/// The hint of a photo leaves the photo and the name to be seen.
#[gpui::test]
fn the_credit_stands_under_the_picture_from_where_the_name_begins(cx: &mut TestAppContext) {
    let mut app = open(cx, library_of(&many(10), 1));
    app.tap("2");
    app.glide();
    for (w, h) in [(320.0, 700.0), (420.0, 900.0), (840.0, 1080.0), (1440.0, 900.0)] {
        app.resize(w, h);
        app.glide();
        let (f, picture, row, d) = app.read(|r| {
            let f = r.last_frame();
            let i = r.browse.artist_focus as usize;
            (f, r.tip_rect(Tip::Photo(i), &f, &header_layout(&f, false)).unwrap(), r.name_rect(i, &f), r.directory())
        });
        let (x, y) = spot(Tip::Photo(0), picture, (200.0, 34.0), &f, true);
        assert!(y >= picture.y + picture.h && y <= picture.y + picture.h + 8.0, "{w}: {y} under {picture:?}");
        assert_eq!(x, (row.x + d.text).min(w - 212.0), "{w}");
    }
}
