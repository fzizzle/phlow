//! The queue as something to arrange (the experiment `Queue`): when each song
//! starts and when the music ends, one song put next, entries dragged to
//! another time, and every change undone. The song that plays goes on through
//! all of it, except where undo goes back to another.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use gpui::{
    AnyElement, Context, DispatchPhase, InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseMoveEvent,
    MouseUpEvent, ParentElement, Role, SharedString, StatefulInteractiveElement, Styled, Window, canvas, div,
    prelude::FluentBuilder, px,
};
use phlow_audio::{AudioCmd, QueueItem, QueueKey};
use phlow_library::TrackId;
use phlow_theme::Tokens;

use super::times::{Ahead, clock, length, steady};
use super::{Place, height};
use crate::flat::{self, bubble};
use crate::glass::{HOVER_FILL, hsla};
use crate::header::Rect;
use crate::icons::{Glyph, icon};
use crate::layout::Frame;
use crate::listening::{QUEUE_ROW_HEIGHT, current, popover_close, popover_middle, stage_layout, upcoming};
use crate::player::HIT;
use crate::root::header_button::focus_rings;
use crate::root::{Experiment, PhlowRoot, Tip, white};
use crate::search::Hit;
use crate::state::View;
use crate::text::{BODY_TRACKING, Look, fit_figures};

/// Changes that can be undone.
const KEPT: usize = 50;
/// Every step holds the whole queue of its time. In one with a library in it
/// they go back this many entries together, but always this many steps.
const KEPT_ENTRIES: usize = 250_000;
const KEPT_ALWAYS: usize = 10;
/// How far the pointer goes before a press is a drag.
const SLOP: f32 = 5.0;
/// This close to an end of the list a drag scrolls it, by at most this many
/// pixels a second.
const EDGE: f32 = 36.0;
const EDGE_SPEED: f32 = 700.0;
/// The sign in a button of this file, and the button's corners.
const SIGN: f32 = 18.0;
const RADIUS: f32 = 9.0;
const PRESSED: f32 = 0.14;
/// The headline: its size, its weight and the space before the button after it.
const HEADLINE: (f32, f32, f32) = (14.0, 600.0, 6.0);
/// What the song before a replaced queue must have been heard for, to be worth
/// going back to if it was not even running.
const TOUCHED: u64 = 1_000;

/// Where the queue was before a change.
struct Step {
    /// What undoing it does.
    words: SharedString,
    items: Arc<[QueueItem]>,
    cursor: usize,
    /// How far the song was, where another was gone to. An edit leaves what
    /// plays alone, and so does undoing it.
    ms: Option<u64>,
}

/// An entry that the pointer holds.
struct Grab {
    key: QueueKey,
    from: f32,
    y: f32,
    moved: bool,
    /// When the list last moved under it.
    stepped: Instant,
}

type Summed = (Arc<[QueueItem]>, Option<usize>, u64, Rc<Ahead>);

#[derive(Default)]
pub(in crate::root) struct Tools {
    past: RefCell<Vec<Step>>,
    /// The song that undo goes back to: the queue that comes with it is not a
    /// change of its own.
    returning: Option<QueueKey>,
    grab: Option<Grab>,
    /// A drag just ended: the click it ends with is not one.
    dropped: bool,
    /// The entry that was moved comes into view once it is there.
    follow: bool,
    summed: RefCell<Option<Summed>>,
    /// When the song that plays ends on the clock.
    ends: Cell<Option<(QueueKey, SystemTime)>>,
}

impl Tools {
    pub(super) fn dragged(&self) -> Option<QueueKey> {
        self.grab.as_ref().filter(|g| g.moved).map(|g| g.key)
    }

    /// A new press has nothing to do with the last drag.
    pub(super) fn pressed(&mut self) {
        self.dropped = false;
    }

    /// What the click that ends here was: false for the end of a drag.
    pub(super) fn is_click(&mut self) -> bool {
        !std::mem::take(&mut self.dropped)
    }
}

/// How many of the oldest steps are let go of, by the entries in each from the
/// oldest on.
fn forgotten(steps: impl DoubleEndedIterator<Item = usize> + ExactSizeIterator) -> usize {
    let all = steps.len();
    let mut entries = 0;
    let kept = steps.rev().enumerate().take_while(|(n, step)| {
        entries += step;
        *n < KEPT && (*n < KEPT_ALWAYS || entries <= KEPT_ENTRIES)
    });
    all - kept.count()
}

fn quoted(title: &str) -> String {
    format!("“{title}”")
}

fn songs(n: usize) -> String {
    if n == 1 { "1 song".into() } else { format!("{n} songs") }
}

impl PhlowRoot {
    pub(in crate::root) fn queue_tools(&self) -> bool {
        self.experiment(Experiment::Queue)
    }

    /// Dismiss transient controls. Comparing the same queue preserves its history.
    pub(in crate::root) fn experiment_changed_queue(&mut self, _: bool, _: &mut Window, cx: &mut Context<Self>) {
        let past = std::mem::take(&mut self.queue.tools.past);
        self.queue.tools = Tools { past, ..Tools::default() };
        cx.notify();
    }

    // ------------------------------------------------------------ time

    /// The songs to come. Worked out once for each queue.
    fn ahead(&self) -> Rc<Ahead> {
        let (items, cursor) = self.player.queue();
        let mut summed = self.queue.tools.summed.borrow_mut();
        if let Some((of, at, generation, ahead)) = &*summed
            && Arc::ptr_eq(of, &items)
            && (*at, *generation) == (cursor, self.snap.generation)
        {
            return ahead.clone();
        }
        let ahead = Rc::new(Ahead::new(upcoming(&items, cursor).iter().map(|i| self.length_of(i.track))));
        *summed = Some((items, cursor, self.snap.generation, ahead.clone()));
        ahead
    }

    fn length_of(&self, track: TrackId) -> u64 {
        self.snap.track_by_id(track).map_or(0, |t| self.snap.tracks[t as usize].duration_ms)
    }

    /// What is left of the song that plays.
    fn rest_of_song(&self) -> u64 {
        self.player.duration().saturating_sub(self.player.position(Instant::now()).unwrap_or(0))
    }

    /// `after` milliseconds past the end of the song that plays: on the clock
    /// while it does, and otherwise how long that is from where it stands.
    fn when(&self, after: u64, sure: bool) -> String {
        let about = if sure { "" } else { "~" };
        let now = SystemTime::now();
        let time = self.song_ends(now).and_then(|end| clock(end + Duration::from_millis(after), now));
        time.map_or_else(
            || format!("in {about}{}", length(self.rest_of_song() + after)),
            |time| format!("{about}{time}"),
        )
    }

    fn song_ends(&self, now: SystemTime) -> Option<SystemTime> {
        let key = self.player.key().filter(|_| self.sounding)?;
        let before = self.queue.tools.ends.get().filter(|(of, _)| *of == key).map(|(_, at)| at);
        let end = steady(before, now + Duration::from_millis(self.rest_of_song()));
        self.queue.tools.ends.set(Some((key, end)));
        Some(end)
    }

    /// When the `i`th song to come starts.
    pub(super) fn starts(&self, i: usize) -> String {
        let (at, sure) = self.ahead().start(i);
        if i == 0 && !self.sounding { "Next".into() } else { self.when(at, sure) }
    }

    /// When it is all over with `more` milliseconds after it, in the words for
    /// ever less room.
    fn finish(&self, more: u64) -> [String; 3] {
        let (total, sure) = self.ahead().total();
        let (total, now) = (total + more, SystemTime::now());
        let about = if sure { "" } else { "~" };
        match self.song_ends(now).and_then(|end| clock(end + Duration::from_millis(total), now)) {
            Some(at) => [format!("Music until {about}{at}"), format!("Until {about}{at}"), format!("{about}{at}")],
            None => {
                let left = format!("{about}{}", length(self.rest_of_song() + total));
                let long = if self.sounding { format!("{left} of music") } else { format!("{left} left") };
                [long.clone(), long, left]
            }
        }
    }

    /// What the button that adds the album in front says: with what it costs.
    pub(in crate::root) fn append_tip(&self) -> SharedString {
        let words = "Add album to queue";
        let album = self.browse.front(&self.snap).filter(|_| self.queue_tools());
        let Some(album) = album.map(|a| &self.snap.albums[a as usize]) else { return words.into() };
        let more: u64 = album.tracks.iter().map(|t| self.snap.tracks[*t as usize].duration_ms).sum();
        let n = songs(album.tracks.len());
        if self.sounding {
            format!("{words} · {n}. {}", self.finish(more)[0]).into()
        } else {
            format!("{words} · {n}, {}", length(more)).into()
        }
    }

    /// What a press on the `i`th song of the album in front does to the queue,
    /// with the tools: it says that the rest of the album comes with it.
    pub(in crate::root) fn play_from_tip(&self, i: usize) -> Option<SharedString> {
        let album = self.browse.front(&self.snap).filter(|_| self.queue_tools())?;
        let tracks = self.snap.albums[album as usize].tracks.get(i..)?;
        let song = &self.snap.tracks[*tracks.first()? as usize];
        if self.playing == Some(song.id) {
            return None;
        }
        let ms: u64 = tracks.iter().map(|t| self.snap.tracks[*t as usize].duration_ms).sum();
        let title = crate::caption::sanitize_caption_line(&song.title).into_owned();
        Some(if tracks.len() == 1 {
            format!("Play {title} · {}", length(ms)).into()
        } else {
            format!("Play album from {title} · {}, {}", songs(tracks.len()), length(ms)).into()
        })
    }

    // ------------------------------------------------------------ changes

    /// One song, and nothing with it, comes after the one that plays.
    pub(in crate::root) fn play_next(&mut self, track: TrackId, cx: &mut Context<Self>) {
        let Some(at) = self.snap.track_by_id(track) else { return };
        let (title, path) = {
            let song = &self.snap.tracks[at as usize];
            (crate::caption::sanitize_caption_line(&song.title).into_owned(), song.path.clone())
        };
        // From here on the queue is the user's: a late opening cue must not replace it.
        self.browse.mark_explicit_playback();
        let first = self.player.queue().0.is_empty();
        let item = QueueItem { key: QueueKey(0), track, path };
        self.send_queue(AudioCmd::Insert { items: vec![item], after: None });
        let title = quoted(&title);
        self.say(match () {
            _ if first => format!("{title} is ready to play"),
            _ if self.sounding => format!("{title} plays next, {}", self.when(0, true)),
            _ => format!("{title} plays next"),
        }, cx);
        cx.notify();
    }

    /// Shift and Enter in the search field: the song that was found comes next,
    /// alone, and the search stays for another one. The field itself takes any
    /// Enter, so this is asked before it. An answer that is not there yet, an
    /// album or an artist does nothing, rather than what Enter alone does.
    pub(in crate::root) fn queue_found(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let m = e.keystroke.modifiers;
        let shift = m.shift && !m.control && !m.alt && !m.platform;
        if e.keystroke.key != "enter" || !shift || !self.queue_tools() {
            return;
        }
        cx.stop_propagation();
        if let Some(Hit::Track(t)) = self.search.session.active_hit().filter(|_| !e.is_held) {
            self.play_next(self.snap.tracks[t as usize].id, cx);
        }
    }

    /// The `i`th song of the list in this view.
    fn listed(&self, i: usize) -> Option<TrackId> {
        match self.browse.view() {
            View::Albums { .. } => {
                let album = self.browse.front(&self.snap)?;
                Some(self.snap.tracks[*self.snap.albums[album as usize].tracks.get(i)? as usize].id)
            }
            View::Songs => self.browse.songs.table().filter(|t| i < t.len()).map(|t| t.song(i).id),
            _ => None,
        }
    }

    pub(in crate::root) fn play_next_tip(&self, i: usize) -> Option<SharedString> {
        let song = &self.snap.tracks[self.snap.track_by_id(self.listed(i)?)? as usize];
        Some(format!("Play only {} next", crate::caption::sanitize_caption_line(&song.title)).into())
    }

    pub(in crate::root) fn queue_next_tip(&self, key: QueueKey) -> Option<SharedString> {
        let (items, cursor) = self.player.queue();
        let item = upcoming(&items, cursor).iter().find(|i| i.key == key)?;
        Some(format!("Move {} to next", self.queued_song(item).title).into())
    }

    /// Every edit of the queue passes here on its way to the engine.
    pub(in crate::root) fn remember_edit(&self, cmd: &AudioCmd) {
        let (items, cursor) = self.player.queue();
        let Some(cursor) = cursor.filter(|_| self.queue_tools()) else { return };
        let one = |new: &[QueueItem]| match new {
            [item] => quoted(&self.queued_song(item).title),
            new => songs(new.len()),
        };
        let words = match cmd {
            AudioCmd::Remove(key) => format!("Put {} back", quoted(&self.queued_name(*key))),
            AudioCmd::Move { key, .. } => format!("Move {} back", quoted(&self.queued_name(*key))),
            AudioCmd::Append(new) | AudioCmd::Insert { items: new, .. } => format!("Take {} out again", one(new)),
            _ => return,
        };
        self.keep_step(Step { words: words.into(), items, cursor, ms: None });
    }

    /// Another song is about to be gone to. `ms` is how far this one is.
    fn remember_place(&self, items: Arc<[QueueItem]>, cursor: usize, ms: u64) {
        let title = quoted(&self.queued_song(&items[cursor]).title);
        let words = format!("Back to {title} at {}", crate::songs::format_duration(ms));
        self.keep_step(Step { words: words.into(), items, cursor, ms: Some(ms) });
    }

    fn keep_step(&self, step: Step) {
        let mut past = self.queue.tools.past.borrow_mut();
        past.push(step);
        let gone = forgotten(past.iter().map(|step| step.items.len()));
        past.drain(..gone);
    }

    /// Before an entry of the queue is gone to, over those before it.
    pub(super) fn remember_jump(&self) {
        let (items, cursor) = self.player.queue();
        if let Some(cursor) = cursor.filter(|_| self.queue_tools()) {
            self.remember_place(items, cursor, self.player.position(Instant::now()).unwrap_or(0));
        }
    }

    /// The engine has another queue than `old`, which stood at `was`. The status
    /// is still that of `old`.
    pub(in crate::root) fn queue_changed(&mut self, old: &Arc<[QueueItem]>, was: Option<usize>, cx: &mut Context<Self>) {
        let (items, cursor) = self.player.queue();
        if !self.queue_tools() {
            // An untracked jump, replacement or edit makes old undo steps unsafe.
            let past = self.queue.tools.past.get_mut();
            if !past.is_empty() && (cursor != was || !Arc::ptr_eq(old, &items) && *items != **old) {
                past.clear();
            }
            return;
        }
        let grabbed = self.queue.tools.grab.as_ref().map(|g| g.key);
        if grabbed.is_some_and(|key| upcoming(&items, cursor).iter().all(|i| i.key != key)) {
            // It plays now, or is gone.
            self.queue.tools.grab = None;
            cx.notify();
        }
        if std::mem::take(&mut self.queue.tools.follow) {
            self.reveal_queued(Instant::now());
        }
        // What plays never leaves its queue, only with all of it.
        let Some(was) = was.filter(|i| items.iter().all(|new| new.key != old[*i].key)) else { return };
        let here = current(&items, cursor).map(|i| i.key);
        if self.queue.tools.returning.take().is_some_and(|key| Some(key) == here) {
            return;
        }
        let ms = self.player.position(Instant::now()).filter(|_| self.player.key() == Some(old[was].key)).unwrap_or(0);
        if self.sounding || ms >= TOUCHED {
            self.remember_place(old.clone(), was, ms);
        }
        cx.notify();
    }

    pub(super) fn can_undo(&self) -> bool {
        self.queue_tools() && !self.queue.tools.past.borrow().is_empty()
    }

    /// Whether the button for it is in the window.
    pub(in crate::root) fn shows_undo(&self) -> bool {
        self.can_undo() && self.queue_place().is_some()
    }

    pub(in crate::root) fn undo_tip(&self) -> Option<SharedString> {
        self.queue.tools.past.borrow().last().map(|step| step.words.clone())
    }

    /// Takes the last change back.
    pub(super) fn undo_queue(&mut self, cx: &mut Context<Self>) {
        loop {
            let Some(step) = self.queue.tools.past.borrow_mut().pop() else { return };
            let (items, cursor) = self.player.queue();
            if let Some(ms) = step.ms {
                let key = step.items[step.cursor].key;
                self.queue.tools.returning = items.iter().all(|i| i.key != key).then_some(key);
                self.browse.mark_explicit_playback();
                self.end_seek(cx);
                let play = self.sounding;
                self.send_audio(AudioCmd::Replace { items: step.items.to_vec(), start: step.cursor, play });
                self.send_audio(AudioCmd::SeekTo { key, ms, final_seek: true });
            } else {
                let Some(at) = cursor.filter(|_| items.iter().any(|i| i.key == step.items[step.cursor].key)) else {
                    // It was about another queue.
                    continue;
                };
                let reached: HashSet<QueueKey> = items[..=at].iter().map(|i| i.key).collect();
                let back = step.items[step.cursor + 1..].iter().filter(|i| !reached.contains(&i.key));
                let back: Vec<QueueItem> = back.cloned().collect();
                if back[..] == items[at + 1..] {
                    // What it changed has played.
                    continue;
                }
                self.send_audio(AudioCmd::SetUpcoming(back));
            }
            self.hints.pointer_down();
            // Replace any “plays next” confirmation, even with the queue open.
            let message = if step.ms.is_some() { step.words.to_string() } else { "Queue edit undone".to_owned() };
            self.say(message, cx);
            cx.notify();
            return;
        }
    }

    /// Moves an entry that is to come to right after `after`, or to next.
    fn move_queued(&mut self, key: QueueKey, after: Option<QueueKey>, cx: &mut Context<Self>) {
        let (items, cursor) = self.player.queue();
        let future = upcoming(&items, cursor);
        let Some(i) = future.iter().position(|item| item.key == key) else { return };
        let before = i.checked_sub(1).map(|b| future[b].key);
        if after == Some(key) || after == before {
            return;
        }
        self.browse.mark_explicit_playback();
        self.queue.on.set(key, &items, cursor);
        self.queue.tools.follow = true;
        self.send_audio(AudioCmd::Move { key, after });
        cx.notify();
    }

    // ------------------------------------------------------------ keys

    /// The keys of these tools. Returns whether that is all there is to the key.
    pub(in crate::root) fn queue_key(&mut self, e: &KeyDownEvent, window: &Window, cx: &mut Context<Self>) -> bool {
        if !self.queue_tools() || self.searching() || self.browse.help_open {
            return false;
        }
        let (m, key) = (e.keystroke.modifiers, e.keystroke.key.as_str());
        if m.alt || m.platform || m.function {
            return false;
        }
        if m.control {
            if key != "z" || m.shift {
                return false;
            }
            self.undo_queue(cx);
            return true;
        }
        if key == "escape" && self.queue.tools.grab.take().is_some() {
            self.queue.tools.dropped = true;
            cx.notify();
            return true;
        }
        if self.queue.focus.is_focused(window) {
            return self.arrange_key(key, m.shift, cx);
        }
        if key != "enter" || !m.shift || self.browse.queue_open {
            return false;
        }
        let song = match self.browse.view() {
            View::Albums { .. } => self.walked_song(window),
            View::Songs => self.browse.songs.selected.filter(|_| self.songs.focus.is_focused(window)),
            _ => None,
        };
        let Some(song) = song else { return false };
        if !e.is_held {
            self.play_next(song, cx);
        }
        true
    }

    /// A key for the entry that has the keyboard.
    fn arrange_key(&mut self, key: &str, shift: bool, cx: &mut Context<Self>) -> bool {
        if !matches!((key, shift), ("n", false) | ("up" | "down", true)) {
            return false;
        }
        let (items, cursor) = self.player.queue();
        let future = upcoming(&items, cursor);
        let Some(i) = self.queue.on.key.and_then(|on| future.iter().position(|item| item.key == on)) else {
            return true; // What plays stays where it is.
        };
        let after = |i: Option<usize>| i.map(|i| future[i].key);
        match key {
            "down" if i + 1 < future.len() => self.move_queued(future[i].key, after(Some(i + 1)), cx),
            "up" if i > 0 => self.move_queued(future[i].key, after(i.checked_sub(2)), cx),
            "n" => self.move_queued(future[i].key, None, cx),
            _ => {}
        }
        true
    }

    // ------------------------------------------------------------ dragging

    pub(super) fn grab_queued(&mut self, key: QueueKey, y: f32) {
        self.queue.tools.grab = Some(Grab { key, from: y, y, moved: false, stepped: Instant::now() });
    }

    fn drag_queued(&mut self, y: f32, down: bool, cx: &mut Context<Self>) {
        let Some(grab) = &mut self.queue.tools.grab else { return };
        if !down {
            // The release went somewhere else.
            self.queue.tools.grab = None;
        } else {
            grab.y = y;
            if !grab.moved && (y - grab.from).abs() > SLOP {
                (grab.moved, grab.stepped) = (true, Instant::now());
                self.hints.pointer_down();
            }
            if !grab.moved {
                return;
            }
        }
        cx.notify();
    }

    fn drop_queued(&mut self, cx: &mut Context<Self>) {
        let (w, h) = self.last_size;
        let to = self.drop_gap(&self.frame_now(w, h));
        let Some(grab) = self.queue.tools.grab.take().filter(|g| g.moved) else { return };
        self.queue.tools.dropped = true;
        if let Some((_, gap)) = to {
            let (items, cursor) = self.player.queue();
            let after = gap.checked_sub(1).map(|i| upcoming(&items, cursor)[i].key);
            self.move_queued(grab.key, after, cx);
        }
        cx.notify();
    }

    /// The place of the entry that is dragged, and the gap it would go to, which
    /// is over the entry of that place.
    fn drop_gap(&self, f: &Frame) -> Option<(usize, usize)> {
        let grab = self.queue.tools.grab.as_ref().filter(|g| g.moved)?;
        let list = self.queue_body(f)?.list;
        let (items, cursor) = self.player.queue();
        let future = upcoming(&items, cursor);
        let from = future.iter().position(|i| i.key == grab.key)?;
        let y = self.queue.scroll.exact() + f64::from(grab.y.clamp(list.y, list.y + list.h) - list.y);
        Some((from, ((y / f64::from(QUEUE_ROW_HEIGHT)).round() as usize).min(future.len())))
    }

    /// Scrolls the list under a drag near one of its ends. Returns whether it
    /// goes on.
    pub(super) fn advance_drag(&mut self, list: Rect, now: Instant) -> bool {
        let Some(grab) = self.queue.tools.grab.as_mut().filter(|g| g.moved) else { return false };
        let dt = now.saturating_duration_since(grab.stepped).as_secs_f32().min(0.05);
        grab.stepped = now;
        let (over, under) = (list.y + EDGE - grab.y, grab.y - (list.y + list.h - EDGE));
        let pull = if over > 0.0 { -over } else { under.max(0.0) } / EDGE;
        let scroll = &mut self.queue.scroll;
        let ends = if pull < 0.0 { scroll.exact() <= 0.0 } else { scroll.below() <= 0.0 };
        if pull == 0.0 || ends {
            return false;
        }
        let by = pull.clamp(-1.0, 1.0) * EDGE_SPEED * dt;
        let most = scroll.exact() + f64::from(scroll.below());
        scroll.place((scroll.exact() + f64::from(by)).clamp(0.0, most));
        true
    }

    /// The line where the dragged entry would go, with when it would start and
    /// after what, in the coordinates of the list; and what hears the pointer.
    pub(super) fn drop_mark(&self, f: &Frame, list: Rect, tokens: &Tokens, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if self.queue.tools.grab.is_none() {
            return Vec::new();
        }
        let view = cx.entity();
        // Moves and releases count wherever the pointer is.
        let ears = canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let moved = view.clone();
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        let left = e.pressed_button == Some(MouseButton::Left);
                        moved.update(cx, |this, cx| this.drag_queued(e.position.y.into(), left, cx));
                    }
                });
                window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture && e.button == MouseButton::Left {
                        view.update(cx, |this, cx| {
                            this.drag_queued(e.position.y.into(), true, cx);
                            this.drop_queued(cx);
                        });
                    }
                });
            },
        );
        let mut out = vec![ears.absolute().size_0().into_any_element()];
        let Some((from, gap)) = self.drop_gap(f) else { return out };
        let y = (height(gap) - self.queue.scroll.exact()) as f32;
        let ink = hsla(tokens.focus_ring);
        out.push(
            div()
                .absolute()
                .left(px(18.0))
                .right(px(14.0))
                .top(px((y - 1.0).clamp(0.0, (list.h - 2.0).max(0.0))))
                .h(px(2.0))
                .rounded(px(1.0))
                .bg(ink)
                .into_any_element(),
        );
        // Over the line, or under it where there is no room.
        let top = if y >= 32.0 { y - 32.0 } else { y + 6.0 };
        out.push(
            div()
                .id("queue-drop")
                .debug_selector(|| "queue-drop".into())
                .absolute()
                .left(px(66.0))
                .top(px(top.min((list.h - 28.0).max(0.0))))
                .max_w(px((list.w - 80.0).max(0.0)))
                .px(px(10.0))
                .py(px(4.0))
                .rounded(px(if flat::on() { 3.0 } else { 7.0 }))
                .bg(bubble().0)
                .text_size(px(13.0))
                .line_height(px(18.0))
                .text_color(bubble().1)
                .truncate()
                .child(self.drop_words(from, gap))
                .into_any_element(),
        );
        out
    }

    /// `21:08, after Eventually`: where the `from`th song to come would go.
    fn drop_words(&self, from: usize, gap: usize) -> SharedString {
        let (items, cursor) = self.player.queue();
        let future = upcoming(&items, cursor);
        // In a gap beside itself it stays after what it is after now.
        let before = gap.checked_sub(1).map(|i| if i == from { i.checked_sub(1) } else { Some(i) });
        let before = before.flatten().map(|i| &future[i]).or_else(|| current(&items, cursor));
        let (at, sure) = self.ahead().moved(from, gap);
        let when = self.when(at, sure);
        match before {
            Some(item) => format!("{when}, after {}", self.queued_song(item).title).into(),
            None => when.into(),
        }
    }

    #[cfg(test)]
    pub(in crate::root) fn drop_says(&self) -> Option<String> {
        let (w, h) = self.last_size;
        self.drop_gap(&self.frame_now(w, h)).map(|(from, gap)| self.drop_words(from, gap).to_string())
    }

    #[cfg(test)]
    pub(in crate::root) fn finish_says(&self) -> String {
        self.finish(0)[0].clone()
    }

    // ------------------------------------------------------------ the head of the queue

    /// Its middle, where its words begin, and where the controls that are there
    /// anyway do.
    fn head_room(&self, f: &Frame) -> Option<(f32, f32, f32)> {
        let volume = self.queue_volume(f).map(|(speaker, rail)| speaker.unwrap_or(rail).x);
        Some(match self.queue_place()? {
            Place::Sheet => {
                let panel = self.sheet_rect(f);
                (panel.y + popover_middle(), panel.x + 20.0, volume.unwrap_or(popover_close(panel).x))
            }
            // After the sign that the listening view has there.
            Place::Stage => {
                let head = stage_layout(f, true).lane_header;
                (head.y + head.h / 2.0, head.x + 52.0, volume.unwrap_or(head.x + head.w))
            }
        })
    }

    pub(in crate::root) fn undo_rect(&self, f: &Frame) -> Option<Rect> {
        let (middle, _, right) = self.head_room(f).filter(|_| self.shows_undo())?;
        Some(Rect { x: right - HIT, y: middle - HIT / 2.0, w: HIT, h: HIT })
    }

    /// When the music ends, and the button that takes the last change back, in
    /// the window's coordinates.
    pub(super) fn queue_head(&self, f: &Frame, tokens: &Tokens, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some((middle, left, right)) = self.head_room(f) else { return Vec::new() };
        let undo = self.undo_rect(f);
        let room = undo.map_or(right, |r| r.x) - HEADLINE.2 - left;
        let look = Look {
            family: SharedString::from(self.theme.fonts.body.clone()),
            weight: HEADLINE.1,
            size: HEADLINE.0,
            line: 20.0,
            tracking: BODY_TRACKING,
        };
        let words = self.finish(0);
        let count = upcoming(&self.player.queue().0, self.player.queue().1).len();
        let said = SharedString::from(format!("{}, {} to come", words[0], songs(count)));
        let line = words.iter().map(|w| fit_figures(w, &look, room, window)).find(|line| !line.cut);
        let mut out = Vec::with_capacity(2);
        if let Some(line) = line {
            let ink = white(1.0);
            out.push(
                div()
                    .id("queue-finish")
                    .absolute()
                    .left(px(left))
                    .top(px(middle - 10.0))
                    .w(px(room.max(0.0)))
                    .h(px(20.0))
                    .role(Role::Label)
                    .aria_label(said)
                    .child(crate::root::inlay::layer_with_app(move |b, window, cx| {
                        line.paint(window.pixel_snap_point(b.origin), ink, window, cx)
                    }))
                    .into_any_element(),
            );
        }
        if let Some(r) = undo {
            let handle = self.handle(Tip::UndoQueue);
            let mut b = div()
                .id("queue-undo")
                .absolute()
                .left(px(r.x))
                .top(px(r.y))
                .size(px(r.w))
                .rounded(px(flat::corner(RADIUS)))
                .flex()
                .items_center()
                .justify_center()
                .track_focus(&handle)
                .role(Role::Button)
                .accessibility_id("queue-undo")
                .aria_label(format!("Undo. {}", self.undo_tip().unwrap_or_default()))
                .aria_keyshortcuts("Control+Z")
                .hover(|s| s.bg(white(HOVER_FILL)))
                .active(|s| s.bg(white(PRESSED)))
                .on_hover(cx.listener(|this, over: &bool, _, cx| this.hover_tip(Tip::UndoQueue, *over, cx)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        this.hints.pointer_down();
                        this.keep_keyboard(window, cx);
                    }),
                )
                .on_click(cx.listener(|this, _, _, cx| this.undo_queue(cx)))
                .child(icon(Glyph::Undo, SIGN + 2.0, hsla(tokens.text_primary)));
            if handle.is_focused(window) && self.by_keyboard(window) {
                b = b.children(focus_rings(RADIUS, hsla(tokens.focus_ring)));
            }
            out.push(b.into_any_element());
        }
        out
    }

    // ------------------------------------------------------------ buttons in rows

    /// The button on a song of a list that puts only that song next. `at` is the
    /// middle of it and `side` its size, in the row.
    pub(in crate::root) fn play_next_button(&self, i: usize, at: (f32, f32), side: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let song = self.listed(i).filter(|_| self.queue_tools())?;
        let tip = Tip::PlayNext(i);
        let view = self.browse.view();
        let under = if *view == View::Songs { Tip::Row(i) } else { Tip::Song(i) };
        Some(self.row_button(tip, under, at, side, cx, move |this, cx| this.play_next(song, cx)))
    }

    /// The button on an entry that is to come which puts it next.
    pub(super) fn queue_next_button(&self, key: QueueKey, at: (f32, f32), side: f32, cx: &mut Context<Self>) -> AnyElement {
        let go = move |this: &mut Self, cx: &mut Context<Self>| this.move_queued(key, None, cx);
        self.row_button(Tip::QueueNext(key), Tip::Queued(key), at, side, cx, go)
    }

    /// Whether the pointer is on the row of `tip`.
    fn points_at(&self, tip: Tip, window: &Window) -> bool {
        let (w, h) = self.last_size;
        let (f, at) = (self.frame_now(w, h), window.mouse_position());
        let row = match tip {
            Tip::Queued(key) => return self.queued_at_pointer(window) == Some(key),
            Tip::Song(i) => self.song_rect(i, &f),
            Tip::Row(i) => Some(self.row_rect(i, &f)),
            _ => None,
        };
        row.is_some_and(|r| r.contains(at.x.into(), at.y.into()))
    }

    #[allow(clippy::too_many_arguments)]
    fn row_button(
        &self,
        tip: Tip,
        under: Tip,
        at: (f32, f32),
        side: f32,
        cx: &mut Context<Self>,
        act: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let over = self.hovered == Some(tip);
        div()
            .id("next")
            .absolute()
            .left(px(at.0 - side / 2.0))
            .top(px(at.1 - side / 2.0))
            .size(px(side))
            .rounded(px(flat::corner(RADIUS)))
            .flex()
            .items_center()
            .justify_center()
            .role(Role::Button)
            .aria_label(self.tip_text(tip).unwrap_or_default())
            .on_hover(cx.listener(move |this, over: &bool, window, cx| {
                this.hover_tip(tip, *over, cx);
                if !over && this.points_at(under, window) {
                    // Off the button, and still on its row.
                    this.hover_tip(under, true, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.hints.pointer_down();
                    // The row under it would take the press for its own.
                    window.prevent_default();
                    cx.stop_propagation();
                }),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                act(this, cx);
            }))
            .when(over, |b| b.bg(white(HOVER_FILL)))
            .active(|s| s.bg(white(PRESSED)))
            .child(icon(Glyph::PlayNext, SIGN, white(if over { 1.0 } else { 0.72 })))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::forgotten;

    #[test]
    fn undo_goes_back_far_and_does_not_keep_a_library_for_every_step() {
        let gone = |entries: usize, steps: usize| forgotten(std::iter::repeat_n(entries, steps));
        assert_eq!((gone(20, 50), gone(20, 51)), (0, 1));
        assert_eq!(gone(3_100, 51), 1, "all fifty in the queue of a large library");
        assert_eq!(gone(100_000, 51), 41, "ten in a very large one");
        assert_eq!(gone(0, 0), 0);
    }
}
