//! The settings page: what it asks the keeper of the file and the library for,
//! and what it makes of the answers.

use phlow_library::{ArtistPhotos, PhotoSearch};
use phlow_theme::Rgba;

use super::*;
use crate::experiments::{Experiment, ListeningStyle};
use crate::root::controls::centred;
use crate::settings::{Change, FileState, Problem, SettingsCmd, SettingsEvent, Spot, ThemeChoice};
use crate::state::View;

const KEY: &str = if cfg!(target_os = "macos") { "cmd-," } else { "ctrl-," };

impl App<'_> {
    /// The page, opened by its key.
    pub(super) fn open_settings(&mut self) {
        self.tap(KEY);
        self.frame();
        assert!(self.on_page());
        let _ = (self.asks(), self.told());
    }

    fn on_page(&mut self) -> bool {
        self.read(|r| r.settings.open)
    }

    fn asks(&mut self) -> Vec<SettingsCmd> {
        self.asked.try_iter().collect()
    }

    /// The changes that were asked for.
    fn changes(&mut self) -> Vec<Change> {
        let change = |cmd| if let SettingsCmd::Edit { change, .. } = cmd { Some(change) } else { None };
        self.asks().into_iter().filter_map(change).collect()
    }

    /// What the library was asked for about its folders and photos.
    fn told(&mut self) -> Vec<String> {
        self.read(|r| r.told.take())
    }

    fn hears(&mut self, e: SettingsEvent) {
        self.root.update(self.cx, |r, cx| {
            r.inbox.lock().unwrap().push(UiEvent::Settings(e));
            r.drain(cx);
        });
        self.cx.run_until_parked();
        self.frame();
    }

    /// The keeper says that the file is now as it was, with `change` made to it.
    fn stands(&mut self, change: impl FnOnce(&mut FileState)) {
        let mut file = self.read(|r| r.settings.file.clone());
        change(&mut file);
        self.hears(SettingsEvent::File(file));
    }

    /// Clicks on what is drawn under this name, once it is in sight.
    pub(super) fn click_on(&mut self, name: &'static str) {
        self.frame();
        let page = self.cx.debug_bounds("settings-page").expect("the page is open");
        let b = self.cx.debug_bounds(name).unwrap_or_else(|| panic!("{name} is not there"));
        let over = b.center().y - page.center().y;
        if b.top() < page.top() || b.bottom() > page.bottom() {
            self.read(|r| {
                let s = &r.settings.scroll;
                s.set_offset(point(px(0.0), (s.offset().y - over).clamp(-s.max_offset().y, px(0.0))));
            });
            self.root.update(self.cx, |_, cx| cx.notify());
            self.frame();
        }
        let b = self.cx.debug_bounds(name).unwrap();
        self.click((b.center().x.into(), b.center().y.into()));
        self.cx.run_until_parked();
        self.frame();
    }

    fn shows(&mut self, name: &'static str) -> bool {
        self.frame();
        self.cx.debug_bounds(name).is_some()
    }

    /// What on the page has the keyboard.
    fn on_stop(&mut self) -> Option<String> {
        let root = self.root.clone();
        self.cx.update(|window, cx| root.read(cx).settings.focused(window).map(|stop| format!("{stop:?}")))
    }

    fn on_the_page(&mut self) -> bool {
        let root = self.root.clone();
        self.cx.update(|window, cx| root.read(cx).settings.has_keyboard(window))
    }
}

/// The folders `dirs`, of which those with `~` are in `/home/me`.
fn folders(dirs: &'static [&str]) -> impl FnOnce(&mut FileState) {
    |file| {
        file.saved.folders = dirs.iter().map(|d| d.to_string()).collect();
        file.folders = Some(dirs.iter().map(|d| d.replace('~', "/home/me").into()).collect());
    }
}

fn themes(names: &'static [&str]) -> impl FnOnce(&mut FileState) {
    |file| {
        let choice = |n: &&str| ThemeChoice { name: n.to_string(), colours: [Rgba::rgb8(1, 2, 3, 1.0); 3] };
        file.themes = names.iter().map(choice).collect();
    }
}

fn nine(cx: &mut TestAppContext) -> App<'_> {
    open(cx, library(&TITLES, 1, |_| None))
}

// ---------------------------------------------------------------- the gear

#[gpui::test]
fn the_gear_leads_to_the_page_and_back_to_the_same_record(cx: &mut TestAppContext) {
    let mut app = nine(cx);
    app.settle();
    let before = app.front();
    let _ = app.sent();
    app.header(Control::Settings);
    assert!(app.on_page());
    assert!(app.read(|r| r.pressed(Control::Settings) && !r.pressed(Control::Albums)));
    app.tap("right");
    app.tap("escape");
    assert!(!app.on_page() && !app.read(|r| r.pressed(Control::Settings)));
    assert_eq!(app.front(), before);
    app.header(Control::Settings);
    app.header(Control::Settings);
    assert!(!app.on_page(), "the gear again");
    app.tap("right");
    app.settle();
    assert_ne!(app.front(), before, "the covers have the keyboard again");
    // Any view leaves the page, also the one that is under it.
    for (key, view) in [("1", View::Albums { scope: None }), ("2", View::Artists), ("3", View::Songs), ("3", View::Songs)] {
        app.open_settings();
        app.tap(key);
        app.frame();
        assert_eq!((app.on_page(), app.view()), (false, view), "{key}");
        assert!(!app.on_the_page());
    }
    app.header(Control::Settings);
    app.header(Control::Artists);
    assert_eq!((app.on_page(), app.view()), (false, View::Artists));
    assert!(app.sent().is_empty());
}

/// In both headers, from the narrowest window on, with the most that a header
/// ever has.
#[gpui::test]
fn the_gear_can_be_reached_at_every_width_in_both_headers(cx: &mut TestAppContext) {
    for one_key in [false, true] {
        TRIED.set(if one_key { Experiments::with([Experiment::Controls]) } else { Experiments::none() });
        let mut app = open(cx, records(&[("Alpha", "Ann", 3), ("Bravo", "Ann", 3), ("Charlie", "Cy", 3)], 1));
        for w in [320.0, 390.0, 840.0, 1440.0] {
            app.resize(w, 900.0);
            for searching in [false, true] {
                app.tap("2");
                app.tap("enter");
                app.frame();
                assert!(app.read(|r| r.shows_back()), "{w}");
                if searching {
                    app.tap("/");
                    app.rest_search();
                }
                let f = frame(w, 900.0);
                let hl = if one_key { centred(&f, true) } else { header_layout(&f, true) };
                let (c, gear) = *hl.controls.last().unwrap();
                assert_eq!(c, Control::Settings);
                assert!(gear.x >= 0.0 && gear.x + gear.w <= w && gear.w >= 40.0, "{w}: {gear:?}");
                app.click((gear.x + gear.w / 2.0, gear.y + gear.h / 2.0));
                app.cx.run_until_parked();
                app.frame();
                assert!(app.on_page(), "{w}, {one_key}, searching: {searching}");
                assert!(!app.read(|r| r.searching()));
                app.tap("escape");
                assert!(app.read(|r| !r.settings.open && r.shows_back()), "{w}: the artist is still open");
            }
        }
        app.close();
    }
}

#[gpui::test]
fn the_page_leaves_listening_and_listening_leaves_the_page(cx: &mut TestAppContext) {
    let mut app = nine(cx);
    app.settle();
    app.plays_album("Alpha");
    app.tap("f");
    assert!(app.read(|r| r.listening()));
    app.open_settings();
    assert!(!app.read(|r| r.listening()));
    app.tap("f");
    assert!(app.read(|r| r.listening() && !r.settings.open));
    app.tap("f");
    app.frame();
    assert!(app.read(|r| !r.listening() && !r.settings.open));
    app.tap("right");
    assert!(!app.on_the_page());
}

#[gpui::test]
fn the_queue_that_is_open_stays_open(cx: &mut TestAppContext) {
    let mut app = nine(cx);
    app.settle();
    app.plays_album("Alpha");
    app.tap("q");
    app.tap(KEY);
    app.frame();
    assert!(app.read(|r| r.settings.open && r.browse.queue_open));
    app.tap("escape");
    app.frame();
    assert!(app.read(|r| r.settings.open && !r.browse.queue_open), "the queue is over the page");
    assert!(app.on_the_page());
    app.tap("q");
    app.tap(KEY);
    app.frame();
    assert!(app.read(|r| !r.settings.open && r.browse.queue_open));
    app.tap("escape");
    app.frame();
    let front = app.front();
    app.tap("right");
    app.settle();
    assert_ne!(app.front(), front, "the covers have the keyboard");
}

#[gpui::test]
fn the_songs_that_play_keep_their_keys(cx: &mut TestAppContext) {
    let mut app = nine(cx);
    app.settle();
    app.plays_album("Alpha");
    let keys = ["space", "shift-right", "shift-left"];
    let sent = |app: &mut App| {
        keys.map(|key| {
            let _ = app.sent();
            app.tap(key);
            format!("{:?}", app.sent())
        })
    };
    let view = sent(&mut app);
    assert!(view.iter().all(|cmds| cmds != "[]"), "{view:?}");
    app.open_settings();
    assert_eq!(sent(&mut app), view);
    assert!(app.on_page());
    // A row has Space for itself.
    app.tap("tab");
    assert_eq!(sent(&mut app)[0], "[]");
}

#[gpui::test]
fn f10_opens_the_experiments_and_so_does_their_row(cx: &mut TestAppContext) {
    use crate::root::experiments::Trial;
    let mut app = nine(cx);
    let open = |app: &mut App| app.read(|r| r.shows_trial(Trial::Close));
    app.tap("f10");
    assert!(open(&mut app), "there is no button for it in the header");
    app.tap("f10");
    app.open_settings();
    app.tap("f10");
    assert!(open(&mut app) && app.on_page());
    app.tap("f10");
    app.click_on("settings-Experiments");
    assert!(open(&mut app) && app.on_page());
    app.tap("f10");
    app.click_on("settings-Shortcuts");
    assert!(app.read(|r| r.browse.help_open && r.settings.open));
    app.tap(KEY);
    assert!(app.read(|r| !r.browse.help_open && !r.settings.open), "the key closes both");
}

// ------------------------------------------------------------- appearance

#[gpui::test]
fn a_theme_is_chosen_from_the_list_with_one_press(cx: &mut TestAppContext) {
    let mut app = nine(cx);
    app.open_settings();
    assert!(!app.shows("settings-Themes"), "with one there is nothing to choose");
    app.stands(themes(&["glass", "dusk", "paper"]));
    assert!(!app.shows("settings-Theme(\"dusk\")"));
    app.click_on("settings-Themes");
    app.click_on("settings-Theme(\"dusk\")");
    assert_eq!(app.changes(), [Change::Theme("dusk".into())]);
    assert_eq!(app.read(|r| r.settings.file.saved.theme.clone()), "dusk");
    app.tap("down");
    assert_eq!(app.changes(), [Change::Theme("paper".into())]);
    app.tap("escape");
    assert!(app.on_page() && !app.shows("settings-Theme(\"dusk\")"), "first the list goes");
    app.tap("escape");
    assert!(!app.on_page());
}

#[gpui::test]
fn the_finish_and_the_artwork_change_as_by_their_keys(cx: &mut TestAppContext) {
    let mut app = nine(cx);
    app.open_settings();
    app.click_on("settings-Finish(Flat)");
    assert!(app.read(|r| r.is_flat()));
    assert_eq!(app.finishes.try_iter().collect::<Vec<_>>(), [Finish::Flat]);
    app.tap("left");
    assert!(!app.read(|r| r.is_flat()));
    app.click_on("settings-Style(LineByLine)");
    assert!(app.read(|r| r.experiment(Experiment::Listening) && r.listening_style() == ListeningStyle::LineByLine));
    assert!(app.trials.try_iter().count() > 0);
    // They stand in the state file, not in this one.
    assert!(app.changes().is_empty());
}

/// F8 there is the row of the page: no second switch comes over it.
#[gpui::test]
fn f8_moves_the_mark_in_its_row_and_shows_that(cx: &mut TestAppContext) {
    let mut app = nine(cx);
    app.resize(420.0, 900.0);
    app.settle();
    app.tap("f8");
    assert!(app.read(|r| r.experiments.peeks(Instant::now())), "anywhere else it says which it is");
    app.open_settings();
    assert!(app.read(|r| !r.experiments.peeks(Instant::now())), "it does not stay over the page");
    let in_sight = |app: &mut App<'_>| {
        app.frame();
        let (page, row) = (app.cx.debug_bounds("settings-page").unwrap(), app.cx.debug_bounds("settings-Finish(Flat)").unwrap());
        row.top() >= page.top() && row.bottom() <= page.bottom()
    };
    let before = app.read(|r| r.settings.scroll.offset());
    app.tap("f8");
    assert!(in_sight(&mut app));
    assert_eq!(app.read(|r| r.settings.scroll.offset()), before, "the page stays where it is");
    app.tap("end");
    assert!(!in_sight(&mut app));
    app.tap("f8");
    assert!(app.read(|r| r.is_flat() && !r.experiments.peeks(Instant::now())));
    assert!(in_sight(&mut app));
}

#[gpui::test]
fn tab_goes_from_row_to_row_and_the_arrows_choose_in_one(cx: &mut TestAppContext) {
    let mut app = nine(cx);
    app.open_settings();
    app.stands(folders(&["~/Music"]));
    let mut stops = Vec::new();
    for _ in 0..12 {
        app.tap("tab");
        app.frame();
        stops.extend(app.on_stop());
    }
    assert_eq!(
        stops,
        [
            "Finish(Glass)", "Motion(Full)", "Style(Sleeve)", "Photos", "Remove(\"~/Music\")", "Add", "Scan", "Experiments",
            "Shortcuts", "OpenConfig", "OpenConfigFolder", "OpenThemes",
        ]
    );
    app.tap("escape");
    app.open_settings();
    app.tap("tab");
    app.tap("tab");
    // It was "full" in this window, the last of the three.
    app.tap("right");
    assert_eq!(app.changes(), [Change::Motion(MotionPref::System)]);
    app.tap("right");
    assert_eq!(app.changes(), [Change::Motion(MotionPref::Reduced)]);
    assert!(app.read(|r| r.still()));
}

// ----------------------------------------------------------------- photos

#[gpui::test]
fn the_switch_for_photos_tells_the_library_once(cx: &mut TestAppContext) {
    let mut app = nine(cx);
    assert_eq!(app.told(), ["FetchArtistPhotos(false)"], "at the start");
    app.open_settings();
    app.click_on("settings-Photos");
    assert_eq!(app.changes(), [Change::ArtistPhotos(true)]);
    assert_eq!(app.told(), ["FetchArtistPhotos(true)"]);
    // The keeper's word about it is no other change.
    app.stands(|f| f.answers = 1);
    assert_eq!(app.told(), [""; 0]);
    // How far it is comes from the library.
    let photos = ArtistPhotos { search: PhotoSearch::Looking { done: 12, of: 159 }, ..Default::default() };
    app.root.update(app.cx, |r, cx| {
        r.on_library(LibraryEvent::ArtistPhotos(Arc::new(photos)), Instant::now(), cx);
        cx.notify();
    });
    app.frame();
    app.click_on("settings-Photos");
    assert_eq!(app.told(), ["FetchArtistPhotos(false)"]);
}

// ---------------------------------------------------------------- folders

#[gpui::test]
fn a_folder_goes_only_after_a_second_word(cx: &mut TestAppContext) {
    let mut app = nine(cx);
    app.open_settings();
    app.stands(folders(&["~/Music", "/nas"]));
    assert_eq!(app.told(), ["SetRoots([\"/home/me/Music\", \"/nas\"])"]);
    app.click_on("settings-Remove(\"/nas\")");
    assert!(app.changes().is_empty());
    // The keyboard is on the safe word, and Escape is the same.
    app.tap("enter");
    app.frame();
    assert!(app.on_page() && !app.shows("settings-ReallyRemove"));
    assert_eq!(app.on_stop().as_deref(), Some("Remove(\"/nas\")"));
    app.click_on("settings-Remove(\"/nas\")");
    app.tap("escape");
    assert!(app.on_page() && !app.shows("settings-ReallyRemove"));
    app.click_on("settings-Remove(\"/nas\")");
    app.click_on("settings-ReallyRemove");
    assert_eq!(app.changes(), [Change::RemoveFolder("/nas".into())]);
    // The library waits for what the file says, and hears it once.
    assert_eq!(app.told(), [""; 0]);
    for _ in 0..2 {
        app.stands(|f| {
            f.answers = 1;
            folders(&["~/Music"])(f);
        });
    }
    assert_eq!(app.told(), ["SetRoots([\"/home/me/Music\"])"]);
}

/// Until then the library shows all it has, and an empty list is an answer too.
#[gpui::test]
fn no_folders_is_something_else_than_not_known(cx: &mut TestAppContext) {
    let mut app = nine(cx);
    app.root.update(app.cx, |r, _| r.settings.file.folders = None);
    let _ = app.told();
    app.stands(|f| f.saved.theme = "paper".into());
    assert_eq!(app.told(), [""; 0]);
    app.stands(folders(&[]));
    assert_eq!(app.told(), ["SetRoots([])"]);
    app.stands(folders(&[]));
    assert_eq!(app.told(), [""; 0]);
}

#[gpui::test]
fn folders_from_the_command_line_stay(cx: &mut TestAppContext) {
    GIVEN.set(Some(vec!["/given".into()]));
    let mut app = nine(cx);
    app.open_settings();
    app.stands(folders(&["~/Music", "/nas"]));
    assert_eq!(app.told(), [""; 0]);
    assert!(!app.shows("settings-Add") && !app.shows("settings-Remove(\"/nas\")"));
}

/// A note belongs to the row above it. The line comes after both.
#[gpui::test]
fn no_line_stands_between_a_row_and_its_note(cx: &mut TestAppContext) {
    for given in [None, Some(vec!["/given".into()]), Some(vec!["/given".into(), "/other".into()])] {
        let folders_given = given.as_ref().map_or(0, Vec::len);
        GIVEN.set(given);
        let mut app = nine(cx);
        app.open_settings();
        app.stands(folders(&["~/Music", "/nas"]));
        let mut drawn = |what: &str, n: usize| app.shows(Box::leak(format!("settings-{what}-{n}").into_boxed_str()));
        let notes: Vec<usize> = (1..80).filter(|n| drawn("note", *n)).collect();
        assert!(notes.iter().all(|n| !drawn("rule", n - 1)), "{notes:?}");
        // The one about the command line is the last: a row each, and a line between two.
        if folders_given > 0 {
            let note = *notes.last().unwrap();
            assert!(drawn("rule", note + 1), "the next row is another matter");
            assert_eq!(drawn("rule", note - 2), folders_given > 1, "{folders_given}");
        }
        app.close();
    }
}

#[gpui::test]
fn a_folder_that_is_listed_twice_is_one_row(cx: &mut TestAppContext) {
    let mut app = nine(cx);
    app.open_settings();
    app.stands(folders(&["~/Music", "/nas", "~/Music"]));
    app.click_on("settings-Remove(\"~/Music\")");
    app.click_on("settings-ReallyRemove");
    assert_eq!(app.changes(), [Change::RemoveFolder("~/Music".into())]);
    assert_eq!(app.read(|r| r.settings.file.saved.folders.clone()), ["/nas"]);
    assert!(!app.shows("settings-Remove(\"~/Music\")"));
}

#[gpui::test]
fn a_folder_is_added_from_the_chooser_of_the_system(cx: &mut TestAppContext) {
    let mut app = nine(cx);
    app.open_settings();
    app.click_on("settings-Add");
    // A second press while it waits is none.
    app.click_on("settings-Add");
    app.cx.simulate_path_prompt_response(|o| {
        assert!(o.directories && !o.files);
        Some(vec!["/more".into()])
    });
    app.cx.run_until_parked();
    assert_eq!(app.changes(), [Change::AddFolder("/more".into())]);
    assert!(!app.cx.did_prompt_for_paths());
    app.click_on("settings-Add");
    app.cx.simulate_path_prompt_response(|_| None);
    app.cx.run_until_parked();
    assert!(app.changes().is_empty(), "nothing was chosen");
}

#[gpui::test]
fn a_chooser_that_never_answers_can_be_asked_for_again(cx: &mut TestAppContext) {
    let mut app = nine(cx);
    app.open_settings();
    app.click_on("settings-Add");
    app.cx.executor().advance_clock(Duration::from_secs(6));
    app.cx.run_until_parked();
    app.click_on("settings-Add");
    for name in ["/late", "/new"] {
        app.cx.simulate_path_prompt_response(|_| Some(vec![name.into()]));
    }
    app.cx.run_until_parked();
    assert_eq!(app.changes().len(), 2, "an answer counts also when it is late");
}

#[gpui::test]
fn folders_that_nobody_knows_can_be_added(cx: &mut TestAppContext) {
    let mut app = nine(cx);
    app.open_settings();
    app.stands(|f| (f.folders, f.saved.folders) = (None, vec![]));
    assert_eq!(app.told(), [""; 0], "that is no reason to forget music");
    app.click_on("settings-Add");
    assert!(app.cx.did_prompt_for_paths());
}

#[gpui::test]
fn a_scan_is_asked_for_and_the_page_says_how_it_goes(cx: &mut TestAppContext) {
    let mut app = nine(cx);
    app.open_settings();
    app.click_on("settings-Scan");
    assert_eq!(app.told(), ["Rescan"]);
    let progress = LibraryEvent::ScanProgress(phlow_library::ScanProgress { done: 3, total: 9 });
    app.root.update(app.cx, |r, cx| {
        r.on_library(progress, Instant::now(), cx);
        cx.notify();
    });
    app.click_on("settings-Scan");
    assert_eq!(app.told(), [""; 0], "it runs already");
}

// ---------------------------------------------------------------- the file

#[gpui::test]
fn an_answer_to_an_older_change_does_not_undo_a_newer_one(cx: &mut TestAppContext) {
    let mut app = nine(cx);
    app.open_settings();
    let before = app.read(|r| r.settings.file.clone());
    let says = |answers, motion| {
        SettingsEvent::File(FileState { answers, saved: crate::settings::Saved { motion, ..before.saved.clone() }, ..before.clone() })
    };
    app.click_on("settings-Motion(Reduced)");
    app.click_on("settings-Motion(System)");
    app.hears(says(1, MotionPref::Reduced));
    assert_eq!(app.read(|r| r.motion), MotionPref::System);
    // This one knows both, and somebody wrote in the file meanwhile: it counts.
    app.hears(says(2, MotionPref::Full));
    assert_eq!(app.read(|r| r.motion), MotionPref::Full);
}

#[gpui::test]
fn a_mistake_in_the_file_is_said_and_locks_what_stands_in_it(cx: &mut TestAppContext) {
    let mut app = nine(cx);
    app.stands(folders(&["~/Music"]));
    app.stands(|f| f.problems = vec![Problem { at: Some((8, 10)), words: "motion must be something else".into() }]);
    // The page is closed, so the window says it.
    assert!(app.read(|r| r.has_toast()));
    app.open_settings();
    assert!(!app.read(|r| r.has_toast()));
    app.stands(themes(&["glass", "dusk"]));
    for name in ["settings-Motion(Reduced)", "settings-Photos"] {
        app.click_on(name);
    }
    assert!(!app.shows("settings-Add") && !app.shows("settings-Remove(\"~/Music\")"));
    assert!(app.changes().is_empty() && !app.shows("settings-Themes"));
    // The finish does not stand in it.
    app.click_on("settings-Finish(Flat)");
    assert!(app.read(|r| r.is_flat()));
    app.click_on("settings-Mend");
    assert_eq!(app.cx.opened_path(), app.read(|r| Some(r.settings.config())));
    app.stands(|f| f.problems.clear());
    assert!(!app.shows("settings-Mend") && app.shows("settings-Add"));
}

#[gpui::test]
fn what_could_not_be_stored_is_said_at_its_row_and_can_be_tried_again(cx: &mut TestAppContext) {
    let mut app = nine(cx);
    app.open_settings();
    app.click_on("settings-Motion(Reduced)");
    let _ = app.changes();
    let again = Change::Motion(MotionPref::Reduced);
    let failed = SettingsEvent::Said { at: Spot::Motion, words: "Not saved: the disk is full.".into(), again: Some(again.clone()) };
    app.hears(failed.clone());
    app.stands(|f| (f.answers, f.saved.motion) = (1, MotionPref::Full));
    assert_eq!(app.read(|r| r.motion), MotionPref::Full);
    assert_eq!(app.read(|r| r.settings.messages().len()), 1);
    app.click_on("settings-Again(Motion)");
    assert_eq!(app.changes(), [again]);
    assert!(app.read(|r| r.settings.messages().is_empty()));
    // With the page closed the window says it.
    app.tap("escape");
    app.hears(failed);
    assert!(app.read(|r| r.has_toast() && r.settings.messages().is_empty()));
}

#[gpui::test]
fn files_are_opened_with_what_the_system_has(cx: &mut TestAppContext) {
    let mut app = nine(cx);
    app.open_settings();
    let (config, themes) = app.read(|r| (r.settings.config(), r.settings.themes_dir()));
    for (name, path) in [("settings-OpenConfig", &config), ("settings-OpenThemes", &themes), ("settings-OpenConfigFolder", &config)] {
        app.click_on(name);
        assert_eq!(app.cx.opened_path().as_ref(), Some(path), "{name}");
    }
    // The system would say nothing of one that is not there.
    std::fs::remove_dir(&themes).unwrap();
    app.click_on("settings-OpenThemes");
    assert_eq!(app.read(|r| r.settings.messages()[0].0), Spot::Files);
}

// ----------------------------------------------------------------- layout

#[gpui::test]
fn the_keyboard_brings_its_row_into_sight(cx: &mut TestAppContext) {
    let mut app = nine(cx);
    app.resize(420.0, 540.0);
    app.settle();
    let front = app.front();
    app.open_settings();
    app.tap("pagedown");
    app.frame();
    assert!(app.read(|r| f32::from(r.settings.scroll.offset().y)) < 0.0);
    app.tap("home");
    app.frame();
    let page = app.cx.debug_bounds("settings-page").unwrap();
    for _ in 0..11 {
        app.tap("tab");
        app.frame();
        app.frame();
        let stop = app.on_stop().expect("every stop is on the page");
        // The bounds of a name are only to be had for a name that lives on.
        let b = app.cx.debug_bounds(Box::leak(format!("settings-{stop}").into_boxed_str())).unwrap();
        assert!(b.top() >= page.top() - px(0.5) && b.bottom() <= page.bottom() + px(0.5), "{stop}: {b:?} in {page:?}");
    }
    app.tap(KEY);
    assert!(!app.on_page());
    assert_eq!(front, app.front());
}

#[gpui::test]
fn every_control_is_on_the_page_at_every_width(cx: &mut TestAppContext) {
    let mut app = nine(cx);
    app.settle();
    app.open_settings();
    app.stands(folders(&["~/Music", "/run/media/somebody/averylongvolumename/Music"]));
    app.stands(themes(&["glass", "a-theme-with-a-name-that-is-far-too-long-for-its-row"]));
    app.click_on("settings-Themes");
    app.click_on("settings-Remove(\"~/Music\")");
    let sets = [
        ["settings-Finish(Glass)", "settings-Finish(Flat)", "settings-Finish(Flat)"],
        ["settings-Motion(System)", "settings-Motion(Reduced)", "settings-Motion(Full)"],
        ["settings-Style(Sleeve)", "settings-Style(Overtones)", "settings-Style(LineByLine)"],
        ["settings-Keep", "settings-ReallyRemove", "settings-ReallyRemove"],
        ["settings-OpenConfig", "settings-OpenConfigFolder", "settings-OpenConfigFolder"],
    ];
    let alone = [
        "settings-Themes", "settings-Theme(\"glass\")", "settings-Photos", "settings-Add", "settings-Scan", "settings-Experiments",
        "settings-Remove(\"/run/media/somebody/averylongvolumename/Music\")", "settings-Shortcuts", "settings-OpenThemes",
    ];
    for (w, h) in [(320.0, 400.0), (344.0, 900.0), (399.0, 900.0), (400.0, 900.0), (420.0, 900.0), (840.0, 1080.0), (1440.0, 900.0)] {
        app.resize(w, h);
        app.settle();
        let page = app.cx.debug_bounds("settings-page").unwrap();
        let f = frame(w, h);
        assert!(page.left() >= px(0.0) && page.right() <= px(w) && page.size.width <= px(664.0), "{w}: {page:?}");
        let hl = header_layout(&f, false);
        assert!(f32::from(page.top()) >= hl.left.y + hl.left.h && f32::from(page.bottom()) <= f.player_top, "{w}x{h}: {page:?}");
        for name in alone.into_iter().chain(sets.into_iter().flatten()) {
            let b = app.cx.debug_bounds(name).unwrap_or_else(|| panic!("{name} is not there at {w}"));
            assert!(b.left() >= page.left() && b.right() <= page.right() + px(0.5), "{name} at {w}: {b:?} in {page:?}");
            assert!(b.size.width >= px(40.0) && b.size.height >= px(40.0), "{name} at {w}: {b:?}");
        }
        for set in sets {
            let at = set.map(|name| app.cx.debug_bounds(name).unwrap());
            assert!(at[0].right() <= at[1].left() + px(16.0) && at[0].left() < at[1].left(), "{w}: {at:?}");
        }
        for style in ListeningStyle::ALL {
            let tile = app.cx.debug_bounds(Box::leak(format!("settings-Style({style:?})").into_boxed_str())).unwrap();
            let label = app.cx.debug_bounds("settings-label-Listening artwork").unwrap();
            assert!(tile.left() >= page.left() && tile.right() <= page.right() && tile.top() >= label.bottom(), "{w}: {tile:?}");
            assert!(tile.size.width >= px(44.0) && tile.size.height >= px(44.0), "{w}: {tile:?}");
        }
        // Beside a label there is some room, or all of them go under it.
        if w >= 400.0 {
            let labels = ["settings-label-Finish", "settings-label-Motion"];
            for (label, set) in labels.into_iter().zip(sets) {
                let label = app.cx.debug_bounds(label).unwrap();
                let first = app.cx.debug_bounds(set[0]).unwrap();
                let beside = first.center().y == label.center().y && first.left() >= label.right() + px(24.0);
                let under = first.top() > label.center().y + px(11.0) && first.left() < label.right();
                assert!(beside || under, "{label:?}, {first:?} at {w}");
                assert!(beside || w < 840.0, "{w}");
            }
        }
    }
}

/// However long the path in the question is, both answers end where the rows do.
#[gpui::test]
fn a_long_path_leaves_the_answers_their_room(cx: &mut TestAppContext) {
    let mut app = nine(cx);
    app.settle();
    app.open_settings();
    let dirs: [&[&str]; 3] =
        [&["~/Music"], &["/run/media/disk/Music"], &["/run/media/somebody/averylongvolumenamewithoutanywheretobreakit/Music"]];
    for dirs in dirs {
        app.stands(folders(dirs));
        let dir = dirs[0];
        app.click_on(Box::leak(format!("settings-Remove({dir:?})").into_boxed_str()));
        for (w, h) in [(320.0, 900.0), (400.0, 900.0), (420.0, 900.0), (840.0, 1080.0), (1440.0, 900.0)] {
            app.resize(w, h);
            app.settle();
            // The face of a word goes 8 px past the end of the rows, that of a whole row 12.
            let row = app.cx.debug_bounds("settings-Shortcuts").unwrap();
            let [keep, remove] = ["settings-Keep", "settings-ReallyRemove"].map(|name| app.cx.debug_bounds(name).unwrap());
            assert!(remove.right() <= row.right() - px(3.5), "{dir} at {w}: {remove:?} in {row:?}");
            assert!(keep.left() >= row.left() && keep.right() <= remove.left() + px(0.5), "{dir} at {w}: {keep:?}, {remove:?}");
        }
        app.resize(840.0, 1080.0);
        app.click_on("settings-Keep");
    }
}

/// A test window comes to rest with the page as it does without: then nothing asks for a frame.
#[gpui::test]
fn a_page_at_rest_asks_for_no_frames(cx: &mut TestAppContext) {
    let mut app = nine(cx);
    let rests = |app: &mut App, what: &str| {
        // On a slow machine something may still fade when the records already lie still.
        let start = Instant::now();
        loop {
            app.settle();
            let asked = app.cx.update(|window, cx| window.simulate_next_frame(cx));
            app.cx.run_until_parked();
            if asked == 0 {
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(10), "{what} asks for frames for ever");
        }
        // And it stays so.
        app.settle();
        assert_eq!(app.cx.update(|window, cx| window.simulate_next_frame(cx)), 0, "{what}");
        app.cx.run_until_parked();
    };
    rests(&mut app, "the window without the page");
    app.open_settings();
    rests(&mut app, "the page");
    app.tap("pagedown");
    rests(&mut app, "the page further down");
}
