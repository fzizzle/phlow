//! The import experiment: records in ink, the note about a scan, and what an
//! empty window says.

use phlow_library::{ScanProgress, ScanReport};

use super::*;
use crate::experiments::Experiment;
use crate::import::Note;

impl App<'_> {
    fn import_trial(&mut self, on: bool) {
        let root = self.root.clone();
        let next = if on { Experiments::with([Experiment::Import]) } else { Experiments::default() };
        self.cx.update(|window, cx| root.update(cx, |r, cx| r.set_experiments(next, window, cx)));
        self.cx.run_until_parked();
        self.frame();
    }

    fn import_hears(&mut self, e: LibraryEvent) {
        self.root.update(self.cx, |r, cx| {
            r.on_library(e, Instant::now(), cx);
            cx.notify();
        });
        self.cx.run_until_parked();
        self.frame();
    }

    fn import_scanned(&mut self, r: ScanReport) {
        self.import_hears(LibraryEvent::ScanFinished(r));
    }

    fn import_at(&mut self, selector: &'static str) -> Option<(f32, f32)> {
        self.cx.debug_bounds(selector).map(|b| (f32::from(b.center().x), f32::from(b.center().y)))
    }

    fn import_said(&mut self) -> Option<Note> {
        self.read(|r| r.scans.feed.note(r.snap.albums.len(), 0, Instant::now()))
    }
}

fn unplugged() -> ScanReport {
    ScanReport { offline_roots: vec!["/nowhere".into()], ..Default::default() }
}

#[gpui::test]
fn the_scan_message_clears_the_labelled_views(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.resize(1440.0, 960.0);
    let root = app.root.clone();
    let both = Experiments::with([Experiment::Import, Experiment::Navigation]);
    app.cx.update(|window, cx| root.update(cx, |r, cx| r.set_experiments(both, window, cx)));
    app.import_scanned(unplugged());
    let note = app.cx.debug_bounds("import-note").expect("scan message");
    let header = app.read(|r| r.header_plan(&frame(1440.0, 960.0), false));
    assert!(f32::from(note.origin.x) >= header.left.x + header.left.w);
    assert!(f32::from(note.origin.x + note.size.width) <= header.search.x);
}

#[gpui::test]
fn a_record_whose_folder_is_away_waits_in_ink_and_leaves_the_queue_alone(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.queued();
    app.bring("Alpha");
    app.import_trial(true);
    app.import_scanned(unplugged());
    assert!(app.import_at("import-note").is_some());
    assert!(app.read(|r| r.ink_light()) < 1.0);
    app.keys("enter");
    assert_eq!(app.queued(), None, "nothing of it could play");

    // As before with the experiment off, and at once when the folder is back.
    app.import_trial(false);
    assert!(app.import_at("import-note").is_none());
    assert_eq!(app.read(|r| r.ink_light()), 1.0);
    app.import_trial(true);
    assert!(app.read(|r| r.ink_light()) < 1.0, "turning it on shows how things are");
    app.import_scanned(ScanReport { unchanged: 27, ..Default::default() });
    assert_eq!(app.read(|r| r.ink_light()), 1.0);
    app.keys("enter");
    assert_eq!(app.queued(), Some(("Alpha 1".into(), 0)));
}

#[gpui::test]
fn the_note_is_put_away_and_the_keyboard_goes_back(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.queued();
    app.import_trial(true);
    app.import_scanned(unplugged());
    let put_away = app.read(|r| r.scans.put_away_handle());
    app.focus(&put_away);
    app.tap("enter");
    app.frame();
    assert!(app.import_at("import-note").is_none());
    app.frame();
    assert!(app.on_covers());
    assert_eq!(app.queued(), None, "Enter was for the button");
}

#[gpui::test]
fn unread_songs_open_a_list_that_keeps_the_keyboard(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.import_trial(true);
    let failed = vec![("/nowhere/a/broken.mp3".into(), "tag parse error: failed to parse Mpeg file".into())];
    app.import_scanned(ScanReport { added: 3, failed, ..Default::default() });
    let see = app.import_at("import-unread").expect("the note leads there");
    app.click(see);
    app.frame();
    assert!(app.import_at("unread-sheet").is_some() && app.import_at("unread-0-0").is_some());
    let front = app.front();
    app.keys("right end home b");
    assert_eq!(app.front(), front);
    app.keys("escape");
    app.frame();
    assert!(app.import_at("unread-sheet").is_none());
    assert_eq!(app.front(), front);
}

#[gpui::test]
fn an_empty_window_shows_progress_and_then_the_first_records(cx: &mut TestAppContext) {
    let nothing = Arc::new(Snapshot::from_parts(vec![], vec![], vec![], 0));
    let mut app = start(cx, nothing, MotionPref::Full);
    app.import_trial(true);
    app.import_hears(LibraryEvent::ScanProgress(ScanProgress { done: 5, total: 27 }));
    assert!(app.import_at("import-notice").is_some() && app.import_at("import-record").is_some());
    app.import_hears(LibraryEvent::Snapshot(library(&TITLES[..2], 2, |_| None)));
    assert!(app.import_at("import-notice").is_none() && app.import_at("import-note").is_some());
    app.bring("Bravo");
    app.keys("enter");
    assert_eq!(app.queued(), Some(("Bravo 1".into(), 0)), "it plays while the rest is read");
    app.import_hears(LibraryEvent::ScanProgress(ScanProgress { done: 20, total: 27 }));
    assert_eq!(app.import_said(), Some(Note::Reading { done: 20, total: 27, ready: Some(2) }));
    app.import_hears(LibraryEvent::Snapshot(library(&TITLES, 3, |_| None)));
    assert_eq!(app.front(), "Bravo", "the others come in around it");
    assert_eq!(app.queued(), None);
}

#[gpui::test]
fn an_empty_folder_and_an_unopened_library_say_so_at_any_size(cx: &mut TestAppContext) {
    let nothing = Arc::new(Snapshot::from_parts(vec![], vec![], vec![], 0));
    let mut app = start(cx, nothing, MotionPref::Reduced);
    app.import_trial(true);
    app.import_hears(LibraryEvent::Error("cannot open library.db".into()));
    assert!(app.import_at("import-notice").is_some() && app.import_at("import-look").is_none());
    app.import_hears(LibraryEvent::Snapshot(Arc::new(Snapshot::from_parts(vec![], vec![], vec![], 1))));
    app.import_scanned(unplugged());
    for (w, h) in [(360.0, 700.0), (560.0, 620.0), (900.0, 560.0), (2560.0, 1440.0)] {
        app.cx.simulate_resize(size(px(w), px(h)));
        app.cx.run_until_parked();
        app.frame();
        let f = frame(w, h);
        let (x, y) = app.import_at("import-look").expect("it can look again");
        assert!(x > 0.0 && x < w && y < f.player_top, "{w} x {h}: {x} {y}");
    }
}

#[gpui::test]
fn a_new_record_develops_from_ink_to_colour(cx: &mut TestAppContext) {
    let key = CoverKey(7);
    let nothing = Arc::new(Snapshot::from_parts(vec![], vec![], vec![], 0));
    let mut app = start(cx, nothing, MotionPref::Full);
    app.import_trial(true);
    app.import_hears(LibraryEvent::ScanProgress(ScanProgress { done: 5, total: 27 }));
    app.import_hears(LibraryEvent::Snapshot(library(&TITLES[..2], 2, |t| (t == "Alpha").then_some(key))));
    let image = Arc::new(image::RgbaImage::from_pixel(64, 64, image::Rgba([200, 40, 40, 255])));
    app.import_hears(LibraryEvent::Cover { key, size: VariantSize::S256, image });
    let developing = |app: &mut App| app.read(|r| r.inking(Instant::now()));
    for _ in 0..50 {
        if developing(&mut app) {
            break;
        }
        app.frame();
    }
    assert!(developing(&mut app));
    std::thread::sleep(Duration::from_millis(900));
    app.frame();
    assert!(!developing(&mut app));
}
