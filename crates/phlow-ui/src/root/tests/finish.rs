//! Glass and flat in a window: that they are switched, kept and apart from the
//! experiments, and what flat does without.

use phlow_library::CoverPalette;

use super::*;
use crate::experiments::Experiment;
use crate::root::experiments::Trial;

/// `TITLES`, each with a sleeve of a colour of its own.
fn coloured() -> Arc<Snapshot> {
    let mut snap = Arc::into_inner(library(&TITLES, 1, |_| None)).unwrap();
    for (album, accent) in snap.albums.iter_mut().zip([[200, 40, 40], [40, 80, 200], [30, 150, 60]].into_iter().cycle()) {
        album.palette = Some(CoverPalette {
            background: accent.map(|c| c / 3),
            primary: [240; 3],
            secondary: [180; 3],
            accent,
            light: false,
            thumbhash: vec![],
        });
    }
    Arc::new(snap)
}

fn open_flat(cx: &mut TestAppContext, tried: Experiments, motion: MotionPref) -> App<'_> {
    FINISH.set(Finish::Flat);
    TRIED.set(tried);
    open_with(cx, coloured(), motion)
}

impl App<'_> {
    fn finish(&mut self) -> Finish {
        self.read(|r| r.finish_now())
    }

    fn focused_choice(&mut self) -> Option<Trial> {
        let all: Vec<_> = self.read(|r| Trial::all().map(|t| (t, r.handle(Tip::Trial(t)))).collect());
        self.cx.update(|window, _| all.into_iter().find(|(_, h)| h.is_focused(window)).map(|(t, _)| t))
    }

    /// The colours of the page and of the deck as they are drawn next.
    fn grounds(&mut self) -> [phlow_theme::Rgba; 2] {
        self.root.update(self.cx, |r, _| {
            let (s, _) = r.surfaces(Instant::now());
            [s.page.surface_base, s.deck.surface_base]
        })
    }
}

#[gpui::test]
fn it_is_glass_until_f8_and_that_is_remembered(cx: &mut TestAppContext) {
    let mut app = open(cx, coloured());
    app.settle();
    assert_eq!(app.finish(), Finish::Glass);
    assert_eq!(app.finishes.try_iter().count(), 0, "nor is anything written");
    app.tap("f8");
    assert!(app.finish() == Finish::Flat && app.read(|r| r.is_flat()), "at once");
    app.tap("f8");
    assert!(app.finish() == Finish::Glass && !app.read(|r| r.is_flat()));
    assert_eq!(app.finishes.try_iter().collect::<Vec<_>>(), [Finish::Flat, Finish::Glass]);
}

#[gpui::test]
fn the_finish_and_the_experiments_leave_each_other_alone(cx: &mut TestAppContext) {
    let tried = Experiments::with([Experiment::Playbar, Experiment::Songs]);
    let mut app = open_flat(cx, tried, MotionPref::Full);
    app.settle();
    let chosen = |app: &mut App| app.read(|r| r.experiments.state().1);
    assert_eq!((app.finish(), chosen(&mut app)), (Finish::Flat, tried));
    app.tap("f8");
    assert_eq!((app.finish(), chosen(&mut app)), (Finish::Glass, tried));
    app.tap("f8");
    app.tap("f9");
    assert!(app.finish() == Finish::Flat && !chosen(&mut app).on);
    app.tap("f10");
    for key in ["end", "enter", "up", "enter"] {
        app.tap(key);
    }
    assert_eq!((app.finish(), chosen(&mut app)), (Finish::Flat, Experiments::recommended()));
    app.tap("up");
    app.tap("enter");
    assert_eq!((app.finish(), chosen(&mut app)), (Finish::Flat, Experiments::with(Experiment::ALL)), "presets keep the finish");
}

#[gpui::test]
fn the_panel_has_both_finishes_for_the_pointer_and_the_keyboard(cx: &mut TestAppContext) {
    let mut app = open(cx, coloured());
    app.settle();
    app.tap("f10");
    app.frame();
    app.tap("home");
    assert_eq!(app.focused_choice(), Some(Trial::Finish(Finish::Glass)));
    app.tap("right");
    assert_eq!((app.finish(), app.focused_choice()), (Finish::Flat, Some(Trial::Finish(Finish::Flat))));
    app.tap("down");
    assert_eq!(app.focused_choice(), Some(Trial::Side(false)));
    app.tap("up");
    assert_eq!(app.focused_choice(), Some(Trial::Finish(Finish::Flat)), "where it is set");
    app.frame();
    let (w, h) = app.read(|r| r.last_size);
    let at = app.read(|r| r.trial_rect(Trial::Finish(Finish::Glass), &frame(w, h))).unwrap();
    app.click(middle(at));
    assert_eq!(app.finish(), Finish::Glass);
}

#[gpui::test]
fn a_change_of_finish_keeps_the_place_the_queue_and_the_song(cx: &mut TestAppContext) {
    for tried in [Experiments::none(), Experiments::with(Experiment::ALL)] {
        TRIED.set(tried);
        let mut app = open(cx, coloured());
        app.settle();
        app.tap("right");
        app.settle();
        app.tap("enter");
        app.settle();
        let place = |r: &PhlowRoot| (r.browse.to_save(), r.browse.front(&r.snap), r.browse.view().clone(), r.player.key());
        let sent = app.read(|r| r.sent.borrow().len());
        for keys in [vec!["1"], vec!["2"], vec!["3"], vec!["1", "f"], vec!["escape", "q"], vec!["escape", "/"], vec!["escape", "?"]] {
            for key in &keys {
                app.tap(key);
            }
            app.settle();
            let before = (app.read(place), app.read(|r| (r.listening(), r.searching())));
            for _ in 0..2 {
                app.tap("f8");
                app.settle();
                let after = (app.read(place), app.read(|r| (r.listening(), r.searching())));
                assert_eq!(after, before, "after {keys:?}");
            }
        }
        assert_eq!(app.read(|r| r.sent.borrow().len()), sent, "the engine heard nothing of it");
        app.close();
    }
}

#[gpui::test]
fn the_page_is_the_record_in_front_and_the_deck_the_one_that_plays(cx: &mut TestAppContext) {
    let mut app = open_flat(cx, Experiments::none(), MotionPref::Reduced);
    app.settle();
    let resting = app.grounds();
    let title = format!("{} 1", app.front());
    let song = app.read(|r| r.snap.tracks.iter().find(|t| *t.title == *title).unwrap().id);
    app.status(Some(song), 0);
    let playing = app.grounds();
    assert!(playing[0] == resting[0] && playing[1] != resting[1], "a song colours the deck alone");
    app.tap("right");
    app.settle();
    let browsing = app.grounds();
    assert!(browsing[0] != playing[0] && browsing[1] == playing[1], "at once with reduced motion");
    app.tap("f");
    app.settle();
    let listening = app.grounds();
    assert_eq!(listening, [playing[1]; 2], "listening is the deck all over");
    app.tap("escape");
    app.settle();
    assert_eq!(app.grounds(), browsing);
}

pub(super) fn paper() -> phlow_theme::Theme {
    let mut paper = builtin_glass();
    paper.tokens = phlow_theme::generate(
        phlow_theme::Rgba::rgb8(0xF2, 0xEE, 0xE6, 1.0),
        phlow_theme::Rgba::rgb8(0x1C, 0x1B, 0x19, 1.0),
        phlow_theme::Rgba::rgb8(0xB4, 0x3A, 0x2F, 1.0),
    );
    paper
}

/// Glass is a dark room whatever the theme, and flat has the paper of a light one. Either
/// way what is written can be read.
#[gpui::test]
fn a_light_theme_can_be_read_in_both_finishes(cx: &mut TestAppContext) {
    use phlow_theme::contrast;
    let mut app = open(cx, coloured());
    app.settle();
    app.root.update(app.cx, |r, cx| {
        r.set_theme(Arc::new(paper()), Instant::now());
        cx.notify();
    });
    std::thread::sleep(Duration::from_millis(160));
    for finish in [Finish::Glass, Finish::Flat] {
        app.root.update(app.cx, |r, cx| r.set_finish(finish, cx));
        app.settle();
        for view in ["1", "2", "3", "f"] {
            app.tap(view);
            app.settle();
            let s = app.root.update(app.cx, |r, _| r.surfaces(Instant::now()).0);
            for t in [s.page, s.sheet, s.deck] {
                // What glass is over, its room's own light at the most, is dark.
                let grounds = if finish == Finish::Glass {
                    assert!(crate::ground::dark(&t), "{view}: Listening stays in the dark");
                    vec![t.surface_base, t.room_substrate, crate::ground::brightest()]
                } else {
                    assert!(!crate::ground::dark(&t), "{view}: paper");
                    vec![t.surface_base]
                };
                for ground in grounds {
                    for under in [ground, t.hover.over(ground), t.selected.over(ground)] {
                        for ink in [t.text_primary, t.text_secondary, t.playing] {
                            assert!(contrast(ink, under) >= 4.5, "{finish:?} {view}: {} on {}", ink.to_hex(), under.to_hex());
                        }
                        for mark in [t.accent, t.focus_ring, t.playback_fill] {
                            assert!(contrast(mark, under) >= 3.0, "{finish:?} {view}: {} on {}", mark.to_hex(), under.to_hex());
                        }
                    }
                    assert!(contrast(t.text_faint, ground) >= 4.5, "{finish:?} {view}");
                }
            }
        }
        app.tap("escape");
    }
}

#[gpui::test]
fn another_theme_comes_in_the_finish_of_the_window(cx: &mut TestAppContext) {
    let mut app = open_flat(cx, Experiments::none(), MotionPref::Reduced);
    app.settle();
    let paper = paper();
    let radius = paper.radii.cover;
    app.root.update(app.cx, |r, cx| {
        r.set_theme(Arc::new(paper), Instant::now());
        cx.notify();
    });
    app.settle();
    assert!(app.read(|r| r.is_flat() && r.theme.radii.cover < radius));
    let [page, deck] = app.grounds();
    assert!(page.r > 0.7 && deck.r > 0.5, "{page:?} {deck:?}");
    app.tap("f8");
    assert_eq!(app.read(|r| r.theme.radii.cover), radius, "glass has it as it was loaded");
}

#[gpui::test]
fn flat_bakes_no_light_and_no_glass(cx: &mut TestAppContext) {
    let mut app = open_flat(cx, Experiments::with(Experiment::ALL), MotionPref::Full);
    app.settle();
    for key in ["enter", "2", "3", "1", "q", "escape", "f10", "escape", "f", "escape", "?"] {
        app.tap(key);
        app.settle();
    }
    assert!(app.read(|r| r.room.waiting().is_none() && r.overlays.images().count() == 0));
}

#[gpui::test]
fn every_view_is_drawn_flat_in_windows_of_any_size(cx: &mut TestAppContext) {
    for tried in [Experiments::none(), Experiments::with(Experiment::ALL)] {
        let mut app = open_flat(cx, tried, MotionPref::Reduced);
        app.settle();
        app.tap("enter");
        for (w, h) in [(320.0, 400.0), (420.0, 700.0), (899.0, 500.0), (1440.0, 960.0)] {
            app.cx.simulate_resize(size(px(w), px(h)));
            for view in ["1", "2", "3"] {
                app.tap(view);
                app.settle();
            }
            for key in ["q", "escape", "f", "escape", "f10", "escape"] {
                app.tap(key);
                app.settle();
            }
            assert!(app.read(|r| r.is_flat() && r.last_size == (w, h)), "at {w} x {h}");
        }
        app.close();
    }
}

#[gpui::test]
fn the_edge_of_the_deck_seeks_from_one_side_of_the_window_to_the_other(cx: &mut TestAppContext) {
    let mut app = open_flat(cx, Experiments::none(), MotionPref::Reduced);
    app.settle();
    let title = format!("{} 1", app.front());
    let song = app.read(|r| r.snap.tracks.iter().find(|t| *t.title == *title).unwrap().id);
    app.status(Some(song), 0);
    app.frame();
    let (w, h) = app.read(|r| r.last_size);
    let y = crate::player::band(&frame(w, h)).y + 2.0;
    for (x, part) in [(w * 0.75, 0.75), (1.0, 0.0), (w - 1.0, 1.0)] {
        app.press(x, y);
        let at = app.read(|r| r.player.position(Instant::now()).unwrap()) as f32 / 3_600_000.0;
        app.release(x, y);
        assert!((at - part).abs() < 0.01, "{x}: {at}");
    }
}
