//! The stack in a real (test) window: events go in where the platform's do.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, unbounded};
use gpui::{
    Entity, InputEvent, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ScrollDelta, ScrollEvent,
    AppContext as _, TestAppContext, TouchEvent, TouchPhase, VisualTestContext, point, px, size,
};
use phlow_audio::{AudioEvent, NullSink, PlaybackStatus, QueueKey, Sink};
use phlow_library::{
    AlbumId, ArtistId, AudioFormat, CoverKey, CoverRequest, LibraryConfig, LibraryEvent, RawAlbum, RawArtist, RawTrack, Snapshot,
    TrackId, VariantSize,
};
use phlow_theme::builtin_glass;

use super::hints::spot;
use super::overlays::RESIZE_SETTLE;
use super::player::Part;
use super::{PhlowRoot, RoomField, Tip};
use crate::bridge::UiEvent;
use crate::glass::{GlassKind, drop_shadows, inset_shadows, recipe};
use crate::header::{Control, Rect, header_layout};
use crate::ruler::LetterRow;
use crate::experiments::Experiments;
use crate::flat::Finish;
use crate::layout::frame;
use crate::light::Art;
use crate::player::SavedVolume;
use crate::settings::{Saved, SettingsCmd, SettingsInputs};
use crate::shell::{MotionPref, UiInputs};
use crate::stack::Sprite;
use crate::state::{SavedBrowse, ScopeOrigin};

mod albums;
mod artists;
mod controls;
mod discography;
mod experiments;
mod finish;
mod focus;
mod help;
mod import;
mod listening;
mod keys;
mod media;
mod motion;
mod navigation;
mod place;
mod playbar;
mod player;
mod queue;
mod queue_tools;
#[path = "listening/scene/tests.rs"]
mod scene;
mod search;
mod settings;
mod songs;
mod wall;

/// Whether the window has a region at its top that it is dragged by.
const MAC: bool = crate::layout::DRAG_HEIGHT > 0.0;

/// `titles` as albums of three songs each, in that order, without art.
fn library(titles: &[&str], generation: u64, cover: impl Fn(&str) -> Option<CoverKey>) -> Arc<Snapshot> {
    // Ten times an id has to fit, for the songs.
    let id = |t: &str| t.bytes().fold(7i64, |h, b| h.wrapping_mul(31).wrapping_add(b as i64)) & (i64::MAX >> 4);
    let artist = RawArtist { id: ArtistId(1), name: "Tester".into(), sort_name: "tester".into() };
    let albums = titles.iter().map(|t| RawAlbum {
        id: AlbumId(id(t)),
        title: (*t).into(),
        artist: ArtistId(1),
        year: None,
        cover: cover(t),
        palette: None,
    });
    let tracks = titles.iter().flat_map(|t| {
        (1..=3).map(move |n| RawTrack {
            id: TrackId(id(t) * 10 + n),
            path: std::path::Path::new("/nowhere/song.flac").into(),
            title: format!("{t} {n}").into(),
            artist: "Tester".into(),
            album: AlbumId(id(t)),
            track_no: Some(n as u32),
            disc_no: None,
            year: None,
            original_year: None,
            genre: None,
            duration_ms: 1000,
            format: AudioFormat::Flac,
        })
    });
    Arc::new(Snapshot::from_parts(tracks.collect(), albums.collect(), vec![artist], generation))
}

/// Albums as (title, artist, number of songs), without art.
fn records(albums: &[(&str, &str, usize)], generation: u64) -> Arc<Snapshot> {
    let undated: Vec<_> = albums.iter().map(|&(t, a, n)| (t, a, n, None)).collect();
    dated(&undated, generation)
}

/// The same with the year of each, which orders an artist's records.
fn dated(albums: &[(&str, &str, usize, Option<i32>)], generation: u64) -> Arc<Snapshot> {
    let id = |t: &str| t.bytes().fold(7i64, |h, b| h.wrapping_mul(31).wrapping_add(b as i64) % (1 << 40)).abs();
    let mut artists: Vec<RawArtist> = Vec::new();
    for (_, a, ..) in albums {
        if artists.iter().all(|r| &*r.name != *a) {
            artists.push(RawArtist { id: ArtistId(id(a)), name: (*a).into(), sort_name: a.to_lowercase().into() });
        }
    }
    // Albums of one name have ids of their own.
    let album_id = |i: usize| id(albums[i].0) + albums[..i].iter().filter(|a| a.0 == albums[i].0).count() as i64;
    let raw = albums.iter().enumerate().map(|(i, (t, a, _, year))| RawAlbum {
        id: AlbumId(album_id(i)),
        title: (*t).into(),
        artist: ArtistId(id(a)),
        year: *year,
        cover: None,
        palette: None,
    });
    let tracks = albums.iter().enumerate().flat_map(|(i, (t, a, songs, year))| {
        let album = album_id(i);
        (1..=*songs).map(move |n| RawTrack {
            id: TrackId(album * 1000 + n as i64),
            path: std::path::Path::new("/nowhere/song.flac").into(),
            title: format!("{t} {n}").into(),
            artist: (*a).into(),
            album: AlbumId(album),
            track_no: Some(n as u32),
            disc_no: None,
            year: *year,
            original_year: None,
            genre: None,
            duration_ms: 61_000,
            format: AudioFormat::Flac,
        })
    });
    Arc::new(Snapshot::from_parts(tracks.collect(), raw.collect(), artists, generation))
}

const TITLES: [&str; 9] = ["Alpha", "Bravo", "Charlie", "Delta", "Echo", "Foxtrot", "Golf", "Hotel", "India"];

thread_local! {
    /// What the next window that opens finds chosen.
    static TRIED: Cell<Experiments> = const { Cell::new(Experiments::none()) };
    static FINISH: Cell<Finish> = const { Cell::new(Finish::Glass) };
    /// The folders it is given on the command line.
    static GIVEN: Cell<Option<Vec<std::path::PathBuf>>> = const { Cell::new(None) };
    /// What it does at the end.
    static AT_QUIT: Cell<Option<Box<dyn FnOnce()>>> = const { Cell::new(None) };
    /// The window is made as the real one is, of `Paced`.
    static PACED: Cell<bool> = const { Cell::new(false) };
    /// The machine runs on its battery.
    static BATTERY: Cell<bool> = const { Cell::new(false) };
}

struct App<'a> {
    root: Entity<PhlowRoot>,
    cx: &'a mut VisualTestContext,
    audio: Receiver<AudioEvent>,
    /// What the app is asked to remember.
    volumes: Receiver<SavedVolume>,
    places: Receiver<SavedBrowse>,
    trials: Receiver<Experiments>,
    finishes: Receiver<Finish>,
    /// What the keeper of the settings is asked for.
    asked: Receiver<SettingsCmd>,
    _data: tempfile::TempDir,
}

/// Cancel the test scheduler's receiver before joining the bridge. Otherwise
/// the sender's last drop can wake the scheduler from the bridge thread.
fn shutdown_workers(root: &Entity<PhlowRoot>, cx: &mut VisualTestContext) {
    root.update(cx, |r, _| r._pump = gpui::Task::ready(()));
    cx.run_until_parked();
    root.update(cx, |r, _| r.shutdown());
}

/// GPUI can keep the test window alive after its last local handle. Stop the
/// real workers before the fixture's temporary files go away.
pub(super) fn close_test_window(root: &Entity<PhlowRoot>, cx: &mut VisualTestContext) {
    if !std::thread::panicking() {
        shutdown_workers(root, cx);
        cx.update(|window, _| window.remove_window());
    }
}

impl Drop for App<'_> {
    fn drop(&mut self) {
        close_test_window(&self.root, self.cx);
    }
}

/// A window of 840 x 1400 showing `snap`, with silent engines and no files.
fn open(cx: &mut TestAppContext, snap: Arc<Snapshot>) -> App<'_> {
    open_with(cx, snap, MotionPref::Full)
}

fn open_with(cx: &mut TestAppContext, snap: Arc<Snapshot>, motion: MotionPref) -> App<'_> {
    let mut app = start(cx, Arc::new(Snapshot::from_parts(vec![], vec![], vec![], 0)), motion);
    app.adopt(snap);
    app
}

/// A window on the library it finds at its start, `known`, before any event.
fn start(cx: &mut TestAppContext, known: Arc<Snapshot>, motion: MotionPref) -> App<'_> {
    start_at(cx, known, motion, SavedVolume::default())
}

fn start_at(cx: &mut TestAppContext, known: Arc<Snapshot>, motion: MotionPref, volume: SavedVolume) -> App<'_> {
    start_on(cx, known, motion, volume, Box::new(NullSink::new()))
}

/// A window whose last run was at `place`, before it has a library.
fn start_again(cx: &mut TestAppContext, place: SavedBrowse) -> App<'_> {
    let none = Arc::new(Snapshot::from_parts(vec![], vec![], vec![], 0));
    start_with(cx, none, MotionPref::Full, SavedVolume::default(), Some(place), Box::new(NullSink::new()))
}

fn start_on(
    cx: &mut TestAppContext,
    known: Arc<Snapshot>,
    motion: MotionPref,
    volume: SavedVolume,
    sink: Box<dyn Sink>,
) -> App<'_> {
    start_with(cx, known, motion, volume, None, sink)
}

fn start_with(
    cx: &mut TestAppContext,
    known: Arc<Snapshot>,
    motion: MotionPref,
    volume: SavedVolume,
    browse: Option<SavedBrowse>,
    sink: Box<dyn Sink>,
) -> App<'_> {
    let data = tempfile::tempdir().unwrap();
    let (library, _) =
        phlow_library::spawn(LibraryConfig { data_dir: data.path().to_path_buf(), roots: vec![] });
    let (audio, heard) = phlow_audio::spawn(sink, true);
    let (_, library_events) = unbounded::<LibraryEvent>();
    let (_, audio_events) = unbounded::<AudioEvent>();
    let (save_volume, volumes) = unbounded();
    let (save_browse, places) = unbounded();
    let (save_experiments, trials) = unbounded();
    let (save_finish, finishes) = unbounded();
    let (ask, asked) = unbounded();
    let (config, themes_dir) = (data.path().join("config.toml"), data.path().join("themes"));
    std::fs::write(&config, "").unwrap();
    std::fs::create_dir(&themes_dir).unwrap();
    let saved = Saved { motion, ..Saved::default() };
    let settings = SettingsInputs { config, themes_dir, ask, given: GIVEN.take(), ..SettingsInputs::alone(saved) };
    let inputs = UiInputs {
        library,
        library_events,
        audio,
        audio_events,
        settings,
        shared: Arc::new(RwLock::new(known)),
        viewport: (840.0, 1400.0),
        roots: vec![],
        theme: Arc::new(builtin_glass()),
        motion,
        portal: crossbeam_channel::never(),
        on_battery: || BATTERY.get(),
        media: crossbeam_channel::never(),
        volume,
        save_volume,
        browse,
        save_browse,
        experiments: TRIED.take(),
        save_experiments,
        finish: FINISH.take(),
        save_finish,
        at_quit: AT_QUIT.take(),
        started: Instant::now(),
        pose: None,
        bench: None,
    };
    cx.update(|cx| cx.bind_keys(crate::shell::key_bindings()));
    let (root, cx) = if PACED.take() {
        let (paced, cx) = cx.add_window_view(|window, cx| {
            let root = cx.new(|cx| PhlowRoot::new(window, cx, inputs));
            super::paced::Paced::new(root, cx)
        });
        (paced.read_with(cx, |paced, _| paced.root.clone()), cx)
    } else {
        cx.add_window_view(|window, cx| PhlowRoot::new(window, cx, inputs))
    };
    cx.simulate_resize(size(px(840.0), px(1400.0)));
    App { root, cx, audio: heard, volumes, places, trials, finishes, asked, _data: data }
}

impl App<'_> {
    fn quit(&mut self) {
        shutdown_workers(&self.root, self.cx);
    }

    fn close(self) {
        drop(self);
    }

    fn adopt(&mut self, snap: Arc<Snapshot>) {
        self.root.update(self.cx, |r, cx| {
            r.set_snapshot(snap, Instant::now(), cx);
            cx.notify();
        });
        self.cx.run_until_parked();
    }

    fn frame(&mut self) {
        self.cx.update(|window, cx| window.simulate_next_frame(cx));
        self.cx.run_until_parked();
    }

    /// Draws frames until the stack and the song list rest.
    fn settle(&mut self) {
        for _ in 0..400 {
            self.frame();
            if self.read(|r| r.stack.at_rest() && !r.inlay.scroll.is_moving()) {
                return;
            }
            std::thread::sleep(Duration::from_millis(4));
        }
        panic!("the stack never rested");
    }

    fn read<R>(&mut self, f: impl FnOnce(&PhlowRoot) -> R) -> R {
        self.root.read_with(self.cx, |r, _| f(r))
    }

    /// Title of the visible record.
    fn front(&mut self) -> String {
        self.read(|r| r.snap.albums[r.browse.front(&r.snap).unwrap() as usize].title.to_string())
    }

    fn press(&mut self, x: f32, y: f32) {
        self.cx.simulate_mouse_down(point(px(x), px(y)), MouseButton::Left, Modifiers::default());
    }

    fn release(&mut self, x: f32, y: f32) {
        self.cx.simulate_mouse_up(point(px(x), px(y)), MouseButton::Left, Modifiers::default());
    }

    fn drag(&mut self, x: f32, y: f32) {
        self.cx.simulate_mouse_move(point(px(x), px(y)), MouseButton::Left, Modifiers::default());
    }

    fn scroll(&mut self, y: f32, delta: ScrollDelta, modifiers: Modifiers) {
        self.cx.simulate_event(scrolled(y, delta, modifiers));
    }

    /// `before`, the arrival of `snap` and `after`, with no frame in between.
    fn adopt_between(&mut self, before: &[gpui::PlatformInput], snap: Arc<Snapshot>, after: &[gpui::PlatformInput]) {
        let root = self.root.clone();
        self.cx.update(|window, cx| {
            for e in before {
                window.dispatch_event(e.clone(), cx);
            }
            root.update(cx, |r, cx| {
                r.set_snapshot(snap, Instant::now(), cx);
                cx.notify();
            });
            for e in after {
                window.dispatch_event(e.clone(), cx);
            }
        });
        self.cx.run_until_parked();
    }

    /// Delivers a playback status as the bridge does.
    fn status(&mut self, track: Option<TrackId>, position_ms: u64) {
        self.playback(track, true, position_ms);
    }

    fn playback(&mut self, track: Option<TrackId>, playing: bool, position_ms: u64) {
        let e = AudioEvent::Status(PlaybackStatus {
            key: track.map(|t| QueueKey(t.0 as u64)),
            track,
            playing,
            position_ms,
            at: Instant::now(),
            duration_ms: 3_600_000,
            end_ms: None,
            volume: 1.0,
            muted: true,
            delay: Duration::ZERO,
        });
        self.root.update(self.cx, |r, cx| {
            r.inbox.lock().unwrap().push(UiEvent::Audio(e));
            r.drain(cx);
        });
        self.cx.run_until_parked();
    }

    /// The newest queue and its cursor, if one was sent since the last call.
    fn queue(&mut self) -> Option<(Vec<String>, usize)> {
        let mut last = None;
        while let Ok(e) = self.audio.recv_timeout(Duration::from_millis(60)) {
            if let AudioEvent::Queue { items, cursor } = e
                && let Some(at) = cursor
            {
                last = Some((items.iter().map(|i| i.track).collect::<Vec<_>>(), at));
            }
        }
        let (tracks, at) = last?;
        let title = |r: &PhlowRoot, t: TrackId| r.snap.tracks[r.snap.track_by_id(t).unwrap() as usize].title.to_string();
        Some((self.read(|r| tracks.iter().map(|t| title(r, *t)).collect()), at))
    }

    /// First song title and the starting position of the newest queue, if one
    /// was sent since the last call.
    fn queued(&mut self) -> Option<(String, usize)> {
        let (titles, at) = self.queue()?;
        Some((titles.into_iter().next()?, at))
    }

    fn click(&mut self, (x, y): (f32, f32)) {
        self.press(x, y);
        self.release(x, y);
    }

    /// A finger that comes down and goes up again.
    fn finger(&mut self, (x, y): (f32, f32)) {
        for phase in [TouchPhase::Started, TouchPhase::Ended] {
            self.cx.simulate_event(TouchEvent { phase, position: point(px(x), px(y)), ..Default::default() });
        }
    }

    /// Gives `handle` the keyboard, in a window that has it.
    fn focus(&mut self, handle: &gpui::FocusHandle) {
        self.cx.update(|window, _| window.activate_window());
        self.cx.run_until_parked();
        self.cx.update(|window, cx| window.focus(handle, cx));
        self.cx.run_until_parked();
    }

    /// Goes to the record called `title`.
    fn bring(&mut self, title: &str) {
        self.cx.simulate_keystrokes("home");
        self.settle();
        while self.front() != title {
            self.cx.simulate_keystrokes("right");
            self.settle();
        }
    }

    /// A key going down and up again, which is what presses a button.
    fn tap(&mut self, key: &str) {
        self.cx.simulate_keystrokes(key);
        let keystroke = gpui::Keystroke { key: key.into(), ..Default::default() };
        self.cx.simulate_event(gpui::KeyUpEvent { keystroke });
        self.cx.run_until_parked();
    }

    /// Whether the covers have the keyboard.
    fn on_covers(&mut self) -> bool {
        let rail = self.read(|r| r.rail_focus.clone());
        self.cx.update(|window, _| rail.is_focused(window))
    }

    /// The song with keyboard focus in the list, if the list has it.
    fn focused_song(&mut self) -> Option<usize> {
        let (list, row) = self.read(|r| (r.inlay.focus.clone(), r.browse.song_focus));
        self.cx.update(|window, _| list.is_focused(window)).then_some(row).flatten()
    }
}

const MIDDLE: f32 = 286.0;

fn scrolled(y: f32, delta: ScrollDelta, modifiers: Modifiers) -> ScrollEvent {
    ScrollEvent {
        position: point(px(420.0), px(y)),
        delta,
        modifiers,
        touch_phase: TouchPhase::Moved,
        source: Default::default(),
    }
}

/// The left button going down, or up, on the middle of the rail.
fn button(x: f32, down: bool) -> gpui::PlatformInput {
    let (button, position, modifiers) = (MouseButton::Left, point(px(x), px(MIDDLE)), Modifiers::default());
    if down {
        MouseDownEvent { button, position, modifiers, click_count: 1, first_mouse: false }.to_platform_input()
    } else {
        MouseUpEvent { button, position, modifiers, click_count: 1 }.to_platform_input()
    }
}

fn notch(n: f32) -> ScrollDelta {
    ScrollDelta::Lines(point(0.0, -3.0 * n))
}

#[gpui::test]
fn the_wheel_moves_the_stack_and_the_browse_state_follows(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    let start = app.read(|r| r.stack.nearest().unwrap());
    assert_eq!(app.front(), TITLES[start]);
    app.scroll(MIDDLE, notch(1.0), Modifiers::default());
    app.settle();
    assert_eq!(app.front(), TITLES[start + 1]);
    assert_eq!(app.read(|r| r.browse.album_target as usize), start + 1);
    // Ctrl is for something else, and below the rail is the song list.
    app.scroll(MIDDLE, notch(1.0), Modifiers::control());
    app.scroll(900.0, notch(1.0), Modifiers::default());
    app.settle();
    assert_eq!(app.front(), TITLES[start + 1]);
}

#[gpui::test]
fn reduced_motion_arrives_at_once_and_only_fades(cx: &mut TestAppContext) {
    let mut app = open_with(cx, library(&TITLES, 1, |_| None), MotionPref::Reduced);
    let start = app.read(|r| r.stack.nearest().unwrap());
    app.cx.simulate_keystrokes("right");
    assert_eq!(app.front(), TITLES[start + 1], "there in the next frame");
    assert_eq!(app.read(|r| r.stack.pos()), (start + 1) as f64);
    assert!(app.read(|r| r.stack.ghost(Instant::now()).is_some()), "the old pose is still under it");
    std::thread::sleep(Duration::from_millis(105));
    app.frame();
    assert!(app.read(|r| r.stack.at_rest()));
}

#[gpui::test]
fn a_tap_on_the_front_plays_it_from_the_first_song(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    let front = app.front();
    assert_eq!(app.queued(), Some((format!("{front} 1"), 1)), "the opening cue");
    assert!(!app.read(|r| r.browse.explicit_playback()));
    app.press(420.0, MIDDLE);
    app.release(421.0, MIDDLE);
    assert_eq!(app.queued(), Some((format!("{front} 1"), 0)));
    assert!(app.read(|r| r.browse.explicit_playback()));

    // A neighbour comes to the front first.
    app.press(660.0, MIDDLE);
    app.release(660.0, MIDDLE);
    app.settle();
    assert_ne!(app.front(), front);
    assert_eq!(app.queued(), None);
}

#[gpui::test]
fn an_interrupted_flight_does_not_play(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    let _ = app.queued();
    // The glass is baked on this thread here. In the middle of the flight that
    // would take the stack past the place this is about.
    std::thread::sleep(RESIZE_SETTLE);
    app.frame();
    app.scroll(MIDDLE, notch(1.0), Modifiers::default());
    for _ in 0..30 {
        std::thread::sleep(Duration::from_millis(4));
        app.frame();
        let pos = app.read(|r| r.stack.pos());
        if (pos - pos.round()).abs() > 0.25 {
            break;
        }
    }
    app.press(420.0, MIDDLE);
    app.release(420.0, MIDDLE);
    app.settle();
    assert_eq!(app.queued(), None);
}

#[gpui::test]
fn a_release_outside_the_rail_ends_the_drag(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    let _ = app.queued();
    let start = app.read(|r| r.stack.nearest().unwrap());
    app.press(420.0, MIDDLE);
    app.drag(300.0, 700.0);
    app.drag(220.0, 1200.0);
    assert!(app.read(|r| r.stack.dragging()), "moves count below the rail");
    app.release(220.0, 1200.0);
    assert!(!app.read(|r| r.stack.pressed()));
    app.settle();
    assert!(app.read(|r| r.stack.nearest().unwrap()) > start);
    assert_eq!(app.queued(), None);

    // A press on a record whose release never arrives ends with the next move.
    app.press(420.0, MIDDLE);
    app.cx.simulate_event(MouseMoveEvent {
        position: point(px(430.0), px(MIDDLE)),
        pressed_button: None,
        modifiers: Modifiers::default(),
    });
    assert!(!app.read(|r| r.stack.pressed()));
    app.cx.simulate_event(MouseUpEvent {
        button: MouseButton::Left,
        position: point(px(420.0), px(MIDDLE)),
        modifiers: Modifiers::default(),
        click_count: 1,
    });
    assert_eq!(app.queued(), None);
}

#[gpui::test]
fn losing_the_window_drops_the_press(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    let _ = app.queued();
    app.cx.update(|window, _| window.activate_window());
    app.cx.run_until_parked();
    app.press(420.0, MIDDLE);
    assert!(app.read(|r| r.stack.pressed()));
    app.cx.deactivate_window();
    assert!(!app.read(|r| r.stack.pressed()));
    app.release(420.0, MIDDLE);
    assert_eq!(app.queued(), None);
}

#[gpui::test]
fn keys_browse_jump_and_play(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    let _ = app.queued();
    app.cx.simulate_keystrokes("home");
    app.settle();
    assert_eq!(app.front(), "Alpha");
    app.cx.simulate_keystrokes("right");
    app.settle();
    assert_eq!(app.front(), "Bravo");
    app.cx.simulate_keystrokes("end");
    app.settle();
    assert_eq!(app.front(), "India");
    app.cx.simulate_keystrokes("g");
    app.settle();
    assert_eq!(app.front(), "Golf");
    // `f` opens Listening one day; it must not trap the keys before that.
    std::thread::sleep(Duration::from_millis(1010));
    app.cx.simulate_keystrokes("f q m right");
    app.settle();
    assert_eq!(app.front(), "Hotel");
    app.cx.simulate_keystrokes("enter");
    assert_eq!(app.queued(), Some(("Hotel 1".into(), 0)));

    // Enter belongs to a focused button.
    let albums = app.read(|r| r.handle(Tip::Header(Control::Albums)));
    app.cx.update(|window, cx| window.focus(&albums, cx));
    app.cx.simulate_keystrokes("enter");
    assert_eq!(app.queued(), None);
}

#[gpui::test]
fn the_same_record_stays_in_front_when_the_library_changes(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.cx.simulate_keystrokes("home right right");
    app.settle();
    assert_eq!(app.front(), "Charlie");
    app.press(420.0, MIDDLE);
    let more = ["Aardvark", "Alpha", "Bravo", "Bronze", "Charlie", "Delta"];
    app.adopt(library(&more, 2, |_| None));
    assert_eq!(app.front(), "Charlie");
    assert_eq!(app.read(|r| (r.stack.nearest(), r.stack.pressed())), (Some(4), false));
    // The front record itself goes: something else is in front, safely.
    app.adopt(library(&["Alpha", "Zulu"], 3, |_| None));
    app.settle();
    let front = app.front();
    assert!(front == "Alpha" || front == "Zulu");
    app.adopt(library(&[], 4, |_| None));
    assert_eq!(app.read(|r| r.stack.nearest()), None);
}

/// [`TITLES`] with one more album before them all.
const MORE: [&str; 10] =
    ["Aardvark", "Alpha", "Bravo", "Charlie", "Delta", "Echo", "Foxtrot", "Golf", "Hotel", "India"];

#[gpui::test]
fn a_tap_that_meets_a_library_change_plays_nothing(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.cx.simulate_keystrokes("home right right");
    app.settle();
    let _ = app.queued();
    // Pressed before the change, released after it.
    app.press(420.0, MIDDLE);
    app.adopt_between(&[], library(&MORE, 2, |_| None), &[button(420.0, false)]);
    assert_eq!(app.queued(), None);
    app.settle();
    assert_eq!(app.front(), "Charlie");
    // A whole tap on the neighbour, on covers painted before the change.
    app.adopt_between(&[], library(&TITLES, 3, |_| None), &[button(180.0, true), button(180.0, false)]);
    assert_eq!(app.queued(), None);
    app.settle();
    assert_eq!(app.front(), "Charlie");
    // And the next tap works again.
    app.press(420.0, MIDDLE);
    app.release(420.0, MIDDLE);
    assert_eq!(app.queued(), Some(("Charlie 1".into(), 0)));
}

#[gpui::test]
fn a_notch_that_meets_a_library_change_is_not_lost(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.cx.simulate_keystrokes("home right right");
    app.settle();
    let notch = scrolled(MIDDLE, notch(1.0), Modifiers::default()).to_platform_input();
    app.adopt_between(&[], library(&MORE, 2, |_| None), std::slice::from_ref(&notch));
    app.settle();
    assert_eq!(app.front(), "Delta", "turned after the change");
    app.adopt_between(&[notch], library(&TITLES, 3, |_| None), &[]);
    app.settle();
    assert_eq!(app.front(), "Echo", "turned before the change");
}

#[gpui::test]
fn a_new_song_asks_for_its_cover_and_a_small_step_of_it_wakes_nothing(cx: &mut TestAppContext) {
    let key = |t: &str| Some(CoverKey(t.as_bytes()[0] as u128));
    let mut app = open(cx, library(&TITLES, 1, key));
    // Alpha is too far behind the last record to be fetched for the stack.
    app.cx.simulate_keystrokes("end");
    app.settle();
    let thumb = CoverRequest { key: key("Alpha").unwrap(), size: VariantSize::S128 };
    assert!(!app.read(|r| r.covers.queued().contains(&thumb)));

    let woken = Rc::new(Cell::new(0));
    let count = woken.clone();
    let root = app.root.clone();
    app.cx.update(|_, cx| cx.observe(&root, move |_, _| count.set(count.get() + 1)).detach());
    let song = app.read(|r| r.snap.tracks.iter().find(|t| &*t.title == "Alpha 1").unwrap().id);
    app.status(Some(song), 0);
    assert_eq!(woken.get(), 1);
    assert!(app.read(|r| r.covers.queued().contains(&thumb)), "asked for while nothing else moves");
    for ms in [100, 200, 300] {
        app.status(Some(song), ms);
    }
    assert_eq!(woken.get(), 1, "a pixel of the bar takes seconds");
    app.status(None, 0);
    assert_eq!(woken.get(), 2);
    assert!(!app.read(|r| r.covers.queued().contains(&thumb)), "nor is it wanted once the song is gone");
}

/// GPUI takes a Gaussian's sigma where CSS takes twice that.
#[test]
fn glass_shadows_blur_half_as_far_as_their_css_radius() {
    let theme = builtin_glass();
    let sigmas = |s: &[gpui::BoxShadow]| s.iter().map(|s| f32::from(s.blur_radius)).collect::<Vec<_>>();
    let outer = drop_shadows(GlassKind::Header, recipe(&theme, GlassKind::Header));
    assert_eq!(sigmas(&outer), [0.0, 11.0]);
    assert_eq!((f32::from(outer[1].offset.y), f32::from(outer[1].spread_radius)), (8.0, -6.0));
    let inner = inset_shadows(GlassKind::Header);
    assert_eq!(sigmas(&inner), [2.5, 3.0, 1.0, 1.0]);
    assert_eq!(f32::from(inner[2].spread_radius), -2.0);
    assert_eq!(sigmas(&super::header_button::pressed_shadows()), [0.5, 0.5, 2.0]);

    for (kind, drop, inner) in [
        (GlassKind::Caption, 10.0, vec![2.5, 3.0, 1.0, 1.0]),
        (GlassKind::Player, 18.0, vec![3.0, 1.5, 1.5, 1.5]),
        (GlassKind::Results, 28.0, vec![2.0]),
        (GlassKind::Sheet, 28.0, vec![2.0]),
    ] {
        assert_eq!(sigmas(&drop_shadows(kind, recipe(&theme, kind))), [0.0, drop], "{kind:?}");
        assert_eq!(sigmas(&inset_shadows(kind)), inner, "{kind:?}");
    }
    // `0 4px 12px` around a hint.
    let hint = crate::tooltip::shadows();
    assert_eq!((sigmas(&hint), f32::from(hint[1].offset.y)), (vec![0.0, 6.0], 4.0));
}

/// Hints stand clear of the whole caption and the whole index, over the middle
/// of what they name.
#[test]
fn hints_of_the_caption_and_the_letters_stand_above_their_block() {
    let bubble = (180.0, 34.0);
    for (w, h) in [(840.0, 1400.0), (420.0, 880.0), (1600.0, 1000.0)] {
        let f = frame(w, h);
        let c = crate::caption::caption_layout(&f);
        for (tip, x) in [(Tip::Artist, c.artist_button.0), (Tip::Append, c.append_button.0)] {
            let at = Rect { x, y: c.artist_button.1, w: 38.0, h: 38.0 };
            let (left, top) = spot(tip, at, bubble, &f, true);
            assert_eq!(top, f.cap_top - 42.0, "{tip:?} at {w}");
            let centred = x + 19.0 - 90.0;
            assert_eq!(left, centred.clamp(12.0, w - 192.0), "{tip:?} at {w}");
        }
        for (tip, y) in [(Tip::Title, f.cap_top), (Tip::ArtistLine, f.cap_top + f.title_line)] {
            let at = Rect { x: c.text_left, y, w: c.text_width, h: 22.0 };
            assert_eq!(spot(tip, at, (300.0, 52.0), &f, true), (w / 2.0 - 150.0, f.cap_top - 60.0), "{tip:?} at {w}");
        }
        for tip in [Tip::Letter(3), Tip::Earlier, Tip::Later] {
            let at = Rect { x: 200.0, y: f.index_top + 22.0, w: 40.0, h: 30.0 };
            assert_eq!(spot(tip, at, bubble, &f, true), (130.0, f.index_top - 42.0), "{tip:?} at {w}");
        }
        // Not past the window's edge.
        let at = Rect { x: w - 30.0, y: f.index_top + 22.0, w: 20.0, h: 30.0 };
        assert_eq!(spot(Tip::Later, at, bubble, &f, true).0, w - 192.0);
    }
}

/// The digits of a rail take the place of the letters, whole: half a row of
/// letters showing over or under them reads as a fault.
#[test]
fn hints_of_the_rails_cover_the_letters_and_nothing_beside_them() {
    let bubble = (120.0, 34.0);
    for (w, h) in [(840.0, 1400.0), (420.0, 880.0), (370.0, 880.0), (1600.0, 1000.0)] {
        let f = frame(w, h);
        let at = Rect { x: w / 2.0, y: f.player_top + 50.0, w: 0.0, h: 24.0 };
        for part in [Part::Seek, Part::Volume] {
            let (left, top) = spot(Tip::Deck(part), at, bubble, &f, true);
            assert_eq!((left, top), (w / 2.0 - 60.0, f.index_top + 22.0), "{part:?} at {w}");
            assert!(top + 34.0 >= f.index_top + 52.0 && top + 34.0 <= f.player_top, "{part:?} at {w}");
            // One record alone has no index.
            assert_eq!(spot(Tip::Deck(part), at, bubble, &f, false).1, f.player_top - 42.0, "{part:?} at {w}");
        }
        assert_eq!(spot(Tip::Deck(Part::Play), at, bubble, &f, true).1, f.player_top - 42.0, "at {w}");
    }
}

#[gpui::test]
fn the_glass_and_the_room_are_charged_to_the_frame_that_first_paints_them(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    std::thread::sleep(RESIZE_SETTLE);
    app.settle();
    assert!(app.read(|r| r.overlays.images().count()) > 1);
    app.frame();
    assert_eq!(app.read(|r| r.covers.uploads()), 0, "nothing is new");

    // A new theme bakes the header's faces again; each lands with a frame.
    let frames = Rc::new(Cell::new(0));
    let count = frames.clone();
    let root = app.root.clone();
    app.cx.update(|_, cx| cx.observe(&root, move |_, _| count.set(count.get() + 1)).detach());
    app.root.update(app.cx, |r, cx| {
        r.set_theme(Arc::new(builtin_glass()), Instant::now());
        cx.notify();
    });
    let (mut seen, mut charged) = (frames.get(), 0);
    while app.cx.executor().tick() {
        if frames.get() != seen {
            seen = frames.get();
            charged += app.read(|r| r.covers.uploads());
        }
    }
    let glass: usize = app.read(|r| r.overlays.images().map(|i| i.bytes()).sum());
    assert!(glass > 0);
    assert_eq!(charged, glass);

    // The room's field waits for its turn, and is charged when it shows.
    let a = Art { key: CoverKey(999), bg: [9, 9, 9], light: false, tinge: None };
    app.root.update(app.cx, |r, cx| {
        let _ = r.room.select(Some(a), RoomField::Flat, Instant::now());
        cx.notify();
    });
    app.cx.run_until_parked();
    let blue = Arc::new(image::RgbaImage::from_pixel(256, 256, image::Rgba([10, 10, 200, 255])));
    app.root.update(app.cx, |r, cx| r.cover_arrived(a.key, VariantSize::S256, blue, cx));
    // A frame may follow at once, so every step is read: it draws one at most.
    let mut charged = app.read(|r| r.covers.uploads());
    for _ in 0..200 {
        while app.cx.executor().tick() {
            charged = charged.max(app.read(|r| r.covers.uploads()));
        }
        if charged > 0 {
            break;
        }
        // A timer wakes the window when the field's turn has come.
        std::thread::sleep(Duration::from_millis(4));
        app.cx.executor().advance_clock(Duration::from_millis(4));
        // That may have drawn the frame in question, and the next one follows.
        charged = charged.max(app.read(|r| r.covers.uploads()));
        app.cx.update(|window, cx| window.simulate_next_frame(cx));
        charged = charged.max(app.read(|r| r.covers.uploads()));
    }
    let field: usize = app.read(|r| r.room_images.iter().map(|i| if i.shaded_painted { i.shaded.as_ref().unwrap().bytes() } else { i.image.bytes() }).sum());
    assert!(field > 0);
    assert_eq!(charged, field);
    app.frame();
    assert_eq!(app.read(|r| r.covers.uploads()), 0, "once");

    // So is the shadow of the sleeves, which is made anew for each size of them.
    app.root.update(app.cx, |r, cx| {
        r.sleeve_shadow = Default::default();
        cx.notify();
    });
    let mut charged = 0;
    while app.cx.executor().tick() {
        charged = charged.max(app.read(|r| r.covers.uploads()));
    }
    let shadow = app.read(|r| r.sleeve_shadow.bytes());
    assert!(shadow > 0);
    assert_eq!(charged, shadow);
}

#[gpui::test]
fn records_without_art_wait_for_nothing(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.settle();
    assert!(app.read(|r| r.covers.settled() && r.covers.cpu_bytes() == 0));
    assert!(app.read(|r| r.room.waiting().is_none()));
}

#[gpui::test]
fn one_batch_serves_the_stack_and_the_room_and_a_failure_settles(cx: &mut TestAppContext) {
    let key = |t: &str| Some(CoverKey(t.len() as u128 * 1000 + t.as_bytes()[0] as u128));
    let mut app = open(cx, library(&TITLES, 1, key));
    let front = app.front();
    let wanted = key(&front).unwrap();
    assert_eq!(app.read(|r| r.room.waiting()), Some(wanted));
    assert!(!app.read(|r| r.covers.settled()));

    // The front cover arrives: the stack shows it and the room bakes from it.
    let red = Arc::new(image::RgbaImage::from_pixel(256, 256, image::Rgba([200, 10, 10, 255])));
    app.root.update(app.cx, |r, cx| r.cover_arrived(wanted, VariantSize::S256, red, cx));
    app.cx.run_until_parked();
    app.frame();
    assert!(app.read(|r| r.covers.has(wanted, VariantSize::S256)));
    assert_eq!(app.read(|r| r.room_images.len()), 1, "the field was baked from the same cover");
    assert!(app.read(|r| r.covers.texture_bytes()) > 256 * 256 * 4, "face, side face and reflection");

    // Moving to a record already held feeds the room without another request.
    app.cx.simulate_keystrokes("right");
    app.settle();
    let next = key(&app.front()).unwrap();
    app.root.update(app.cx, |r, cx| {
        for t in TITLES {
            for size in [VariantSize::S256, VariantSize::S512] {
                let k = key(t).unwrap();
                if k != wanted {
                    r.cover_failed(k, size, cx);
                }
            }
        }
        r.cover_failed(wanted, VariantSize::S512, cx);
    });
    app.cx.run_until_parked();
    app.frame();
    assert!(app.read(|r| r.covers.is_missing(next)));
    assert!(app.read(|r| r.covers.settled()), "failed covers leave nothing pending");
    assert_eq!(app.read(|r| r.room.waiting()), None);
}

/// The re-review's case in the window: the room waits for a cover the stack
/// has no use for, and the stack replaces the batch before it is answered.
#[gpui::test]
fn the_rooms_cover_stays_in_every_batch_until_its_field_arrives(cx: &mut TestAppContext) {
    let key = |t: &str| Some(CoverKey(t.as_bytes()[0] as u128));
    let mut app = open(cx, library(&TITLES, 1, key));
    let a = Art { key: CoverKey(999), bg: [9, 9, 9], light: false, tinge: None };
    let wanted = CoverRequest { key: a.key, size: VariantSize::S256 };
    app.root.update(app.cx, |r, cx| {
        let _ = r.room.select(Some(a), RoomField::Flat, Instant::now());
        cx.notify();
    });
    app.cx.run_until_parked();
    let first = app.read(|r| r.covers.queued().to_vec());
    assert!(first.contains(&wanted));
    // A narrow window needs no large faces: a new batch replaces this one.
    app.cx.simulate_scale_factor_change(1.0);
    app.cx.simulate_resize(size(px(330.0), px(500.0)));
    app.cx.run_until_parked();
    let second = app.read(|r| r.covers.queued().to_vec());
    assert_ne!(first, second);
    assert!(second.contains(&wanted), "{second:?}");

    let blue = Arc::new(image::RgbaImage::from_pixel(256, 256, image::Rgba([10, 10, 200, 255])));
    app.root.update(app.cx, |r, cx| r.cover_arrived(a.key, VariantSize::S256, blue, cx));
    app.cx.run_until_parked();
    assert!(app.read(|r| r.room_images.iter().any(|i| i.key == a.into())), "A's field arrived");
    assert_eq!(app.read(|r| r.room.waiting()), None);
}

// ---------------------------------------------------------------- caption and songs

/// Centres of the faces on the 504 px caption row at 840 x 1400.
/// The Mac window reserves an extra 20 points above the cover at this size.
const CAPTION_Y: f32 = if MAC { 547.0 } else { 527.0 };
const PERSON: (f32, f32) = (187.0, CAPTION_Y);
const APPEND: (f32, f32) = (653.0, CAPTION_Y);

/// Middle of the song in row `n` of the list at 840 x 1400.
fn song(n: usize) -> (f32, f32) {
    let f = frame(840.0, 1400.0);
    (420.0, f.song_top + f.row * (n as f32 + 0.5))
}

#[gpui::test]
fn the_caption_buttons_stay_at_the_edges_of_the_caption_whatever_the_title(cx: &mut TestAppContext) {
    let wide = "W".repeat(90);
    let korean = "\u{d53c} \u{b540} \u{b208}\u{bb3c} ".repeat(20);
    let marks = "o\u{302}\u{323}".repeat(60);
    let arabic = "\u{633}\u{644}\u{627}\u{645} ".repeat(30);
    let breaks = "One line\nand another\r\nand one more that goes on and on for a while";
    let titles = ["Short", wide.as_str(), korean.as_str(), marks.as_str(), arabic.as_str(), breaks];
    let albums: Vec<(&str, &str, usize)> = titles.iter().map(|t| (*t, *t, 2)).collect();
    let mut app = open(cx, records(&albums, 1));
    let _ = app.queue();
    app.cx.simulate_keystrokes("home");
    for _ in titles {
        app.settle();
        let front = app.front();
        let (title, artist) = app.read(|r| r.caption.widths());
        assert!(title <= 408.0 && artist <= 408.0, "{title} and {artist} for {front}");
        assert_eq!(app.read(|r| r.caption.cut()), (front != "Short", front != "Short"));
        // The 44 px around each face, and not a pixel more.
        for (dx, dy, hit) in [
            (-21.5, -21.5, true),
            (21.5, 21.5, true),
            (-23.0, 0.0, false),
            (0.0, -24.0, false),
            (23.5, 0.0, false),
        ] {
            let (x, y) = (APPEND.0 + dx, APPEND.1 + dy);
            app.click((x, y));
            assert_eq!(app.queue().is_some(), hit, "{x},{y} for {front}");
        }
        app.cx.simulate_keystrokes("right");
    }
}

#[gpui::test]
fn the_person_shows_the_artists_records_and_the_stack_icon_puts_them_all_back(cx: &mut TestAppContext) {
    let all = [("Alpha", "Ann", 3), ("Bravo", "Bob", 3), ("Charlie", "Ann", 3), ("Delta", "Dee", 3), ("Echo", "Ann", 3)];
    let mut app = open(cx, records(&all, 1));
    app.bring("Charlie");
    let order = |r: &PhlowRoot| r.browse.order(&r.snap).len();
    app.click(PERSON);
    assert_eq!(app.read(order), 3);
    assert_eq!(app.front(), "Charlie");
    assert_eq!(app.read(|r| (r.stack.pos(), r.stack.len(), r.browse.scope_origin)), (1.0, 3, ScopeOrigin::Albums));
    // Another of the artist's records, then back to all of them around it.
    app.cx.simulate_keystrokes("right");
    app.settle();
    assert_eq!(app.front(), "Echo");
    app.click(PERSON);
    assert_eq!(app.front(), "Echo");
    assert_eq!(app.read(|r| (r.stack.pos(), r.stack.len())), (4.0, 5));

    // Back in the header and Escape leave the scope as well.
    app.click(PERSON);
    assert_eq!(app.read(order), 3);
    app.cx.simulate_keystrokes("escape");
    assert_eq!((app.read(order), app.front()), (5, "Echo".into()));
    app.click(PERSON);
    let back = header_layout(&frame(840.0, 1400.0), true).controls[0].1;
    app.click((back.x + back.w / 2.0, back.y + back.h / 2.0));
    assert_eq!((app.read(order), app.front()), (5, "Echo".into()));
}

#[gpui::test]
fn append_adds_the_whole_album_once_and_says_so_for_a_moment(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.bring("Bravo");
    app.click(song(1));
    assert_eq!(app.queue(), Some((vec!["Bravo 1".into(), "Bravo 2".into(), "Bravo 3".into()], 1)));
    app.bring("Delta");
    app.click(APPEND);
    assert!(app.read(|r| r.caption.added(r.front_id(), Instant::now())));
    let both: Vec<String> = ["Bravo", "Delta"].iter().flat_map(|t| (1..=3).map(move |n| format!("{t} {n}"))).collect();
    assert_eq!(app.queue(), Some((both, 1)), "in album order, after what was there, the cursor where it was");

    // Another record was not added, and the check goes by itself.
    app.cx.simulate_keystrokes("right");
    app.settle();
    assert!(!app.read(|r| r.caption.added(r.front_id(), Instant::now())));
    app.click(APPEND);
    std::thread::sleep(Duration::from_millis(500));
    app.click(APPEND);
    std::thread::sleep(Duration::from_millis(500));
    assert!(app.read(|r| r.caption.added(r.front_id(), Instant::now())), "the second press starts its own 900 ms");
    std::thread::sleep(Duration::from_millis(420));
    assert!(!app.read(|r| r.caption.added(r.front_id(), Instant::now())));
}

#[gpui::test]
fn an_opening_cue_never_replaces_what_the_user_appended(cx: &mut TestAppContext) {
    // The library of the last run is on screen before the engine's first event.
    let mut app = start(cx, library(&TITLES, 1, |_| None), MotionPref::Full);
    app.frame();
    let front = app.front();
    app.click(APPEND);
    let appended: Vec<String> = (1..=3).map(|n| format!("{front} {n}")).collect();
    assert_eq!(app.queue(), Some((appended, 0)));
    app.adopt(library(&MORE, 2, |_| None));
    assert_eq!(app.queue(), None, "the snapshot's opening cue would replace it");
    // What comes next still goes after it.
    app.bring("Delta");
    app.click(APPEND);
    let (titles, at) = app.queue().unwrap();
    assert_eq!((titles.len(), titles[0].clone(), titles[3].as_str(), at), (6, format!("{front} 1"), "Delta 1", 0));
}

#[gpui::test]
fn append_and_person_act_on_the_album_that_was_pressed(cx: &mut TestAppContext) {
    let all = [("Alpha", "Ann", 3), ("Bravo", "Bob", 3), ("Charlie", "Ann", 3), ("Delta", "Dee", 3)];
    let mut app = open(cx, records(&all, 1));
    let order = |r: &PhlowRoot| r.browse.order(&r.snap).len();
    // The covers are about to leave when the pointer goes down, and glide on.
    let press_in_flight = |app: &mut App, from: &str, (x, y): (f32, f32)| {
        app.cx.simulate_keystrokes("right");
        // Press where the button overlaps the rail, then release at its centre.
        app.press(x, y - 10.0);
        assert!(!app.read(|r| r.stack.pressed()), "the button must not grab the covers");
        assert_eq!(app.front(), from);
        app.settle();
    };
    app.bring("Alpha");
    app.click(song(0));
    let _ = app.queue();
    press_in_flight(&mut app, "Alpha", APPEND);
    assert_eq!(app.front(), "Bravo");
    app.release(APPEND.0, APPEND.1);
    let (titles, _) = app.queue().unwrap();
    assert_eq!(titles[3..], ["Alpha 1", "Alpha 2", "Alpha 3"]);
    assert!(!app.read(|r| r.caption.added(r.front_id(), Instant::now())), "Bravo was not added");

    // The artist of the pressed album, with that album in front.
    app.bring("Alpha");
    press_in_flight(&mut app, "Alpha", PERSON);
    app.release(PERSON.0, PERSON.1);
    app.settle();
    assert_eq!((app.read(order), app.front()), (2, "Alpha".into()));
    // And all albums again, around the one that was pressed.
    press_in_flight(&mut app, "Alpha", PERSON);
    assert_eq!(app.front(), "Charlie");
    app.release(PERSON.0, PERSON.1);
    app.settle();
    assert_eq!((app.read(order), app.front()), (4, "Alpha".into()));
}

#[gpui::test]
fn a_caption_button_does_nothing_for_an_album_that_went_away(cx: &mut TestAppContext) {
    let all = [("Alpha", "Ann", 3), ("Bravo", "Bob", 3), ("Charlie", "Ann", 3), ("Delta", "Bob", 3)];
    let without: Vec<_> = all.iter().copied().filter(|a| a.0 != "Bravo").collect();
    let order = |r: &PhlowRoot| r.browse.order(&r.snap).len();
    let mut app = open(cx, records(&all, 1));
    for (n, (x, y)) in [APPEND, PERSON].into_iter().enumerate() {
        app.adopt(records(&all, 2 + 2 * n as u64));
        app.bring("Bravo");
        let _ = app.queue();
        app.press(x, y);
        app.adopt(records(&without, 3 + 2 * n as u64));
        app.release(x, y);
        app.settle();
        assert_eq!((app.queue(), app.read(order)), (None, 3));
        assert!(!app.read(|r| r.browse.explicit_playback()));
    }
    // Nor does the stack icon once its artist is gone and all albums show
    // again: it must not turn into the person and enter another one.
    app.adopt(records(&all, 8));
    app.bring("Alpha");
    app.click(PERSON);
    assert_eq!(app.read(order), 2);
    app.press(PERSON.0, PERSON.1);
    app.adopt(records(&all.map(|(t, _, n)| (t, "Bob", n)), 9));
    assert_eq!((app.read(order), app.front()), (4, "Alpha".into()));
    app.release(PERSON.0, PERSON.1);
    assert!(app.read(|r| r.browse.active_scope().is_none()));
}

#[gpui::test]
fn a_key_on_a_caption_button_acts_on_the_album_in_front(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.bring("Bravo");
    // A press that ended elsewhere leaves nothing behind.
    app.press(APPEND.0, APPEND.1);
    app.release(20.0, 1390.0);
    app.cx.simulate_keystrokes("right");
    app.settle();
    let append = app.read(|r| r.handle(Tip::Append));
    app.focus(&append);
    let _ = app.queue();
    app.tap("enter");
    let (titles, _) = app.queue().unwrap();
    assert_eq!(titles[titles.len() - 3..], ["Charlie 1", "Charlie 2", "Charlie 3"]);
    assert!(app.cx.update(|window, _| append.is_focused(window)), "a key leaves the focus where it is");
}

/// GPUI presses a button when the key comes up, and the covers may have moved by then.
#[gpui::test]
fn a_key_on_a_caption_button_is_about_the_album_it_went_down_on(cx: &mut TestAppContext) {
    let all = [("Alpha", "Ann", 3), ("Bravo", "Bob", 3), ("Charlie", "Ann", 3), ("Delta", "Dee", 3)];
    let mut app = open(cx, records(&all, 1));
    let order = |r: &PhlowRoot| r.browse.order(&r.snap).len();
    // The key goes down on one album, the wheel brings the next, the key comes up.
    let press_on = |app: &mut App, tip: Tip, key: &str, next: &str| {
        let button = app.read(|r| r.handle(tip));
        app.focus(&button);
        app.cx.simulate_keystrokes(key);
        app.scroll(MIDDLE, notch(1.0), Modifiers::default());
        app.settle();
        assert_eq!(app.front(), next);
        // The key repeats while it is held, which is not another press.
        let keystroke = gpui::Keystroke { key: key.into(), ..Default::default() };
        let held = gpui::KeyDownEvent { keystroke: keystroke.clone(), is_held: true, prefer_character_input: false };
        app.cx.simulate_event(held);
        app.cx.simulate_event(gpui::KeyUpEvent { keystroke });
        app.cx.run_until_parked();
    };
    for key in ["enter", "space"] {
        app.bring("Alpha");
        app.click(song(0));
        let _ = app.queue();
        press_on(&mut app, Tip::Append, key, "Bravo");
        let (titles, _) = app.queue().unwrap();
        assert_eq!(titles[3..], ["Alpha 1", "Alpha 2", "Alpha 3"], "{key}");

        press_on(&mut app, Tip::Artist, key, "Charlie");
        app.settle();
        assert_eq!((app.read(order), app.front()), (1, "Bravo".into()), "{key}");
        app.click(PERSON);
        app.settle();
        assert_eq!(app.read(order), 4);
    }
}

#[gpui::test]
fn after_a_click_on_a_caption_button_the_covers_have_the_keyboard(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    for place in [APPEND, PERSON] {
        app.bring("Bravo");
        let append = app.read(|r| r.handle(Tip::Append));
        app.focus(&append);
        app.click(place);
        assert!(app.on_covers());
        let _ = app.queue();
        app.tap("enter");
        assert_eq!(app.queued(), Some(("Bravo 1".into(), 0)), "Enter plays, it does not press again");
    }
}

#[gpui::test]
fn focus_goes_back_to_the_covers_when_its_control_goes_away(cx: &mut TestAppContext) {
    let wide = "W".repeat(90);
    let all = [(wide.as_str(), "Ann", 3), ("Xylophone", "Bob", 3), ("Yellow", "Ann", 3)];
    let mut app = open(cx, records(&all, 1));
    app.bring(&wide);
    // A cut title can be tabbed to. The next one is not cut.
    let title = app.read(|r| r.handle(Tip::Title));
    app.focus(&title);
    assert_eq!(app.read(|r| r.hints.visible(Instant::now())), Some(Tip::Title));
    app.cx.simulate_keystrokes("right");
    app.settle();
    assert_eq!(app.front(), "Xylophone");
    assert!(app.on_covers());
    app.bring(&wide);
    assert_eq!(app.read(|r| r.hints.visible(Instant::now())), None, "nor does its hint come back");

    // Back in the header goes away with the artist's records.
    app.click(PERSON);
    let back = app.read(|r| r.handle(Tip::Header(Control::Back)));
    app.focus(&back);
    app.tap("enter");
    assert!(app.read(|r| r.browse.active_scope().is_none()));
    assert!(app.on_covers());
    app.click(PERSON);
    assert_eq!(app.read(|r| r.hints.visible(Instant::now())), None);

    // The index, with the only record left.
    let strip = app.read(|r| r.handle(Tip::Strip));
    app.focus(&strip);
    app.adopt(records(&all[1..2], 2));
    assert!(app.on_covers());
}

#[gpui::test]
fn a_song_plays_from_its_place_and_the_current_one_toggles(cx: &mut TestAppContext) {
    let mut app = open(cx, records(&[("Alpha", "Ann", 20), ("Bravo", "Bob", 2)], 1));
    app.bring("Alpha");
    let _ = app.queue();
    app.click(song(2));
    let (titles, at) = app.queue().unwrap();
    assert_eq!((titles.len(), titles[0].as_str(), at), (20, "Alpha 1", 2));
    assert!(app.read(|r| r.browse.explicit_playback()));
    let third = app.read(|r| r.snap.tracks.iter().find(|t| &*t.title == "Alpha 3").unwrap().id);
    app.playback(Some(third), true, 0);
    app.click(song(2));
    assert_eq!(app.queue(), None, "the queue stays; the song pauses");
    app.click(song(3));
    assert_eq!(app.queue().unwrap().1, 3);
    // Presses keep out of the gap beside the 504 px column.
    app.click((160.0, song(4).1));
    assert_eq!(app.queue(), None);
}

#[gpui::test]
fn songs_of_a_record_that_has_passed_cannot_be_played(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.bring("Alpha");
    let _ = app.queue();
    app.cx.simulate_keystrokes("right");
    for _ in 0..60 {
        std::thread::sleep(Duration::from_millis(2));
        app.frame();
        if app.front() == "Bravo" {
            break;
        }
    }
    assert!(app.read(|r| r.stack.travelling()));
    assert!(!app.read(|r| r.inlay.turn.live()), "Alpha's songs are still shown, but only that");
    app.click(song(1));
    assert_eq!(app.queue(), None);
    app.settle();
    assert!(app.read(|r| r.inlay.turn.live()));
    app.click(song(1));
    assert_eq!(app.queued(), Some(("Bravo 1".into(), 1)));
}

#[gpui::test]
fn the_keyboard_walks_the_songs_and_comes_back_to_the_covers(cx: &mut TestAppContext) {
    let mut app = open(cx, records(&[("Alpha", "Ann", 40), ("Bravo", "Bob", 2)], 1));
    app.bring("Alpha");
    let _ = app.queue();
    assert_eq!(app.focused_song(), None);
    app.cx.simulate_keystrokes("down");
    assert_eq!(app.focused_song(), Some(0));
    app.cx.simulate_keystrokes("down down");
    assert_eq!(app.focused_song(), Some(2));
    app.cx.simulate_keystrokes("enter");
    assert_eq!(app.queued(), Some(("Alpha 1".into(), 2)));
    // To the last song, all of it in view and nothing faded.
    app.cx.simulate_keystrokes("end");
    app.settle();
    assert_eq!(app.focused_song(), Some(39));
    assert_eq!(app.read(|r| r.inlay.scroll.below()), 0.0);
    assert!(app.read(|r| r.inlay.scroll.pos()) > 1000.0);
    app.cx.simulate_keystrokes("home");
    app.settle();
    assert_eq!((app.focused_song(), app.read(|r| r.inlay.scroll.pos())), (Some(0), 0.0));
    app.cx.simulate_keystrokes("up");
    assert_eq!(app.focused_song(), None);
    assert!(app.read(|r| r.browse.song_focus).is_none());
    app.cx.simulate_keystrokes("right");
    app.settle();
    assert_eq!(app.front(), "Bravo");

    // Another record in front takes the keyboard off the songs at once.
    app.cx.simulate_keystrokes("down");
    assert_eq!(app.focused_song(), Some(0));
    app.scroll(MIDDLE, notch(-1.0), Modifiers::default());
    app.settle();
    assert_eq!((app.front(), app.focused_song()), ("Alpha".into(), None));
    app.cx.simulate_keystrokes("right");
    app.settle();
    assert_eq!(app.front(), "Bravo");
}

#[gpui::test]
fn tab_into_the_songs_shows_the_one_it_lands_on(cx: &mut TestAppContext) {
    let mut app = open(cx, records(&[("Alpha", "Ann", 40), ("Bravo", "Bob", 2)], 1));
    app.cx.simulate_resize(size(px(420.0), px(880.0)));
    app.bring("Alpha");
    let in_view = |r: &PhlowRoot| {
        let f = frame(420.0, 880.0);
        let row = r.song_rect(r.browse.song_focus.unwrap(), &f).unwrap();
        row.y >= f.song_top - 0.01 && row.y + row.h <= f.song_top + f.song_h + 0.01
    };
    let tab_in = |app: &mut App| {
        let append = app.read(|r| r.handle(Tip::Append));
        app.focus(&append);
        app.cx.dispatch_action(super::FocusNext);
        app.settle();
    };
    // The current song, far below the fold.
    let song = app.read(|r| r.snap.tracks.iter().find(|t| &*t.title == "Alpha 25").unwrap().id);
    app.status(Some(song), 0);
    tab_in(&mut app);
    assert_eq!(app.focused_song(), Some(24));
    assert!(app.read(in_view));
    // The first song, with the list scrolled past it.
    app.status(None, 0);
    app.scroll(600.0, notch(8.0), Modifiers::default());
    app.settle();
    assert!(app.read(|r| r.inlay.scroll.pos()) > 400.0);
    tab_in(&mut app);
    assert_eq!(app.focused_song(), Some(0));
    assert!(app.read(in_view));
    // Coming back to the window moves nothing.
    app.cx.simulate_keystrokes("down");
    app.scroll(600.0, notch(4.0), Modifiers::default());
    app.settle();
    let at = app.read(|r| r.inlay.scroll.pos());
    app.cx.deactivate_window();
    app.cx.run_until_parked();
    app.cx.update(|window, _| window.activate_window());
    app.settle();
    assert_eq!((app.focused_song(), app.read(|r| r.inlay.scroll.pos())), (Some(1), at));
}

/// GPUI calls focus listeners while it draws, and forgets a notify made then.
#[gpui::test]
fn what_a_new_focus_shows_is_drawn_at_once(cx: &mut TestAppContext) {
    let mut app = open(cx, records(&TITLES.map(|t| (t, "Tester", 3)), 1));
    app.settle();
    let woken = Rc::new(Cell::new(0));
    let count = woken.clone();
    let root = app.root.clone();
    app.cx.update(|_, cx| cx.observe(&root, move |_, _| count.set(count.get() + 1)).detach());
    let (append, strip, list, letters) = app
        .read(|r| (r.handle(Tip::Append), r.handle(Tip::Strip), r.inlay.focus.clone(), r.ruler.focus.clone()));
    for (handle, name) in [(append, "button"), (list, "songs"), (strip, "strip"), (letters, "letters")] {
        woken.set(0);
        app.focus(&handle);
        assert!(woken.get() > 0, "{name}");
    }
}

/// The list can lose the keyboard and get it back before the next frame, and
/// another record can come to the front before that frame too.
#[gpui::test]
fn a_list_that_got_the_keyboard_back_still_loses_it_with_its_record(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.bring("Alpha");
    app.cx.simulate_keystrokes("down");
    app.settle();
    assert_eq!(app.focused_song(), Some(0));
    app.root.update(app.cx, |r, cx| {
        r.leave_inlay();
        r.enter_inlay();
        assert_eq!(r.browse.song_focus, Some(0));
        r.stack.go_to(1, crate::stack::MotionStyle::Off, Instant::now());
        cx.notify();
    });
    app.cx.run_until_parked();
    assert_eq!(app.front(), "Bravo");
    assert!(app.on_covers(), "no song has the keyboard, so the covers do");
}

#[gpui::test]
fn down_goes_to_the_songs_of_the_record_that_is_arriving(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.bring("Alpha");
    let _ = app.queue();
    app.cx.simulate_keystrokes("right right right");
    app.frame();
    assert!(app.read(|r| r.stack.travelling()));
    assert_ne!(app.front(), "Delta", "still on the way");
    app.cx.simulate_keystrokes("down");
    assert_eq!((app.front(), app.focused_song()), ("Delta".into(), Some(0)));
    assert!(app.read(|r| r.stack.travelling()), "the covers go on gliding");
    app.cx.simulate_keystrokes("down");
    app.settle();
    assert_eq!((app.front(), app.focused_song()), ("Delta".into(), Some(1)));
    assert_eq!(app.read(|r| r.stack.pos()), 3.0);
    app.cx.simulate_keystrokes("enter");
    assert_eq!(app.queued(), Some(("Delta 1".into(), 1)));
}

#[gpui::test]
fn the_hint_of_a_song_goes_when_the_list_turns(cx: &mut TestAppContext) {
    let mut app = open(cx, records(&[("Alpha", "Ann", 4), ("Bravo", "Bob", 4)], 1));
    app.bring("Alpha");
    let shown = |app: &mut App| app.read(|r| r.hints.visible(Instant::now()));
    let (x, y) = song(2);
    app.cx.simulate_mouse_move(point(px(x), px(y)), None, Modifiers::default());
    std::thread::sleep(Duration::from_millis(365));
    assert_eq!(shown(&mut app), Some(Tip::Song(2)));
    // Another album's songs come under the resting pointer. (A key would have
    // taken the pointer's hint away by itself.)
    app.adopt(records(&[("Bravo", "Bob", 4)], 2));
    assert_eq!((app.front(), shown(&mut app)), ("Bravo".into(), None));
    std::thread::sleep(Duration::from_millis(365));
    assert_eq!(shown(&mut app), Some(Tip::Song(2)), "the new song waits its own moment");
}

#[gpui::test]
fn a_rescan_keeps_the_song_and_the_place_in_the_list(cx: &mut TestAppContext) {
    let mut app = open(cx, records(&[("Bravo", "Bob", 40), ("Charlie", "Cat", 2)], 1));
    app.bring("Bravo");
    app.cx.simulate_keystrokes("down end up up");
    app.settle();
    let before = app.read(|r| (r.browse.track_focus_id, r.inlay.scroll.pos()));
    assert!(before.1 > 1000.0);
    app.adopt(records(&[("Alpha", "Ann", 3), ("Bravo", "Bob", 41), ("Charlie", "Cat", 2)], 2));
    assert_eq!(app.front(), "Bravo");
    assert_eq!(app.read(|r| (r.browse.track_focus_id, r.inlay.scroll.pos())), before);
    assert_eq!(app.focused_song(), Some(37));
    let _ = app.queue();
    app.cx.simulate_keystrokes("enter");
    assert_eq!(app.queued(), Some(("Bravo 1".into(), 37)));
    // The album itself goes: nothing to walk, nothing to press.
    app.adopt(records(&[("Alpha", "Ann", 3)], 3));
    app.settle();
    assert_eq!(app.focused_song(), None);
    assert_eq!(app.read(|r| r.inlay.scroll.pos()), 0.0);
}

#[gpui::test]
fn the_wheel_over_the_songs_glides_the_list_and_leaves_the_covers(cx: &mut TestAppContext) {
    let mut app = open(cx, records(&[("Alpha", "Ann", 40), ("Bravo", "Bob", 2)], 1));
    app.bring("Alpha");
    app.scroll(900.0, notch(1.0), Modifiers::default());
    app.frame();
    let early = app.read(|r| r.inlay.scroll.pos());
    app.settle();
    let late = app.read(|r| r.inlay.scroll.pos());
    assert!(early < late, "{early} {late}");
    assert_eq!(app.front(), "Alpha");
    // A press lands on the song now under the pointer.
    let _ = app.queue();
    app.click(song(0));
    let at = app.queued().unwrap().1;
    assert_eq!(at, ((late + 24.0) / 48.0) as usize);
    // Another album starts at its first song.
    app.cx.simulate_keystrokes("right");
    app.settle();
    assert_eq!(app.read(|r| r.inlay.scroll.pos()), 0.0);
}

#[gpui::test]
fn hints_name_what_a_press_does(cx: &mut TestAppContext) {
    let mut app = open(cx, records(&[("Alpha", "Ann", 4), ("Bravo", "Bob", 2)], 1));
    app.bring("Alpha");
    let says = |app: &mut App, tip| app.read(|r| r.tip_text(tip).map(|t| t.to_string()));
    assert_eq!(says(&mut app, Tip::Song(1)).as_deref(), Some("Play Alpha 2 \u{b7} Ann \u{b7} 1:01"));
    assert_eq!(says(&mut app, Tip::Artist).as_deref(), Some("Show albums by Ann"));
    assert_eq!(says(&mut app, Tip::Append).as_deref(), Some("Add album to queue"));
    assert_eq!(says(&mut app, Tip::Title), None, "it can be read in full where it stands");
    let second = app.read(|r| r.snap.tracks.iter().find(|t| &*t.title == "Alpha 2").unwrap().id);
    app.playback(Some(second), true, 0);
    assert_eq!(says(&mut app, Tip::Song(1)).as_deref(), Some("Pause Alpha 2 \u{b7} Ann \u{b7} 1:01"));
    app.click(PERSON);
    assert_eq!(says(&mut app, Tip::Artist).as_deref(), Some("Show all albums"));

    // Resting the pointer on a song shows its hint, and moving on takes it away.
    let to = |app: &mut App, (x, y): (f32, f32)| {
        app.cx.simulate_mouse_move(point(px(x), px(y)), None, Modifiers::default());
    };
    to(&mut app, song(2));
    assert_eq!(app.read(|r| r.hints.visible(Instant::now())), None);
    std::thread::sleep(Duration::from_millis(365));
    assert_eq!(app.read(|r| r.hints.visible(Instant::now())), Some(Tip::Song(2)));
    to(&mut app, (420.0, 1390.0));
    assert_eq!(app.read(|r| r.hints.visible(Instant::now())), None);
    // The keyboard's song says it at once.
    app.cx.simulate_keystrokes("down");
    assert_eq!(app.read(|r| r.hints.visible(Instant::now())), Some(Tip::Song(0)));
}

#[gpui::test]
fn pausing_the_song_redraws_its_mark(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    let song = app.read(|r| r.snap.tracks[0].id);
    app.playback(Some(song), true, 0);
    let woken = Rc::new(Cell::new(0));
    let count = woken.clone();
    let root = app.root.clone();
    app.cx.update(|_, cx| cx.observe(&root, move |_, _| count.set(count.get() + 1)).detach());
    app.playback(Some(song), false, 500);
    app.playback(Some(song), false, 500);
    assert_eq!(woken.get(), 1);
    assert!(!app.read(|r| r.sounding));
}

#[gpui::test]
fn the_songs_rise_into_place_once_and_not_with_reduced_motion(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    let first = app.read(|r| r.inlay.lift());
    assert!(first > 0.0 && first <= 8.0, "{first}");
    app.settle();
    for _ in 0..200 {
        std::thread::sleep(Duration::from_millis(4));
        app.frame();
    }
    assert_eq!(app.read(|r| r.inlay.lift()), 0.0);
    app.cx.simulate_keystrokes("right");
    app.settle();
    assert_eq!(app.read(|r| r.inlay.lift()), 0.0, "only when the view opens");
}

#[gpui::test]
fn reduced_motion_shows_the_songs_where_they_belong(cx: &mut TestAppContext) {
    let mut app = open_with(cx, records(&[("Alpha", "Ann", 40)], 1), MotionPref::Reduced);
    assert_eq!(app.read(|r| r.inlay.lift()), 0.0);
    app.scroll(900.0, notch(1.0), Modifiers::default());
    assert!(app.read(|r| r.inlay.scroll.pos() > 0.0 && !r.inlay.scroll.is_moving()), "there at once");
}

/// The colour strip and the letters in a window of 840 x 1400: the middle of
/// `slot` of `n` on the strip, and of `letter` when `start` is the first shown.
fn on_strip(slot: usize, n: usize) -> (f32, f32) {
    let f = frame(840.0, 1400.0);
    ((840.0 - f.reading) / 2.0 + f.reading * (slot as f32 + 0.5) / n as f32, f.index_top + 9.0)
}

fn letters(start: u8) -> LetterRow {
    let f = frame(840.0, 1400.0);
    let at = Rect { x: (840.0 - f.reading) / 2.0, y: f.index_top + 22.0, w: f.reading, h: 30.0 };
    LetterRow::new(at, f.class, start)
}

fn middle(r: Rect) -> (f32, f32) {
    (r.x + r.w / 2.0, r.y + r.h / 2.0)
}

#[gpui::test]
fn the_strip_brings_a_record_at_once_and_keeps_the_last_place(cx: &mut TestAppContext) {
    let mut app = open(cx, records(&TITLES.map(|t| (t, "Tester", 3)), 1));
    let _ = app.queue();
    // A press stops the covers where they were going.
    app.cx.simulate_keystrokes("end");
    app.frame();
    assert!(app.read(|r| !r.stack.at_rest()));
    let (x, y) = on_strip(2, 9);
    app.press(x, y);
    assert_eq!(app.front(), "Charlie");
    assert_eq!(app.read(|r| (r.stack.pos(), r.stack.at_rest())), (2.0, true));
    // Held, it follows the pointer wherever that goes, and no further than the ends.
    app.drag(on_strip(6, 9).0, y - 300.0);
    assert_eq!((app.front(), app.read(|r| r.stack.pos())), ("Golf".into(), 6.0));
    app.drag(2000.0, y);
    assert_eq!(app.front(), "India");
    app.drag(-5.0, y);
    assert_eq!(app.front(), "Alpha");
    // Where it is let go counts, even without a move there first.
    app.release(on_strip(4, 9).0, y);
    assert_eq!((app.front(), app.read(|r| r.stack.pos())), ("Echo".into(), 4.0));
    app.drag(on_strip(8, 9).0, y);
    assert_eq!(app.front(), "Echo", "let go");
    assert_eq!(app.queue(), None, "browsing plays nothing");
    // The arrows go on browsing the covers.
    app.cx.simulate_keystrokes("right");
    app.settle();
    assert_eq!(app.front(), "Foxtrot");
}

#[gpui::test]
fn letting_the_strip_go_where_it_was_pressed_moves_nothing(cx: &mut TestAppContext) {
    let mut app = open(cx, records(&TITLES.map(|t| (t, "Tester", 3)), 1));
    let (x, y) = on_strip(2, 9);
    app.press(x, y);
    assert_eq!(app.front(), "Charlie");
    app.cx.simulate_keystrokes("right");
    app.settle();
    app.drag(x, y + 3.0);
    assert_eq!(app.front(), "Delta", "up or down is not along the strip");
    app.release(x, y + 3.0);
    app.settle();
    assert_eq!(app.front(), "Delta");
}

#[gpui::test]
fn the_strip_names_the_record_until_a_moment_after(cx: &mut TestAppContext) {
    let mut app = open(cx, records(&TITLES.map(|t| (t, "Tester", 3)), 1));
    let shown = |r: &PhlowRoot| r.hints.visible(Instant::now()).and_then(|t| r.tip_text(t)).map(|t| t.to_string());
    let (x, y) = on_strip(3, 9);
    app.press(x, y);
    assert_eq!(app.read(shown).as_deref(), Some("Delta"));
    app.drag(on_strip(5, 9).0, MIDDLE);
    assert_eq!(app.read(shown).as_deref(), Some("Foxtrot"), "what the pointer passes says nothing");
    app.cx.executor().advance_clock(Duration::from_secs(2));
    app.cx.run_until_parked();
    assert_eq!(app.read(shown).as_deref(), Some("Foxtrot"), "as long as it is held");
    app.release(on_strip(5, 9).0, y);
    app.cx.executor().advance_clock(Duration::from_millis(690));
    app.cx.run_until_parked();
    assert_eq!(app.read(shown).as_deref(), Some("Foxtrot"));
    app.cx.executor().advance_clock(Duration::from_millis(20));
    app.cx.run_until_parked();
    assert_eq!(app.read(shown), None);
}

#[gpui::test]
fn the_keyboard_moves_the_strip(cx: &mut TestAppContext) {
    let mut app = open(cx, records(&TITLES.map(|t| (t, "Tester", 3)), 1));
    app.bring("Alpha");
    let strip = app.read(|r| r.handle(Tip::Strip));
    app.focus(&strip);
    for (key, front) in [
        ("right", "Bravo"),
        ("up", "Charlie"),
        ("left", "Bravo"),
        ("down", "Alpha"),
        ("end", "India"),
        ("home", "Alpha"),
    ] {
        app.cx.simulate_keystrokes(key);
        app.settle();
        assert_eq!(app.front(), front, "after {key}");
        assert_eq!(app.read(|r| r.hints.visible(Instant::now())), Some(Tip::Strip));
    }
    assert!(app.cx.update(|window, _| strip.is_focused(window)));
    assert_eq!(app.focused_song(), None, "up and down are the strip's here");
    app.cx.executor().advance_clock(Duration::from_millis(710));
    app.cx.run_until_parked();
    assert_eq!(app.read(|r| r.hints.visible(Instant::now())), None);
}

#[gpui::test]
fn a_scrub_ends_with_its_window_or_its_button(cx: &mut TestAppContext) {
    let mut app = open(cx, records(&TITLES.map(|t| (t, "Tester", 3)), 1));
    app.cx.update(|window, _| window.activate_window());
    app.cx.run_until_parked();
    let (x, y) = on_strip(3, 9);
    app.press(x, y);
    app.cx.deactivate_window();
    app.cx.run_until_parked();
    app.drag(on_strip(7, 9).0, y);
    assert_eq!(app.front(), "Delta", "the window was left");

    app.press(x, y);
    app.cx.simulate_mouse_move(point(px(on_strip(7, 9).0), px(y)), None, Modifiers::default());
    app.drag(on_strip(8, 9).0, y);
    assert_eq!(app.front(), "Delta", "the button came up somewhere else");
}

#[gpui::test]
fn a_letter_brings_its_first_record_and_an_empty_one_nothing(cx: &mut TestAppContext) {
    let all = [("Amber", "A", 1), ("Azure", "A", 1), ("Beige", "A", 1), ("Dun", "A", 1), ("Dusk", "A", 1), ("1999", "A", 1)];
    let mut app = open(cx, records(&all, 1));
    let _ = app.queue();
    app.bring("Amber");
    assert_eq!(app.read(|r| r.ruler.letters().start()), 0);
    let row = letters(0);
    app.click(middle(row.rect(4)));
    app.settle();
    assert_eq!(app.front(), "Dun");
    app.click(middle(row.rect(3)));
    app.settle();
    assert_eq!(app.front(), "Dun", "nothing under C");
    app.click(middle(row.rect(0)));
    app.settle();
    assert_eq!(app.front(), "1999");
    // Held, the pointer takes the covers along from letter to letter.
    app.press(middle(row.rect(1)).0, middle(row.rect(1)).1);
    app.settle();
    assert_eq!(app.front(), "Amber");
    app.drag(middle(row.rect(2)).0, 900.0);
    app.settle();
    assert_eq!(app.front(), "Beige");
    app.drag(middle(row.rect(3)).0, 900.0);
    app.settle();
    assert_eq!(app.front(), "Beige");
    app.drag(5000.0, 900.0);
    app.release(5000.0, 900.0);
    app.settle();
    assert_eq!(app.front(), "Beige", "nothing under F, the last letter shown");
    assert_eq!(app.queue(), None);
}

#[gpui::test]
fn a_letter_finds_the_first_match_in_an_artists_own_order(cx: &mut TestAppContext) {
    let all = [
        ("Amber", "Bob", 1, Some(1980)),
        ("Zinc", "Ann", 1, Some(1990)),
        ("Azure", "Ann", 1, Some(1995)),
        ("Apricot", "Ann", 1, Some(2001)),
        ("Beige", "Bob", 1, Some(2002)),
    ];
    let mut app = open(cx, dated(&all, 1));
    app.bring("Apricot");
    app.click(PERSON);
    app.settle();
    assert_eq!(app.read(|r| (r.stack.pos(), r.stack.len())), (2.0, 3));
    app.click(middle(letters(0).rect(1)));
    app.settle();
    assert_eq!((app.front(), app.read(|r| r.stack.pos())), ("Azure".into(), 1.0), "the older of the two");
    app.click(middle(letters(0).rect(2)));
    app.settle();
    assert_eq!(app.front(), "Azure", "nothing of Ann's under B");
    // The strip counts her three records only.
    app.click(on_strip(0, 3));
    assert_eq!(app.front(), "Zinc");
}

#[gpui::test]
fn the_arrows_turn_the_letters_and_only_another_record_turns_them_back(cx: &mut TestAppContext) {
    let all = ["Alpha", "Bravo", "Kilo", "Lima", "Mike", "Victor"].map(|t| (t, "Tester", 1));
    let mut app = open(cx, records(&all, 1));
    app.bring("Alpha");
    let start = |r: &PhlowRoot| r.ruler.letters().start();
    assert_eq!(app.read(start), 0);
    app.click(middle(letters(0).earlier().unwrap()));
    assert_eq!(app.read(start), 0, "nothing before the first");
    let later = middle(letters(0).later().unwrap());
    app.click(later);
    assert_eq!(app.read(start), 7);
    app.frame();
    app.frame();
    assert_eq!((app.read(start), app.front()), (7, "Alpha".into()));
    // The covers pass A and B on their way; the letters wait for them.
    app.click(middle(letters(7).rect(11)));
    for _ in 0..4 {
        app.frame();
        assert_eq!(app.read(start), 7);
    }
    app.settle();
    assert_eq!((app.front(), app.read(start)), ("Kilo".into(), 7));
    app.click(later);
    app.click(later);
    app.click(later);
    assert_eq!(app.read(start), 20);
    app.cx.simulate_keystrokes("right");
    app.settle();
    assert_eq!((app.front(), app.read(start)), ("Lima".into(), 9), "back around the record in front");
}

#[gpui::test]
fn the_keyboard_walks_the_letters_that_have_records(cx: &mut TestAppContext) {
    let all = ["Alpha", "Bravo", "Kilo", "Victor"].map(|t| (t, "Tester", 1));
    let mut app = open(cx, records(&all, 1));
    app.bring("Bravo");
    let row = app.read(|r| r.ruler.focus.clone());
    app.focus(&row);
    let walked = |r: &PhlowRoot| r.ruler.walked;
    assert_eq!(app.read(walked), Some(2), "from the letter in front");
    app.cx.simulate_keystrokes("right");
    assert_eq!((app.read(walked), app.front()), (Some(11), "Bravo".into()), "chosen with Enter, not by passing");
    assert!(app.read(|r| r.ruler.letters().start()) > 4, "and brought into view");
    app.cx.simulate_keystrokes("enter");
    app.settle();
    assert_eq!(app.front(), "Kilo");
    app.cx.simulate_keystrokes("end space");
    app.settle();
    assert_eq!(app.front(), "Victor");
    app.cx.simulate_keystrokes("right home enter");
    app.settle();
    assert_eq!(app.front(), "Alpha");
    assert!(app.cx.update(|window, _| row.is_focused(window)));
}

#[gpui::test]
fn wide_windows_show_all_letters_and_one_record_has_no_index(cx: &mut TestAppContext) {
    let mut app = open(cx, records(&TITLES.map(|t| (t, "Tester", 1)), 1));
    app.cx.simulate_resize(size(px(1600.0), px(1000.0)));
    app.cx.run_until_parked();
    let f = frame(1600.0, 1000.0);
    let at = Rect { x: (1600.0 - f.reading) / 2.0, y: f.index_top + 22.0, w: f.reading, h: 30.0 };
    app.click(middle(LetterRow::new(at, f.class, 0).rect(8)));
    app.settle();
    assert_eq!(app.front(), "Hotel");
    app.click((at.x + 1.0, f.index_top + 9.0));
    assert_eq!(app.front(), "Alpha");

    app.cx.simulate_resize(size(px(840.0), px(1400.0)));
    let (x, y) = on_strip(0, 1);
    app.press(x, y);
    assert!(app.read(|r| r.ruler.held()));
    app.adopt(records(&[("Alpha", "Tester", 3)], 2));
    assert!(!app.read(|r| r.ruler.held()), "nothing left to hold");
    app.release(x, y);
    app.press(x, y);
    assert!(!app.read(|r| r.ruler.held()));
}

#[gpui::test]
fn only_an_error_of_the_library_is_a_failed_scan(cx: &mut TestAppContext) {
    let nothing = || Arc::new(Snapshot::from_parts(vec![], vec![], vec![], 0));
    let mut app = start(cx, nothing(), MotionPref::Full);
    let mut heard = |words: &str| {
        let e = LibraryEvent::Error(words.into());
        app.root.update(app.cx, |r, cx| r.on_library(e, Instant::now(), cx));
        app.frame();
        let failed = app.read(|r| matches!(r.import.view(), crate::import::ImportView::Failed(_)));
        (failed, app.read(|r| r.has_toast()))
    };
    assert_eq!(heard("failed to watch /mnt/music: OS file watch limit reached."), (false, true));
    assert_eq!(heard("Covers could not be stored: the disk is full"), (false, true));
    assert_eq!(heard("database is locked"), (true, true));
}
