//! The facts under a record, in a window: they file its neighbours around it.

use super::*;
use crate::experiments::Experiment;
use crate::filing::Filing;
use crate::state::View;

/// Titles in alphabetical order, with years that are in another.
fn shelf(generation: u64) -> Arc<Snapshot> {
    dated(
        &[
            ("Alpha", "Ann", 3, Some(2001)),
            ("Bravo", "Bob", 3, Some(1969)),
            ("Charlie", "Cat", 3, Some(1997)),
            ("Delta", "Ann", 12, Some(1975)),
            ("Echo", "Eve", 3, Some(1998)),
            ("Foxtrot", "Bob", 3, Some(1996)),
            ("Golf", "Gus", 3, None),
        ],
        generation,
    )
}

fn open_filed(cx: &mut TestAppContext, motion: MotionPref) -> App<'_> {
    TRIED.set(Experiments::with([Experiment::Albums]));
    open_with(cx, shelf(1), motion)
}

impl App<'_> {
    fn fact(&mut self, by: Filing) -> (f32, f32) {
        middle(self.read(|r| r.album_facts.rect(by)).unwrap_or_else(|| panic!("{by:?} does not show")))
    }

    fn file(&mut self, by: Filing) {
        let at = self.fact(by);
        self.click(at);
        self.cx.run_until_parked();
    }

    /// Titles beside the record in front.
    fn beside(&mut self) -> (Option<String>, Option<String>) {
        self.read(|r| {
            let order = r.browse.order(&r.snap);
            let at = order.slot(r.browse.front(&r.snap).unwrap()).unwrap();
            let title = |slot: usize| order.album(slot).map(|a| r.snap.albums[a as usize].title.to_string());
            (at.checked_sub(1).and_then(title), title(at + 1))
        })
    }

    fn filing(&mut self) -> Filing {
        self.read(|r| r.browse.filing())
    }
}

fn pair(a: &str, b: &str) -> (Option<String>, Option<String>) {
    (Some(a.into()), Some(b.into()))
}

#[gpui::test]
fn a_fact_files_the_neighbours_around_the_record_in_hand(cx: &mut TestAppContext) {
    let mut app = open_filed(cx, MotionPref::Full);
    app.bring("Charlie");
    assert_eq!(app.beside(), pair("Bravo", "Delta"));
    app.file(Filing::Year);
    assert_eq!((app.front(), app.filing()), ("Charlie".into(), Filing::Year));
    assert_eq!(app.beside(), pair("Foxtrot", "Echo"));
    // The cover itself did not move, and the covers have the keyboard.
    assert!(app.read(|r| r.stack.at_rest() && r.stack.pos() == r.stack.target() as f64));
    assert!(app.on_covers());
    app.settle();
    app.cx.simulate_keystrokes("right");
    app.settle();
    assert_eq!(app.front(), "Echo");
    // Nothing plays because of it.
    assert_eq!(app.queued().map(|q| q.1), Some(1), "only the opening cue");
    // Back with the same fact, with A to Z, and with Escape.
    app.file(Filing::Year);
    assert_eq!((app.front(), app.filing()), ("Echo".into(), Filing::Title));
    app.file(Filing::Length);
    app.file(Filing::Title);
    assert_eq!((app.front(), app.beside()), ("Echo".into(), pair("Delta", "Foxtrot")));
    app.file(Filing::Year);
    app.tap("escape");
    assert_eq!((app.front(), app.filing()), ("Echo".into(), Filing::Title));
}

#[gpui::test]
fn the_ruler_has_marks_that_lead_to_their_records(cx: &mut TestAppContext) {
    let mut app = open_filed(cx, MotionPref::Full);
    app.bring("Charlie");
    app.file(Filing::Year);
    app.settle();
    // 1960s, 1970s, 1990s, 2000s, and one without a year.
    assert_eq!(app.read(|r| r.bucket_in_front().unwrap().0), 2);
    let text = |app: &mut App<'_>, i| app.read(|r| r.tip_text(Tip::Letter(i)).unwrap().to_string());
    assert_eq!(text(&mut app, 2), "First album of the 1990s");
    let mark = app.read(|r| r.ruler_tip_rect(Tip::Letter(3))).expect("the 2000s show");
    app.click(middle(mark));
    app.settle();
    assert_eq!(app.front(), "Alpha");
    // The keyboard walks them as it does the letters.
    let letters = app.read(|r| r.ruler.focus.clone());
    app.focus(&letters);
    app.cx.simulate_keystrokes("end");
    assert_eq!(app.read(|r| r.ruler.walked), Some(4));
    app.cx.simulate_keystrokes("home");
    app.tap("enter");
    app.settle();
    assert_eq!(app.front(), "Bravo");
    // The strip still goes through all of them.
    let f = app.read(|r| r.file_frame(frame(840.0, 1400.0)));
    app.click(((f.w + f.reading) / 2.0 - 2.0, f.index_top + 9.0));
    app.settle();
    assert_eq!(app.front(), "Golf");
    assert!(app.read(|r| r.album_facts.shows(Filing::Year)), "the way back stays, though it has no year");
    app.tap("escape");
    assert_eq!(app.read(|r| r.bucket_in_front().unwrap().glyph()), 'G');
}

/// An artist's records are a different set: a fact there is about all of them.
#[gpui::test]
fn a_fact_leads_out_of_an_artist_and_the_order_outlives_other_views(cx: &mut TestAppContext) {
    let mut app = open_filed(cx, MotionPref::Full);
    app.bring("Foxtrot");
    app.root.update(app.cx, |r, cx| {
        let artist = r.snap.artists[r.snap.albums[r.browse.front(&r.snap).unwrap() as usize].artist_idx as usize].id;
        r.browse.open_artist(artist, ScopeOrigin::Albums, &r.snap);
        r.show_order(cx);
    });
    app.settle();
    app.file(Filing::Year);
    assert_eq!(app.read(|r| r.browse.view().clone()), View::Albums { scope: None });
    assert_eq!((app.front(), app.beside()), ("Foxtrot".into(), pair("Delta", "Charlie")));
    app.tap("3");
    assert!(!app.read(|r| r.album_facts.shows(Filing::Year)));
    app.tap("1");
    assert_eq!((app.front(), app.beside()), ("Foxtrot".into(), pair("Delta", "Charlie")));
    // A new library keeps both.
    app.adopt(shelf(2));
    assert_eq!((app.front(), app.beside()), ("Foxtrot".into(), pair("Delta", "Charlie")));
}

#[gpui::test]
fn the_keyboard_reaches_the_facts_and_stays_on_the_one_it_pressed(cx: &mut TestAppContext) {
    let mut app = open_filed(cx, MotionPref::Full);
    app.bring("Charlie");
    let append = app.read(|r| r.handle(Tip::Append));
    app.focus(&append);
    app.cx.simulate_keystrokes("tab");
    let on = |app: &mut App<'_>, by| {
        let handle = app.read(|r| r.handle(Tip::Fact(by)));
        app.cx.update(|window, _| handle.is_focused(window))
    };
    assert!(on(&mut app, Filing::Title), "the facts follow the buttons");
    app.cx.simulate_keystrokes("tab");
    app.tap("enter");
    assert_eq!(app.filing(), Filing::Year);
    assert!(on(&mut app, Filing::Year));
    app.tap("space");
    assert_eq!(app.filing(), Filing::Title);
}

/// The covers may bring another record between the press and the release.
#[gpui::test]
fn a_press_is_about_the_record_it_was_shown_for(cx: &mut TestAppContext) {
    let mut app = open_filed(cx, MotionPref::Full);
    app.bring("Charlie");
    let (x, y) = app.fact(Filing::Year);
    app.press(x, y);
    app.scroll(MIDDLE, notch(1.0), Modifiers::default());
    app.release(x, y);
    app.settle();
    assert_eq!((app.front(), app.filing()), ("Charlie".into(), Filing::Year));
}

#[gpui::test]
fn the_neighbours_change_places_and_then_rest(cx: &mut TestAppContext) {
    for (motion, turns) in [(MotionPref::Full, true), (MotionPref::Reduced, true)] {
        let mut app = open_filed(cx, motion);
        app.bring("Charlie");
        app.file(Filing::Year);
        assert_eq!(app.read(|r| r.album_facts.turning().is_some()), turns);
        std::thread::sleep(Duration::from_millis(300));
        app.frame();
        app.frame();
        assert!(app.read(|r| r.album_facts.turning().is_none()), "{motion:?}: it asks for no more frames");
    }
}

/// Without the experiment nothing of it shows, and turning it off puts the
/// records back around the one in front.
#[gpui::test]
fn off_it_is_the_player_as_it_was(cx: &mut TestAppContext) {
    let mut app = open(cx, shelf(1));
    let f = frame(840.0, 1400.0);
    assert!(app.read(|r| Filing::ALL.iter().all(|by| !r.album_facts.shows(*by)) && r.file_frame(f) == f));
    let turn = |app: &mut App<'_>, tried: Experiments| {
        app.root.clone().update_in(app.cx, |r, window, cx| r.set_experiments(tried, window, cx));
        app.cx.run_until_parked();
    };
    app.bring("Charlie");
    turn(&mut app, Experiments::with([Experiment::Albums]));
    app.file(Filing::Year);
    app.settle();
    turn(&mut app, Experiments::default());
    assert_eq!((app.front(), app.filing(), app.beside()), ("Charlie".into(), Filing::Title, pair("Bravo", "Delta")));
    assert!(app.read(|r| Filing::ALL.iter().all(|by| !r.album_facts.shows(*by))));
    assert!(app.read(|r| r.shown_index()));
}

/// In every size the facts are clear of the caption and of the songs.
#[gpui::test]
fn the_facts_fit_between_the_caption_and_the_songs(cx: &mut TestAppContext) {
    let mut app = open_filed(cx, MotionPref::Full);
    for (w, h) in [(840.0, 1400.0), (420.0, 880.0), (360.0, 740.0), (1280.0, 800.0), (1600.0, 1000.0)] {
        app.cx.simulate_resize(size(px(w), px(h)));
        app.frame();
        app.read(|r| {
            let f = r.file_frame(frame(w, h));
            let shown: Vec<Rect> = Filing::ALL.iter().filter_map(|by| r.album_facts.rect(*by)).collect();
            assert!(shown.len() >= 3 || (shown.len() == 1 && f.song_h >= 3.0 * f.row), "{w} x {h}");
            assert!(shown.windows(2).all(|p| p[0].x + p[0].w <= p[1].x), "{w} x {h}");
            for fact in shown {
                assert!(fact.y >= f.cap_top + f.cap_h && fact.y + fact.h <= f.song_top, "{w} x {h}: {fact:?}");
                assert!(fact.x >= 0.0 && fact.x + fact.w <= w);
            }
        });
    }
    app.resize(672.0, 560.0);
    app.bring("Alpha");
    app.frame();
    app.read(|r| {
        let f = r.file_frame(frame(672.0, 560.0));
        assert!(f.song_h >= 3.0 * f.row);
        assert!(crate::caption::caption_layout(&f).text_width > 360.0);
        assert_eq!(Filing::ALL.iter().filter(|by| r.album_facts.shows(**by)).count(), 1);
    });
    let sort = app.read(|r| r.handle(Tip::Fact(Filing::Title)));
    app.focus(&sort);
    app.tap("enter");
    assert_eq!(app.filing(), Filing::Year);
    assert!(app.cx.update(|window, _| sort.is_focused(window)));
    app.tap("enter");
    assert_ne!(app.filing(), Filing::Year);
    // Too short for them: the songs go first.
    app.cx.simulate_resize(size(px(1000.0), px(420.0)));
    app.frame();
    assert!(app.read(|r| Filing::ALL.iter().all(|by| !r.album_facts.shows(*by))));
}
