//! The deck in a window: what its controls and keys send, and what it shows.

use gpui::WindowVisibility;
use phlow_audio::testing::{StepControl, StepSink};
use phlow_audio::{AudioCmd, QueueItem, QueueKey};

use super::super::player::Part;
use super::*;
use crate::experiments::ListeningStyle;
use crate::icons::Glyph;
use crate::player::{Parts, parts};
use crate::state::View;

/// Where the deck's parts are in a window of 840 x 1400, and of 1600 x 1000.
fn small() -> Parts {
    parts(&frame(840.0, 1400.0))
}

fn large() -> Parts {
    parts(&frame(1600.0, 1000.0))
}

/// A point on a rail, `along` of its way.
pub(super) fn on(rail: Rect, along: f32) -> (f32, f32) {
    (rail.x + rail.w * along, rail.y + rail.h / 2.0)
}

/// Three minutes and twenty seconds.
const LONG: u64 = 200_000;

impl App<'_> {
    pub(super) fn heard(&mut self, e: AudioEvent) {
        self.root.update(self.cx, |r, cx| {
            r.inbox.lock().unwrap().push(UiEvent::Audio(e));
            r.drain(cx);
        });
        self.cx.run_until_parked();
    }

    pub(super) fn track(&mut self, title: &str) -> TrackId {
        self.read(|r| r.snap.tracks.iter().find(|t| &*t.title == title).expect(title).id)
    }

    /// The engine says that occurrence `key` of `title` is at `position_ms`.
    pub(super) fn plays(&mut self, key: u64, title: &str, playing: bool, position_ms: u64) {
        let track = self.track(title);
        self.says(key, track, playing, position_ms);
    }

    pub(super) fn says(&mut self, key: u64, track: TrackId, playing: bool, position_ms: u64) {
        self.heard(AudioEvent::Status(PlaybackStatus {
            key: Some(QueueKey(key)),
            track: Some(track),
            playing,
            position_ms,
            at: Instant::now(),
            duration_ms: LONG,
            end_ms: None,
            volume: 0.68,
            muted: false,
            delay: Duration::ZERO,
        }));
    }

    /// A queue of `titles` with the keys from 1 on, and `cursor` in it.
    pub(super) fn queue_is(&mut self, titles: &[&str], cursor: usize) {
        let path: Arc<std::path::Path> = std::path::Path::new("/nowhere/song.flac").into();
        let items: Vec<QueueItem> = (1..)
            .zip(titles)
            .map(|(key, t)| QueueItem { key: QueueKey(key), track: self.track(t), path: path.clone() })
            .collect();
        self.heard(AudioEvent::Queue { items: items.into(), cursor: Some(cursor) });
    }

    /// The three songs of `album` queued, with the second one playing.
    pub(super) fn plays_album(&mut self, album: &str) {
        let titles = [1, 2, 3].map(|n| format!("{album} {n}"));
        self.queue_is(&titles.each_ref().map(|t| t.as_str()), 1);
        self.plays(2, &titles[1], true, 0);
        let _ = self.sent();
    }

    /// What was sent to the engine since the last call.
    pub(super) fn sent(&mut self) -> Vec<String> {
        self.read(|r| r.sent.borrow_mut().drain(..).map(|c| say(&c)).collect())
    }

    pub(super) fn middle_of(&mut self, part: Part) -> (f32, f32) {
        middle(self.read(|r| r.player.rect(part)).unwrap_or_else(|| panic!("{part:?} is not there")))
    }

    pub(super) fn press_part(&mut self, part: Part) {
        let at = self.middle_of(part);
        self.click(at);
        self.cx.run_until_parked();
    }

    pub(super) fn tip(&mut self, part: Part) -> String {
        self.read(|r| r.tip_text(Tip::Deck(part))).map_or_else(String::new, |t| t.to_string())
    }

    /// The hint that shows now.
    pub(super) fn hint(&mut self) -> Option<String> {
        self.read(|r| r.hints.visible(Instant::now()).and_then(|tip| r.tip_text(tip))).map(|t| t.to_string())
    }

    pub(super) fn resize(&mut self, w: f32, h: f32) {
        self.cx.simulate_resize(size(px(w), px(h)));
        self.cx.run_until_parked();
    }

    /// Draws frames until nothing moves: the songs under the cover come up last.
    pub(super) fn rest(&mut self) {
        self.settle();
        for _ in 0..80 {
            std::thread::sleep(Duration::from_millis(8));
            self.frame();
        }
    }

    /// Lets `ms` pass for timers and for the clock.
    pub(super) fn wait(&mut self, ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
        self.cx.executor().advance_clock(Duration::from_millis(ms));
        self.cx.run_until_parked();
    }

    /// What the deck says: the song, then the artist and the album under it.
    pub(super) fn labels(&mut self) -> (String, String, String) {
        self.read(|r| {
            let song = r.player.song().expect("a song");
            (song.title.to_string(), song.artist.to_string(), song.album.to_string())
        })
    }
}

/// A command in a few words.
fn say(c: &AudioCmd) -> String {
    match c {
        AudioCmd::Replace { items, start, play } => format!("replace {} from {start} {play}", items.len()),
        AudioCmd::SeekTo { key, ms, final_seek: true } => format!("seek {} {ms}", key.0),
        AudioCmd::SeekTo { key, ms, .. } => format!("coarse {} {ms}", key.0),
        AudioCmd::SetVolume(v) => format!("volume {v:.2}"),
        other => format!("{other:?}").to_lowercase(),
    }
}

// -------------------------------------------------------------------- transport

#[gpui::test]
fn buttons_and_keys_are_the_same_transport(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.plays_album("Alpha");
    app.press_part(Part::Play);
    app.press_part(Part::Next);
    app.press_part(Part::Previous);
    assert_eq!(app.sent(), ["toggle", "next", "previous"]);
    assert!(app.on_covers(), "a press leaves the keyboard with the covers");
    app.cx.simulate_keystrokes("space shift-right shift-left");
    assert_eq!(app.sent(), ["toggle", "next", "previous"]);
    assert_eq!((app.tip(Part::Play), app.tip(Part::Next)), ("Pause".into(), "Next song".into()));
    app.plays(2, "Alpha 2", false, 0);
    assert_eq!(app.tip(Part::Play), "Play");

    // Every view has the deck, and its keys.
    app.root.update(app.cx, |r, cx| {
        r.browse.set_view(View::Artists, &r.snap);
        cx.notify();
    });
    app.cx.run_until_parked();
    app.press_part(Part::Play);
    app.cx.simulate_keystrokes("space shift-right m");
    assert_eq!(app.sent(), ["toggle", "toggle", "next", "setmuted(true)"]);
}

#[gpui::test]
fn the_last_song_has_no_next_and_an_empty_deck_no_actions(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    let _ = app.sent();
    for part in [Part::Play, Part::Next, Part::Previous, Part::Seek, Part::Queue, Part::Expand] {
        app.press_part(part);
    }
    app.cx.simulate_keystrokes("space shift-left shift-right q f");
    assert_eq!(app.sent(), [""; 0], "nothing is playing");
    app.queue_is(&["Alpha 1", "Alpha 2"], 1);
    app.plays(2, "Alpha 2", true, 0);
    app.press_part(Part::Next);
    app.cx.simulate_keystrokes("shift-right");
    assert_eq!(app.sent(), [""; 0], "nothing comes after it");
    app.press_part(Part::Previous);
    assert_eq!(app.sent(), ["previous"]);
    app.queue_is(&["Alpha 1", "Alpha 2"], 0);
    app.press_part(Part::Next);
    assert_eq!(app.sent(), ["next"]);
}

#[gpui::test]
fn the_first_space_starts_the_song_that_was_cued(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    assert_eq!(app.sent(), ["volume 0.68", "replace 3 from 1 false"]);
    assert!(!app.read(|r| r.browse.explicit_playback()));
    app.plays(2, "Echo 2", false, 0);
    app.cx.simulate_keystrokes("space");
    assert_eq!(app.sent(), ["toggle"], "and cues nothing again");
    assert!(app.read(|r| r.browse.explicit_playback()));
    app.adopt(library(&TITLES, 2, |_| None));
    assert_eq!(app.sent(), [""; 0]);
}

#[gpui::test]
fn space_plays_after_a_press_on_the_header(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.plays_album("Alpha");
    let albums = header_layout(&frame(840.0, 1400.0), false).controls[0].1;
    app.click(middle(albums));
    app.cx.simulate_keystrokes("space");
    assert_eq!(app.sent(), ["toggle"]);
}

#[gpui::test]
fn enter_plays_the_record_the_covers_are_going_to(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.bring("Alpha");
    let _ = app.queue();
    app.cx.simulate_keystrokes("right right right");
    app.frame();
    assert!(app.read(|r| r.stack.travelling()));
    assert_ne!(app.front(), "Delta", "still on the way");
    app.cx.simulate_keystrokes("enter");
    assert_eq!(app.queued(), Some(("Delta 1".into(), 0)));
    assert!(app.read(|r| r.stack.travelling()), "the covers go on gliding");
    app.settle();
    assert_eq!(app.front(), "Delta");
}

// -------------------------------------------------------------------- the song

#[gpui::test]
fn the_deck_keeps_the_song_while_another_record_is_in_front(cx: &mut TestAppContext) {
    let mut app = open(cx, records(&[("Alpha", "Ann", 30), ("Bravo", "Bob", 3), ("Charlie", "Cid", 3)], 1));
    app.queue_is(&["Alpha 24"], 0);
    app.plays(1, "Alpha 24", true, 0);
    app.bring("Charlie");
    let _ = app.sent();
    assert_eq!(app.labels(), ("Alpha 24".into(), "Ann".into(), "Alpha".into()));
    for part in [Part::Title, Part::Thumb] {
        app.bring("Charlie");
        app.press_part(part);
        app.settle();
        assert_eq!(app.front(), "Alpha", "{part:?}");
        app.settle();
        let f = frame(840.0, 1400.0);
        let row = app.read(|r| r.song_rect(23, &f)).unwrap();
        assert!(row.y >= f.song_top && row.y + row.h <= f.song_top + f.song_h, "{part:?}: its row shows: {row:?}");
    }
    assert_eq!(app.sent(), [""; 0], "the queue and the place in the song are left alone");
}

#[gpui::test]
fn the_playing_record_comes_back_from_another_artists_scope(cx: &mut TestAppContext) {
    let all = [("Alpha", "Ann", 3), ("Bravo", "Bob", 3), ("Charlie", "Ann", 3), ("Delta", "Dan", 3)];
    let mut app = open(cx, records(&all, 1));
    app.resize(1600.0, 1000.0);
    app.queue_is(&["Charlie 1"], 0);
    app.plays(1, "Charlie 1", true, 0);
    app.bring("Bravo");
    app.root.update(app.cx, |r, cx| {
        let bob = r.snap.artists.iter().find(|a| &*a.name == "Bob").unwrap().id;
        r.browse.open_artist(bob, ScopeOrigin::Albums, &r.snap);
        r.show_order(cx);
    });
    app.settle();
    assert_eq!(app.read(|r| r.browse.order(&r.snap).len()), 1);
    app.press_part(Part::Album);
    app.settle();
    assert!(app.read(|r| r.browse.active_scope().is_none()));
    assert_eq!(app.front(), "Charlie");

    // The artist shows their records, at the one that plays.
    app.bring("Delta");
    let _ = app.sent();
    assert_eq!(app.tip(Part::Artist), "Show albums by Ann");
    app.press_part(Part::Artist);
    app.settle();
    assert_eq!(app.read(|r| r.browse.order(&r.snap).len()), 2);
    assert_eq!(app.front(), "Charlie");
    let back = header_layout(&frame(1600.0, 1000.0), true);
    let back = back.controls.iter().find(|(c, _)| *c == Control::Back).unwrap().1;
    app.click(middle(back));
    app.settle();
    let (view, row) = app.read(|r| (r.browse.view().clone(), r.browse.artist_focus as usize));
    assert_eq!((view, app.read(|r| r.snap.artists[row].name.to_string())), (View::Artists, "Ann".into()));
    app.tap("escape");
    app.settle();
    assert_eq!((app.read(|r| r.browse.order(&r.snap).len()), app.front()), (4, "Charlie".into()));
    assert_eq!(app.sent(), [""; 0]);
}

#[gpui::test]
fn a_press_on_the_song_is_about_the_song_that_was_pressed(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.queue_is(&["Alpha 1", "India 1"], 0);
    app.plays(1, "Alpha 1", true, 0);
    app.bring("Echo");
    let (x, y) = app.middle_of(Part::Thumb);
    app.press(x, y);
    app.plays(2, "India 1", true, 0);
    app.release(x, y);
    app.settle();
    assert_eq!(app.front(), "Alpha");
}

#[gpui::test]
fn a_finger_on_the_song_and_on_the_caption_does_what_a_press_does(cx: &mut TestAppContext) {
    let mut app = open(cx, records(&[("Alpha", "Ann", 3), ("Bravo", "Bob", 3), ("Charlie", "Cid", 3)], 1));
    app.queue_is(&["Alpha 1"], 0);
    app.plays(1, "Alpha 1", true, 0);
    for part in [Part::Thumb, Part::Title] {
        app.bring("Charlie");
        let at = app.middle_of(part);
        app.finger(at);
        app.settle();
        assert_eq!(app.front(), "Alpha", "{part:?}");
    }
    app.bring("Bravo");
    let _ = app.sent();
    app.finger(APPEND);
    let sent = app.sent();
    assert!(matches!(&sent[..], [one] if one.starts_with("append(")), "{sent:?}");
    app.finger(PERSON);
    app.settle();
    assert_eq!((app.read(|r| r.browse.order(&r.snap).len()), app.front()), (1, "Bravo".into()));
}

#[gpui::test]
fn a_song_that_left_the_library_keeps_its_name_but_not_its_links(cx: &mut TestAppContext) {
    let all = [("Alpha", "Ann", 3), ("Bravo", "Bob", 3), ("Charlie", "Cid", 3)];
    let mut app = open(cx, records(&all, 1));
    app.resize(1600.0, 1000.0);
    app.queue_is(&["Bravo 1"], 0);
    app.plays(1, "Bravo 1", true, 0);
    let track = app.track("Bravo 1");
    app.adopt(records(&[all[0], all[2]], 2));
    app.settle();
    let front = app.front();
    app.says(1, track, true, 250);
    assert_eq!(app.labels(), ("Bravo 1".into(), "Bob".into(), "Bravo".into()));
    for part in [Part::Thumb, Part::Title, Part::Artist, Part::Album] {
        app.press_part(part);
    }
    app.settle();
    assert_eq!(app.front(), front);
    assert!(app.read(|r| r.browse.active_scope().is_none()));
    assert_eq!((app.tip(Part::Artist), app.tip(Part::Album)), ("Bob".into(), "Bravo".into()));
    // Pausing it still works.
    app.cx.simulate_keystrokes("space");
    assert_eq!(app.sent().last().unwrap(), "toggle");
    // A song nothing is known about says so by its file.
    app.queue_is(&["Alpha 1"], 0);
    app.says(1, TrackId(-7), true, 0);
    assert_eq!(app.labels(), ("song".into(), "".into(), "".into()));
}

// -------------------------------------------------------------------- seeking

#[gpui::test]
fn the_rail_shows_a_seek_at_once_and_sends_one_precise_one(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.plays_album("Alpha");
    assert_eq!(app.hint(), None, "no digits at rest");
    let rail = small().seek;
    let (x, y) = on(rail, 0.25);
    app.press(x, y);
    assert_eq!(app.hint().unwrap(), "Seek · 0:50 / 3:20");
    assert_eq!(app.sent(), [""; 0], "a click says where when it is let go");
    app.drag(on(rail, 0.5).0, 300.0);
    assert_eq!(app.hint().unwrap(), "Seek · 1:40 / 3:20", "wherever the pointer is");
    app.wait(90);
    assert_eq!(app.sent(), ["coarse 2 100000"]);
    app.drag(2000.0, 300.0);
    app.release(on(rail, 0.75).0, 20.0);
    // Moves that take long may send it somewhere on the way.
    let sent = app.sent();
    let (last, way) = sent.split_last().unwrap();
    assert!(last == "seek 2 150000" && way.iter().all(|s| s.starts_with("coarse")), "{sent:?}");
    // The old place is not shown again before the engine has gone to the new one.
    app.plays(2, "Alpha 2", true, 100_000);
    assert_eq!(app.read(|r| r.player.position(Instant::now())), Some(150_000));
    app.plays(2, "Alpha 2", true, 150_000);
    app.heard(AudioEvent::Seeked { key: QueueKey(2), position_ms: 149_990 });
    app.wait(20);
    assert!(app.read(|r| r.player.position(Instant::now())).unwrap() > 150_000, "and it plays on");
    app.wait(800);
    assert_eq!(app.hint(), None, "the digits go away");
}

#[gpui::test]
fn the_picture_is_later_than_the_rail(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    let now = Instant::now();
    assert_eq!(app.read(|r| r.player.heard(now)), None, "nothing plays");
    let track = app.track("Alpha 1");
    app.queue_is(&["Alpha 1"], 0);
    app.heard(AudioEvent::Status(PlaybackStatus {
        key: Some(QueueKey(1)),
        track: Some(track),
        playing: true,
        position_ms: 10_000,
        at: now,
        duration_ms: LONG,
        end_ms: None,
        volume: 0.68,
        muted: false,
        delay: Duration::from_millis(250),
    }));
    assert_eq!(app.read(|r| (r.player.position(now), r.player.heard(now))), (Some(10_000), Some(9.75)));
    let seek = app.read(|r| r.handle(Tip::Deck(Part::Seek)));
    app.focus(&seek);
    app.cx.simulate_keystrokes("right");
    let (bar, picture) = app.read(|r| (r.player.position(now).unwrap(), r.player.heard(now).unwrap()));
    assert!(bar >= 15_000, "{bar}");
    assert!((picture - (bar as f64 / 1000.0 - 0.25)).abs() < 1e-6, "{picture} s while the bar is at {bar} ms");
}

#[gpui::test]
fn a_seek_never_reaches_the_next_song(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    let rail = small().seek;
    let (x, y) = on(rail, 0.5);
    // Alpha 1 twice in a row: the same song, but not the same occurrence.
    app.queue_is(&["Alpha 1", "Alpha 1", "Bravo 1"], 0);
    app.plays(1, "Alpha 1", true, 0);
    let _ = app.sent();
    app.press(x, y);
    app.wait(90);
    assert_eq!(app.sent(), ["coarse 1 100000"]);
    app.plays(2, "Alpha 1", true, 0);
    assert_eq!(app.hint(), None);
    app.drag(x + 50.0, y);
    app.release(x + 60.0, y);
    app.wait(90);
    assert_eq!(app.sent(), [""; 0]);
    assert!(app.read(|r| r.player.position(Instant::now())).unwrap() < 1000);
    assert!(!app.read(|r| r.player.held()));

    // Next while the rail is held: the song it leaves goes back first.
    app.press(x, y);
    app.wait(90);
    let _ = app.sent();
    app.cx.simulate_keystrokes("shift-right");
    let sent = app.sent();
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert!(sent[0].starts_with("seek 2 ") && sent[1] == "next", "{sent:?}");
    app.release(x, y);
    assert_eq!(app.sent(), [""; 0]);
}

#[gpui::test]
fn a_seek_that_cannot_finish_goes_back(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.plays_album("Alpha");
    app.plays(2, "Alpha 2", false, 10_000);
    let (x, y) = on(small().seek, 0.5);
    // Escape, before and after the engine heard of it.
    app.press(x, y);
    app.cx.simulate_keystrokes("escape");
    assert_eq!((app.sent(), app.read(|r| r.player.position(Instant::now()))), (vec![], Some(10_000)));
    app.release(x, y);
    assert_eq!(app.sent(), [""; 0]);
    app.press(x, y);
    app.wait(90);
    app.cx.simulate_keystrokes("escape");
    assert_eq!(app.sent(), ["coarse 2 100000", "seek 2 10000"]);
    app.release(x, y);
    // The button came up somewhere else.
    app.press(x, y);
    app.wait(90);
    app.cx.simulate_mouse_move(point(px(x), px(y)), None, Modifiers::default());
    assert_eq!(app.sent(), ["coarse 2 100000", "seek 2 10000"]);
    // The window lost the keyboard, and with it the pointer.
    app.cx.update(|window, _| window.activate_window());
    app.cx.run_until_parked();
    app.press(x, y);
    app.wait(90);
    app.cx.deactivate_window();
    app.cx.run_until_parked();
    assert_eq!(app.sent(), ["coarse 2 100000", "seek 2 10000"]);
    assert!(!app.read(|r| r.player.held()));
}

#[gpui::test]
fn the_keyboard_seeks_by_five_seconds(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.plays_album("Alpha");
    app.plays(2, "Alpha 2", false, 10_000);
    app.cx.simulate_keystrokes("home");
    app.settle();
    let front = app.front();
    let seek = app.read(|r| r.handle(Tip::Deck(Part::Seek)));
    app.focus(&seek);
    assert_eq!(app.hint().unwrap(), "Seek · 0:10 / 3:20");
    app.cx.simulate_keystrokes("right");
    assert_eq!(app.sent(), ["seek 2 15000"]);
    assert_eq!(app.hint().unwrap(), "Seek · 0:15 / 3:20");
    app.cx.simulate_keystrokes("up left left left left");
    assert_eq!(app.hint().unwrap(), "Seek · 0:00 / 3:20");
    app.wait(90);
    let sent = app.sent();
    assert!(sent.len() < 5 && sent.last().unwrap() == "seek 2 0", "quick presses go out as one: {sent:?}");
    app.wait(90);
    app.cx.simulate_keystrokes("end");
    assert_eq!(app.sent(), ["seek 2 200000"]);
    app.wait(90);
    app.cx.simulate_keystrokes("home");
    assert_eq!(app.sent(), ["seek 2 0"]);
    assert_eq!(app.front(), front, "the covers stay");
    app.cx.simulate_keystrokes("space");
    assert_eq!(app.sent(), ["toggle"]);
}

/// A length nobody knows: the time still passes, and nothing pretends to more.
#[gpui::test]
fn a_song_of_unknown_length_shows_the_time_alone(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.cx.simulate_keystrokes("home");
    app.rest();
    app.queue_is(&["Alpha 1"], 0);
    app.heard(AudioEvent::Status(PlaybackStatus {
        key: Some(QueueKey(1)),
        track: Some(TrackId(-7)),
        playing: true,
        position_ms: 72_100,
        at: Instant::now(),
        duration_ms: 0,
        end_ms: None,
        volume: 0.68,
        muted: false,
        delay: Duration::ZERO,
    }));
    let seek = app.read(|r| r.handle(Tip::Deck(Part::Seek)));
    app.focus(&seek);
    assert_eq!(app.hint().unwrap(), "1:12");
    let rail = small().seek;
    let at = app.read(|r| r.deck_tip_rect(Part::Seek, Instant::now())).unwrap();
    assert_eq!(middle(at).0, middle(rail).0, "over the rail, not at an end of it");
    assert!(app.read(|r| r.player.ticking()), "the seconds go on");
    app.wait(1_000);
    assert_eq!(app.hint().unwrap(), "1:13");
    let spoken = app.spoken();
    assert!(spoken.contains("1:13, length unknown"), "{spoken}");
    assert!(!spoken.contains("1:13 of"), "{spoken}");
    // It cannot be moved, by key or by pointer.
    let _ = app.sent();
    app.cx.simulate_keystrokes("right end");
    app.click(middle(rail));
    assert_eq!(app.sent(), [""; 0]);
    assert!(!app.read(|r| r.player.held()));
}

#[gpui::test]
fn a_rail_that_is_held_keeps_its_place_when_the_window_is_resized(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.resize(1600.0, 1000.0);
    app.plays_album("Alpha");
    let (x, y) = on(large().seek, 0.25);
    app.press(x, y);
    app.resize(420.0, 880.0);
    let rail = parts(&frame(420.0, 880.0)).seek;
    let (x, y) = on(rail, 0.5);
    app.drag(x, y);
    assert_eq!(app.hint().unwrap(), "Seek · 1:40 / 3:20", "measured on the rail that is there");
    app.release(on(rail, 0.75).0, y);
    assert_eq!(app.sent().last().unwrap(), "seek 2 150000");
    assert!(!app.read(|r| r.player.held()));

    // The volume has no rail in a narrower window.
    app.resize(1600.0, 1000.0);
    let _ = app.saved();
    let (x, y) = on(large().volume.unwrap(), 0.25);
    app.press(x, y);
    assert!(app.read(|r| r.player.held()));
    app.resize(840.0, 1400.0);
    assert!(!app.read(|r| r.player.held()), "nothing is left to hold");
    assert_eq!(app.saved(), [(25, false)], "it stays where it was heard");
    let _ = app.sent();
    app.release(x, y);
    app.resize(1600.0, 1000.0);
    app.drag(on(large().volume.unwrap(), 0.9).0, y);
    assert_eq!(app.sent(), [""; 0]);
    // What the pointer passes has its hints again.
    let (x, y) = middle(large().next);
    app.cx.simulate_mouse_move(point(px(x), px(y)), None, Modifiers::default());
    std::thread::sleep(Duration::from_millis(365));
    assert_eq!(app.hint().unwrap(), "Next song");
}

// -------------------------------------------------------------------- seeking in the engine

/// A window whose engine plays files of ten seconds, no faster than the test
/// lets it.
struct Live<'a> {
    app: App<'a>,
    sink: StepControl,
    _songs: tempfile::TempDir,
}

const RATE: u32 = 8_000;
const SONG: u64 = 10_000;

/// Ten seconds of near silence.
fn write_song(path: &std::path::Path) {
    let data = RATE * 2 * (SONG / 1000) as u32;
    let mut wav = Vec::with_capacity(44 + data as usize);
    wav.extend(b"RIFF");
    wav.extend((36 + data).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    for half in [1u16, 1] {
        wav.extend(half.to_le_bytes()); // PCM, one channel
    }
    wav.extend(RATE.to_le_bytes());
    wav.extend((RATE * 2).to_le_bytes());
    for half in [2u16, 16] {
        wav.extend(half.to_le_bytes()); // bytes a frame, bits a sample
    }
    wav.extend(b"data");
    wav.extend(data.to_le_bytes());
    wav.extend((0..data / 2).flat_map(|i| ((i % 7) as i16).to_le_bytes()));
    std::fs::write(path, wav).unwrap();
}

/// Two songs in the queue, with the one at `start` playing.
fn live(cx: &mut TestAppContext, start: usize) -> Live<'_> {
    let (sink, control) = StepSink::new();
    let none = Arc::new(Snapshot::from_parts(vec![], vec![], vec![], 0));
    let mut app = start_on(cx, none, MotionPref::Full, SavedVolume::default(), Box::new(sink));
    app.adopt(library(&TITLES, 1, |_| None));
    let songs = tempfile::tempdir().unwrap();
    let items: Vec<QueueItem> = ["Alpha 1", "Alpha 2"]
        .map(|title| {
            let path = songs.path().join(format!("{title}.wav"));
            write_song(&path);
            QueueItem { key: QueueKey(0), track: app.track(title), path: path.as_path().into() }
        })
        .into();
    app.read(|r| r.send_queue(AudioCmd::Replace { items, start, play: true }));
    let mut live = Live { app, sink: control, _songs: songs };
    live.run(200);
    let title = live.app.labels().0;
    assert_eq!((title.as_str(), live.state().1), (["Alpha 1", "Alpha 2"][start], true));
    live
}

#[gpui::test]
fn line_analysis_supplies_the_meter_before_switching_to_overtones(cx: &mut TestAppContext) {
    TRIED.set(Experiments::parse("line-by-line").unwrap());
    let mut live = live(cx, 0);
    live.app.keys("f");
    assert!(live.app.read(|r| r.line_by_line_on()));
    for _ in 0..100 {
        live.run(20);
        if live.app.read(|r| r.listening_levels().is_some()) {
            break;
        }
    }
    let levels = live.app.read(|r| r.listening_levels()).expect("the line worker measured the song");
    assert_eq!(levels.len(), (SONG / 50) as usize);
    assert!(live.app.read(|r| !r.line_by_line.will_measure(r.playing.unwrap())));
    // By way of the Sleeve, which has no use for them.
    live.app.turns_to(ListeningStyle::Sleeve);
    live.app.turns_to(ListeningStyle::Overtones);
    assert!(Arc::ptr_eq(&levels, &live.app.read(|r| r.listening_levels()).unwrap()));
}

#[gpui::test]
fn both_artworks_share_the_playing_songs_measurement(cx: &mut TestAppContext) {
    TRIED.set(Experiments::parse("overtones").unwrap());
    let mut live = live(cx, 0);
    live.app.keys("f");
    // Listening also works with the original player, without Drawn.
    for _ in 0..50 {
        live.run(20);
        if live.app.read(|r| r.listening_levels().is_some()) {
            break;
        }
    }
    let first = live.app.read(|r| r.listening_levels()).expect("the playing song was measured");
    assert_eq!(first.len(), (SONG / 50) as usize);
    let before = live.state().0;
    live.app.keys("v");
    let second = live.app.read(|r| r.listening_levels()).unwrap();
    assert!(Arc::ptr_eq(&first, &second));
    assert_eq!(live.state().0, before);
    assert!(live.app.read(|r| r.line_by_line_on()));
}

/// The deck with its lines is not drawn while the view rests, and the threads need the
/// loudness of every song all the same.
#[gpui::test]
fn songs_are_measured_while_the_controls_are_away(cx: &mut TestAppContext) {
    for style in ["playbar,overtones", "playbar,line-by-line"] {
        TRIED.set(Experiments::parse(style).unwrap());
        let mut app = open_with(cx, library(&TITLES, 1, |_| None), MotionPref::Reduced);
        let songs = tempfile::tempdir().unwrap();
        let items: Arc<[QueueItem]> = (1..)
            .zip(["Alpha 1", "Alpha 2", "Alpha 3"])
            .map(|(key, title)| {
                let path = songs.path().join(format!("{title}.wav"));
                write_song(&path);
                QueueItem { key: QueueKey(key), track: app.track(title), path: path.as_path().into() }
            })
            .collect();
        for (cursor, title) in ["Alpha 1", "Alpha 2", "Alpha 3"].into_iter().enumerate() {
            app.heard(AudioEvent::Queue { items: items.clone(), cursor: Some(cursor) });
            app.plays(cursor as u64 + 1, title, true, 0);
            if cursor == 0 {
                app.keys("f");
                app.leave_alone();
            }
            for _ in 0..200 {
                if app.read(|r| r.listening_levels().is_some()) {
                    break;
                }
                app.wait(10);
            }
            assert!(app.rests());
            assert!(app.read(|r| r.listening_levels().is_some()), "{style}: {title}");
        }
    }
}

/// `rows` as a frame would ask for them, until `done`.
fn measure_until(live: &mut Live, rows: bool, done: impl Fn(&PhlowRoot) -> bool) {
    for _ in 0..300 {
        live.measure(rows);
        if live.app.read(&done) {
            return;
        }
        live.run(20);
        live.app.read(|r| {
            for title in ["Alpha 1", "Alpha 2"] {
                let track = r.snap.tracks.iter().find(|t| &*t.title == title).unwrap().id;
                assert!(r.song_rows(track).is_none() || r.is_measured(track), "both come at once");
            }
        });
    }
    panic!("it was never measured");
}

#[gpui::test]
fn one_pass_measures_the_loudness_and_the_rows(cx: &mut TestAppContext) {
    let mut live = live(cx, 0);
    let (first, second) = (live.app.track("Alpha 1"), live.app.track("Alpha 2"));
    measure_until(&mut live, true, |r| r.is_measured(first));
    let rows = live.app.read(|r| r.song_rows(first)).expect("they come with the loudness");
    assert_eq!(rows.frames(), 600);
    assert!(live.app.read(|r| r.song_rows(second).is_none()));
    measure_until(&mut live, true, |r| r.is_measured(second));
    assert!(live.app.read(|r| r.song_rows(second)).is_some());
    live.measure(true);
    assert_eq!(live.app.read(|r| r.being_measured()), None);
}

#[gpui::test]
fn without_a_scene_no_rows_are_made(cx: &mut TestAppContext) {
    let mut live = live(cx, 0);
    let (first, second) = (live.app.track("Alpha 1"), live.app.track("Alpha 2"));
    measure_until(&mut live, false, |r| r.is_measured(first) && r.is_measured(second));
    live.measure(false);
    assert_eq!(live.app.read(|r| r.being_measured()), None);
    assert!(live.app.read(|r| r.song_rows(first).is_none() && r.song_rows(second).is_none()));
}

#[gpui::test]
fn choosing_a_scene_starts_the_right_pass(cx: &mut TestAppContext) {
    let mut live = live(cx, 0);
    let (first, second) = (live.app.track("Alpha 1"), live.app.track("Alpha 2"));
    let measuring = |live: &mut Live| live.app.read(|r| r.being_measured());
    live.measure(false);
    assert_eq!(measuring(&mut live), Some((first, false)));
    live.measure(true);
    assert_eq!(measuring(&mut live), Some((first, true)), "the pass starts again, with rows");
    live.measure(false);
    assert_eq!(measuring(&mut live), Some((first, true)), "it measures the loudness too");
    live.measure(true);
    assert_eq!(measuring(&mut live), Some((first, true)));
    measure_until(&mut live, true, |r| r.song_rows(first).is_some());
    measure_until(&mut live, true, |r| r.song_rows(second).is_some());
    live.measure(false);
    assert!(live.app.read(|r| r.song_rows(first).is_some()), "what was made stays");
}

#[gpui::test]
fn a_song_of_known_loudness_gets_a_pass_for_its_rows(cx: &mut TestAppContext) {
    let mut live = live(cx, 0);
    let (first, second) = (live.app.track("Alpha 1"), live.app.track("Alpha 2"));
    measure_until(&mut live, false, |r| r.is_measured(first) && r.is_measured(second));
    live.measure(true);
    assert_eq!(live.app.read(|r| r.being_measured()), Some((first, true)));
    live.measure(false);
    assert_eq!(live.app.read(|r| r.being_measured()), None, "nobody wants them any more");
    measure_until(&mut live, true, |r| r.song_rows(first).is_some());
    // The next song's file is gone by now. It keeps its lines, and is tried once.
    std::fs::remove_file(live._songs.path().join("Alpha 2.wav")).unwrap();
    live.measure(false);
    live.run(20);
    measure_until(&mut live, true, |r| r.being_measured().is_none());
    assert!(live.app.read(|r| r.song_rows(second).is_none() && r.is_measured(second)));
}

#[gpui::test]
fn a_first_pass_that_fails_halfway_leaves_nothing_and_is_not_tried_again(cx: &mut TestAppContext) {
    let mut live = live(cx, 0);
    let (first, second) = (live.app.track("Alpha 1"), live.app.track("Alpha 2"));
    let good = concat!(env!("CARGO_MANIFEST_DIR"), "/../phlow-library/tests/fixtures/lib/Alpha/Fixture One/01.mp3");
    let mut bytes = std::fs::read(good).unwrap();
    for (i, b) in bytes.iter_mut().enumerate().skip(3400) {
        *b = (i as u32).wrapping_mul(2654435761).to_le_bytes()[3];
    }
    std::fs::write(live._songs.path().join("Alpha 2.wav"), bytes).unwrap();
    measure_until(&mut live, true, |r| r.is_measured(first));
    live.measure(true);
    assert_eq!(live.app.read(|r| r.being_measured()), Some((second, true)));
    measure_until(&mut live, true, |r| r.being_measured().is_none());
    assert!(live.app.read(|r| !r.is_measured(second) && r.song_rows(second).is_none()));
    live.measure(true);
    assert_eq!(live.app.read(|r| r.being_measured()), None);
}

/// The library of [`live`] after a scan that found another file for each of `titles`.
fn replaced(generation: u64, titles: &[&str]) -> Arc<Snapshot> {
    let mut snap = Arc::into_inner(library(&TITLES, generation, |_| None)).unwrap();
    snap.tracks.iter_mut().filter(|t| titles.contains(&&*t.title)).for_each(|t| t.file.size += 1);
    Arc::new(snap)
}

#[gpui::test]
fn a_replaced_file_is_measured_again(cx: &mut TestAppContext) {
    let mut live = live(cx, 0);
    let (first, second) = (live.app.track("Alpha 1"), live.app.track("Alpha 2"));
    measure_until(&mut live, true, |r| r.is_measured(first));
    live.measure(true);
    assert_eq!(live.app.read(|r| r.being_measured()), Some((second, true)));
    live.app.adopt(replaced(2, &["Alpha 2"]));
    assert_eq!(live.app.read(|r| r.being_measured()), None, "that pass read the old file");
    measure_until(&mut live, true, |r| r.is_measured(second));
    live.app.adopt(replaced(3, &["Alpha 2"]));
    assert!(live.app.read(|r| r.is_measured(second) && r.song_rows(second).is_some()), "no file has changed");
    live.app.adopt(replaced(4, &[]));
    assert!(live.app.read(|r| !r.is_measured(second) && r.song_rows(second).is_none()));
    assert!(live.app.read(|r| r.is_measured(first) && r.song_rows(first).is_some()), "the others stay");
    measure_until(&mut live, true, |r| r.is_measured(second) && r.song_rows(second).is_some());
}

#[gpui::test]
fn the_playing_song_keeps_its_loudness_when_its_file_is_replaced(cx: &mut TestAppContext) {
    let mut live = live(cx, 0);
    let first = live.app.track("Alpha 1");
    measure_until(&mut live, false, |r| r.is_measured(first));
    let heard = live.app.read(|r| r.loudness(first)).unwrap();
    // Another file takes its place. The engine plays on from the one it has opened.
    let (path, other) = (live._songs.path().join("Alpha 1.wav"), live._songs.path().join("other.wav"));
    let mut wav = std::fs::read(&path).unwrap();
    wav[44..].as_chunks_mut::<2>().0.iter_mut().for_each(|s| *s = 9000i16.to_le_bytes());
    std::fs::write(&other, wav).unwrap();
    std::fs::rename(&other, &path).unwrap();
    live.app.adopt(replaced(2, &["Alpha 1"]));
    assert!(Arc::ptr_eq(&heard, &live.app.read(|r| r.loudness(first)).unwrap()));
    measure_until(&mut live, true, |r| r.song_rows(first).is_some());
    assert!(Arc::ptr_eq(&heard, &live.app.read(|r| r.loudness(first)).unwrap()), "nor does a pass change it");

    live.app.press_part(Part::Next);
    live.run(200);
    assert_eq!(live.app.labels().0, "Alpha 2");
    assert!(live.app.read(|r| !r.is_measured(first) && r.song_rows(first).is_none()), "now it is over");
    live.app.press_part(Part::Previous);
    live.run(200);
    assert_eq!(live.app.labels().0, "Alpha 1");
    measure_until(&mut live, true, |r| r.is_measured(first));
    let now = live.app.read(|r| r.loudness(first)).unwrap();
    assert!(now[0] > 100.0 * heard[0], "{} and {}", now[0], heard[0]);
}

impl Live<'_> {
    fn measure(&mut self, rows: bool) {
        self.app.root.update(self.app.cx, |r, cx| r.measure_songs(rows, cx));
    }

    /// Lets `ms` pass for the window, its timers and the engine alike. The sink
    /// never gets ahead of the window, however slow this machine is.
    fn run(&mut self, ms: u64) {
        for _ in 0..ms / 10 {
            self.app.wait(10);
            self.sink.render_now((RATE / 100) as usize);
            assert!(self.app.read(|r| r.audio.sync(Duration::from_secs(5))));
            while let Ok(e) = self.app.audio.try_recv() {
                self.app.heard(e);
            }
        }
    }

    /// The occurrence that plays, whether it does, and where it is.
    fn state(&mut self) -> (Option<QueueKey>, bool, u64) {
        self.app.read(|r| (r.player.key(), r.sounding, r.player.position(Instant::now()).unwrap_or(0)))
    }
}

#[gpui::test]
fn a_rail_held_at_its_end_stays_in_the_song(cx: &mut TestAppContext) {
    let rail = small().seek;
    let at = |along: f32| on(rail, along);
    // In the middle of the queue, and at its end, where nothing would follow.
    for start in [0, 1] {
        let mut live = live(cx, start);
        let song = live.state().0;
        let hold_the_end = |live: &mut Live| {
            live.app.press(at(0.5).0, at(0.5).1);
            live.app.drag(at(1.0).0, at(1.0).1);
            assert!(live.app.read(|r| r.player.held()));
        };
        hold_the_end(&mut live);
        // Much longer than what is left of the song there.
        for held in 0..25 {
            live.run(100);
            let (key, playing, shown) = live.state();
            assert_eq!((key, playing, shown), (song, true, SONG), "{start}: after {held} tenths of a second");
        }
        assert!(live.app.read(|r| r.player.held()));
        live.app.drag(at(0.5).0, at(0.5).1);
        live.run(100);
        live.app.release(at(0.5).0, at(0.5).1);
        live.run(300);
        let (key, playing, now) = live.state();
        assert_eq!((key, playing), (song, true), "{start}: it plays on where it was let go");
        assert!((5_000..6_500).contains(&now), "{start}: {now}");

        // Escape goes back to where the song was.
        hold_the_end(&mut live);
        let _ = live.app.sent();
        live.run(1_500);
        let sent = live.app.sent();
        assert!(sent.len() >= 2 && sent.iter().all(|s| s.ends_with(" 9000")), "{sent:?}");
        live.app.cx.simulate_keystrokes("escape");
        live.run(300);
        live.app.release(at(1.0).0, at(1.0).1);
        let (key, playing, now) = live.state();
        assert_eq!((key, playing), (song, true), "{start}: after Escape");
        assert!((5_000..7_500).contains(&now), "{start}: {now}");

        // Let go at the end, it is over.
        hold_the_end(&mut live);
        live.app.release(at(1.0).0, at(1.0).1);
        live.run(400);
        let (key, playing, _) = live.state();
        assert_eq!(playing, start == 0, "{start}");
        assert_eq!(key != song, start == 0, "{start}");
    }
}

// -------------------------------------------------------------------- the rails and the rest of the keys

#[gpui::test]
fn enter_on_a_rail_plays_nothing(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.resize(1600.0, 1000.0);
    app.plays_album("Alpha");
    for part in [Part::Seek, Part::Volume] {
        let rail = app.read(|r| r.handle(Tip::Deck(part)));
        app.focus(&rail);
        app.tap("enter");
        assert_eq!(app.sent(), [""; 0], "{part:?}");
    }
}

#[gpui::test]
fn the_arrows_with_shift_skip_from_a_rail_too(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.resize(1600.0, 1000.0);
    app.plays_album("Alpha");
    for part in [Part::Seek, Part::Volume] {
        let rail = app.read(|r| r.handle(Tip::Deck(part)));
        app.focus(&rail);
        app.cx.simulate_keystrokes("shift-right shift-left");
        assert_eq!(app.sent(), ["next", "previous"], "{part:?}");
    }
}

/// The colour strip moves the covers. A slip of the Shift key must not change
/// what plays.
#[gpui::test]
fn the_arrows_with_shift_do_nothing_on_the_colour_strip(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.plays_album("Alpha");
    app.bring("Echo");
    let strip = app.read(|r| r.handle(Tip::Strip));
    app.focus(&strip);
    let _ = app.sent();
    app.cx.simulate_keystrokes("shift-right shift-left shift-right");
    app.settle();
    assert_eq!((app.sent(), app.front()), (vec![], "Echo".into()));
    app.cx.simulate_keystrokes("right");
    app.settle();
    assert_eq!(app.front(), "Foxtrot", "without it they still move");
}

#[gpui::test]
fn enter_on_the_strip_plays_the_record_the_covers_are_going_to(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.bring("Alpha");
    let _ = app.queue();
    let strip = app.read(|r| r.handle(Tip::Strip));
    app.focus(&strip);
    app.cx.simulate_keystrokes("right right right");
    app.frame();
    assert!(app.read(|r| r.stack.travelling()));
    assert_ne!(app.front(), "Delta", "still on the way");
    app.tap("enter");
    assert_eq!(app.queued(), Some(("Delta 1".into(), 0)));
    app.settle();
    assert_eq!(app.front(), "Delta");
    app.tap("enter");
    assert_eq!(app.queued(), Some(("Delta 1".into(), 0)), "and at rest the one in front");
}

/// GPUI presses a link when the key comes up.
#[gpui::test]
fn a_key_on_the_song_is_about_the_song_it_went_down_on(cx: &mut TestAppContext) {
    let all = [("Alpha", "Ann", 3), ("Bravo", "Bob", 3), ("Charlie", "Cid", 3), ("Delta", "Cid", 3)];
    let mut app = open(cx, records(&all, 1));
    app.resize(1600.0, 1000.0);
    for part in [Part::Title, Part::Album, Part::Artist] {
        for key in ["enter", "space"] {
            app.queue_is(&["Alpha 1", "Delta 1"], 0);
            app.plays(1, "Alpha 1", true, 0);
            app.bring("Bravo");
            let link = app.read(|r| r.handle(Tip::Deck(part)));
            app.focus(&link);
            app.cx.simulate_keystrokes(key);
            app.plays(2, "Delta 1", true, 0);
            let keystroke = gpui::Keystroke { key: key.into(), ..Default::default() };
            app.cx.simulate_event(gpui::KeyUpEvent { keystroke });
            app.settle();
            assert_eq!(app.front(), "Alpha", "{part:?} {key}");
            assert_eq!(app.read(|r| r.browse.order(&r.snap).len()), if part == Part::Artist { 1 } else { 4 }, "{part:?}");
            app.focus(&link);
            app.tap(key);
            app.settle();
            assert_eq!(app.front(), "Delta", "{part:?} {key}: the next press is about the next song");
            app.root.update(app.cx, |r, cx| {
                r.browse.set_view(View::Albums { scope: None }, &r.snap);
                r.show_order(cx);
            });
            app.settle();
            let covers = app.read(|r| r.rail_focus.clone());
            app.focus(&covers);
        }
    }
}

// -------------------------------------------------------------------- volume

#[gpui::test]
fn volume_follows_the_pointer_the_keys_and_the_speaker(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.resize(1600.0, 1000.0);
    assert_eq!(app.sent()[0], "volume 0.68");
    let rail = large().volume.unwrap();
    let (x, y) = on(rail, 0.25);
    app.press(x, y);
    assert_eq!(app.hint().unwrap(), "Volume · 25%");
    app.drag(on(rail, 0.5).0, 40.0);
    app.drag(0.0, 40.0);
    app.release(0.0, 40.0);
    assert_eq!(app.sent(), ["volume 0.25", "volume 0.50", "volume 0.00"]);
    assert_eq!(app.tip(Part::Speaker), "Unmute");
    assert!(!app.read(|r| r.player.mark_shown()), "the speaker says it");
    app.press_part(Part::Speaker);
    assert_eq!(app.sent(), ["volume 0.68"], "what it was before the slide");
    // M is the same button, and turning the volume is meant to be heard.
    app.cx.simulate_keystrokes("m");
    assert_eq!((app.sent(), app.tip(Part::Speaker)), (vec!["setmuted(true)".into()], "Unmute".into()));
    let volume = app.read(|r| r.handle(Tip::Deck(Part::Volume)));
    app.focus(&volume);
    app.cx.simulate_keystrokes("right");
    assert_eq!(app.sent(), ["volume 0.69", "setmuted(false)"]);
    app.cx.simulate_keystrokes("left down home left end right");
    assert_eq!(app.sent(), ["volume 0.68", "volume 0.67", "volume 0.00", "volume 1.00"]);
    // Escape puts a slide back.
    app.press(x, y);
    app.cx.simulate_keystrokes("escape");
    app.release(x, y);
    assert_eq!(app.sent(), ["volume 0.25", "volume 1.00"]);
}

/// Escape puts back all of it: a slide that began in silence ends in silence,
/// and that is what the next start finds.
#[gpui::test]
fn escape_from_a_slide_leaves_the_sound_muted(cx: &mut TestAppContext) {
    let saved = SavedVolume { level: 0.31, muted: true };
    let mut app = start_at(cx, library(&TITLES, 1, |_| None), MotionPref::Full, saved);
    app.resize(1600.0, 1000.0);
    let _ = app.sent();
    let (x, y) = on(large().volume.unwrap(), 0.25);
    app.press(x, y);
    assert_eq!(app.sent(), ["volume 0.25", "setmuted(false)"], "moving it is meant to be heard");
    app.drag(on(large().volume.unwrap(), 0.5).0, y);
    app.cx.simulate_keystrokes("escape");
    app.release(x, y);
    assert_eq!(app.sent(), ["volume 0.50", "volume 0.31", "setmuted(true)"]);
    assert_eq!(app.tip(Part::Speaker), "Unmute");
    assert_eq!(app.saved(), [], "nothing is different");
    // Muted a moment before: that still has to be written.
    app.cx.simulate_keystrokes("m");
    assert_eq!(app.saved(), [(31, false)]);
    app.cx.simulate_keystrokes("m");
    app.press(x, y);
    app.cx.simulate_keystrokes("escape");
    app.release(x, y);
    assert_eq!(app.saved(), [(31, true)]);
    // Unless it was turned to nothing, the speaker brings the same level back.
    let _ = app.sent();
    app.press_part(Part::Speaker);
    assert_eq!(app.sent(), ["setmuted(false)"]);
}

#[gpui::test]
fn the_speaker_undoes_a_whole_run_of_keys(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.resize(1600.0, 1000.0);
    let volume = app.read(|r| r.handle(Tip::Deck(Part::Volume)));
    app.focus(&volume);
    for _ in 0..68 {
        app.cx.simulate_keystrokes("left");
    }
    assert_eq!(app.sent().last().unwrap(), "volume 0.00");
    app.cx.simulate_keystrokes("m");
    assert_eq!(app.sent(), ["volume 0.68"], "not the last percent on the way down");
    // Left alone for a while, the level it has is the one to come back to.
    for _ in 0..10 {
        app.cx.simulate_keystrokes("left");
    }
    app.wait(1_050);
    app.cx.simulate_keystrokes("left left home m");
    assert_eq!(app.sent().last().unwrap(), "volume 0.58");
    // A slide starts anew, however soon it follows the keys.
    app.cx.simulate_keystrokes("left left");
    let (x, y) = on(large().volume.unwrap(), 0.4);
    app.press(x, y);
    app.release(x, y);
    app.focus(&volume);
    app.cx.simulate_keystrokes("home m");
    assert_eq!(app.sent().last().unwrap(), "volume 0.40");
}

impl App<'_> {
    /// What a screen reader is told of the window.
    pub(super) fn spoken(&mut self) -> String {
        self.cx.simulate_accessibility_activation();
        self.frame();
        self.cx.update(|window, _| window.debug_a11y_tree_json()).expect("a tree")
    }

    /// The volumes to remember since the last call, once any wait is over.
    fn saved(&mut self) -> Vec<(u32, bool)> {
        self.cx.executor().advance_clock(Duration::from_secs(2));
        self.cx.run_until_parked();
        self.saved_at_once()
    }

    fn saved_at_once(&mut self) -> Vec<(u32, bool)> {
        self.volumes.try_iter().map(|v| ((v.level * 100.0).round() as u32, v.muted)).collect()
    }
}

#[gpui::test]
fn the_volume_is_remembered_once_it_is_settled(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.resize(1600.0, 1000.0);
    // The engine is silenced from outside, as by `--mute`, and says so.
    app.plays_album("Alpha");
    assert_eq!(app.saved(), [], "nobody has touched it");
    let rail = large().volume.unwrap();
    let (x, y) = on(rail, 0.25);
    app.press(x, y);
    for at in [0.3, 0.4, 0.5] {
        app.drag(on(rail, at).0, y);
        assert_eq!(app.saved(), [], "still held");
    }
    app.release(on(rail, 0.5).0, y);
    assert_eq!(app.saved(), [(50, false)]);
    // A slide to nothing, which leaves what the speaker brings back.
    app.press(x, y);
    app.drag(0.0, y);
    app.release(0.0, y);
    assert_eq!(app.saved(), [(0, false)]);
    app.press_part(Part::Speaker);
    assert_eq!(app.saved(), [(50, false)]);
    // A held arrow key is one change.
    let volume = app.read(|r| r.handle(Tip::Deck(Part::Volume)));
    app.focus(&volume);
    for _ in 0..20 {
        app.cx.simulate_keystrokes("right");
        app.cx.executor().advance_clock(Duration::from_millis(40));
    }
    assert_eq!(app.saved_at_once(), []);
    assert_eq!(app.saved(), [(70, false)]);
    app.cx.simulate_keystrokes("m");
    assert_eq!(app.saved(), [(70, true)]);
    // There and back is no change.
    app.cx.simulate_keystrokes("m m");
    app.press(x, y);
    app.cx.simulate_keystrokes("escape");
    app.release(x, y);
    assert_eq!(app.saved(), [], "still muted");
    app.cx.simulate_keystrokes("m");
    assert_eq!(app.saved(), [(70, false)]);
    let _ = app.sent();
    app.focus(&volume);
    app.cx.simulate_keystrokes("left right");
    assert_eq!(app.sent(), ["volume 0.69", "volume 0.70"]);
    assert_eq!(app.saved(), []);
    // Quitting does not wait.
    app.cx.simulate_keystrokes("left");
    app.quit();
    assert_eq!(app.saved_at_once(), [(69, false)]);
}

#[gpui::test]
fn quitting_in_the_middle_of_a_slide_remembers_the_volume_before_it(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.resize(1600.0, 1000.0);
    app.cx.simulate_keystrokes("m");
    assert_eq!(app.saved(), [(68, true)]);
    let volume = app.read(|r| r.handle(Tip::Deck(Part::Volume)));
    app.focus(&volume);
    // The key's change has not been remembered yet when the pointer comes.
    app.cx.simulate_keystrokes("left");
    let (x, y) = on(large().volume.unwrap(), 0.9);
    app.press(x, y);
    app.drag(on(large().volume.unwrap(), 0.2).0, y);
    app.quit();
    assert_eq!(app.saved_at_once(), [(67, false)]);
}

#[gpui::test]
fn a_remembered_volume_is_there_before_the_first_song(cx: &mut TestAppContext) {
    let saved = SavedVolume { level: 0.31, muted: true };
    let mut app = start_at(cx, library(&TITLES, 1, |_| None), MotionPref::Full, saved);
    app.resize(1600.0, 1000.0);
    assert_eq!(app.sent()[..2], ["volume 0.31", "setmuted(true)"]);
    assert_eq!(app.tip(Part::Speaker), "Unmute");
    app.press_part(Part::Speaker);
    assert_eq!(app.sent(), ["setmuted(false)"]);
    assert_eq!(app.saved(), [(31, false)]);
}

#[gpui::test]
fn the_speaker_brings_sound_back_after_a_start_at_nothing(cx: &mut TestAppContext) {
    let saved = SavedVolume { level: 0.0, muted: false };
    let mut app = start_at(cx, library(&TITLES, 1, |_| None), MotionPref::Full, saved);
    app.resize(1600.0, 1000.0);
    assert_eq!(app.sent()[0], "volume 0.00");
    app.press_part(Part::Speaker);
    assert_eq!(app.sent(), ["volume 0.68"]);
}

#[gpui::test]
fn a_first_run_mutes_nothing_and_leaves_nothing_to_remember(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    let sent = app.sent();
    assert_eq!(sent[0], "volume 0.68");
    assert!(!sent.iter().any(|s| s.starts_with("setmuted")), "{sent:?}");
    app.quit();
    assert_eq!(app.saved(), []);
}

// -------------------------------------------------------------------- waking

#[gpui::test]
fn the_window_wakes_for_a_new_pixel_and_for_nothing_else(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.rest();
    app.queue_is(&["Alpha 1"], 0);
    let woken = Rc::new(Cell::new(0));
    let count = woken.clone();
    let root = app.root.clone();
    app.cx.update(|_, cx| cx.observe(&root, move |_, _| count.set(count.get() + 1)).detach());
    let track = app.track("Alpha 1");
    let began = Instant::now();
    // An hour: a pixel of the bar takes seconds.
    let at = |playing: bool, ms: u64| {
        AudioEvent::Status(PlaybackStatus {
            key: Some(QueueKey(1)),
            track: Some(track),
            playing,
            position_ms: ms,
            at: began + Duration::from_millis(ms),
            duration_ms: 3_600_000,
            end_ms: None,
            volume: 0.68,
            muted: false,
            delay: Duration::ZERO,
        })
    };
    app.heard(at(true, 0));
    assert_eq!(woken.get(), 1);
    for ms in [1, 2, 3, 4] {
        app.heard(at(true, ms));
    }
    assert_eq!(woken.get(), 1, "the same pixel");
    assert!(app.read(|r| r.player.ticking()), "one timer waits for the next");
    app.heard(at(false, 5));
    assert_eq!(woken.get(), 2);
    assert!(!app.read(|r| r.player.ticking()), "a paused song moves nothing");
    app.heard(at(false, 1_800_000));
    assert_eq!(woken.get(), 3, "a jump shows");
    app.heard(at(true, 1_800_000));
    assert!(app.read(|r| r.player.ticking()));
    app.heard(AudioEvent::Status(PlaybackStatus {
        key: None,
        track: None,
        playing: false,
        position_ms: 0,
        at: Instant::now(),
        duration_ms: 0,
        end_ms: None,
        volume: 0.68,
        muted: false,
        delay: Duration::ZERO,
    }));
    assert!(!app.read(|r| r.player.ticking()));
}

/// On another workspace nobody sees the bar grow.
#[gpui::test]
fn a_window_out_of_sight_sleeps(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.rest();
    app.plays_album("Alpha");
    assert!(app.read(|r| r.player.ticking()));
    app.cx.simulate_visibility_change(WindowVisibility::Hidden);
    app.cx.run_until_parked();
    assert!(!app.read(|r| r.player.ticking()));
    let woken = Rc::new(Cell::new(0));
    let count = woken.clone();
    let root = app.root.clone();
    app.cx.update(|_, cx| cx.observe(&root, move |_, _| count.set(count.get() + 1)).detach());
    app.plays(2, "Alpha 2", true, 100_000);
    app.plays(2, "Alpha 2", true, 100_250);
    assert_eq!(woken.get(), 0);
    assert!(!app.read(|r| r.player.ticking()));
    app.cx.simulate_visibility_change(WindowVisibility::Visible);
    app.cx.run_until_parked();
    assert!(woken.get() > 0);
    assert!(app.read(|r| r.player.ticking()));
}

// -------------------------------------------------------------------- failures

#[gpui::test]
fn a_failure_stays_in_the_deck_until_the_next_try(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.queue_is(&["Alpha 1", "Alpha 2"], 0);
    app.plays(1, "Alpha 1", false, 0);
    assert_eq!(app.read(|r| r.player.fault().map(|f| f.to_string())), None);
    let missing = "i/o error: No such file or directory (os error 2)";
    app.heard(AudioEvent::Error { key: QueueKey(1), message: missing.into() });
    let fault = |app: &mut App| app.read(|r| r.player.fault().map(|f| f.to_string()));
    assert_eq!(fault(&mut app).as_deref(), Some(missing));
    assert_eq!(app.tip(Part::Thumb), format!("This file is missing ({missing})"));
    // A narrow deck says it in a word, and that matters more than that it is muted.
    assert_eq!(app.read(|r| r.player.fault_shown()), Some("This file is missing."));
    app.cx.simulate_keystrokes("m");
    assert!(!app.read(|r| r.player.mark_shown()));
    app.resize(420.0, 880.0);
    assert_eq!(app.read(|r| r.player.fault_shown()), Some("Missing"));
    app.resize(840.0, 1400.0);
    app.cx.simulate_keystrokes("m");
    // The next song plays: it is not about that one.
    app.plays(2, "Alpha 2", true, 0);
    assert_eq!(fault(&mut app), None);
    app.plays(1, "Alpha 1", false, 0);
    assert!(fault(&mut app).is_some());
    let _ = app.sent();
    app.press_part(Part::Play);
    assert_eq!(app.sent(), ["toggle"], "it can be tried again");
    assert_eq!(fault(&mut app), None);
    // No device, then one.
    app.heard(AudioEvent::Error { key: QueueKey(1), message: "audio device error: host is down".into() });
    assert_eq!(app.tip(Part::Thumb), "No sound output (audio device error: host is down)");
    let track = app.track("Alpha 1");
    app.heard(AudioEvent::TrackStarted { key: QueueKey(1), track, first_frame: 0 });
    assert_eq!(fault(&mut app), None);
}

/// Where no line under the song is left to say it, the cover does.
#[gpui::test]
fn a_narrow_deck_shows_that_it_is_muted(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.plays_album("Alpha");
    let shown = |app: &mut App| app.read(|r| (r.player.sign(), r.player.mark_shown()));
    for w in [370.0, 320.0] {
        app.resize(w, 880.0);
        assert_eq!(shown(&mut app), (None, false), "{w}");
        assert!(!app.spoken().contains("\"Muted\""));
        app.cx.simulate_keystrokes("m");
        assert_eq!(shown(&mut app), (Some((Glyph::Muted, 18.0)), false), "{w}");
        assert!(app.spoken().contains("\"Muted\""), "{w}");
        // The cover still leads to the record.
        app.bring("Echo");
        app.press_part(Part::Thumb);
        app.settle();
        assert_eq!(app.front(), "Alpha");
        // What went wrong matters more.
        app.fails(2, MISSING);
        assert_eq!(shown(&mut app).0, Some((Glyph::Alert, 20.0)), "{w}");
        app.cx.simulate_keystrokes("space m");
        assert_eq!(shown(&mut app), (None, false), "{w}");
    }
    // With a line under the song the sign stands there, and the cover stays clear.
    app.cx.simulate_keystrokes("m");
    for w in [420.0, 840.0] {
        app.resize(w, 1000.0);
        assert_eq!(shown(&mut app), (None, true), "{w}");
        assert_eq!(app.read(|r| r.player.mark_width()), Some(14.0));
    }
    app.resize(1600.0, 1000.0);
    assert_eq!(shown(&mut app), (None, false), "the speaker says it");
}

/// A dead file and a dead output ask for different things of whoever sees them.
#[gpui::test]
fn the_deck_tells_the_file_from_the_output_at_any_width(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.queue_is(&["Alpha 1", "Alpha 2"], 0);
    app.plays(1, "Alpha 1", false, 0);
    let cases = [
        (MISSING, Glyph::Alert, "This file is missing."),
        ("decode error: bad frame", Glyph::Alert, "Cannot play this song."),
        ("audio device error: host is down", Glyph::NoSound, "No sound output."),
    ];
    for (message, glyph, words) in cases {
        app.fails(1, message);
        let (mut said, mut silent) = (0, 0);
        for w in (340..=470).step_by(5).chain([840, 1600]) {
            app.resize(w as f32, 1000.0);
            let side = if w == 1600 { 26.0 } else { 20.0 };
            assert_eq!(app.read(|r| r.player.sign()), Some((glyph, side)), "{w}");
            match app.read(|r| r.player.fault_whole()) {
                Some(whole) => {
                    assert!(whole, "{w}: a word is said in full or not at all");
                    said += 1;
                }
                None => silent += 1,
            }
            if w % 50 == 0 {
                assert!(app.spoken().contains(words), "{w}: a screen reader hears it whole");
            }
        }
        assert!(said > 4 && silent > 8, "{message}: {said} {silent}");
    }
}

const MISSING: &str = "i/o error: No such file or directory (os error 2)";

impl App<'_> {
    fn fails(&mut self, key: u64, message: &str) {
        self.heard(AudioEvent::Error { key: QueueKey(key), message: message.into() });
    }

    /// What the toast says, if one shows.
    fn toast(&mut self) -> Option<String> {
        let (what, end, why) = self.read(|r| r.toast_words())?;
        assert!(self.cx.debug_bounds("toast").is_some(), "{what} is on screen");
        Some(why.map_or(what.to_string(), |why| format!("{what}{end} · {why}")))
    }

    /// The words of the toast that are never cut.
    fn uncut(&mut self) -> String {
        self.read(|r| r.toast_words()).expect("a message").1.to_string()
    }
}

#[gpui::test]
fn the_deck_says_it_alone_when_its_own_song_fails(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.queue_is(&["Alpha 1", "Alpha 2"], 0);
    app.plays(1, "Alpha 1", false, 0);
    for message in [MISSING, "decode error: bad frame", "audio device error: host is down"] {
        app.fails(1, message);
        assert!(app.read(|r| r.player.fault_shown()).is_some());
        assert_eq!((app.toast(), app.cx.debug_bounds("toast")), (None, None), "{message}");
    }
    // The failure may be heard of before the song it is about.
    app.queue_is(&["Bravo 1"], 0);
    app.fails(1, MISSING);
    app.plays(1, "Bravo 1", false, 0);
    assert_eq!(app.toast(), None);
    // Whoever goes on from a failure has seen it.
    app.queue_is(&["Alpha 1", "Alpha 2"], 0);
    app.plays(1, "Alpha 1", false, 0);
    app.fails(1, MISSING);
    app.press_part(Part::Next);
    app.plays(2, "Alpha 2", true, 0);
    assert_eq!(app.toast(), None);
    // Nothing was wrong with the song that got no device.
    app.fails(2, "audio device error: host is down");
    app.plays(1, "Alpha 1", true, 0);
    assert_eq!(app.toast(), None);
}

#[gpui::test]
fn a_long_name_hides_neither_the_count_nor_the_reason(cx: &mut TestAppContext) {
    let long = "A Name That Goes On Much Longer Than Any Narrow Window Has Room For";
    let mut app = open(cx, library(&[long], 1, |_| None));
    app.cx.simulate_resize(size(px(420.0), px(880.0)));
    app.tap("3");
    app.plays_album(long);
    app.fails(3, MISSING);
    assert_eq!(app.uncut(), "”", "the quote closes after a name that is cut");
    let (toast, end) = (app.cx.debug_bounds("toast").unwrap(), app.cx.debug_bounds("toast-end").unwrap());
    assert!(end.right() + px(8.0 + 30.0 + 12.0) < toast.right(), "{end:?} in {toast:?}");
    app.fails(1, MISSING);
    assert_eq!(app.uncut(), "” and 1 more");
    let toast = app.cx.debug_bounds("toast").expect("a message");
    let end = app.cx.debug_bounds("toast-end").expect("its count");
    // " and 1 more" whole, and the reason after it.
    assert!(end.size.width > px(60.0) && end.left() > toast.left() + px(60.0), "{end:?}");
    assert!(end.right() + px(8.0 + 30.0 + 12.0) < toast.right(), "{end:?} in {toast:?}");
}

#[gpui::test]
fn a_skipped_song_is_named_in_the_decks_words(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    // The next song fails while one plays.
    app.plays_album("Alpha");
    app.fails(3, MISSING);
    assert_eq!(app.toast().unwrap(), "Skipped “Alpha 3” · This file is missing.");
    // It plays after all.
    let track = app.track("Alpha 3");
    app.heard(AudioEvent::TrackStarted { key: QueueKey(3), track, first_frame: 0 });
    assert_eq!(app.toast(), None);
    // The deck shows the first song for an instant, then the one after it.
    app.queue_is(&["Bravo 1", "Bravo 2", "Bravo 3", "Delta 1"], 0);
    app.plays(1, "Bravo 1", true, 0);
    app.fails(1, "unsupported: no track");
    app.plays(2, "Bravo 2", true, 0);
    assert_eq!(app.toast().unwrap(), "Skipped “Bravo 1” · Cannot play this song.");
    // Pausing is not about the song that was skipped.
    app.press_part(Part::Play);
    assert!(app.toast().is_some());
    // Several in a row are one message.
    app.fails(3, "unsupported: no track");
    assert_eq!(app.toast().unwrap(), "Skipped “Bravo 1” and 1 more · Cannot play");
    app.fails(4, MISSING);
    assert_eq!(app.toast().unwrap(), "Skipped “Bravo 1” and 2 more · Cannot play");
    // Without those songs in the queue it is old news.
    app.queue_is(&["Bravo 1", "Bravo 2"], 1);
    assert_eq!(app.toast().unwrap(), "Skipped “Bravo 1” · Cannot play this song.");
    app.queue_is(&[], 0);
    assert_eq!(app.toast(), None);
}

#[gpui::test]
fn a_failure_the_deck_shows_leaves_another_message_alone(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.queue_is(&["Alpha 1", "Alpha 2"], 0);
    app.plays(1, "Alpha 1", false, 0);
    let say = |app: &mut App, words: &str| {
        app.root.update(app.cx, |r, cx| r.show_toast(words.into(), cx));
        app.cx.run_until_parked();
    };
    say(&mut app, "The folder is gone");
    app.fails(1, MISSING);
    assert_eq!(app.toast().unwrap(), "The folder is gone");
    // Once the deck has gone on, the song is the news.
    app.plays(2, "Alpha 2", true, 0);
    assert_eq!(app.toast().unwrap(), "Skipped “Alpha 1” · This file is missing.");
    // And something newer than that.
    say(&mut app, "The folder is back");
    assert_eq!(app.toast().unwrap(), "The folder is back");
    app.fails(1, MISSING);
    assert_eq!(app.toast().unwrap(), "Skipped “Alpha 1” · This file is missing.");
    app.wait(50);
    app.cx.executor().advance_clock(Duration::from_secs(7));
    app.cx.run_until_parked();
    assert_eq!(app.toast(), None);
}

#[gpui::test]
fn a_newer_message_leaves_the_song_that_the_deck_still_shows(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.queue_is(&["Alpha 1", "Alpha 2", "Alpha 3"], 0);
    app.plays(1, "Alpha 1", false, 0);
    app.fails(1, MISSING);
    app.fails(3, MISSING);
    assert_eq!(app.toast().unwrap(), "Skipped “Alpha 3” · This file is missing.");
    app.root.update(app.cx, |r, cx| r.show_toast("The folder is gone".into(), cx));
    app.cx.run_until_parked();
    assert_eq!(app.toast().unwrap(), "The folder is gone");
    // Only now does the deck say no more about the first song.
    app.plays(2, "Alpha 2", true, 0);
    assert_eq!(app.toast().unwrap(), "Skipped “Alpha 1” · This file is missing.");
}

#[gpui::test]
fn a_toast_covers_neither_the_index_nor_the_deck(cx: &mut TestAppContext) {
    let long = "A title that goes on and on ".repeat(12);
    let mut app = open(cx, records(&[(&long, "Ann", 3), ("Bravo", "Bob", 3), ("Charlie", "Cid", 3)], 1));
    for (w, h) in [(840.0, 1400.0), (420.0, 880.0), (320.0, 560.0), (1600.0, 1000.0)] {
        app.resize(w, h);
        for title in ["Bravo 2", &format!("{long} 2")] {
            app.queue_is(&["Charlie 1", title], 0);
            app.plays(1, "Charlie 1", true, 0);
            app.fails(2, MISSING);
            let b = app.cx.debug_bounds("toast").expect("a toast");
            let f = frame(w, h);
            let (left, top): (f32, f32) = (b.left().into(), b.top().into());
            let (right, bottom): (f32, f32) = (b.right().into(), b.bottom().into());
            assert!(bottom <= f.index_top - 4.0, "{w}x{h}: {bottom} reaches the index at {}", f.index_top);
            assert!(top >= f.header_top() + f.header_button() && bottom - top < 40.0, "{w}x{h}: {top} to {bottom}");
            assert!(left >= 12.0 && right <= w - 12.0, "{w}x{h}: {left} to {right}");
        }
    }
}

// -------------------------------------------------------------------- focus

#[gpui::test]
fn the_keyboard_goes_back_when_a_control_of_the_deck_goes_away(cx: &mut TestAppContext) {
    let mut app = open(cx, library(&TITLES, 1, |_| None));
    app.resize(1600.0, 1000.0);
    app.plays_album("Alpha");
    let narrower = [(Part::Volume, 940.0), (Part::Speaker, 840.0), (Part::Album, 840.0), (Part::Previous, 360.0)];
    for (part, narrower) in narrower {
        app.resize(1600.0, 1000.0);
        let handle = app.read(|r| r.handle(Tip::Deck(part)));
        app.focus(&handle);
        assert!(!app.on_covers(), "{part:?}");
        app.resize(narrower, 1000.0);
        assert!(app.on_covers(), "{part:?}");
    }
    // Previous stays within reach.
    app.cx.simulate_keystrokes("shift-left");
    assert_eq!(app.sent(), ["previous"]);
    // Its own buttons answer to Enter and Space.
    let play = app.read(|r| r.handle(Tip::Deck(Part::Play)));
    app.focus(&play);
    app.tap("enter");
    app.tap("space");
    assert_eq!(app.sent(), ["toggle", "toggle"]);
}
