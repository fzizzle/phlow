//! The experiment `Queue` in a window, against the engine's own queue: what is
//! sent is applied to it and heard back, as the engine does.

use phlow_audio::{AudioCmd, Queue, QueueItem, QueueKey};

use super::*;
use crate::experiments::{Experiment, Experiments};
use crate::listening::popover_layout;

const SIZE: (f32, f32) = (840.0, 1400.0);

/// A window with the tools, and the queue that its engine would have.
struct Evening<'a> {
    app: App<'a>,
    queue: Queue,
    /// Every command but those about the volume.
    sent: Vec<AudioCmd>,
}

fn evening<'a>(cx: &'a mut TestAppContext, titles: &[&str], cursor: usize) -> Evening<'a> {
    let app = open(cx, library(&TITLES, 1, |_| None));
    let mut e = Evening { app, queue: Queue::default(), sent: vec![] };
    e.tools(true);
    let path: Arc<std::path::Path> = std::path::Path::new("/nowhere/song.flac").into();
    let items = (1..).zip(titles).map(|(key, t)| QueueItem { key: QueueKey(key), track: e.app.track(t), path: path.clone() });
    let items = items.collect();
    e.queue.replace(items, cursor);
    e.tell();
    e.plays(true, 0);
    let _ = e.app.sent();
    e
}

impl Evening<'_> {
    fn tools(&mut self, on: bool) {
        let root = self.app.root.clone();
        self.app.cx.update(|window, cx| {
            let which = on.then_some(Experiment::Queue);
            root.update(cx, |r, cx| r.set_experiments(Experiments::with(which), window, cx));
        });
        self.app.cx.run_until_parked();
    }

    fn tell(&mut self) {
        self.app.heard(AudioEvent::Queue { items: self.queue.snapshot(), cursor: self.queue.cursor() });
    }

    fn plays(&mut self, playing: bool, ms: u64) {
        let item = self.queue.current().unwrap().clone();
        self.app.says(item.key.0, item.track, playing, ms);
    }

    /// The engine does what was asked for.
    fn heard(&mut self) -> usize {
        let new: Vec<AudioCmd> = self.app.read(|r| r.sent.borrow_mut().drain(..).collect());
        for cmd in new.clone() {
            match cmd {
                AudioCmd::Replace { items, start, .. } => self.queue.replace(items, start),
                AudioCmd::Append(items) => self.queue.append(items),
                AudioCmd::Remove(key) => drop(self.queue.remove(key)),
                AudioCmd::Insert { items, after } => drop(self.queue.insert(items, after)),
                AudioCmd::Move { key, after } => drop(self.queue.move_after(key, after)),
                AudioCmd::SetUpcoming(items) => drop(self.queue.set_upcoming(items)),
                AudioCmd::Jump(key) => drop(self.queue.jump(key)),
                _ => {}
            }
        }
        self.tell();
        let n = new.len();
        self.sent.extend(new);
        n
    }

    fn keys(&mut self, keys: &str) -> usize {
        self.app.keys(keys);
        self.heard()
    }

    /// What plays, and what comes after it.
    fn songs(&mut self) -> Vec<String> {
        let from = self.queue.cursor().unwrap();
        let tracks: Vec<_> = self.queue.items()[from..].iter().map(|i| i.track).collect();
        self.app.read(|r| tracks.iter().map(|t| r.snap.tracks[r.snap.track_by_id(*t).unwrap() as usize].title.to_string()).collect())
    }

    /// The middle of the `n`th song to come, counted from 0, in the open sheet.
    fn row(&mut self, n: usize) -> (f32, f32) {
        let upcoming = self.queue.items().len() - self.queue.cursor().unwrap() - 1;
        let list = popover_layout(&frame(SIZE.0, SIZE.1), true, upcoming).queue.list;
        (list.x + 120.0, list.y + (n as f32 + 0.5) * 56.0)
    }

    /// Nothing that would be heard was sent.
    fn undisturbed(&self) -> bool {
        use AudioCmd::{Append, Insert, Move, Remove, SetUpcoming};
        self.sent.iter().all(|c| matches!(c, Append(_) | Insert { .. } | Move { .. } | Remove(_) | SetUpcoming(_)))
    }
}

const FOUR: [&str; 4] = ["Alpha 1", "Bravo 1", "Charlie 1", "Delta 1"];

#[gpui::test]
fn one_song_is_put_next_and_nothing_with_it(cx: &mut TestAppContext) {
    let mut e = evening(cx, &FOUR, 0);
    e.app.bring("Golf");
    let front = e.app.read(|r| r.browse.album_target);
    assert_eq!(e.keys("down down shift-enter"), 1);
    assert_eq!(e.songs(), ["Alpha 1", "Golf 2", "Bravo 1", "Charlie 1", "Delta 1"]);
    assert!(e.undisturbed());
    assert_eq!(e.app.read(|r| r.browse.album_target), front, "the place in the library stays");
    let said = e.app.read(|r| r.toast_words()).unwrap().0;
    assert!(said.starts_with("“Golf 2” plays next, "), "{said}");
    // The button of a row does the same for its own song.
    let row = e.app.read(|r| r.song_rect(2, &frame(SIZE.0, SIZE.1))).unwrap();
    let (x, y) = (row.x + row.w - 22.0, row.y + row.h / 2.0);
    e.app.cx.simulate_mouse_move(point(px(x), px(y)), None, Modifiers::default());
    e.app.frame();
    e.app.click((x, y));
    assert_eq!(e.heard(), 1);
    assert_eq!(e.songs()[..3], ["Alpha 1", "Golf 3", "Golf 2"]);
    assert!(e.undisturbed());
    // Undo works from here too, one after the other.
    e.keys("ctrl-z ctrl-z");
    assert_eq!(e.songs(), FOUR);
    assert!(e.undisturbed());
}

#[gpui::test]
fn every_edit_is_undone_while_the_song_plays_on(cx: &mut TestAppContext) {
    let mut e = evening(cx, &FOUR, 0);
    e.keys("q down down delete");
    assert_eq!(e.songs(), ["Alpha 1", "Bravo 1", "Delta 1"]);
    e.keys("n");
    assert_eq!(e.songs(), ["Alpha 1", "Delta 1", "Bravo 1"], "the keyboard was on it");
    e.keys("shift-down");
    assert_eq!(e.songs(), ["Alpha 1", "Bravo 1", "Delta 1"]);
    e.keys("shift-down home shift-down");
    assert_eq!(e.songs(), ["Alpha 1", "Bravo 1", "Delta 1"], "the last has nowhere to go, and what plays stays");
    let tip = |e: &mut Evening| e.app.read(|r| r.undo_tip()).map(|t| t.to_string());
    assert_eq!(tip(&mut e).as_deref(), Some("Move “Delta 1” back"));
    e.keys("ctrl-z");
    e.keys("ctrl-z");
    assert_eq!(tip(&mut e).as_deref(), Some("Put “Charlie 1” back"));
    // The button, once the song has gone on meanwhile.
    e.queue.next();
    e.tell();
    e.plays(true, 0);
    let undo = e.app.read(|r| r.undo_rect(&frame(SIZE.0, SIZE.1))).unwrap();
    e.app.click(middle(undo));
    e.heard();
    assert_eq!(e.songs(), ["Bravo 1", "Charlie 1", "Delta 1"]);
    assert_eq!(tip(&mut e), None);
    assert_eq!(e.app.read(|r| r.undo_rect(&frame(SIZE.0, SIZE.1))), None);
    assert!(e.undisturbed());
}

#[gpui::test]
fn a_queue_that_was_replaced_comes_back_with_its_second(cx: &mut TestAppContext) {
    let mut e = evening(cx, &FOUR, 1);
    e.keys("q end delete escape");
    let since = std::time::Instant::now();
    e.plays(true, 83_000);
    e.app.bring("Golf");
    e.keys("down enter");
    assert_eq!(e.songs(), ["Golf 1", "Golf 2", "Golf 3"]);
    e.plays(true, 500);
    e.keys("ctrl-z");
    assert_eq!(e.songs(), ["Bravo 1", "Charlie 1"]);
    let Some(AudioCmd::SeekTo { key, ms, final_seek: true }) = e.sent.last() else { panic!("{:?}", e.sent.last()) };
    assert_eq!(*key, QueueKey(2));
    // It played on by the clock on the wall until then.
    let latest = 83_000 + since.elapsed().as_millis() as u64;
    assert!((83_000..=latest).contains(ms), "{ms} of {latest}");
    e.plays(true, 83_000);
    // What was changed before that can still be undone.
    e.keys("ctrl-z");
    assert_eq!(e.songs(), ["Bravo 1", "Charlie 1", "Delta 1"]);
    assert_eq!(e.keys("ctrl-z"), 0);
}

#[gpui::test]
fn a_press_selects_and_a_double_one_plays(cx: &mut TestAppContext) {
    let mut e = evening(cx, &FOUR, 0);
    e.keys("q");
    let at = e.row(2);
    e.app.click(at);
    assert_eq!((e.heard(), e.app.read(|r| r.queue.on.key)), (0, Some(QueueKey(4))));
    // The song that plays is no exception.
    let now = popover_layout(&frame(SIZE.0, SIZE.1), true, 3).queue.current_row.unwrap();
    e.app.click(middle(now));
    assert_eq!(e.heard(), 0);
    e.app.click(at);
    let at = point(px(at.0), px(at.1));
    let (button, modifiers) = (MouseButton::Left, Modifiers::default());
    e.app.cx.simulate_event(MouseDownEvent { button, position: at, modifiers, click_count: 2, first_mouse: false });
    e.app.cx.simulate_event(MouseUpEvent { button, position: at, modifiers, click_count: 2 });
    e.heard();
    assert_eq!(e.songs(), ["Delta 1"]);
    assert!(matches!(e.sent[..], [AudioCmd::Jump(QueueKey(4))]));
    // The songs in between are not lost either.
    e.keys("ctrl-z");
    assert_eq!(e.songs(), FOUR);
}

#[gpui::test]
fn a_drag_says_when_the_song_would_start_and_moves_it(cx: &mut TestAppContext) {
    let mut e = evening(cx, &FOUR, 0);
    // Paused, so that the words do not depend on the clock.
    e.plays(false, 0);
    e.keys("q");
    let (from, to) = (e.row(2), e.row(0));
    e.app.press(from.0, from.1);
    e.app.frame();
    e.app.drag(from.0, from.1 - 3.0);
    assert_eq!(e.app.read(|r| r.drop_says()), None, "still a press");
    e.app.drag(to.0, to.1 - 20.0);
    e.app.frame();
    let said = e.app.read(|r| r.drop_says()).unwrap();
    assert!(said.starts_with("in ") && said.ends_with(", after Alpha 1"), "{said}");
    // Escape lets go of it, and so does nothing else: the queue stays open.
    e.keys("escape");
    assert!(e.app.read(|r| r.browse.queue_open));
    e.app.release(to.0, to.1 - 20.0);
    assert_eq!(e.heard(), 0);

    e.app.press(from.0, from.1);
    e.app.frame();
    e.app.drag(to.0, to.1 + 20.0);
    e.app.release(to.0, to.1 + 20.0);
    assert_eq!(e.heard(), 1);
    assert_eq!(e.songs(), ["Alpha 1", "Bravo 1", "Delta 1", "Charlie 1"]);
    // Let go where it was, it stays and is not played.
    e.app.press(from.0, from.1);
    e.app.frame();
    e.app.drag(from.0, from.1 + 9.0);
    e.app.release(from.0, from.1 + 9.0);
    assert_eq!(e.heard(), 0);
    e.keys("ctrl-z");
    assert_eq!(e.songs(), FOUR);
    assert!(e.undisturbed());
}

#[gpui::test]
fn the_head_says_when_the_music_ends(cx: &mut TestAppContext) {
    let mut e = evening(cx, &FOUR, 0);
    e.plays(false, 0);
    let paused = e.app.read(|r| r.finish_says());
    assert!(paused.ends_with(" left"), "{paused}");
    e.plays(true, 0);
    let playing = e.app.read(|r| r.finish_says());
    assert!(playing.starts_with("Music until "), "{playing}");
    // Every size has room for the undo button inside the window.
    e.keys("q end delete");
    for (w, h) in [(360.0, 640.0), (420.0, 880.0), (840.0, 1400.0), (1600.0, 900.0)] {
        e.app.resize(w, h);
        for listening in [false, true] {
            if listening {
                e.app.keys("escape f");
            }
            e.app.frame();
            let undo = e.app.read(|r| r.undo_rect(&frame(w, h))).unwrap();
            assert!(undo.x >= 0.0 && undo.x + undo.w <= w && undo.y >= 0.0, "{w} {listening} {undo:?}");
            if listening {
                e.app.keys("f q");
            }
        }
    }
}

#[gpui::test]
fn comparing_without_editing_preserves_undo(cx: &mut TestAppContext) {
    let mut e = evening(cx, &FOUR, 0);
    e.keys("q end delete");
    e.keys("f9");
    e.keys("f9");
    e.keys("ctrl-z");
    assert_eq!(e.songs(), FOUR);
    e.keys("end delete");
    e.tools(false);
    e.keys("end delete");
    e.tools(true);
    assert_eq!(e.keys("ctrl-z"), 0, "an untracked removal invalidates undo");
}

#[gpui::test]
fn switching_the_tools_off_changes_nothing_but_the_tools(cx: &mut TestAppContext) {
    let mut e = evening(cx, &FOUR, 0);
    e.keys("q end delete");
    let before = e.songs();
    e.tools(false);
    assert_eq!(e.heard(), 0, "nothing is sent for it");
    assert_eq!((e.songs(), e.app.read(|r| r.browse.queue_open)), (before.clone(), true));
    assert_eq!(e.keys("ctrl-z n shift-up"), 0);
    // One press plays again.
    let at = e.row(0);
    e.app.click(at);
    e.heard();
    assert!(matches!(e.sent.last(), Some(AudioCmd::Jump(QueueKey(2)))));
    e.tools(true);
    assert_eq!(e.keys("ctrl-z"), 0, "the history does not outlive an untracked jump");
}

#[gpui::test]
fn the_buttons_say_what_comes_with_a_song(cx: &mut TestAppContext) {
    let mut e = evening(cx, &FOUR, 0);
    e.app.bring("Golf");
    let say = |e: &mut Evening, tip: Tip| e.app.read(|r| r.tip_text(tip)).unwrap().to_string();
    assert_eq!(say(&mut e, Tip::PlayNext(1)), "Play only Golf 2 next");
    assert_eq!(say(&mut e, Tip::Song(1)), "Play album from Golf 2 · 2 songs, under a minute");
    let append = say(&mut e, Tip::Append);
    assert!(append.starts_with("Add album to queue · 3 songs. Music until "), "{append}");
    e.tools(false);
    assert_eq!(say(&mut e, Tip::Append), "Add album to queue");
    assert!(say(&mut e, Tip::Song(1)).starts_with("Play Golf 2 · "));
}

#[gpui::test]
fn a_long_queue_sums_its_times_once(cx: &mut TestAppContext) {
    let titles: Vec<&str> = (0..10_000).map(|i| FOUR[i % 4]).collect();
    let mut e = evening(cx, &titles, 0);
    e.keys("q end");
    let started = Instant::now();
    for _ in 0..100 {
        e.app.read(|r| r.finish_says());
    }
    assert!(started.elapsed() < Duration::from_millis(200), "{:?}", started.elapsed());
    e.keys("shift-up");
    let n = e.queue.items().len();
    assert_eq!(e.queue.items()[n - 2].key, QueueKey(10_000));
}

#[gpui::test]
fn a_found_song_is_put_next_alone_and_the_search_stays(cx: &mut TestAppContext) {
    let mut e = evening(cx, &FOUR, 0);
    e.app.keys("/");
    e.app.types("golf 2");
    assert_eq!(e.keys("shift-enter"), 0, "there is no answer yet");
    e.app.answer();
    assert_eq!(e.songs(), FOUR, "and it is not taken later");
    assert_eq!(e.keys("shift-enter"), 1);
    assert_eq!(e.songs(), ["Alpha 1", "Golf 2", "Bravo 1", "Charlie 1", "Delta 1"]);
    assert!(e.undisturbed());
    assert!(e.app.read(|r| r.searching()));
    e.app.frame();
    let next = e.app.cx.debug_bounds("search-next").unwrap().center();
    e.app.click((next.x.into(), next.y.into()));
    e.heard();
    assert_eq!(e.songs()[..3], ["Alpha 1", "Golf 2", "Golf 2"]);
    assert!(e.app.read(|r| r.searching()));
}
