//! The queue: the song that plays over the ones that come after it, in the
//! listening view beside the record and as a sheet of glass over the deck. Rows
//! are known by their occurrence, so a press or a key is about the entry it was
//! made on, however often its song is queued.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{Context, FocusHandle, RenderImage, ScrollEvent, SharedString, Window};
use phlow_audio::{AudioCmd, QueueItem, QueueKey};
use phlow_library::{CoverKey, TrackId};

use super::inlay::wheel;
use super::player::{Part, Transport};
use super::{PhlowRoot, Tip};
use crate::header::Rect;
use crate::inlay::ListScroll;
use crate::layout::Frame;
use crate::listening::{
    POPOVER_DECK_GAP, QUEUE_ROW_HEIGHT, QueueBodyLayout, QueueFocus, current, pick_action, pick_tooltip, popover_close, popover_layout,
    popover_middle, remove_tooltip, stage_layout, upcoming, visible_upcoming_range, volume_parts,
};
use crate::stack::MotionStyle;
use crate::state::{Action, Focus, Key, View};
use crate::text::Line;

mod drawing;
mod times;
mod tools;

pub(super) use drawing::faded;
use drawing::{Entry, HEAD_ICON, REMOVE};

/// Logical pixels per line of a notched wheel: a notch moves a song and a half.
const LINE: f32 = 28.0;
/// How long a sheet takes to appear.
const FADE_IN: Duration = Duration::from_millis(120);

/// Where the queue shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Place {
    /// In the listening view, beside the record or under it.
    Stage,
    /// Over the deck.
    Sheet,
}

/// What had the keyboard before a sheet or the listening view did.
pub(super) struct Back {
    focus: FocusHandle,
    /// The song of the album in front that it was on.
    song: Option<TrackId>,
}

/// What the rows were set for: library, theme, scale, the list's width, and
/// whether they say when they start.
type Set = (u64, u64, f32, f32, bool);

pub(super) struct Queue {
    /// Focus of the list: one stop, and the arrow keys walk the rows.
    pub(super) focus: FocusHandle,
    /// The songs to come; the one that plays stays over them.
    pub(super) scroll: ListScroll,
    /// The entry that has the keyboard.
    pub(super) on: QueueFocus,
    /// By occurrence, and whether it was the playing one.
    rows: HashMap<(QueueKey, bool), Rc<Entry>>,
    set: Option<Set>,
    /// The time in each row, and how it is set.
    clocks: HashMap<QueueKey, (String, Line)>,
    /// What the experiment keeps: see `tools`.
    pub(super) tools: tools::Tools,
    back: Option<Back>,
    /// When the sheet opened.
    opened: Option<Instant>,
    /// The button of the deck sent the keyboard here: that shows, as if a key had.
    called: bool,
    /// The large cover of the listening view, as this frame paints it.
    pub(super) art: Option<Arc<RenderImage>>,
}

impl Queue {
    pub(super) fn new(focus: FocusHandle) -> Self {
        Self {
            focus,
            scroll: ListScroll::default(),
            on: QueueFocus::default(),
            rows: HashMap::new(),
            set: None,
            clocks: HashMap::new(),
            tools: tools::Tools::default(),
            back: None,
            opened: None,
            called: false,
            art: None,
        }
    }

    #[cfg(test)]
    pub(super) fn set_rows(&self) -> usize {
        self.rows.len()
    }

    /// The keyboard goes somewhere of its own, and not back.
    pub(super) fn forget_back(&mut self) {
        self.back = None;
    }

    /// The list lost focus.
    pub(super) fn left(&mut self) {
        self.called = false;
    }
}

impl PhlowRoot {
    // ------------------------------------------------------------ place

    pub(super) fn listening(&self) -> bool {
        matches!(self.browse.view(), View::Listening { .. })
    }

    /// Where the queue shows, if it does.
    pub(super) fn queue_place(&self) -> Option<Place> {
        if self.browse.queue_open {
            return Some(Place::Sheet);
        }
        (self.listening() && !self.immersive()).then_some(Place::Stage)
    }

    /// Where its rows are in the window.
    fn queue_body(&self, f: &Frame) -> Option<QueueBodyLayout> {
        let (items, cursor) = self.player.queue();
        let playing = current(&items, cursor).is_some();
        Some(match self.queue_place()? {
            Place::Stage => stage_layout(f, playing).queue,
            Place::Sheet => popover_layout(&self.popover_frame(f), playing, upcoming(&items, cursor).len()).queue,
        })
    }

    /// The speaker and the volume rail at the head of the queue, where the deck
    /// has no room for them.
    pub(super) fn queue_volume(&self, f: &Frame) -> Option<(Option<Rect>, Rect)> {
        // The drawn playbar has a speaker at every size, and nearly always a volume.
        let bar = self.bar_place(f).map(|bar| bar.parts);
        if bar.is_some_and(|p| p.volume.is_some()) {
            return None;
        }
        let at = self.queue_volume_place(f)?;
        Some(if bar.is_some() { (None, at.1) } else { at })
    }

    fn queue_volume_place(&self, f: &Frame) -> Option<(Option<Rect>, Rect)> {
        match self.queue_place()? {
            Place::Stage => {
                let head = stage_layout(f, true).lane_header;
                volume_parts(f, head.x + head.w - 10.0, head.y + head.h / 2.0)
            }
            Place::Sheet => {
                let panel = self.sheet_rect(f);
                volume_parts(f, popover_close(panel).x - 4.0, panel.y + popover_middle())
            }
        }
    }

    pub(super) fn sheet_rect(&self, f: &Frame) -> Rect {
        let (items, cursor) = self.player.queue();
        popover_layout(&self.popover_frame(f), current(&items, cursor).is_some(), upcoming(&items, cursor).len()).panel
    }

    /// The window as the sheet finds it. In flat it comes up out of the band, at
    /// the edge of the window, and stands on the line of the song.
    fn popover_frame(&self, f: &Frame) -> Frame {
        if !self.is_flat() {
            return Frame { player_top: f.player_top - f.apart, ..*f };
        }
        Frame { player_w: f.w, player_top: self.band_top(f) + POPOVER_DECK_GAP - 3.0, ..*f }
    }

    /// The button that closes the sheet.
    pub(super) fn close_rect(&self, f: &Frame) -> Option<Rect> {
        self.browse.queue_open.then(|| popover_close(self.sheet_rect(f)))
    }

    /// Sizes the list for this frame.
    fn place_queue(&mut self, f: &Frame) -> Option<QueueBodyLayout> {
        let q = self.queue_body(f)?;
        let (items, cursor) = self.player.queue();
        self.queue.scroll.extent(height(upcoming(&items, cursor).len()), q.list.h);
        Some(q)
    }

    /// Advances the list once a frame. Returns whether it needs another.
    pub(super) fn advance_queue(&mut self, f: &Frame, now: Instant) -> bool {
        if self.place_queue(f).is_none() {
            return false;
        }
        let dragging = self.queue_body(f).is_some_and(|q| self.advance_drag(q.list, now));
        self.queue.scroll.step(now) || dragging || self.sheet_shows(now) < 1.0
    }

    /// How far the sheet has appeared.
    fn sheet_shows(&self, now: Instant) -> f32 {
        shows(self.queue.opened, self.motion_style(), now)
    }

    /// The covers of the rows that show and of those next to them.
    pub(super) fn queue_covers(&self, f: &Frame) -> Vec<CoverKey> {
        let Some(q) = self.queue_body(f) else { return Vec::new() };
        let (items, cursor) = self.player.queue();
        let future = upcoming(&items, cursor);
        let seen = visible_upcoming_range(future.len(), self.queue.scroll.pos(), q.list.h, 2);
        let mut out: Vec<CoverKey> = Vec::with_capacity(seen.len() + 1);
        for item in current(&items, cursor).into_iter().chain(&future[seen]) {
            if let Some(key) = self.cover_of(item.track).filter(|key| !out.contains(key)) {
                out.push(key);
            }
        }
        out
    }

    /// The cover of the song that comes next.
    pub(super) fn next_cover(&self) -> Option<CoverKey> {
        let (items, cursor) = self.player.queue();
        self.cover_of(upcoming(&items, cursor).first()?.track)
    }

    fn cover_of(&self, track: TrackId) -> Option<CoverKey> {
        let song = &self.snap.tracks[self.snap.track_by_id(track)? as usize];
        self.snap.albums[song.album as usize].cover
    }

    /// The row of the occurrence `key`, in window coordinates.
    pub(super) fn queued_rect(&self, key: QueueKey, f: &Frame) -> Option<Rect> {
        let q = self.queue_body(f)?;
        let (items, cursor) = self.player.queue();
        if current(&items, cursor).is_some_and(|i| i.key == key) {
            return q.current_row;
        }
        let i = upcoming(&items, cursor).iter().position(|i| i.key == key)?;
        let y = i as f64 * f64::from(QUEUE_ROW_HEIGHT) - self.queue.scroll.exact();
        Some(Rect { y: q.list.y + y as f32, h: QUEUE_ROW_HEIGHT, ..q.list })
    }

    /// The button at the end of that row.
    pub(super) fn unqueue_rect(&self, key: QueueKey, f: &Frame) -> Option<Rect> {
        let row = self.queued_rect(key, f)?;
        let (side, after, _) = REMOVE;
        Some(Rect { x: row.x + row.w - after - side, y: row.y + (row.h - side) / 2.0, w: side, h: side })
    }

    /// Where the sign stands that nothing comes after the playing song.
    pub(super) fn queue_end_rect(&self, f: &Frame) -> Option<Rect> {
        let list = self.queue_body(f)?.list;
        Some(Rect { x: list.x + 24.0, y: list.y + (QUEUE_ROW_HEIGHT - HEAD_ICON) / 2.0, w: HEAD_ICON, h: HEAD_ICON })
    }

    /// The occurrence whose row is under the pointer, also while the list moves
    /// under it.
    fn queued_at_pointer(&self, window: &Window) -> Option<QueueKey> {
        let (w, h) = self.last_size;
        let q = self.queue_body(&self.frame_now(w, h))?;
        let (items, cursor) = self.player.queue();
        let at = window.mouse_position();
        let (x, y) = (f32::from(at.x), f32::from(at.y));
        if q.current_row.is_some_and(|r| r.contains(x, y)) {
            return current(&items, cursor).map(|i| i.key);
        }
        q.list.contains(x, y).then_some(())?;
        let i = (self.queue.scroll.exact() + f64::from(y - q.list.y)) / f64::from(QUEUE_ROW_HEIGHT);
        upcoming(&items, cursor).get(i as usize).map(|i| i.key)
    }

    // ------------------------------------------------------------ the engine's word

    /// The queue changed, after `old` with its cursor at `was`. The keyboard
    /// stays with its entry or goes to a neighbour, and the first row in view
    /// stays where it is. At its top the list stays at its top.
    pub(super) fn follow_queue(&mut self, old: &[QueueItem], was: Option<usize>, cx: &mut Context<Self>) {
        if self.queue_place().is_none() {
            if self.immersive() {
                // It says what comes after the record.
                cx.notify();
            }
            return;
        }
        cx.notify();
        let (items, cursor) = self.player.queue();
        self.queue.on.reconcile(&items, cursor);
        let (before, after) = (upcoming(old, was), upcoming(&items, cursor));
        let pos = self.queue.scroll.exact();
        if pos > 0.0 {
            let seen = visible_upcoming_range(before.len(), self.queue.scroll.pos(), self.last_size.1, 0);
            // Where each of them is now, in one pass: there may be very many.
            let mut now: HashMap<QueueKey, Option<usize>> = before[seen.clone()].iter().map(|i| (i.key, None)).collect();
            for (j, item) in after.iter().enumerate() {
                if let Some(place) = now.get_mut(&item.key) {
                    *place = Some(j);
                }
            }
            let still = seen.into_iter().find_map(|i| Some((i, now.get(&before[i].key).copied().flatten()?)));
            let view = self.queue.scroll.view();
            let scroll = &mut self.queue.scroll;
            match still {
                Some((i, j)) => {
                    scroll.extent(height(before.len().max(after.len())), view);
                    scroll.shift((j as f64 - i as f64) * f64::from(QUEUE_ROW_HEIGHT));
                    scroll.extent(height(after.len()), view);
                }
                None => scroll.reset(),
            }
        }
        // What was pointed at may have passed.
        let gone = |tip: Tip| match tip {
            Tip::Queued(key) | Tip::Unqueue(key) => items.iter().skip(cursor.unwrap_or(0)).all(|i| i.key != key),
            _ => false,
        };
        self.hovered = self.hovered.filter(|tip| !gone(*tip));
        self.hints.forget(gone);
    }

    // ------------------------------------------------------------ opening and closing

    /// Whether the queue can be opened: there is one, or it is there already.
    pub(super) fn can_queue(&self) -> bool {
        self.queue_place().is_some() || !self.player.queue().0.is_empty()
    }

    /// Whether the listening view can be opened or left.
    pub(super) fn can_listen(&self) -> bool {
        self.listening() || self.player.key().is_some()
    }

    /// Does what a key or a button asked for, if it is about the songs that play
    /// or about their queue. Returns whether another surface has the keyboard
    /// now.
    pub(super) fn act(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match action {
            Action::TogglePlay => self.transport(Transport::Toggle, cx),
            Action::NextSong => self.transport(Transport::Next, cx),
            Action::PreviousSong => self.transport(Transport::Previous, cx),
            Action::ToggleMute => self.toggle_mute(cx),
            Action::WalkQueue(key) => self.walk_queue(key, window, cx),
            Action::FocusQueue if self.immersive() => {
                // There it is not beside the record, so it opens as everywhere else.
                self.browse.queue_open = true;
                self.browse.focus = Focus::Modal;
                self.queue_toggled(window, cx);
                return true;
            }
            Action::FocusQueue => {
                self.walk_queue(Key::Home, window, cx);
                self.queue.called = true;
                return true;
            }
            Action::ToggleQueue => {
                self.queue_toggled(window, cx);
                return true;
            }
            Action::ToggleListening => {
                self.listening_toggled(window, cx);
                return true;
            }
            Action::ToggleHelp => {
                self.help_toggled(window, cx);
                return true;
            }
            Action::OpenSearch => {
                self.open_search(window, cx);
                return true;
            }
            Action::CloseSearch => {
                self.escape_search(window, cx);
                return true;
            }
            _ => {}
        }
        false
    }

    /// What has the keyboard, to be remembered: something else gets it.
    pub(super) fn keep_back(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<Back> {
        let song = self.walked_song(window);
        if song.is_some() {
            self.browse.song_focus = None;
            self.browse.track_focus_id = None;
        }
        window.focused(cx).map(|focus| Back { focus, song })
    }

    /// Gives the keyboard back to what had it.
    pub(super) fn give_back(&mut self, back: Option<Back>, window: &mut Window, cx: &mut Context<Self>) {
        let to = match back {
            Some(Back { focus, song: None }) => focus,
            Some(Back { focus, song: Some(song) }) if self.walk_again(song) => focus,
            _ => self.surface().clone(),
        };
        window.focus(&to, cx);
    }

    fn queue_toggled(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hints.pointer_down();
        if self.browse.queue_open {
            self.cancel_stack(cx);
            self.let_go_ruler(cx);
            self.let_go_songs(cx);
            self.queue.back = self.keep_back(window, cx);
            self.queue.opened = Some(Instant::now());
            let (items, cursor) = self.player.queue();
            self.queue.on.focus_current(&items, cursor);
            self.queue.scroll.reset();
            let list = self.queue.focus.clone();
            window.focus(&list, cx);
        } else {
            self.queue.opened = None;
            let back = self.queue.back.take();
            self.give_back(back, window, cx);
        }
        cx.notify();
    }

    fn listening_toggled(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hints.pointer_down();
        self.hovered = self.hovered.filter(|tip| matches!(tip, Tip::Deck(_)));
        // A button of the deck keeps the keyboard: it is there in both.
        let on_deck = self.controls.iter().any(|(tip, h)| matches!(tip, Tip::Deck(_)) && h.is_focused(window));
        if self.listening() {
            self.leave_settings();
            self.cancel_stack(cx);
            self.let_go_ruler(cx);
            self.let_go_songs(cx);
            self.queue.on.clear();
            self.queue.scroll.reset();
            self.queue.back = self.keep_back(window, cx);
            if !on_deck {
                let root = self.focus.clone();
                window.focus(&root, cx);
            }
        } else if on_deck {
            self.queue.back = None;
        } else {
            let back = self.queue.back.take();
            self.give_back(back, window, cx);
        }
        self.light_room(Duration::ZERO, Instant::now(), cx);
        cx.notify();
    }

    /// Closes the sheet from a button, or from outside.
    pub(super) fn close_queue(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.browse.queue_open {
            let action = self.browse.toggle_queue();
            self.act(action, window, cx);
        }
    }

    /// What Tab stops at: on the sheet and in search, which keep the keyboard,
    /// only at what is theirs.
    pub(super) fn tab(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.stir(cx);
        if self.browse.help_open {
            // It has the one, which says what it is when it is asked for.
            let close = self.help.focus.clone();
            window.focus(&close, cx);
            self.hints.focus(Tip::CloseHelp, true, Instant::now());
            return cx.notify();
        }
        if self.searching() {
            return self.tab_in_search(window, cx);
        }
        if !self.browse.queue_open {
            if back { window.focus_prev(cx) } else { window.focus_next(cx) }
            return;
        }
        let (w, h) = self.last_size;
        let volume = self.queue_volume(&self.frame_now(w, h));
        let speaker = volume.and_then(|(speaker, _)| speaker).map(|_| Tip::Deck(Part::Speaker));
        let rail = volume.map(|_| Tip::Deck(Part::Volume));
        let mut stops: Vec<FocusHandle> =
            speaker.into_iter().chain(rail).chain(self.can_undo().then_some(Tip::UndoQueue)).chain([Tip::CloseQueue]).map(|tip| self.handle(tip)).collect();
        stops.push(self.queue.focus.clone());
        let n = stops.len();
        let next = match stops.iter().position(|h| h.is_focused(window)) {
            Some(at) if back => (at + n - 1) % n,
            Some(at) => (at + 1) % n,
            None => 0,
        };
        window.focus(&stops[next], cx);
    }

    /// The list took focus: the keyboard is on the playing song, unless it is
    /// on another already.
    pub(super) fn enter_queue(&mut self) {
        if self.queue.on.key.is_none() {
            let (items, cursor) = self.player.queue();
            self.queue.on.focus_current(&items, cursor);
        }
    }

    // ------------------------------------------------------------ input

    /// A key for the rows: it moves over them, and Enter takes the one it is on.
    fn walk_queue(&mut self, key: Key, window: &mut Window, cx: &mut Context<Self>) {
        let (items, cursor) = self.player.queue();
        if key == Key::Enter {
            let on = self.queue.on.key.filter(|_| self.queue.focus.is_focused(window));
            if let Some(key) = on {
                self.pick_queued(key, cx);
            }
            return;
        }
        let (w, h) = self.last_size;
        let Some(q) = self.place_queue(&self.frame_now(w, h)) else { return };
        let (page, now) = (((q.list.h / QUEUE_ROW_HEIGHT) as isize - 1).max(1), Instant::now());
        let on = &mut self.queue.on;
        match key {
            Key::End => on.step(&items, cursor, isize::MAX),
            _ if key == Key::Home || on.key.is_none() => on.focus_current(&items, cursor),
            Key::Up => on.step(&items, cursor, -1),
            Key::Down => on.step(&items, cursor, 1),
            Key::PageUp => on.step(&items, cursor, -page),
            Key::PageDown => on.step(&items, cursor, page),
            _ => return,
        };
        self.reveal_queued(now);
        self.hints.pointer_down();
        if let Some(key) = self.queue.on.key {
            // Only a song that is cut has more to say.
            let set = [true, false].iter().find_map(|playing| self.queue.rows.get(&(key, *playing)));
            if set.is_some_and(|e| e.line.cut) {
                self.hints.focus(Tip::Queued(key), true, now);
            }
        }
        let list = self.queue.focus.clone();
        window.focus(&list, cx);
        cx.notify();
    }

    /// Shows all of the row that has the keyboard.
    fn reveal_queued(&mut self, now: Instant) {
        let (items, cursor) = self.player.queue();
        let Some(row) = self.queue.on.visible_index(&items, cursor) else { return };
        let full = self.motion_style() == MotionStyle::Full;
        let above = usize::from(current(&items, cursor).is_some());
        if row < above {
            self.queue.scroll.go(0.0, full, now);
        } else {
            self.queue.scroll.reveal(height(row - above), height(row - above + 1), full, now);
        }
    }

    /// A press anywhere in the list gives it the keyboard.
    fn queue_pressed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hints.pointer_down();
        self.queue.called = false;
        self.queue.tools.pressed();
        let list = self.queue.focus.clone();
        window.focus(&list, cx);
        window.prevent_default();
        cx.notify();
    }

    fn queue_scroll(&mut self, e: &ScrollEvent, cx: &mut Context<Self>) {
        if e.modifiers.control {
            return;
        }
        let full = self.motion_style() == MotionStyle::Full;
        if wheel(&mut self.queue.scroll, e, LINE, full, Instant::now()) {
            self.hints.forget(|tip| matches!(tip, Tip::Queued(_) | Tip::Unqueue(_)));
            cx.notify();
        }
    }

    /// Plays the entry `key`, or pauses and resumes it if it is the one that
    /// plays. An entry that has passed does nothing.
    fn pick_queued(&mut self, key: QueueKey, cx: &mut Context<Self>) {
        let (items, cursor) = self.player.queue();
        self.queue.on.set(key, &items, cursor);
        match pick_action(&items, cursor, key) {
            Some(AudioCmd::Toggle) => self.transport(Transport::Toggle, cx),
            Some(_) => {
                self.remember_jump();
                self.jump_to(key, cx)
            }
            None => {}
        }
        cx.notify();
    }

    /// Takes an entry out of the queue. What plays stays in it.
    fn remove_queued(&mut self, key: QueueKey, cx: &mut Context<Self>) {
        let (items, cursor) = self.player.queue();
        if upcoming(&items, cursor).iter().any(|i| i.key == key) {
            self.browse.mark_explicit_playback();
            self.queue.on.after_remove(&items, cursor, key);
            self.hints.forget(|tip| tip == Tip::Unqueue(key) || tip == Tip::Queued(key));
            self.send_audio(AudioCmd::Remove(key));
            cx.notify();
        }
    }

    /// Delete on the row that has the keyboard.
    pub(super) fn remove_walked(&mut self, cx: &mut Context<Self>) {
        if let Some(key) = self.queue.on.key {
            self.remove_queued(key, cx);
            self.reveal_queued(Instant::now());
        }
    }

    // ------------------------------------------------------------ words

    /// What a press on the row of `key` does.
    pub(super) fn queued_tip(&self, key: QueueKey) -> Option<SharedString> {
        if self.queue.tools.dragged().is_some() {
            return None;
        }
        let (items, cursor) = self.player.queue();
        let playing = current(&items, cursor).filter(|i| i.key == key);
        let item = playing.or_else(|| upcoming(&items, cursor).iter().find(|i| i.key == key))?;
        let words = pick_tooltip(playing.is_some(), self.sounding, &self.queued_song(item).title);
        // With the tools one press only selects.
        Some(if self.queue_tools() { format!("Double-click: {words}") } else { words }.into())
    }

    /// What the button at its end does.
    pub(super) fn unqueue_tip(&self, key: QueueKey) -> Option<SharedString> {
        let (items, cursor) = self.player.queue();
        let item = upcoming(&items, cursor).iter().find(|i| i.key == key)?;
        Some(remove_tooltip(&self.queued_song(item).title).into())
    }
}

/// How far a sheet that opened `at` has appeared.
pub(super) fn shows(at: Option<Instant>, style: MotionStyle, now: Instant) -> f32 {
    let Some(at) = at.filter(|_| style == MotionStyle::Full) else { return 1.0 };
    let t = now.saturating_duration_since(at).as_secs_f32() / FADE_IN.as_secs_f32();
    1.0 - (1.0 - t.min(1.0)).powi(2)
}

/// Height of `n` rows.
fn height(n: usize) -> f64 {
    n as f64 * f64::from(QUEUE_ROW_HEIGHT)
}
