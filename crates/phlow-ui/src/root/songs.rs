//! The Songs table in the window: a raised surface with the headers on it, the
//! rows that are in sight under them, and a thumb for long lists. Sorting a
//! library and lining up a queue happen on workers.

use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, CursorStyle, DispatchPhase, ElementId, FocusHandle, Hsla,
    Div, InteractiveElement, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels,
    Role, ScrollEvent, SharedString, Stateful, StatefulInteractiveElement, Styled, Window, canvas, div, fill, point,
    prelude::FluentBuilder, px, size,
};
use phlow_audio::AudioCmd;
use phlow_library::{Column, SortKey, TrackId};
use phlow_theme::{TextStyle, Tokens};

use super::header_button::{inner_rings, paint_inner_rings};
use super::inlay::{layer_with_app, paint_faded, wheel};
use super::status::MESSAGE_ROOM;
use super::wall::WallPart;
use super::{Experiment, PhlowRoot, RoomField, Tip, hex, shadow, white};
use crate::caption::sanitize_caption_line;
use crate::flat;
use crate::glass::{HEAD_WASH, RoomSample, hsla, raised_alpha};
use crate::header::Rect;
use crate::icons::{Glyph, paint_glyph};
use crate::inlay::{ListScroll, faded};
use crate::layout::Frame;
use crate::songs::{COLUMNS, Cell, SIGN_GAP, Sheet, Sorted, Want, fades, format_duration};
use crate::stack::MotionStyle;
use crate::state::{Action, Key, KeyPress, View};
use crate::text::{BODY_TRACKING, Line, Look, fit_figures, fit_line, full_line};

/// A title at rest.
const TITLE_REST: f32 = 0xD6 as f32 / 255.0;
/// The surface: its corners, its rim and the line under its headers.
const CORNER: f32 = 12.0;
const RIM: f32 = 0.16;
const RULE: f32 = 0.10;
/// Logical pixels per line of a notched wheel: a notch moves three rows.
const LINE: f32 = 32.0;
/// Songs kept shaped beyond those on screen.
const KEPT: usize = 400;
/// The thumb: its width, its least height, its distance from the edge, and the
/// width of what takes a press on it.
const THUMB: (f32, f32, f32, f32) = (4.0, 36.0, 5.0, 16.0);
/// What is left clear above its way.
const TRACK_INSET: f32 = 4.0;
/// The sort sign beside a header.
const SORT_SIGN: f32 = 12.0;
/// From a header's word to the edge of what takes a press on it.
const HEAD_PAD: f32 = 8.0;

/// What a row was shaped for: library, theme, scale, the table's width.
type Set = (u64, u64, f32, f32);

/// The words of a song, in the order of the columns that show.
#[derive(Clone)]
struct Words(Rc<[Line]>);

impl Words {
    fn cut(&self) -> bool {
        self.0.iter().any(|line| line.cut)
    }
}

/// What the headers were shaped for: theme, scale, the window's width, and how
/// they sort.
type HeadSet = (u64, f32, f32, Vec<SortKey>);

/// A header, ready to paint.
struct Head {
    /// Where its word stands, from the table's left edge.
    cell: Cell,
    pad: f32,
    /// None where there is only room for the sign.
    word: Option<Line>,
    /// How it sorts, and its number when several do.
    sign: Option<Glyph>,
    number: Option<(usize, Line)>,
}

impl Head {
    /// What the sign and the number take beside the word.
    fn beside(&self) -> f32 {
        self.sign.map_or(0.0, |_| SORT_SIGN) + self.number.as_ref().map_or(0.0, |(_, n)| n.width() + 1.0)
    }

    /// Makes its place no wider than what is in it.
    fn trim(&mut self) {
        let word = self.word.as_ref().map_or(0.0, Line::width);
        let w = word + self.sign.map_or(0.0, |_| SIGN_GAP + self.beside());
        if self.cell.right {
            self.cell.x += self.cell.w - w;
        }
        self.cell.w = w;
    }
}

/// What the alpha of the surface was calculated for: the theme, the light behind
/// it and the part of the window's height it spans.
pub(super) type Ground = (Tokens, [u8; 3], (f32, f32));

pub(super) struct SongList {
    /// Focus of the rows: one stop, and the arrow keys walk the songs.
    pub(super) focus: FocusHandle,
    pub(super) scroll: ListScroll,
    /// Height of a row when last placed.
    row: f32,
    shaped: HashMap<TrackId, Words>,
    set: Option<Set>,
    /// The headers of the last frame. None when it had no table.
    heads: Option<(HeadSet, Rc<[Head]>)>,
    surface: Option<(Ground, f32)>,
    /// Where the pointer holds the thumb, from its top.
    grip: Option<f32>,
    /// The row that was under the pointer in the last frame.
    pub(super) pointed: Option<usize>,
    /// Whether the table has been on screen, and so has a place of its own.
    pub(super) opened: bool,
    /// A header was clicked: the new order shows from the selected song.
    turned: bool,
    /// A message takes room from the end of the table in this frame.
    message: bool,
}

impl SongList {
    pub(super) fn new(focus: FocusHandle) -> Self {
        Self {
            focus,
            scroll: ListScroll::default(),
            row: 0.0,
            shaped: HashMap::new(),
            set: None,
            heads: None,
            surface: None,
            grip: None,
            pointed: None,
            opened: false,
            turned: false,
            message: false,
        }
    }
}

/// One row as it is painted.
struct Face {
    words: Words,
    cells: Rc<[Cell]>,
    /// Line boxes from the top of the row.
    lines: [f32; 2],
    title: Hsla,
    quiet: Hsla,
    fills: Vec<Hsla>,
    ring: Option<Hsla>,
    /// From the row's edges to the fills and the ring.
    mark: (f32, f32),
    radius: f32,
    sign: Option<(Glyph, f32, f32)>,
    sign_color: Hsla,
}

impl Face {
    fn paint(&self, b: Bounds<Pixels>, alpha: f32, window: &mut Window, cx: &mut App) {
        let mark = Bounds {
            origin: point(b.left() + px(self.mark.0), b.top()),
            size: size(b.size.width - px(self.mark.0 + self.mark.1), b.size.height),
        };
        for color in &self.fills {
            window.paint_quad(fill(mark, color.opacity(alpha)).corner_radii(px(self.radius)));
        }
        if let Some(ring) = self.ring {
            paint_inner_rings(window, mark, self.radius, ring.opacity(alpha));
        }
        // All words of a line stand on the baseline of its first, and that on a
        // whole device pixel.
        let mut base = [None; 2];
        for (cell, line) in self.cells.iter().zip(self.words.0.iter()) {
            let at = usize::from(cell.line);
            let on = *base[at].get_or_insert(self.lines[at] + line.baseline());
            let x = cell.x + if cell.right { (cell.w - line.width()).max(0.0) } else { 0.0 };
            let mut origin = window.pixel_snap_point(point(b.left() + px(x), b.top() + px(on)));
            origin.y -= px(line.baseline());
            let color = if cell.column == Column::Title { self.title } else { self.quiet };
            line.paint(origin, color.opacity(alpha), window, cx);
        }
    }

    /// The sign is one shape, so it fades as a whole.
    fn paint_sign(&self, b: Bounds<Pixels>, view: (f32, f32), fades: (f32, f32), window: &mut Window) {
        if let Some((glyph, x, side)) = self.sign {
            let middle = b.top() + px(self.lines[0] + self.words.0[0].height() / 2.0);
            let alpha = faded(middle.into(), view, fades);
            if alpha <= 0.0 {
                return;
            }
            paint_glyph(window, glyph, point(b.left() + px(x), middle - px(side / 2.0)), side, self.sign_color.opacity(alpha));
        }
    }
}

/// What a column is called over the table, and in a hint.
pub(super) fn column_name(column: Column) -> &'static str {
    match column {
        Column::Title => "Title",
        Column::Artist => "Artist",
        Column::Album => "Album",
        Column::AlbumArtist => "Album artist",
        Column::Year => "Year",
        Column::Genre => "Genre",
        Column::Duration => "Time",
        Column::TrackNo => "Track",
    }
}

/// The way of the thumb beside `list`: clear of the line under the headers.
pub(super) fn thumb_track(list: Rect) -> Rect {
    Rect { x: list.x + list.w - THUMB.2 - THUMB.0, y: list.y + TRACK_INSET, w: THUMB.0, h: list.h - TRACK_INSET }
}

impl PhlowRoot {
    fn sheet(&self) -> Sheet {
        let (w, h) = self.last_size;
        self.sheet_in(&self.frame_now(w, h))
    }

    /// The table in `f`, as it stands now: shorter while a message is under it.
    pub(super) fn sheet_in(&self, f: &Frame) -> Sheet {
        Sheet::new(f).lowered(self.wall_room(f)).shortened(if self.songs.message { MESSAGE_ROOM } else { 0.0 })
    }

    /// Whether the table is what shows.
    pub(super) fn shows_table(&self) -> bool {
        *self.browse.view() == View::Songs && self.browse.songs.table().is_some_and(|t| !t.is_empty())
    }

    /// Whether the message of this frame is under the table, over the deck.
    pub(super) fn message_under_table(&self) -> bool {
        self.songs.message
    }

    /// The row at `i`, in window coordinates.
    pub(super) fn row_rect(&self, i: usize, f: &Frame) -> Rect {
        let s = self.sheet_in(f);
        let top = (s.span(i).0 - self.songs.scroll.exact()) as f32;
        Rect { x: s.list.x, y: s.list.y + top, w: s.list.w, h: s.row }
    }

    /// The header of `column`, in window coordinates.
    pub(super) fn head_rect(&self, column: Column, f: &Frame) -> Option<Rect> {
        let (s, cell) = (self.sheet_in(f), self.head_cell(column)?);
        Some(Rect { x: s.panel.x + cell.x, y: s.panel.y, w: cell.w, h: s.head })
    }

    /// The place of the header of `column` in the table, if the last frame had it.
    pub(super) fn head_cell(&self, column: Column) -> Option<Cell> {
        let (_, heads) = self.songs.heads.as_ref()?;
        heads.iter().map(|head| head.cell).find(|c| c.column == column)
    }

    /// The headers of the last frame and their numbers, from the left.
    #[cfg(test)]
    pub(super) fn heads_shown(&self) -> impl Iterator<Item = (Cell, Option<String>)> {
        let heads = self.songs.heads.as_ref().map(|(_, heads)| heads.clone());
        let shown = |h: &Head| (h.cell, h.number.as_ref().map(|(n, _)| n.to_string()));
        heads.iter().flat_map(|heads| heads.iter().map(shown)).collect::<Vec<_>>().into_iter()
    }

    /// The thumb, if there is more than the window shows.
    pub(super) fn songs_thumb(&self, f: &Frame) -> Option<Rect> {
        let s = self.sheet_in(f);
        let scroll = &self.songs.scroll;
        let way = scroll.max();
        if way <= 0.0 {
            return None;
        }
        let track = thumb_track(s.list);
        let share = f64::from(s.list.h) / (way + f64::from(s.list.h));
        let h = (f64::from(track.h) * share).max(f64::from(THUMB.1)).min(f64::from(track.h));
        let y = (f64::from(track.h) - h) * (scroll.exact() / way).clamp(0.0, 1.0);
        Some(Rect { x: track.x, y: track.y + y as f32, w: track.w, h: h as f32 })
    }

    // ------------------------------------------------------------ order

    /// Has the library sorted on a worker, as the headers ask.
    pub(super) fn sort_songs(&mut self, cx: &mut Context<Self>) {
        self.browse.songs.wall = self.experiment(Experiment::Songs);
        let job = self.browse.songs.sort(&self.snap);
        let sorted = cx.background_executor().spawn(async move { job.run() });
        cx.spawn(async move |this, cx| {
            let done = sorted.await;
            let _ = this.update(cx, |this, cx| this.songs_sorted(done, cx));
        })
        .detach();
    }

    /// A worker is done. The first song in view stays where it is, unless a
    /// header asked for another order.
    fn songs_sorted(&mut self, done: Sorted, cx: &mut Context<Self>) {
        let old = self.browse.songs.table().cloned();
        let s = self.sheet();
        // The window may have changed since the old order was last on screen.
        self.place_table(&s);
        let (shown, spare) = self.browse.songs.finish(done);
        if shown && let Some(new) = self.browse.songs.table().cloned() {
            let tip = |tip| matches!(tip, Tip::Row(_));
            self.hovered = self.hovered.filter(|t| !tip(*t));
            self.hints.forget(tip);
            let turned = std::mem::take(&mut self.songs.turned);
            if self.wall_sorted(&s, cx) {
                // It is where the way back led.
            } else if turned {
                self.songs.scroll.extent(s.height(new.len()), s.list.h);
                self.songs.scroll.place(self.browse.songs.selected_row().map_or(0.0, |row| s.centre(row)));
            } else {
                let seen = s.visible(self.songs.scroll.exact(), old.as_ref().map_or(0, |t| t.len()));
                let still = |i: usize| new.row(old.as_ref()?.song(i).id);
                self.songs.scroll.swap_rows(seen, still, s.row, s.height(new.len()));
            }
            if *self.browse.view() == View::Songs {
                self.enter_songs();
                cx.notify();
            }
        }
        // With the old order may go the last hold on an old library.
        cx.background_executor().spawn(async move { drop((old, spare)) }).detach();
    }

    /// Whether the table shows the order that was asked for last.
    pub(super) fn sorted(&self) -> bool {
        !self.songs.turned
    }

    /// A header was clicked.
    pub(super) fn sort_by(&mut self, column: Column, shift: bool, cx: &mut Context<Self>) {
        self.browse.songs.click(column, shift);
        self.songs.turned = true;
        self.sort_songs(cx);
        cx.notify();
    }

    /// Plays the order on screen from row `start`. A long queue takes a moment
    /// to line up; what is asked for meanwhile wins over it.
    ///
    /// Known limit: a Pause from a media key goes to the engine at once and is
    /// heard here a moment later. If the queue is lined up in that moment, it is
    /// on its way to the engine behind the Pause, and plays.
    pub(super) fn play_songs(&mut self, start: usize, cx: &mut Context<Self>) {
        let Some(table) = self.browse.songs.table().cloned().filter(|t| start < t.len()) else { return };
        if self.waits_in_ink(table.album(start).id) {
            return;
        }
        self.browse.mark_explicit_playback();
        let keys = self.audio.keys().reserve(table.len());
        let items = cx.background_executor().spawn(async move { table.queue(keys) });
        let intent = self.line_up();
        cx.spawn(async move |this, cx| {
            let items = items.await;
            let late = this.update(cx, |this, _| {
                if this.intent.get() == intent {
                    this.lined_up(AudioCmd::Replace { items, start, play: true });
                    return None;
                }
                Some(items)
            });
            cx.background_executor().spawn(async move { drop(late) }).detach();
        })
        .detach();
    }

    // ------------------------------------------------------------ place

    /// The next order shows from the selected song, as after a click on a header.
    pub(super) fn show_from_selection(&mut self) {
        self.songs.turned = true;
    }

    /// Whether the selected song is in view.
    pub(super) fn selection_shows(&self) -> bool {
        let Some((top, bottom)) = self.browse.songs.selected_row().map(|row| self.sheet().span(row)) else { return false };
        let from = self.songs.scroll.target();
        top >= from && bottom <= from + f64::from(self.sheet().list.h)
    }

    /// The selected song comes into view, wherever the table was.
    pub(super) fn reveal_selection(&mut self) {
        self.show_row();
    }

    pub(super) fn centre_selection(&mut self) {
        let s = self.sheet();
        self.songs.scroll.place(self.browse.songs.selected_row().map_or(0.0, |row| s.centre(row)));
    }

    /// The selected song comes to the middle of the table.
    pub(super) fn glide_to_selection(&mut self) {
        let Some(row) = self.browse.songs.selected_row() else { return };
        let (s, full) = (self.sheet(), self.motion_style() == MotionStyle::Full);
        self.place_table(&s);
        self.songs.scroll.go(s.centre(row), full, Instant::now());
    }

    /// Sizes the list for this frame. Rows of another height keep the first one
    /// in view where it is.
    pub(super) fn place_table(&mut self, s: &Sheet) {
        let n = self.browse.songs.table().map_or(0, |t| t.len());
        let list = &mut self.songs;
        let before = std::mem::replace(&mut list.row, s.row);
        let (pos, to) = (list.scroll.exact(), list.scroll.target());
        list.scroll.extent(s.height(n), s.list.h);
        if before > 0.0 && before != s.row {
            let above = s.height(0);
            let now = |y: f64| if y > 0.0 { (y - above) / f64::from(before) * f64::from(s.row) + above } else { 0.0 };
            list.scroll.carry(now(pos), now(to));
        }
    }

    /// A message takes room at the end of the table, or gives it back, and the
    /// table was `old` until now. The end glides along, and the selected song
    /// stays in view.
    fn message_turned(&mut self, old: &Sheet, s: &Sheet, now: Instant) {
        let full = self.motion_style() == MotionStyle::Full;
        let n = self.browse.songs.table().map_or(0, |t| t.len());
        let scroll = &mut self.songs.scroll;
        if old.list.h < s.list.h {
            if full {
                scroll.settle(s.height(n), s.list.h, now);
            }
            return;
        }
        let Some((top, bottom)) = self.browse.songs.selected_row().map(|row| s.span(row)) else { return };
        let (from, h) = (scroll.target(), f64::from(s.list.h));
        let shown = top >= from && bottom <= from + f64::from(old.list.h);
        if shown && bottom + f64::from(fades(from, f32::MAX).1) > from + h {
            scroll.extent(s.height(n), s.list.h);
            scroll.reveal(top, bottom, full, now);
        }
    }

    /// Advances the list once a frame. Returns whether it needs another.
    pub(super) fn advance_songs(&mut self, f: &Frame, now: Instant) -> bool {
        let message = self.shows_table() && self.has_toast() && self.toast_spot_in_header(f, now).is_none();
        let old = (message != self.songs.message).then(|| self.sheet_in(f));
        self.songs.message = message;
        if *self.browse.view() != View::Songs {
            self.leave_wall();
            return false;
        }
        let s = self.sheet_in(f);
        if let Some(old) = old.filter(|old| old.row == self.songs.row) {
            self.message_turned(&old, &s, now);
        }
        self.place_table(&s);
        let moving = self.songs.scroll.step(now) | self.advance_wall(now);
        // What the keys count in.
        let songs = &mut self.browse.songs;
        songs.first = s.whole(self.songs.scroll.exact());
        songs.page = ((s.list.h / s.row) as usize).saturating_sub(1);
        moving
    }

    /// The table opens: the first time on the song in the deck, later where it
    /// was left.
    pub(super) fn enter_songs(&mut self) {
        if self.enter_carried_song() {
            return;
        }
        let Some(table) = self.browse.songs.table().filter(|t| !t.is_empty() && !self.songs.opened).cloned() else {
            return;
        };
        self.songs.opened = true;
        let s = self.sheet();
        self.place_table(&s);
        self.browse.songs.selected = self.playing.filter(|id| table.row(*id).is_some()).or(Some(table.song(0).id));
        if let Some(row) = self.browse.songs.selected_row() {
            self.songs.scroll.place(s.centre(row));
        }
    }

    // ------------------------------------------------------------ drawing

    fn song_looks(&self, f: &Frame) -> (Look, Look) {
        let set = self.theme.type_scale.set(self.compact(f));
        let look = |style: TextStyle, weight: u16| Look {
            family: SharedString::from(self.theme.fonts.body.clone()),
            weight: weight as f32,
            size: style.size,
            line: style.line,
            tracking: BODY_TRACKING,
        };
        (look(set.row, set.row.weight), look(set.player_subtitle, set.artist_line.weight))
    }

    /// What a raised surface at `at` lies on, and the alpha that keeps its words
    /// readable there, unless `before` has it.
    pub(super) fn raised_ground(
        &self,
        at: Rect,
        f: &Frame,
        room: &RoomSample,
        held: &[RoomField],
        tokens: &Tokens,
        before: Option<(Ground, f32)>,
    ) -> (Ground, f32) {
        let band = (at.y / f.h.max(1.0), (at.y + at.h) / f.h.max(1.0));
        if self.is_flat() {
            return ((*tokens, [0; 3], band), 1.0);
        }
        let behind = self.behind(room, held, band, tokens);
        let ground = match behind[..] {
            // Halfway through a fade it is halfway between, so nothing jumps.
            [from, to] => std::array::from_fn(|i| {
                (from[i] as f32 + (to[i] as f32 - from[i] as f32) * room.mix).ceil() as u8
            }),
            _ => behind[0],
        };
        let on = (*tokens, ground, band);
        before.filter(|(before, _)| *before == on).unwrap_or_else(|| (on, raised_alpha(tokens, &[ground], band)))
    }

    pub(super) fn raised_surface(&self, id: &'static str, at: Rect, alpha: f32, tokens: &Tokens) -> Stateful<Div> {
        div()
            .id(id)
            .absolute()
            .left(px(at.x))
            .top(px(at.y))
            .w(px(at.w))
            .h(px(at.h))
            // In flat it lies on the page like everything else.
            .when(!self.is_flat(), |d| {
                d.rounded(px(CORNER))
                    .bg(hsla(tokens.surface_raised).opacity(alpha))
                    .border_1()
                    .border_color(white(RIM))
                    .shadow(vec![shadow(hex(0x060418, 0.30), 12.0, 14.0, -8.0, false)])
            })
    }

    /// The table for this frame, on its surface.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn songs_elements(
        &mut self,
        f: &Frame,
        scale: f32,
        room: &RoomSample,
        held: &[RoomField],
        tokens: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let table = self.browse.songs.table().filter(|t| !t.is_empty()).cloned();
        let (View::Songs, Some(table)) = (self.browse.view(), table) else {
            self.songs.heads = None;
            return Vec::new();
        };
        let s = self.sheet_in(f);
        let n = table.len();

        // ---- the surface
        let ground = self.raised_ground(s.panel, f, room, held, tokens, self.songs.surface);
        self.songs.surface = Some(ground);
        let surface = self
            .raised_surface("songs-surface", s.panel, ground.1, tokens)
            // The headers stand on a lighter band, over a line.
            .child(
                div()
                    .absolute()
                    .left(px(0.0))
                    .right(px(0.0))
                    .top(px(0.0))
                    .h(px(s.head - 1.0))
                    .rounded_t(px(CORNER - 1.0))
                    .bg(white(if self.is_flat() { 0.0 } else { HEAD_WASH })),
            )
            .child(div().absolute().left(px(0.0)).right(px(0.0)).top(px(s.head - 1.0)).h(px(1.0)).bg(white(RULE)));
        let mut out = self.wall_elements(&table, f, scale, room, held, tokens, window, cx);
        out.push(surface.into_any_element());
        out.extend(self.head_elements(&s, f, scale, tokens, window, cx));

        // ---- the rows
        let (title_look, quiet_look) = self.song_looks(f);
        let set = Some((table.generation(), self.theme_rev, scale, s.list.w));
        if self.songs.set != set {
            self.songs.set = set;
            self.songs.shaped.clear();
        }
        // Whole device pixels, so every row keeps its place against the others.
        let snap = |v: f64| (v * f64::from(scale)).round() / f64::from(scale);
        let pos = snap(self.songs.scroll.exact());
        let view = (snap(f64::from(s.list.y)) as f32, snap(f64::from(s.list.y + s.list.h)) as f32);
        let (over, under) = fades(self.songs.scroll.exact(), self.songs.scroll.below());
        let fades = (snap(f64::from(over)) as f32, snap(f64::from(under)) as f32);
        let mark = s.mark(self.songs_thumb(f).is_some());
        let seen = s.visible(pos, n);
        if self.songs.shaped.len() > KEPT + seen.len() {
            let keep: Vec<TrackId> = seen.clone().map(|row| table.song(row).id).collect();
            self.songs.shaped.retain(|id, _| keep.contains(id));
        }
        let cells: Rc<[Cell]> = s.cells().into();
        let lines = if s.two_lines {
            let above = (s.row - title_look.line - quiet_look.line) / 2.0;
            [above, above + title_look.line]
        } else {
            [(s.row - title_look.line) / 2.0, 0.0]
        };
        let selected = self.browse.songs.selected_row();
        let keyboard = self.songs.focus.is_focused(window) && self.by_keyboard(window);
        let pointed = self.song_under_pointer(&s, f, n, window);
        self.songs.pointed = pointed;
        let mut rows: Vec<AnyElement> = Vec::with_capacity(seen.len());
        for i in seen {
            let song = table.song(i);
            let words = self.songs.shaped.entry(song.id).or_insert_with(|| {
                Words(cells.iter().map(|c| {
                    let room = c.w;
                    let text = |t: &str, look: &Look| fit_line(&sanitize_caption_line(t), look, room, window);
                    let figures = |t: &str| fit_figures(t, &quiet_look, room, window);
                    match c.column {
                        Column::Title => text(&song.title, &title_look),
                        Column::Artist => text(&song.artist, &quiet_look),
                        Column::Year => figures(&song.year.map(|y| y.to_string()).unwrap_or_default()),
                        Column::Duration => figures(&format_duration(song.duration_ms)),
                        _ => text(&table.album(i).title, &quiet_look),
                    }
                }).collect())
            }).clone();
            let here = self.playing == Some(song.id);
            let chosen = selected == Some(i);
            let mut fills = Vec::with_capacity(3);
            fills.extend(flat::playing().filter(|_| here));
            if chosen {
                fills.push(hsla(tokens.selected));
            }
            if pointed == Some(i) {
                fills.push(hsla(tokens.hover));
            }
            let sign = here.then_some(if self.sounding { Glyph::Playing } else { Glyph::Pause });
            let cut = words.cut();
            let face = Face {
                words,
                cells: cells.clone(),
                lines,
                title: if here { hsla(tokens.playing) } else { white(if chosen { 1.0 } else { TITLE_REST }) },
                quiet: hsla(tokens.text_secondary),
                fills,
                ring: (keyboard && chosen).then(|| hsla(tokens.focus_ring)),
                mark,
                radius: self.theme.radii.row,
                sign: sign.map(|g| (g, s.sign.0, s.sign.1)),
                sign_color: hsla(tokens.playing),
            };
            let album = &table.album(i).title;
            let year = song.year.map(|y| format!(", {y}")).unwrap_or_default();
            let id = song.id;
            let mut row = div()
                // By the song, not the place: a press is about the one it went down on.
                .id(ElementId::NamedInteger("song-row".into(), id.0 as u64))
                .absolute()
                .left(px(0.0))
                .top(px((s.span(i).0 - pos) as f32))
                .w(px(s.list.w))
                .h(px(s.row))
                .role(Role::ListBoxOption)
                .aria_label(format!(
                    "{}, {}, {album}{year}, {}",
                    song.title,
                    song.artist,
                    format_duration(song.duration_ms)
                ))
                .aria_selected(chosen)
                .aria_position_in_set(i + 1)
                .aria_size_of_set(n)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, e: &MouseDownEvent, _, cx| this.press_song(id, e.click_count, cx)),
                )
                .child(layer_with_app(move |b, window, cx| {
                    paint_faded(b, view, fades, window, cx, |alpha, window, cx| face.paint(b, alpha, window, cx));
                    face.paint_sign(b, view, fades, window);
                }));
            if cut {
                row = row.on_hover(cx.listener(move |this, over: &bool, _, cx| this.hover_tip(Tip::Row(i), *over, cx)));
            }
            if !here && (pointed == Some(i) || keyboard && chosen) {
                // Where the sign of the song that plays would be.
                let at = (s.sign.0 + s.sign.1 / 2.0, s.row / 2.0);
                row = row.children(self.play_next_button(i, at, s.row.min(32.0), cx));
            }
            if chosen {
                row = row.aria_active_descendant();
            }
            rows.push(row.into_any_element());
        }
        out.push(
            div()
                .id("songs-table")
                .absolute()
                .left(px(s.list.x))
                .top(px(s.list.y))
                .w(px(s.list.w))
                .h(px(s.list.h))
                .overflow_hidden()
                .track_focus(&self.songs.focus)
                .role(Role::ListBox)
                .accessibility_id("songs-table")
                .aria_label("Songs")
                .aria_keyshortcuts("ArrowUp ArrowDown PageUp PageDown Home End Enter")
                // A row can move out from under the pointer, and another under it. On
                // one row nothing changes, and a mouse moves at every refresh.
                .on_mouse_move(cx.listener({
                    let f = *f;
                    move |this, _, window, cx| {
                        if this.song_under_pointer(&s, &f, n, window) != this.songs.pointed {
                            cx.notify();
                        }
                    }
                }))
                .on_hover(cx.listener(|_, _: &bool, _, cx| cx.notify()))
                .on_scroll(cx.listener(|this, e: &ScrollEvent, _, cx| this.songs_scroll(e, cx)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        this.hints.pointer_down();
                        this.keep_keyboard(window, cx);
                    }),
                )
                .children(rows)
                .into_any_element(),
        );
        out.extend(self.thumb_element(&s, f, cx));
        if keyboard && selected.is_none() {
            // No row shows that the keyboard is here, so all of the table does.
            let ring = div()
                .debug_selector(|| "songs-ring".into())
                .absolute()
                .left(px(s.panel.x))
                .top(px(s.panel.y))
                .w(px(s.panel.w))
                .h(px(s.panel.h))
                .children(inner_rings(CORNER, hsla(tokens.focus_ring)));
            out.push(ring.into_any_element());
        }
        out
    }

    /// The headers as they stand: what each column is, and how it sorts.
    fn heads(&mut self, s: &Sheet, f: &Frame, scale: f32, window: &Window) -> Rc<[Head]> {
        let keys = &self.browse.songs.keys;
        if let Some(((rev, at, w, sorted), heads)) = &self.songs.heads
            && (*rev, *at, *w) == (self.theme_rev, scale, f.w)
            && sorted == keys
        {
            return heads.clone();
        }
        let (_, quiet) = self.song_looks(f);
        let look = Look { weight: self.theme.type_scale.set(self.compact(f)).row.weight as f32, ..quiet };
        let small = Look { size: look.size * 0.8, ..look.clone() };
        let head = |cell: Cell| {
            let at = keys.iter().position(|k| k.column == cell.column);
            let number = |i: usize| (i + 1, fit_figures(&(i + 1).to_string(), &small, f32::MAX, window));
            Head {
                cell,
                pad: HEAD_PAD,
                word: Some(full_line(column_name(cell.column), &look, window)),
                sign: at.map(|i| if keys[i].descending { Glyph::Descending } else { Glyph::Ascending }),
                number: at.filter(|_| keys.len() > 1).map(number),
            }
        };
        let mut heads: Vec<Head> = s.heads().into_iter().map(head).collect();
        // What sorts without a column on screen shows where the compact headers
        // leave room, so that no number is missing.
        let hidden = COLUMNS.into_iter().filter(|c| heads.iter().all(|h| h.cell.column != *c));
        let hidden: Vec<(Want, Head)> = hidden
            .filter_map(|column| {
                let rank = keys.iter().position(|k| k.column == column)?;
                let head = head(Cell { column, x: 0.0, w: 0.0, right: false, line: 0 });
                let word = head.word.as_ref().map_or(0.0, Line::width);
                Some((Want { column, rank, word, sign: head.beside() }, head))
            })
            .collect();
        if !hidden.is_empty() && let [.., before, after] = &mut heads[..] {
            before.trim();
            after.trim();
            let wants: Vec<Want> = hidden.iter().map(|(want, _)| *want).collect();
            let places = s.squeezed(before.cell.x + before.cell.w, after.cell.x, &wants);
            let pad = places.first().map_or(HEAD_PAD, |(cell, _)| ((cell.x - before.cell.x - before.cell.w) / 2.0).min(HEAD_PAD));
            for head in [before, after] {
                head.pad = pad;
            }
            let last = heads.len() - 1;
            let squeezed = places.into_iter().filter_map(|(cell, word)| {
                let (_, head) = hidden.iter().find(|(want, _)| want.column == cell.column)?;
                let word = head.word.clone().filter(|_| word);
                Some(Head { cell, pad, word, sign: head.sign, number: head.number.clone() })
            });
            heads.splice(last..last, squeezed.collect::<Vec<_>>());
        }
        let heads: Rc<[Head]> = heads.into();
        self.songs.heads = Some(((self.theme_rev, scale, f.w, keys.clone()), heads.clone()));
        heads
    }

    #[allow(clippy::too_many_arguments)]
    fn head_elements(
        &mut self,
        s: &Sheet,
        f: &Frame,
        scale: f32,
        tokens: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let heads = self.heads(s, f, scale, window);
        let mut out = Vec::with_capacity(heads.len());
        for (i, Head { cell, sign, pad, .. }) in heads.iter().enumerate() {
            let (cell, sign, pad) = (*cell, *sign, *pad);
            let column = cell.column;
            let tip = Tip::Sort(column);
            let handle = self.handle(tip);
            let name = column_name(column);
            let lit = sign.is_some() || self.hovered == Some(tip);
            let color = if lit { hsla(tokens.text_primary) } else { hsla(tokens.text_secondary) };
            let (right, heads) = (cell.right, heads.clone());
            let mut head = div()
                .id(("songs-head", cell.x as usize))
                .absolute()
                .left(px(s.panel.x + cell.x - pad))
                .top(px(s.panel.y + 4.0))
                .w(px(cell.w + 2.0 * pad))
                .h(px(s.head - 8.0))
                .rounded(px(self.theme.radii.row))
                .cursor(CursorStyle::PointingHand)
                .track_focus(&handle)
                .role(Role::ColumnHeader)
                .accessibility_id(SharedString::from(format!("songs-head-{name}")))
                .aria_label(match sign {
                    Some(Glyph::Descending) => format!("{name}, sorted downwards"),
                    Some(_) => format!("{name}, sorted upwards"),
                    None => name.to_owned(),
                })
                .on_hover(cx.listener(move |this, over: &bool, _, cx| this.hover_tip(tip, *over, cx)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        this.hints.pointer_down();
                        this.keep_keyboard(window, cx);
                    }),
                )
                .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| this.sort_by(column, e.modifiers().shift, cx)))
                .child(layer_with_app(move |b, window, cx| {
                    let (head, middle) = (&heads[i], f32::from(b.center().y));
                    let paint = |x: f32, line: &Line, window: &mut Window, cx: &mut App| {
                        let origin = window.pixel_snap_point(point(b.left() + px(x), px(middle - line.height() / 2.0)));
                        line.paint(origin, color, window, cx);
                    };
                    // Figures stand at the right, and so does what they are called.
                    let w = head.word.as_ref().map_or(0.0, Line::width);
                    let (word, mut after) = match right {
                        true => (pad + cell.w - w, pad + cell.w - w - SIGN_GAP - head.beside()),
                        false if head.word.is_none() => (pad, pad),
                        false => (pad, pad + w + SIGN_GAP),
                    };
                    if let Some(line) = &head.word {
                        paint(word, line, window, cx);
                    }
                    if let Some(glyph) = sign {
                        let at = point(b.left() + px(after), px(middle - SORT_SIGN / 2.0));
                        paint_glyph(window, glyph, at, SORT_SIGN, color);
                        after += SORT_SIGN + 1.0;
                    }
                    if let Some((_, number)) = &head.number {
                        paint(after, number, window, cx);
                    }
                }));
            if handle.is_focused(window) && self.by_keyboard(window) {
                head = head.children(inner_rings(self.theme.radii.row, hsla(tokens.focus_ring)));
            }
            out.push(head.into_any_element());
        }
        out
    }

    fn thumb_element(&self, s: &Sheet, f: &Frame, cx: &mut Context<Self>) -> Option<AnyElement> {
        let thumb = self.songs_thumb(f)?;
        let held = self.songs.grip.is_some();
        let view = cx.entity();
        let left = s.list.x + s.list.w - THUMB.3;
        Some(
            div()
                .id("songs-thumb")
                .group("songs-thumb")
                .absolute()
                .left(px(left))
                .top(px(s.list.y))
                .w(px(THUMB.3))
                .h(px(s.list.h))
                // Songs under it are not meant.
                .occlude()
                .on_scroll(cx.listener(|this, e: &ScrollEvent, _, cx| this.songs_scroll(e, cx)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, e: &MouseDownEvent, window, cx| {
                        this.hints.pointer_down();
                        this.keep_keyboard(window, cx);
                        this.hold_thumb(e.position.y.into(), cx);
                    }),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(thumb.x - left))
                        .top(px(thumb.y - s.list.y))
                        .w(px(thumb.w))
                        .h(px(thumb.h))
                        .rounded(px(THUMB.0 / 2.0))
                        .bg(white(if held { 0.6 } else { 0.24 }))
                        .group_hover("songs-thumb", move |d| d.bg(white(if held { 0.6 } else { 0.42 }))),
                )
                .child(
                    // Moves and releases count wherever the pointer is.
                    canvas(
                        |_, _, _| {},
                        move |_, _, window, _| {
                            let moved = view.clone();
                            window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                                if phase == DispatchPhase::Capture {
                                    let left = e.pressed_button == Some(MouseButton::Left);
                                    moved.update(cx, |this, cx| this.drag_thumb(e.position.y.into(), left, cx));
                                }
                            });
                            window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                                if phase == DispatchPhase::Capture && e.button == MouseButton::Left {
                                    view.update(cx, |this, cx| this.let_go_thumb(cx));
                                }
                            });
                        },
                    )
                    .absolute()
                    .size_0(),
                )
                .into_any_element(),
        )
    }

    /// The row under the pointer, also while the list moves under it. With the
    /// keys no second row lights up.
    fn song_under_pointer(&self, s: &Sheet, f: &Frame, n: usize, window: &Window) -> Option<usize> {
        if self.songs.grip.is_some() || !self.in_reach() || !window.is_window_hovered() || window.last_input_was_keyboard() {
            return None;
        }
        let at = window.mouse_position();
        self.row_under(s, f, n, (at.x.into(), at.y.into()))
    }

    /// The row of `n` that shows at `x`, `y` in the window. What takes a press on
    /// the thumb covers the ends of the rows, where there is one.
    pub(super) fn row_under(&self, s: &Sheet, f: &Frame, n: usize, (x, y): (f32, f32)) -> Option<usize> {
        let thumb = if self.songs_thumb(f).is_some() { THUMB.3 } else { 0.0 };
        if !s.list.contains(x, y) || x >= s.list.x + s.list.w - thumb {
            return None;
        }
        s.at(self.songs.scroll.exact() + f64::from(y - s.list.y), n)
    }

    // ------------------------------------------------------------ input

    pub(super) fn songs_scroll(&mut self, e: &ScrollEvent, cx: &mut Context<Self>) {
        if e.modifiers.control || self.songs.grip.is_some() {
            return;
        }
        let full = self.motion_style() == MotionStyle::Full;
        if wheel(&mut self.songs.scroll, e, LINE, full, Instant::now()) {
            self.hints.forget(|tip| matches!(tip, Tip::Row(_)));
            cx.notify();
        }
    }

    /// A press on a song selects it, and the second of two quick ones plays it.
    /// Two presses on two songs are not a double click.
    fn press_song(&mut self, id: TrackId, clicks: usize, cx: &mut Context<Self>) {
        let again = clicks == 2 && self.browse.songs.selected == Some(id);
        self.browse.songs.select(id);
        if again && let Some(row) = self.browse.songs.table().and_then(|t| t.row(id)) {
            self.play_songs(row, cx);
        }
        cx.notify();
    }

    fn hold_thumb(&mut self, y: f32, cx: &mut Context<Self>) {
        let (w, h) = self.last_size;
        let Some(thumb) = self.songs_thumb(&self.frame_now(w, h)) else { return };
        let on = (thumb.y..thumb.y + thumb.h).contains(&y);
        self.songs.grip = Some(if on { y - thumb.y } else { thumb.h / 2.0 });
        if !on {
            self.drag_thumb(y, true, cx);
        }
        cx.notify();
    }

    /// The pointer is at `y`, with its left button down or not.
    fn drag_thumb(&mut self, y: f32, down: bool, cx: &mut Context<Self>) {
        let Some(grip) = self.songs.grip else { return };
        let (w, h) = self.last_size;
        let f = self.frame_now(w, h);
        let thumb = self.songs_thumb(&f).filter(|_| down);
        let Some(thumb) = thumb else {
            // The release went somewhere else.
            self.let_go_thumb(cx);
            return;
        };
        let track = thumb_track(self.sheet_in(&f).list);
        let scroll = &mut self.songs.scroll;
        let way = scroll.max();
        let along = (y - grip - track.y) / (track.h - thumb.h).max(1.0);
        scroll.place(f64::from(along.clamp(0.0, 1.0)) * way);
        cx.notify();
    }

    /// Lets go of what the pointer holds of the songs: the thumb, or covers.
    pub(super) fn let_go_songs(&mut self, cx: &mut Context<Self>) {
        self.cancel_sweep(cx);
        self.let_go_thumb(cx);
    }

    fn let_go_thumb(&mut self, cx: &mut Context<Self>) {
        if self.songs.grip.take().is_some() {
            cx.notify();
        }
    }

    /// A key for the songs.
    pub(super) fn songs_key(&mut self, press: KeyPress, window: &mut Window, cx: &mut Context<Self>) {
        let on = self.controls.iter().find(|(_, h)| h.is_focused(window)).map(|(tip, _)| *tip);
        if let Some(Tip::Sort(column)) = on
            && press.key == Key::Enter
            && press.shift
            && !press.repeat
        {
            // A button takes Enter only without Shift.
            self.sort_by(column, true, cx);
            return;
        }
        if on == Some(Tip::Wall(WallPart::Covers)) && self.wall_key(press, cx) {
            return;
        }
        if !press.key.is_movement() && press.key != Key::Enter || matches!(press.key, Key::Left | Key::Right) {
            return;
        }
        let before = self.browse.songs.selected;
        if let Action::PlaySongs { start } = self.browse.handle_key(press, &self.snap) {
            self.play_songs(start, cx);
        }
        if press.key != Key::Enter {
            let songs = self.songs.focus.clone();
            window.focus(&songs, cx);
            if self.browse.songs.selected != before {
                self.show_row();
            }
            cx.notify();
        }
    }

    /// The keyboard is on another song: it comes into view.
    fn show_row(&mut self) {
        let Some(row) = self.browse.songs.selected_row() else { return };
        let (s, now) = (self.sheet(), Instant::now());
        self.place_table(&s);
        let full = self.motion_style() == MotionStyle::Full;
        let (top, bottom) = s.span(row);
        self.songs.scroll.reveal(top, bottom, full, now);
        self.hints.pointer_down();
        // Only a song with a cut word has more to say.
        let cut = self.browse.songs.selected.and_then(|id| self.songs.shaped.get(&id)).is_some_and(Words::cut);
        if cut {
            self.hints.focus(Tip::Row(row), true, now);
        }
    }

    /// All that the cut words of a row say.
    pub(super) fn row_tip(&self, row: usize) -> Option<SharedString> {
        let table = self.browse.songs.table().filter(|t| row < t.len())?;
        let song = table.song(row);
        let words = self.songs.shaped.get(&song.id)?;
        let cells = self.sheet().cells();
        let cut = cells.iter().zip(words.0.iter()).filter(|(_, line)| line.cut);
        let says: Vec<&str> = cut
            .map(|(c, _)| match c.column {
                Column::Title => &*song.title,
                Column::Artist => &*song.artist,
                _ => &*table.album(row).title,
            })
            .collect();
        (!says.is_empty()).then(|| sanitize_caption_line(&says.join(" · ")).into_owned().into())
    }

    /// What the hint of a header says.
    pub(super) fn sort_tip(&self, column: Column) -> SharedString {
        let (name, keys) = (column_name(column).to_lowercase(), &self.browse.songs.keys);
        if keys.is_empty() || keys.iter().all(|k| k.column == column) {
            format!("Sort by {name}").into()
        } else {
            format!("Sort by {name}, or with Shift as well").into()
        }
    }
}
