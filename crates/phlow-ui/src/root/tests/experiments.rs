//! The panel of the experiments and its keys, in a window. What each of them
//! does is tested with the feature.

use super::*;
use crate::experiments::Experiment::{self, Help, Import, Playbar, Search};
use crate::root::experiments::Trial;
use crate::state::View;

impl App<'_> {
    fn tried(&mut self) -> Vec<Experiment> {
        self.read(|r| Experiment::ALL.into_iter().filter(|e| r.experiment(*e)).collect())
    }

    fn panel_open(&mut self) -> bool {
        self.read(|r| r.shows_trial(Trial::Reset))
    }

    fn press_trial_at(&mut self, trial: Trial) {
        self.frame();
        let (w, h) = self.read(|r| r.last_size);
        let at = self.read(|r| r.trial_rect(trial, &frame(w, h))).expect("the panel is open");
        self.click((at.x + at.w / 2.0, at.y + at.h / 2.0));
        self.cx.run_until_parked();
    }

    fn focused_trial(&mut self) -> Option<Trial> {
        let all: Vec<_> = self.read(|r| Trial::all().map(|t| (t, r.handle(Tip::Trial(t)))).collect());
        self.cx.update(|window, _| all.into_iter().find(|(_, h)| h.is_focused(window)).map(|(t, _)| t))
    }
}

/// A window that finds `tried` in its state.
fn open_trying(cx: &mut TestAppContext, tried: Experiments) -> App<'_> {
    TRIED.set(tried);
    open(cx, library(&TITLES, 1, |_| None))
}

#[gpui::test]
fn listening_artwork_can_be_chosen_by_mouse_and_keyboard(cx: &mut TestAppContext) {
    use crate::experiments::ListeningStyle::{LineByLine, Overtones, Sleeve};
    let mut app = open_trying(cx, Experiments::none());
    app.resize(1440.0, 960.0);
    app.settle();
    app.tap("f10");
    app.press_trial_at(Trial::Style(LineByLine));
    assert_eq!(app.tried(), [Experiment::Listening]);
    assert_eq!(app.read(|r| r.listening_style()), LineByLine);
    app.tap("f10");
    let root = app.read(|r| r.rail_focus.clone());
    app.focus(&root);
    app.tap("f10");
    for _ in 0..=Experiment::Listening as usize {
        app.tap("down");
    }
    assert_eq!(app.focused_trial(), Some(Trial::Feature(Experiment::Listening)));
    app.tap("down");
    assert_eq!(app.focused_trial(), Some(Trial::Style(LineByLine)));
    app.tap("left");
    assert_eq!(app.focused_trial(), Some(Trial::Style(Overtones)));
    app.tap("left");
    assert_eq!(app.focused_trial(), Some(Trial::Style(Sleeve)));
    app.tap("right");
    app.tap("down");
    assert_eq!(app.focused_trial(), Some(Trial::Feature(Experiment::Artists)));
    assert_eq!(app.trials.try_iter().last(), Some(Experiments::parse("overtones").unwrap()));
}

#[gpui::test]
fn nothing_is_on_until_it_is_chosen(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.settle();
    assert_eq!(app.tried(), []);
    assert_eq!(app.trials.try_iter().count(), 0, "nor is anything written");

    // With nothing to compare the switch shows what there is to choose.
    app.tap("f9");
    assert!(app.panel_open());
    app.tap("f9");
    assert!(app.panel_open() && app.tried().is_empty());
    app.tap("f10");
    assert!(!app.panel_open());
}

#[gpui::test]
fn rows_choose_and_the_switch_goes_back_and_forth(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.settle();
    app.tap("f10");
    assert!(app.panel_open());
    app.press_trial_at(Trial::Feature(Playbar));
    app.press_trial_at(Trial::Feature(Help));
    assert_eq!(app.tried(), [Playbar, Help], "each at once");
    app.press_trial_at(Trial::Side(false));
    assert_eq!(app.tried(), []);
    app.press_trial_at(Trial::Side(true));
    assert_eq!(app.tried(), [Playbar, Help]);
    app.press_trial_at(Trial::Feature(Help));
    assert_eq!(app.tried(), [Playbar]);
    app.press_trial_at(Trial::All);
    assert_eq!(app.tried(), Experiment::ALL);
    app.press_trial_at(Trial::Recommended);
    assert_eq!(app.tried().len(), 8);
    app.press_trial_at(Trial::Reset);
    assert_eq!(app.tried(), []);
    let last = app.trials.try_iter().last();
    assert_eq!(last, Some(Experiments::default()), "and that is remembered");
    app.press_trial_at(Trial::Close);
    assert!(!app.panel_open());
}

#[gpui::test]
fn the_choice_of_the_last_run_is_there_again_with_its_side(cx: &mut TestAppContext) {
    let mut left = Experiments::with([Search, Import]);
    left.switch(false);
    let mut app = open_trying(cx, left);
    app.settle();
    assert_eq!(app.tried(), []);
    app.tap("f9");
    assert_eq!(app.tried(), [Search, Import]);
    assert!(!app.panel_open(), "it goes there at once");
    assert_eq!(app.trials.try_iter().last(), Some(Experiments::with([Search, Import])));
}

#[gpui::test]
fn going_back_and_forth_keeps_the_place_the_queue_and_the_song(cx: &mut TestAppContext) {
    let mut app = open_trying(cx, Experiments::with(Experiment::ALL));
    app.settle();
    app.tap("right");
    app.settle();
    app.tap("enter");
    app.settle();
    assert!(app.queue().is_some());
    let sent = app.read(|r| r.sent.borrow().len());
    let place = |r: &PhlowRoot| (r.browse.to_save(), r.browse.front(&r.snap), r.browse.view().clone(), r.player.key());
    for view in ["1", "2", "3"] {
        app.tap(view);
        app.settle();
        let before = app.read(place);
        for _ in 0..4 {
            app.tap("f9");
            app.settle();
            assert_eq!(app.read(place), before, "in view {view}");
        }
    }
    assert_eq!(app.read(|r| r.sent.borrow().len()), sent, "nothing was asked of the engine");
    assert_eq!(app.queue(), None);
}

#[gpui::test]
fn the_panel_works_by_keyboard_and_gives_it_back(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.settle();
    let covers = app.read(|r| r.rail_focus.clone());
    app.focus(&covers);
    let front = app.front();
    app.tap("f10");
    app.frame();
    assert_eq!(app.focused_trial(), Some(Trial::Side(false)));
    app.tap("down");
    assert_eq!(app.focused_trial(), Some(Trial::Feature(Playbar)));
    app.tap("space");
    assert_eq!(app.tried(), [Playbar]);
    app.tap("end");
    app.tap("up");
    app.tap("up");
    app.tap("up");
    assert_eq!(app.focused_trial(), Some(Trial::Feature(Import)));
    app.tap("enter");
    assert_eq!(app.tried(), [Playbar, Import]);
    app.tap("home");
    assert_eq!(app.focused_trial(), Some(Trial::Finish(Finish::Glass)), "the finish is over all of them");
    app.tap("down");
    app.tap("down");
    app.tap("up");
    assert_eq!(app.focused_trial(), Some(Trial::Side(true)));
    app.tap("left");
    assert_eq!((app.tried(), app.focused_trial()), (vec![], Some(Trial::Side(false))));
    app.tap("right");
    assert_eq!(app.tried(), [Playbar, Import]);
    assert_eq!((app.front(), app.queued().map(|q| q.1)), (front, Some(1)), "nothing else heard any of it");
    app.tap("escape");
    app.frame();
    assert!(!app.panel_open() && app.on_covers());
}

#[gpui::test]
fn the_player_goes_on_under_the_panel(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.settle();
    // From its row on the settings page, which then goes.
    app.open_settings();
    app.click_on("settings-Experiments");
    app.header(Control::Settings);
    app.frame();
    assert_eq!(app.focused_trial(), None, "a click leaves the keyboard where it was");
    let front = app.front();
    app.tap("right");
    app.settle();
    assert_ne!(app.front(), front);
    app.tap("3");
    app.frame();
    assert!(app.panel_open() && app.read(|r| *r.browse.view() == View::Songs));
    app.tap("escape");
    assert!(!app.panel_open(), "Esc closes it first");
    assert!(app.read(|r| *r.browse.view() == View::Songs));
}

#[gpui::test]
fn the_switch_works_from_search_which_stays_open(cx: &mut TestAppContext) {
    let mut app = open_trying(cx, Experiments::with([Help]));
    app.settle();
    app.tap("/");
    app.frame();
    app.tap("f9");
    assert_eq!(app.tried(), []);
    app.tap("f10");
    assert!(app.panel_open());
    app.press_trial_at(Trial::Side(true));
    assert_eq!(app.tried(), [Help]);
    assert!(app.read(|r| r.searching()));
}
