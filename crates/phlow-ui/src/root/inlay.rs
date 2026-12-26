//! The songs of the album in front, under its cover like the inside of a CD
//! case: one scroll surface, one tab stop, and rows that stop answering the
//! moment their record is no longer in front.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use gpui::{
    AnyElement, App, Bounds, ContentMask, Context, CursorStyle, FocusHandle, InteractiveElement, IntoElement,
    MouseButton, ParentElement, Pixels, Role, ScrollDelta, ScrollEvent, ScrollSource, SharedString, SpringConfig,
    SpringState, StatefulInteractiveElement, Styled, Task, TouchPhase, Window, div, fill, point, px, size,
};
use phlow_library::TrackId;
use phlow_theme::Tokens;

use super::header_button::paint_inner_rings;
use super::player::Transport;
use super::{PhlowRoot, Tip, wake_at, white};
use crate::flat;
use crate::glass::hsla;
use crate::header::Rect;
use crate::icons::{Glyph, paint_glyph};
use crate::inlay::{FADE, InlayKey, ListScroll, RowKey, Rows, TOP_FADE, Turn, fade_bands, has_disc_break, row_action};
use crate::layout::{Frame, SizeClass};
use crate::stack::MotionStyle;
use crate::state::{Action, Focus, View};
use crate::text::{BODY_TRACKING, Line, Look, fit_line};

/// Space left and right of a song's title.
const TITLE_INSET: (f32, f32) = (32.0, 16.0);
/// How far the songs rise into place when the album view opens.
const LIFT: f32 = 8.0;
/// Logical pixels per line of a notched wheel: a notch moves most of two songs.
const LINE: f32 = 28.0;
/// White of a song at rest, and fill of the current one.
const REST: f32 = 0xD6 as f32 / 255.0;
const CURRENT_FILL: f32 = 0x1F as f32 / 255.0;
const PLAY_MARK: f32 = 16.0;
/// The button that puts a song next, with the tools of the queue.
const NEXT_SIDE: f32 = 36.0;

struct Song {
    id: TrackId,
    title: Arc<str>,
    /// Starts a new disc.
    gap: bool,
}

pub(super) struct Inlay {
    /// Whose songs show, and whose come next.
    pub(super) turn: Turn,
    pub(super) scroll: ListScroll,
    pub(super) focus: FocusHandle,
    songs: Vec<Song>,
    rows: Rows,
    /// Reading width, row height and class `rows` was laid out for.
    placed: Option<(f32, f32, SizeClass)>,
    /// Titles shaped so far, and what they were shaped for: theme, scale, room.
    lines: HashMap<usize, Line>,
    set: Option<(u64, f32, f32)>,
    /// The rise when the view opens: where it is, and when it last moved.
    pub(super) rise: Option<(SpringState, Instant)>,
    opened: bool,
    /// Whether the keyboard was on a song when last looked at.
    walked: bool,
    timer: Option<(Instant, Task<()>)>,
}

impl Inlay {
    pub(super) fn new(focus: FocusHandle) -> Self {
        Self {
            turn: Turn::default(),
            scroll: ListScroll::default(),
            focus,
            songs: Vec::new(),
            rows: Rows::default(),
            placed: None,
            lines: HashMap::new(),
            set: None,
            rise: None,
            opened: false,
            walked: false,
            timer: None,
        }
    }

    /// Scrolls until all of the row of `song` shows, if it is in the list.
    pub(super) fn reveal_song(&mut self, song: TrackId, glide: bool, now: Instant) {
        let row = self.songs.iter().position(|s| s.id == song).and_then(|i| self.rows.rect(i));
        if let Some(r) = row {
            self.scroll.reveal(r.y, r.y + r.h, glide, now);
        }
    }

    /// How far below their place the songs still are.
    pub(super) fn lift(&self) -> f32 {
        self.rise.map_or(0.0, |(s, _)| s.position)
    }
}

/// The mark at the left of a song.
#[derive(Clone, Copy, PartialEq)]
enum Mark {
    None,
    Play,
    Sounding,
    Paused,
}

/// One row as it is painted.
struct Face {
    line: Line,
    color: gpui::Hsla,
    current: bool,
    mark: Mark,
    ring: Option<gpui::Hsla>,
    radius: f32,
}

/// Paints a row in the parts that the fades at the list's edges leave of it,
/// each clipped to itself and at its own alpha. `view` is the list's top and
/// bottom in the window, `fades` the lengths of the two.
pub(super) fn paint_faded(
    b: Bounds<Pixels>,
    view: (f32, f32),
    fades: (f32, f32),
    window: &mut Window,
    cx: &mut App,
    paint: impl Fn(f32, &mut Window, &mut App),
) {
    let row = (f32::from(b.top()), f32::from(b.bottom()));
    let scale = window.scale_factor();
    let whole = |v: f32| (v * scale).round() as i32;
    for band in fade_bands(row, view, fades, scale) {
        if (band.top, band.bottom) == (whole(row.0), whole(row.1)) {
            paint(band.alpha, window, cx);
            continue;
        }
        let (top, bottom) = band.mask(scale);
        let bounds = Bounds { origin: point(b.left(), px(top)), size: size(b.size.width, px(bottom - top)) };
        window.with_content_mask(Some(ContentMask { bounds }), |window| paint(band.alpha, window, cx));
    }
}

/// Moves `scroll` by what a wheel, a touchpad or a finger did; a line of the
/// wheel is `line` pixels, and without `full` motion nothing glides. Returns
/// whether the list moves.
pub(super) fn wheel(scroll: &mut ListScroll, e: &ScrollEvent, line: f32, full: bool, now: Instant) -> bool {
    match e.delta {
        ScrollDelta::Lines(d) => scroll.by(-d.y * line, full, now),
        ScrollDelta::Pixels(d) => {
            let moved = d.y != px(0.0) && scroll.drag(-f32::from(d.y), now);
            match e.touch_phase {
                // GPUI adds momentum to touchscreen pans itself.
                TouchPhase::Ended => scroll.let_go(full && e.source != ScrollSource::Touch, now) || moved,
                _ => moved,
            }
        }
    }
}

impl Face {
    /// Paints the part of the row inside `view`, faded over `fades`.
    fn paint(&self, b: Bounds<Pixels>, view: (f32, f32), fades: (f32, f32), window: &mut Window, cx: &mut App) {
        paint_faded(b, view, fades, window, cx, |alpha, window, cx| self.paint_at(b, alpha, window, cx));
        if self.mark == Mark::Play {
            // One path, so it fades as a whole.
            let scale = window.scale_factor();
            let row = (f32::from(b.top()), f32::from(b.bottom()));
            let middle = (row.0 + row.1) / 2.0;
            let at = (middle * scale).round() as i32;
            if let Some(band) = fade_bands(row, view, fades, scale).iter().find(|b| (b.top..b.bottom).contains(&at)) {
                let at = point(b.left() + px(8.0), px(middle - PLAY_MARK / 2.0));
                paint_glyph(window, Glyph::Play, at, PLAY_MARK, white(band.alpha));
            }
        }
    }

    fn paint_at(&self, b: Bounds<Pixels>, alpha: f32, window: &mut Window, cx: &mut App) {
        if self.current {
            let ground = flat::playing().map_or(white(CURRENT_FILL * alpha), |deck| deck.opacity(alpha));
            window.paint_quad(fill(b, ground).corner_radii(px(self.radius)));
        }
        let middle = b.top() + b.size.height / 2.0;
        let mut stroke = |x: f32, h: f32| {
            let bounds = Bounds { origin: point(b.left() + px(x), middle - px(h / 2.0)), size: size(px(2.0), px(h)) };
            window.paint_quad(fill(bounds, white(alpha)).corner_radii(px(1.0)));
        };
        match self.mark {
            Mark::Sounding => stroke(4.0, 18.0),
            Mark::Paused => {
                stroke(9.0, 14.0);
                stroke(14.0, 14.0);
            }
            Mark::None | Mark::Play => {}
        }
        if let Some(ring) = self.ring {
            paint_inner_rings(window, b, self.radius, ring.opacity(alpha));
        }
        let top = b.top() + (b.size.height - px(self.line.height())) / 2.0;
        let origin = window.pixel_snap_point(point(b.left() + px(TITLE_INSET.0), top));
        self.line.paint(origin, self.color.opacity(alpha), window, cx);
    }
}

impl PhlowRoot {
    fn inlay_key(&self) -> Option<InlayKey> {
        // Under the listening view the songs stay as they were.
        matches!(self.browse.browsing(), View::Albums { .. }).then_some(())?;
        Some(InlayKey { generation: self.snap.generation, album: self.front_id()?, order_rev: self.browse.order_rev })
    }

    /// The list's place in the window.
    fn list_rect(&self, f: &Frame) -> Rect {
        let records = self.browse.order(&self.snap).len();
        Rect { x: (f.w - f.reading) / 2.0, y: f.song_top, w: f.reading, h: f.song_h_for_records(records) }
    }

    /// The row of the song at `offset`, in window coordinates.
    pub(super) fn song_rect(&self, offset: usize, f: &Frame) -> Option<Rect> {
        let (list, row) = (self.list_rect(f), self.inlay.rows.rect(offset)?);
        Some(Rect { x: list.x + row.x, y: list.y + row.y - self.inlay.scroll.pos(), ..row })
    }

    /// Shows the songs of the record in front: now, or once it has stayed
    /// there for a moment.
    fn turn_inlay(&mut self, travelling: bool, now: Instant) {
        let key = self.inlay_key();
        let before = self.inlay.turn.shown();
        if !self.inlay.turn.want(key, travelling, now) {
            return;
        }
        let inlay = &mut self.inlay;
        inlay.songs.clear();
        inlay.lines.clear();
        inlay.placed = None;
        if before.map(|k| k.album) != key.map(|k| k.album) {
            inlay.scroll.reset();
        }
        if let Some(album) = key.and_then(|k| self.snap.album_by_id(k.album)) {
            let tracks = &self.snap.albums[album as usize].tracks;
            inlay.songs.extend(tracks.iter().enumerate().map(|(i, &t)| {
                let t = &self.snap.tracks[t as usize];
                Song { id: t.id, title: t.title.clone(), gap: has_disc_break(&self.snap, tracks, i, 0) }
            }));
        }
        // What was pointed at is another album's song now.
        let song = |tip| matches!(tip, Tip::Song(_));
        self.hovered = self.hovered.filter(|tip| !song(*tip));
        self.hints.forget(song);
    }

    /// Lays the songs out for this frame's size.
    fn place_songs(&mut self, f: &Frame) {
        let list = self.list_rect(f);
        let inlay = &mut self.inlay;
        let size = Some((list.w, f.row, f.class));
        if inlay.placed != size {
            inlay.placed = size;
            let songs = &inlay.songs;
            inlay.rows = Rows::new(songs.len(), list.w, f.row, f.class, |i, first| i != first && songs[i].gap);
        }
        inlay.scroll.extent(inlay.rows.height(), list.h);
    }

    /// Advances the list once a frame, after the covers. Returns whether it
    /// needs another frame.
    pub(super) fn advance_inlay(&mut self, f: &Frame, window: &mut Window, now: Instant, cx: &mut Context<Self>) -> bool {
        self.turn_inlay(self.stack.travelling() || self.ruler.scrubbing(), now);
        let due = self.inlay.turn.next_wake();
        if due != self.inlay.timer.as_ref().map(|(at, _)| *at) {
            self.inlay.timer = due.map(|at| (at, wake_at(at, cx)));
        }

        // Another record in front takes the keyboard off the old one's songs.
        let walking = self.browse.focus == Focus::Row;
        if std::mem::replace(&mut self.inlay.walked, walking) && !walking && self.inlay.focus.is_focused(window) {
            let rail = self.rail_focus.clone();
            window.defer(cx, move |window, cx| window.focus(&rail, cx));
        }

        self.place_songs(f);
        self.reveal_wanted(now);
        let shown = !self.inlay.songs.is_empty();
        if shown && !self.inlay.opened && self.motion_style() == MotionStyle::Full {
            self.inlay.rise = Some((SpringState { position: LIFT, velocity: 0.0 }, now));
        }
        self.inlay.opened = shown;
        if let Some((state, at)) = self.inlay.rise {
            let spring = self.theme.motion.spatial_default;
            let damping = 2.0 * spring.damping_ratio * spring.stiffness.sqrt();
            let dt = now.saturating_duration_since(at).as_secs_f32().min(0.045);
            let next = SpringConfig::new(spring.stiffness, damping, 1.0).step(state, 0.0, dt);
            let done = next.position.abs() < 0.1 && next.velocity.abs() < 4.0;
            self.inlay.rise = (!done && self.motion_style() == MotionStyle::Full).then_some((next, now));
        }
        self.inlay.scroll.step(now) || self.inlay.rise.is_some()
    }

    pub(super) fn more_tracks(&self, f: &Frame) -> usize {
        self.inlay.rows.below(self.inlay.scroll.pos() + self.list_rect(f).h)
    }

    /// The list of songs, or the word that there are none.
    pub(super) fn inlay_elements(
        &mut self,
        f: &Frame,
        scale: f32,
        tokens: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let key = self.inlay.turn.shown().filter(|_| !self.listening())?;
        let list = self.list_rect(f);
        let place = |d: gpui::Stateful<gpui::Div>| {
            d.absolute().left(px(list.x)).top(px(list.y)).w(px(list.w)).h(px(list.h)).overflow_hidden()
        };
        if self.inlay.songs.is_empty() {
            let none = "No songs on this album.";
            let said = div().size_full().flex().items_center().justify_center().text_color(hsla(tokens.text_secondary));
            return Some(place(div().id("songs")).child(said.child(none)).into_any_element());
        }

        let row_style = &self.theme.type_scale.set(f.class == SizeClass::Compact).row;
        let look = Look {
            family: SharedString::from(self.theme.fonts.body.clone()),
            weight: row_style.weight as f32,
            size: row_style.size,
            line: row_style.line,
            tracking: BODY_TRACKING,
        };
        // Whole device pixels, so every row keeps its place against the others.
        let snap = |v: f32| (v * scale).round() / scale;
        let (pos, lift) = (snap(self.inlay.scroll.pos()), snap(self.inlay.lift()));
        let view = (snap(list.y), snap(list.y + list.h));
        let tail = if list.h < 4.0 * f.row { 12.0 } else { FADE };
        let fades = (snap(self.inlay.scroll.pos().min(TOP_FADE)), snap(self.inlay.scroll.below().min(tail)));

        let live = self.inlay.turn.live();
        let keyboard = self.inlay.focus.is_focused(window) && self.by_keyboard(window);
        let walked = (live && keyboard).then_some(self.browse.song_focus).flatten();
        let count = self.inlay.songs.len();
        let seen: Vec<(usize, Rect)> = self.inlay.rows.visible(pos - lift, pos - lift + list.h).collect();
        let mut rows: Vec<AnyElement> = Vec::with_capacity(seen.len());
        for (i, r) in seen {
            let room = (r.w - TITLE_INSET.0 - TITLE_INSET.1 - if self.queue_tools() { NEXT_SIDE } else { 0.0 }).max(0.0);
            let set = Some((self.theme_rev, scale, room));
            if self.inlay.set != set {
                self.inlay.set = set;
                self.inlay.lines.clear();
            }
            let song = &self.inlay.songs[i];
            let line = self.inlay.lines.entry(i).or_insert_with(|| {
                let title = crate::caption::sanitize_caption_line(&song.title);
                fit_line(&title, &look, room, window)
            });
            let current = self.playing == Some(song.id);
            let pointed = live && matches!(self.hovered, Some(Tip::Song(on) | Tip::PlayNext(on)) if on == i);
            let lit = pointed || current || walked == Some(i);
            let face = Face {
                line: line.clone(),
                color: white(if lit { 1.0 } else { REST }),
                current,
                mark: match (current, self.sounding) {
                    (true, true) => Mark::Sounding,
                    (true, false) => Mark::Paused,
                    _ if lit => Mark::Play,
                    _ => Mark::None,
                },
                ring: (walked == Some(i)).then(|| hsla(tokens.focus_ring)),
                radius: self.theme.radii.row,
            };
            let mut row = div()
                .id(("song", i))
                .absolute()
                .left(px(r.x))
                .top(px(r.y - pos + lift))
                .w(px(r.w))
                .h(px(r.h))
                .child(layer_with_app(move |b, window, cx| face.paint(b, view, fades, window, cx)));
            // Rows of a record that has passed are only a picture.
            if live {
                let pressed = RowKey { generation: key.generation, album: key.album, track: song.id };
                row = row
                    .role(Role::ListBoxOption)
                    .aria_label(song.title.clone())
                    .aria_selected(current)
                    .aria_position_in_set(i + 1)
                    .aria_size_of_set(count)
                    .cursor(CursorStyle::PointingHand)
                    .on_hover(cx.listener(move |this, over: &bool, _, cx| this.hover_tip(Tip::Song(i), *over, cx)))
                    .on_click(cx.listener(move |this, _, _, cx| this.activate_song(pressed, cx)));
                if pointed || walked == Some(i) {
                    let side = NEXT_SIDE.min(r.h);
                    row = row.children(self.play_next_button(i, (r.w - 4.0 - NEXT_SIDE / 2.0, r.h / 2.0), side, cx));
                }
                if self.browse.song_focus == Some(i) {
                    row = row.aria_active_descendant();
                }
            }
            rows.push(row.into_any_element());
        }

        // The rows' own state, such as a press, belongs to this album only.
        let album = SharedString::from(format!("{}-{}-{}", key.generation, key.album.0, key.order_rev));
        let mut out = place(div().id("songs"))
            .role(Role::ListBox)
            .accessibility_id("songs")
            .aria_label("Songs")
            .on_scroll(cx.listener(|this, e: &ScrollEvent, _, cx| this.list_scroll(e, cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    // Songs are pressed without taking the keyboard: the
                    // arrows go on browsing the covers.
                    this.hints.pointer_down();
                    window.focus(&this.rail_focus, cx);
                    window.prevent_default();
                    cx.notify();
                }),
            )
            .child(div().id(album).absolute().size_full().children(rows));
        if live {
            out = out.track_focus(&self.inlay.focus).aria_keyshortcuts("ArrowUp ArrowDown Home End Enter");
        }
        Some(out.into_any_element())
    }

    // ------------------------------------------------------------ input

    fn list_scroll(&mut self, e: &ScrollEvent, cx: &mut Context<Self>) {
        if e.modifiers.control || !self.inlay.turn.live() {
            return;
        }
        let (full, now) = (self.motion_style() == MotionStyle::Full, Instant::now());
        let moved = wheel(&mut self.inlay.scroll, e, LINE, full, now);
        if moved {
            cx.notify();
        }
    }

    /// Plays a song from its place in the album, or pauses and resumes the
    /// current one. A row that is no longer in front does nothing.
    fn activate_song(&mut self, row: RowKey, cx: &mut Context<Self>) {
        let Some(front) = self.front_id() else { return };
        match row_action(row, &self.snap, front, self.playing) {
            Action::PlayAlbum { album, from_track } => self.play_album(album, from_track),
            Action::TogglePlay => self.transport(Transport::Toggle, cx),
            _ => {}
        }
        cx.notify();
    }

    /// Enter on the song the keyboard is on.
    pub(super) fn activate_walked(&mut self, cx: &mut Context<Self>) {
        if let (Some(album), Some(track)) = (self.front_id(), self.browse.track_focus_id) {
            self.activate_song(RowKey { generation: self.snap.generation, album, track }, cx);
        }
    }

    /// Shows the songs of the record the covers are on their way to, which is
    /// in front from here on: the keyboard goes to them.
    pub(super) fn flush_inlay(&mut self, now: Instant, cx: &mut Context<Self>) {
        self.stack.arrive();
        if self.follow_stack() {
            self.update_room(now, cx);
        }
        self.turn_inlay(false, now);
    }

    /// The keyboard is on another song: shows all of its row.
    pub(super) fn reveal_walked(&mut self, f: &Frame, now: Instant) {
        let Some(i) = self.browse.song_focus else { return };
        let full = self.motion_style() == MotionStyle::Full;
        self.place_songs(f);
        if let Some(r) = self.inlay.rows.rect(i) {
            self.inlay.scroll.reveal(r.y, r.y + r.h, full, now);
        }
    }

    /// The list took focus. From Tab, the keyboard starts on the current song
    /// or the first, and the list shows it. Where the keyboard already was on a
    /// song, as when the window comes back, nothing moves.
    pub(super) fn enter_inlay(&mut self) {
        if self.browse.focus == Focus::Row || self.inlay.songs.is_empty() {
            return;
        }
        let at = self.inlay.songs.iter().position(|s| Some(s.id) == self.playing).unwrap_or(0);
        self.browse.focus = Focus::Row;
        // Known at once: another record may come to the front before the next frame.
        self.inlay.walked = true;
        self.browse.song_focus = Some(at);
        self.browse.track_focus_id = Some(self.inlay.songs[at].id);
        let (w, h) = self.last_size;
        self.reveal_walked(&self.file_frame(self.frame_now(w, h)), Instant::now());
    }

    /// The song the keyboard is on, if the list has it.
    pub(super) fn walked_song(&self, window: &Window) -> Option<TrackId> {
        self.browse.track_focus_id.filter(|_| self.inlay.focus.is_focused(window))
    }

    /// Puts the keyboard on `song` again, before the list gets it. Returns
    /// whether the song is still listed.
    pub(super) fn walk_again(&mut self, song: TrackId) -> bool {
        let Some(at) = self.inlay.songs.iter().position(|s| s.id == song) else { return false };
        self.browse.focus = Focus::Row;
        self.inlay.walked = true;
        self.browse.song_focus = Some(at);
        self.browse.track_focus_id = Some(song);
        true
    }

    /// The list lost focus.
    pub(super) fn leave_inlay(&mut self) {
        self.inlay.walked = false;
        if self.browse.focus == Focus::Row {
            self.browse.focus = Focus::Surface;
            self.browse.song_focus = None;
            self.browse.track_focus_id = None;
        }
    }
}

/// A canvas filling its parent that also paints text.
pub(super) fn layer_with_app(paint: impl FnOnce(Bounds<Pixels>, &mut Window, &mut App) + 'static) -> impl IntoElement {
    gpui::canvas(|_, _, _| {}, move |bounds, _, window, cx| paint(bounds, window, cx)).absolute().size_full()
}
