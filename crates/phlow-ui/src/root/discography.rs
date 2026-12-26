//! One artist's records, open under their name in the directory. The names part
//! where it stands, the colours beside it unfold into the covers, and closing
//! puts every name back where it was. A record that is chosen opens as it does
//! from anywhere else, and Back finds it here again.
//!
//! All of this is the `Artists` experiment. Without it nothing here is ever open.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use gpui::{
    AnyElement, App, BorderStyle, Bounds, Context, Corners, CursorStyle, ElementId, Hsla, InteractiveElement, IntoElement,
    ParentElement, Pixels, RenderImage, Role, SharedString, StatefulInteractiveElement, Styled, Window, div, fill, point, px,
    quad, size,
};
use phlow_library::{AlbumId, AlbumRow, ArtistId, CoverKey, Snapshot};
use phlow_theme::Tokens;

use super::artists::FADES;
use super::header_button::{focus_rings, paint_inner_rings};
use super::queue::faded;
use super::stack::paint_flat;
use super::{Experiment, MISSING_ART, PhlowRoot, Tip, hex, white};
use crate::artists::{Directory, credit_text};
use crate::caption::sanitize_caption_line;
use crate::flat::{self, rim};
use crate::discography::{Band, PART, Shelf, Span, WALK, between, colour_rect, credit_room, ease, facts, mix};
use crate::glass::{hsla, paint_bitmap};
use crate::header::Rect;
use crate::icons::{Glyph, paint_glyph};
use crate::layout::Frame;
use crate::stack::{MotionStyle, Plan};
use crate::state::{Focus, Key, KeyPress, ScopeOrigin, View};
use crate::text::{BODY_TRACKING, Line, Look, fit_line, fit_name, full_line};

/// Corners of a cover, and of a colour beside a name.
const CORNER: (f32, f32) = (6.0, 1.0);
/// The shade over the records that are not chosen, and over one of them that
/// the pointer is on.
const VEIL: (f32, f32) = (0.42, 0.10);
/// The light edge inside every cover.
const EDGE: f32 = 0x22 as f32 / 255.0;
/// The outlined disc of a record without a cover.
const DISC: [u8; 3] = [0xC6, 0xCF, 0xD1];
/// The mark after the title that it leads on: its size, the space before it, and
/// its white at rest.
const ONWARD: (f32, f32, f32) = (18.0, 4.0, 0.6);
/// White of the line under the title.
const FACTS: f32 = 0.74;
/// White of the credit of a photo, quieter than that line, and while it is
/// pointed at.
const CREDIT: (f32, f32) = (0.62, 1.0);
/// From here on the covers are large enough to be pressed.
const READY: f32 = 0.5;
/// A way of more views than this is not gone in one move.
const FAR: f64 = 2.0;
/// What the credit of a photo begins with.
const PHOTO: &str = "Photo: ";
/// How far under its words the credit of a photo can be pressed. Over them there
/// may be the title of the record, which is something else.
const LINK_UNDER: f32 = 4.0;
/// How far the line under a credit that is pointed at is below its letters' feet.
const LINK_LINE: f32 = 2.0;
/// Covers fetched for a name before it is opened.
const SOON: usize = 12;

/// The words under the covers that can be pressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Words {
    Title,
    Facts,
    Credit,
}

/// The records of one artist, open or on their way.
struct Open {
    artist: ArtistId,
    /// The artist's place among the names.
    row: usize,
    /// The chosen record, by its place among the artist's.
    record: usize,
    /// How far they have unfolded, and how far they had when that began.
    shown: f32,
    from: f32,
    /// Where the covers stood when another was chosen, and when.
    walk: Option<(Vec<Span>, Instant)>,
    /// The record under the pointer.
    hovered: Option<usize>,
}

/// The names on their way apart, or together again.
struct Parting {
    since: Instant,
    /// The list goes along, unless somebody scrolls it meanwhile.
    from: f64,
    to: Option<f64>,
}

/// What the list shows once the names have moved.
#[derive(Clone, Copy)]
enum Goal {
    /// This name with all of its records, moving as little as possible.
    Records(usize),
    /// What it showed before anything was opened.
    Home(usize),
    /// What it shows now, without the gap.
    Stay(usize),
    /// This name in the middle.
    Centre(usize),
}

#[derive(Default)]
pub(super) struct Discography {
    open: Option<Open>,
    /// The one before it, which is closing.
    leaving: Option<Open>,
    parting: Option<Parting>,
    /// Where the list was before anything was opened, until somebody scrolls.
    home: Option<f64>,
    /// The words under the pointer.
    pointed: Option<Words>,
    /// Where the credit of the photo can be pressed, in the window.
    link: Option<Rect>,
    /// Where the title and the facts can be, for the tests.
    #[cfg(test)]
    pub(super) said: [Rect; 2],
    /// The covers that this frame may paint.
    art: HashMap<CoverKey, Arc<RenderImage>>,
    /// Titles and the lines under them, and what they were shaped for: library,
    /// theme, scale, room.
    words: HashMap<AlbumId, (Line, Line)>,
    /// The credits of photos in full, and cut for a room of some pixels.
    credits: HashMap<(ArtistId, Option<u32>), Option<Line>>,
    set: Option<(u64, u64, f32, f32)>,
}

impl Discography {
    fn both(&self) -> impl Iterator<Item = &Open> {
        [&self.leaving, &self.open].into_iter().flatten()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.open.is_none() && self.leaving.is_none()
    }

    /// The name whose records are open.
    pub(super) fn row(&self) -> Option<usize> {
        self.open.as_ref().map(|o| o.row)
    }

    /// How far there are records open, from 0 to 1.
    pub(super) fn shown(&self) -> f32 {
        self.both().map(|o| o.shown).fold(0.0, f32::max)
    }

    /// The gaps in the list, where `h` is the height of a whole one.
    pub(super) fn gaps(&self, h: f32) -> impl Iterator<Item = (usize, f32)> {
        self.both().map(move |o| (o.row, o.shown * h))
    }

    pub(super) fn moving(&self) -> bool {
        self.parting.is_some() || self.both().any(|o| o.walk.is_some())
    }

    /// One frame on, or at the end without `full` motion. Returns where the list
    /// is to be.
    pub(super) fn step(&mut self, full: bool, now: Instant) -> Option<f64> {
        for o in [&mut self.leaving, &mut self.open].into_iter().flatten() {
            o.walk.take_if(|(_, since)| !full || ease(*since, WALK, now) >= 1.0);
        }
        let p = self.parting.as_ref()?;
        let t = if full { ease(p.since, PART, now) } else { 1.0 };
        if t >= 1.0 {
            return self.finish();
        }
        for (o, end) in [(&mut self.leaving, 0.0), (&mut self.open, 1.0)] {
            if let Some(o) = o {
                o.shown = mix(o.from, end, t);
            }
        }
        p.to.map(|to| p.from + (to - p.from) * f64::from(t))
    }

    /// The names are where they were going. Returns where the list is then.
    pub(super) fn finish(&mut self) -> Option<f64> {
        let p = self.parting.take()?;
        self.leaving = None;
        match &mut self.open {
            Some(o) => o.shown = 1.0,
            None => self.home = None,
        }
        p.to
    }

    /// The photos are others, and so is who made them.
    pub(super) fn photos_changed(&mut self) {
        self.credits.clear();
    }

    /// The list has another size, in which the old places mean nothing.
    pub(super) fn resized(&mut self) {
        self.home = None;
        for o in [&mut self.leaving, &mut self.open].into_iter().flatten() {
            o.walk = None;
        }
    }

    /// Somebody scrolls: from here on the list is where they want it.
    pub(super) fn let_go(&mut self) {
        self.home = None;
        if let Some(p) = &mut self.parting {
            p.to = None;
        }
    }
}

/// One cover as it is painted, in the coordinates of its row.
struct Card {
    at: Rect,
    image: Option<Arc<RenderImage>>,
    flat: [u8; 3],
    disc: bool,
    veil: f32,
    ring: Option<Hsla>,
}

/// The caption as it is painted.
struct Caption {
    at: Rect,
    title: Line,
    facts: Line,
    height: f32,
    /// White of the mark after the title.
    onward: f32,
    alpha: f32,
    /// The credit of the artist's photo, and where it stands in the row.
    credit: Option<(Line, Rect)>,
    /// Whether that is pointed at.
    pointed: bool,
}

impl Card {
    fn paint(&self, row: Bounds<Pixels>, corner: f32, still: bool, shade: Hsla, window: &mut Window) {
        let scale = window.scale_factor();
        // On whole device pixels at rest. On its way it would tremble there.
        let dev = |v: f32| if still { (v * scale).round() / scale } else { v };
        let (left, top) = (f32::from(row.left()), f32::from(row.top()));
        let (x, y) = (dev(left + self.at.x), dev(top + self.at.y));
        let (w, h) = (dev(left + self.at.x + self.at.w) - x, dev(top + self.at.y + self.at.h) - y);
        let b = Bounds { origin: point(px(x), px(y)), size: size(px(w), px(h)) };
        match &self.image {
            // The whole cover as high as this, and of it what is in the middle. Two
            // texels are left out: beyond them others of the atlas would bleed in.
            Some(image) => {
                let side = h * (1.0 + 2.0 / (image.size(0).width.0 - 2).max(1) as f32);
                let whole = Bounds { origin: b.center() - point(px(side / 2.0), px(side / 2.0)), size: size(px(side), px(side)) };
                paint_bitmap(window, b, whole, Corners::all(px(corner)), image);
            }
            None => paint_flat(window, b, corner, 1.0, self.flat, (self.disc && w >= 40.0).then_some(DISC)),
        }
        let edge = rim(EDGE);
        window.paint_quad(quad(b, px(corner), shade.opacity(self.veil), px(1.0), edge, BorderStyle::Solid));
        if let Some(ring) = self.ring {
            paint_inner_rings(window, b, corner, ring);
        }
    }
}

impl Caption {
    fn paint(&self, row: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let (x, y) = (row.left() + px(self.at.x), row.top() + px(self.at.y));
        let line = |line: &Line, top: f32, height: f32, white: Hsla, window: &mut Window, cx: &mut App| {
            let at = window.pixel_snap_point(point(x, y + px(top + (height - line.height()) / 2.0)));
            line.paint(at, white, window, cx);
        };
        line(&self.title, 0.0, self.height, white(self.alpha), window, cx);
        line(&self.facts, self.height, self.at.h - self.height, white(FACTS * self.alpha), window, cx);
        let mark = point(x + px(self.title.width() + ONWARD.1), y + px((self.height - ONWARD.0) / 2.0 + 1.0));
        paint_glyph(window, Glyph::ChevronRight, mark, ONWARD.0, white(self.onward * self.alpha));
        if let Some((line, at)) = &self.credit {
            let at = point(row.left() + px(at.x), row.top() + px(at.y + (at.h - line.height()) / 2.0));
            let at = window.pixel_snap_point(at);
            let ink = white(if self.pointed { CREDIT.1 } else { CREDIT.0 } * self.alpha);
            line.paint(at, ink, window, cx);
            if self.pointed {
                let under = window.pixel_snap_point(point(at.x, at.y + px(line.baseline() + LINK_LINE)));
                window.paint_quad(fill(Bounds { origin: under, size: size(px(line.width()), px(1.0)) }, ink));
            }
        }
    }
}

impl PhlowRoot {
    /// Going back leaves the names as if nothing had ever been open.
    pub(super) fn experiment_changed_artists(&mut self, enabled: bool, _: &mut Window, cx: &mut Context<Self>) {
        if !enabled {
            self.close_records();
            cx.notify();
        }
    }

    /// The directory in this frame, with the gap for the records that are open.
    pub(super) fn directory_in(&self, f: &Frame) -> Directory {
        let d = Directory::new(f);
        if self.names.records.is_empty() {
            return d;
        }
        d.parted(self.names.records.gaps(Band::new(&d).h))
    }

    /// The records of `o`, as places in the library.
    fn records_of(&self, o: &Open) -> &[u32] {
        self.snap.artists.get(o.row).map_or(&[], |a| &a.albums)
    }

    fn shelf(&self, o: &Open, f: &Frame) -> Shelf {
        Shelf::new(&Band::new(&Directory::new(f)), self.records_of(o).len(), o.record)
    }

    /// The records of `o` that show, and where they stand now.
    fn standing(&self, o: &Open, f: &Frame, now: Instant) -> Vec<(usize, Span)> {
        let shelf = self.shelf(o, f);
        let walk = o.walk.as_ref().map(|(from, since)| (from, ease(*since, WALK, now)));
        let at = |i: usize| {
            let to = shelf.span(i);
            let from = walk.and_then(|(from, t)| Some((from.get(i)?, t)));
            from.map_or(to, |(from, t)| (mix(from.0, to.0, t), mix(from.1, to.1, t)))
        };
        (0..self.records_of(o).len()).filter_map(|i| Some((i, shelf.cut(at(i))?))).collect()
    }

    // ------------------------------------------------------------ moving

    /// The names part for `next`, and close over what was open.
    fn part_names(&mut self, next: Option<Open>, goal: Goal, now: Instant) {
        let (f, n) = (self.last_frame(), self.snap.artists.len());
        let base = Directory::new(&f);
        let gap = Band::new(&base).h;
        let mut pos = self.names.scroll.exact();
        let r = &mut self.names.records;
        let mut next = next;
        r.leaving = match (r.open.take(), r.leaving.take()) {
            // It was closing, and opens again from there.
            (left, Some(shut)) if next.as_ref().is_some_and(|n| n.artist == shut.artist) => {
                next = next.map(|n| Open { shown: shut.shown, ..n });
                left
            }
            // There is no third gap. The names in view stay where they are.
            (Some(left), Some(shut)) => {
                if shut.row < left.row {
                    pos -= f64::from(shut.shown * gap);
                }
                Some(left)
            }
            (left, shut) => left.or(shut),
        };
        r.open = next;
        for o in [&mut r.leaving, &mut r.open].into_iter().flatten() {
            (o.from, o.hovered) = (o.shown, None);
        }
        r.pointed = None;
        let before = base.parted(r.gaps(gap));
        let then = base.parted(r.open.as_ref().map(|o| (o.row, gap)));
        let h = f64::from(then.list.h);
        let still = |row: usize| then.top(row) - (before.top(row) - pos);
        let stay = |row: usize| {
            let end = before.top(row) + f64::from(before.row + before.gap_under(row));
            if pos <= before.top(row) {
                still(row)
            } else if pos >= end {
                still(before.visible(pos as f32, n).start)
            } else {
                // Its records were all that showed.
                then.top(row) - f64::from(FADES.0)
            }
        };
        let to = match goal {
            Goal::Records(row) => {
                let (top, bottom) = (then.top(row), then.top(row) + f64::from(then.row + then.gap_under(row)));
                still(row).max(bottom + f64::from(FADES.1) - h).min(top - f64::from(FADES.0))
            }
            Goal::Home(row) => {
                let shows = |home: &f64| then.top(row) >= *home && then.top(row) + f64::from(then.row) <= home + h;
                r.home.filter(shows).unwrap_or_else(|| stay(row))
            }
            Goal::Stay(row) => stay(row),
            Goal::Centre(row) => f64::from(then.centre(row)),
        };
        let to = to.clamp(0.0, (f64::from(then.height(n)) - h).max(0.0));
        r.parting = Some(Parting { since: now, from: pos, to: Some(to) });
        if self.motion_style() != MotionStyle::Full {
            self.settle_records();
        }
    }

    /// The names are where they were going, at once.
    fn settle_records(&mut self) {
        let to = self.names.records.finish();
        self.place_names(&self.directory(), self.snap.artists.len(), self.browse.artist_focus as usize);
        if let Some(to) = to {
            self.names.scroll.place(to);
        }
    }

    /// Closes whatever is open, at once.
    fn close_records(&mut self) {
        if let Some(row) = self.names.records.row() {
            self.part_names(None, Goal::Home(row), Instant::now());
        }
        self.settle_records();
    }

    /// Opens the records of the artist in `row`. Returns whether there are any.
    fn unfold_records(&mut self, row: usize, cx: &mut Context<Self>) -> bool {
        let Some(artist) = self.snap.artists.get(row).filter(|a| !a.albums.is_empty()) else { return false };
        // On the record that was in front, if it is one of theirs.
        let front = self.browse.album_id.and_then(|id| self.snap.album_by_id(id));
        let record = artist.albums.iter().position(|a| Some(*a) == front).unwrap_or(0);
        let next = Open { artist: artist.id, row, record, shown: 0.0, from: 0.0, walk: None, hovered: None };
        let now = Instant::now();
        self.browse.focus_artist(row as u32, &self.snap);
        self.place_names(&self.directory(), self.snap.artists.len(), row);
        if self.names.records.is_empty() {
            self.names.records.home = Some(self.names.scroll.exact());
        }
        self.part_names(Some(next), Goal::Records(row), now);
        self.hints.pointer_down();
        self.update_room(now, cx);
        cx.notify();
        true
    }

    /// Closes the records that are open, and puts the names back. Returns whether
    /// there were any.
    pub(super) fn fold_records(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(row) = self.names.records.row().filter(|_| *self.browse.view() == View::Artists) else { return false };
        let now = Instant::now();
        self.browse.focus_artist(row as u32, &self.snap);
        self.part_names(None, Goal::Home(row), now);
        self.hints.pointer_down();
        self.update_room(now, cx);
        cx.notify();
        true
    }

    /// The keyboard goes to the name in `row`: the records of another close on the
    /// way there. Returns whether that takes the list along.
    pub(super) fn leave_records(&mut self, row: usize, now: Instant) -> bool {
        let r = &mut self.names.records;
        if r.row() == Some(row) {
            if r.parting.is_none() {
                let d = self.directory();
                let (top, bottom) = d.span(row);
                let full = self.motion_style() == MotionStyle::Full;
                self.names.scroll.reveal(top - FADES.0, bottom + d.gap_under(row), full, now);
            }
            return true;
        }
        if r.is_empty() {
            return false;
        }
        r.home = None;
        let d = self.directory();
        if (f64::from(d.centre(row)) - self.names.scroll.exact()).abs() > FAR * f64::from(d.list.h) {
            if let Some(from) = self.names.records.row() {
                self.part_names(None, Goal::Stay(from), now);
            }
            self.settle_records();
            return false;
        }
        self.part_names(None, Goal::Centre(row), now);
        true
    }

    /// The directory shows again. Records stay open for the artist it is about:
    /// after a look at one of them, `from_records`, on the one that was in front.
    pub(super) fn enter_records(&mut self, from_records: bool) {
        self.settle_records();
        let Some(o) = &self.names.records.open else { return };
        if Some(o.artist) != self.browse.artist_focus_id || !self.experiment(Experiment::Artists) {
            return self.close_records();
        }
        let front = self.browse.album_id.filter(|_| from_records).and_then(|id| self.snap.album_by_id(id));
        let record = self.records_of(o).iter().position(|a| Some(*a) == front);
        if let (Some(record), Some(o)) = (record, &mut self.names.records.open) {
            (o.record, o.walk, o.hovered) = (record, None, None);
        }
        self.names.records.pointed = None;
    }

    /// Another library after `old`, while records are open: they stay so if the
    /// artist is still there, and what is in view stays where it is. Returns
    /// whether there was anything to do.
    pub(super) fn keep_records(&mut self, old: &Snapshot) -> bool {
        if self.names.records.is_empty() {
            return false;
        }
        let f = self.last_frame();
        if let Some(to) = self.names.records.finish() {
            let d = self.directory_in(&f);
            self.names.scroll.extent(d.height(old.artists.len()), d.list.h);
            self.names.scroll.place(to);
        }
        let d = self.directory_in(&f);
        let seen = d.visible(self.names.scroll.pos(), old.artists.len());
        let still = |i: usize| self.snap.artist_by_id(old.artists[i].id).map(|j| j as usize);
        // The name that is open says best where one is.
        let first = self.names.records.row().filter(|row| seen.contains(row));
        let stays = first.into_iter().chain(seen).find_map(|i| Some((i, still(i)?)));
        let open = self.names.records.open.take().and_then(|o| {
            let row = self.snap.artist_by_id(o.artist)? as usize;
            let albums = &self.snap.artists[row].albums;
            let was = old.artists[o.row].albums.get(o.record).map(|a| old.albums[*a as usize].id);
            let same = was.and_then(|id| self.snap.album_by_id(id)).and_then(|a| albums.iter().position(|b| *b == a));
            let record = same.unwrap_or(o.record).min(albums.len().checked_sub(1)?);
            let artist = self.snap.artists[row].id;
            Some(Open { artist, row, record, walk: None, hovered: None, ..o })
        });
        let r = &mut self.names.records;
        r.open = open;
        let then = self.directory_in(&f);
        let by = stays.map_or(0.0, |(i, j)| then.top(j) - d.top(i));
        let (r, scroll) = (&mut self.names.records, &mut self.names.scroll);
        let above = stays.map_or(0.0, |(i, j)| (j as f64 - i as f64) * f64::from(d.row));
        r.home = r.home.filter(|_| r.open.is_some()).map(|home| if home > 0.0 { (home + above).max(0.0) } else { home });
        let (was, is) = (d.height(old.artists.len()), then.height(self.snap.artists.len()));
        // Room for the old names and the new ones, so that the way there is free.
        scroll.extent(was.max(is), d.list.h);
        if scroll.pos() > 0.0 {
            scroll.shift(by);
        }
        scroll.extent(is, d.list.h);
        true
    }

    // ------------------------------------------------------------ input

    /// A press on a name opens its records there, and another one closes them.
    pub(super) fn press_name(&mut self, id: ArtistId, window: &mut Window, cx: &mut Context<Self>) {
        if !self.experiment(Experiment::Artists) {
            return self.open_name(id, window, cx);
        }
        let Some(row) = self.snap.artist_by_id(id).filter(|_| *self.browse.view() == View::Artists) else { return };
        if self.names.records.row() == Some(row as usize) {
            self.fold_records(cx);
        } else {
            self.unfold_records(row as usize, cx);
        }
    }

    /// A key for the records of the name that the keyboard is on. Returns whether
    /// it was theirs. The others go on to the names.
    pub(super) fn records_key(&mut self, press: KeyPress, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.experiment(Experiment::Artists) || *self.browse.view() != View::Artists {
            return false;
        }
        if press.key == Key::Enter && (press.repeat || self.browse.focus == Focus::Button) {
            // A button takes it when it comes up.
            return true;
        }
        let row = self.browse.artist_focus as usize;
        let taken = match self.names.records.open.as_ref().map(|o| (o.record, self.records_of(o).len())) {
            Some((record, n)) => {
                let to = match press.key {
                    Key::Left => record.saturating_sub(1),
                    Key::Right => (record + 1).min(n - 1),
                    Key::Home => 0,
                    Key::End => n - 1,
                    Key::Enter => {
                        self.open_record(window, cx);
                        return true;
                    }
                    _ => return false,
                };
                self.choose_record(to, cx);
                true
            }
            None => match press.key {
                Key::Enter => {
                    self.unfold_records(row, cx);
                    true
                }
                Key::Right => !press.repeat && self.unfold_records(row, cx),
                _ => false,
            },
        };
        if taken {
            // The arrows come from a control too, and take the keyboard along.
            let names = self.names.focus.clone();
            window.focus(&names, cx);
        }
        taken
    }

    /// Another record opens among its neighbours, and lights the room.
    fn choose_record(&mut self, record: usize, cx: &mut Context<Self>) {
        let now = Instant::now();
        let f = self.last_frame();
        let Some(o) = self.names.records.open.as_ref().filter(|o| o.record != record) else { return };
        let mut from = self.shelf(o, &f).spans();
        if let Some((before, since)) = &o.walk {
            let t = ease(*since, WALK, now);
            for (to, from) in from.iter_mut().zip(before) {
                *to = (mix(from.0, to.0, t), mix(from.1, to.1, t));
            }
        }
        let full = self.motion_style() == MotionStyle::Full;
        if let Some(o) = &mut self.names.records.open {
            (o.record, o.walk) = (record, full.then_some((from, now)));
            // The keys say which one the caption is about.
            o.hovered = None;
        }
        self.leave_records(self.browse.artist_focus as usize, now);
        self.update_room(now, cx);
        cx.notify();
    }

    /// Shows the chosen record with its songs, among the others of the artist.
    /// Back returns to it here.
    fn open_record(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.browse.view().clone();
        let Some(o) = self.names.records.open.as_ref().filter(|_| before == View::Artists) else { return };
        let (artist, Some(&album)) = (o.artist, self.records_of(o).get(o.record)) else { return };
        self.browse.album_id = Some(self.snap.albums[album as usize].id);
        self.browse.open_artist(artist, ScopeOrigin::Directory, &self.snap);
        self.arrived(&before, window, cx);
    }

    /// The place of `album` among the records that are open.
    fn record_at(&self, album: AlbumId) -> Option<usize> {
        let o = self.names.records.open.as_ref()?;
        let album = self.snap.album_by_id(album)?;
        self.records_of(o).iter().position(|a| *a == album)
    }

    /// A press on a cover: it opens among the others, and then with its songs.
    fn press_record(&mut self, album: AlbumId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.record_at(album) else { return };
        if self.names.records.open.as_ref().is_some_and(|o| o.record == i) {
            self.open_record(window, cx);
        } else {
            self.choose_record(i, cx);
        }
    }

    #[cfg(test)]
    pub(super) fn chosen_record(&self) -> Option<u32> {
        let o = self.names.records.open.as_ref()?;
        self.records_of(o).get(o.record).copied()
    }

    /// The cover at `i` in the window, as far as it shows.
    #[cfg(test)]
    pub(super) fn record_rect(&self, i: usize) -> Option<Rect> {
        let (f, o) = (self.last_frame(), self.names.records.open.as_ref()?);
        let (_, (x, w)) = self.standing(o, &f, Instant::now()).into_iter().find(|(k, _)| *k == i)?;
        let (name, band) = (self.name_rect(o.row, &f), Band::new(&Directory::new(&f)));
        Some(Rect { x: name.x + band.left + x, y: name.y + band.top, w, h: band.side })
    }

    // ------------------------------------------------------------ covers

    /// The chosen record, as long as it can light the room.
    pub(super) fn record_with_art(&self) -> Option<u32> {
        let o = self.names.records.open.as_ref()?;
        let album = *self.records_of(o).get(o.record)?;
        self.snap.albums[album as usize].cover.map(|_| album)
    }

    /// Adds the covers that are open to what the window needs, and those of the
    /// names that may be opened next.
    pub(super) fn plan_records(&self, plan: Plan, f: &Frame, scale: f32) -> Plan {
        if !self.experiment(Experiment::Artists) || *self.browse.view() != View::Artists {
            return plan;
        }
        let cover = |a: &u32| self.snap.albums[*a as usize].cover;
        let mut open: Vec<CoverKey> = Vec::new();
        for o in [&self.names.records.open, &self.names.records.leaving].into_iter().flatten() {
            let (records, shelf) = (self.records_of(o), self.shelf(o, f));
            let mut seen: Vec<usize> = shelf.seen().collect();
            seen.sort_by_key(|i| i.abs_diff(o.record));
            open.extend(seen.into_iter().filter_map(|i| cover(&records[i])));
        }
        let pointed = match self.hovered {
            Some(Tip::Name(i)) => Some(i),
            _ => None,
        };
        let rows = pointed.into_iter().chain([self.browse.artist_focus as usize]);
        let soon: Vec<CoverKey> = rows
            .filter_map(|i| self.snap.artists.get(i))
            .flat_map(|a| a.albums.iter().take(SOON).filter_map(cover))
            .collect();
        plan.spread(&open, &soon, Band::new(&Directory::new(f)).side * scale)
    }

    /// Takes the covers that this frame shows out of the stream, between the
    /// others of the frame.
    pub(super) fn paint_records(&mut self) {
        self.names.records.art.clear();
        if self.names.records.is_empty() || *self.browse.view() != View::Artists {
            return;
        }
        let (f, now) = (self.last_frame(), Instant::now());
        let mut keys: Vec<CoverKey> = Vec::new();
        for o in [&self.names.records.open, &self.names.records.leaving].into_iter().flatten() {
            let mut seen = self.standing(o, &f, now);
            // The nearest get the frame's uploads first.
            seen.sort_by_key(|(i, _)| i.abs_diff(o.record));
            let records = self.records_of(o);
            keys.extend(seen.into_iter().filter_map(|(i, _)| self.snap.albums[records[i] as usize].cover));
        }
        for key in keys {
            if let Some(face) = self.covers.paint(key, false).face {
                self.names.records.art.insert(key, face);
            }
        }
    }

    // ------------------------------------------------------------ drawing

    /// The title of `album` and the line under it, for a caption `room` wide.
    fn record_words(&mut self, album: u32, f: &Frame, scale: f32, room: f32, window: &Window) -> (Line, Line) {
        let set = Some((self.snap.generation, self.theme_rev, scale, room));
        if self.names.records.set != set {
            self.names.records.set = set;
            self.names.records.words.clear();
            self.names.records.credits.clear();
        }
        let album = &self.snap.albums[album as usize];
        let (types, family) = (self.theme.type_scale.set(self.compact(f)), SharedString::from(self.theme.fonts.body.clone()));
        let look = |style: &phlow_theme::TextStyle, weight: f32| Look {
            family: family.clone(),
            weight,
            size: style.size,
            line: style.line,
            tracking: BODY_TRACKING,
        };
        let shape = || {
            let title = look(&types.listening_album, 600.0);
            let under = look(&types.player_subtitle, types.player_subtitle.weight as f32);
            let facts = facts(album.original_year.or(album.year), album.tracks.len());
            (
                fit_line(&sanitize_caption_line(&album.title), &title, room - ONWARD.0 - ONWARD.1, window),
                fit_line(&facts, &under, room, window),
            )
        };
        self.names.records.words.entry(album.id).or_insert_with(shape).clone()
    }

    /// The credit of the photo of `artist` on the line of the facts, which stand
    /// `at` in the `room` of the covers, and where it begins there. Where not all
    /// of it fits its author is cut or left out, and the licence is never cut.
    fn credit_words(&mut self, artist: ArtistId, row: usize, f: &Frame, room: f32, at: Span, window: &Window) -> Option<(Line, f32)> {
        let credit = self.credit_of(row)?.clone();
        let (author, licence) = (sanitize_caption_line(&credit.author), sanitize_caption_line(&credit.licence));
        let style = &self.theme.type_scale.set(self.compact(f)).player_subtitle;
        let family = SharedString::from(self.theme.fonts.body.clone());
        let look = Look { family, weight: style.weight as f32, size: style.size, line: style.line, tracking: BODY_TRACKING };
        let tail = format!(", {licence}");
        let credits = &mut self.names.records.credits;
        let whole = credits.entry((artist, None)).or_insert_with(|| fit_name(PHOTO, &author, &tail, &look, f32::MAX, window)).clone()?;
        let (free, at_right) = credit_room(room, at, whole.width());
        let line = if whole.width() <= free {
            whole
        } else {
            let shorter = || {
                fit_name(PHOTO, &author, &tail, &look, free, window)
                    .or_else(|| {
                        // The word alone is for a window that is hardly wider than a cover.
                        // The whole is in its hint, and behind it.
                        let less = [format!("{PHOTO}{licence}"), licence.to_string(), "Photo".into()];
                        less.iter().map(|t| full_line(t, &look, window)).find(|l| l.width() <= free)
                    })
            };
            credits.entry((artist, Some(free.to_bits()))).or_insert_with(shorter).clone()?
        };
        let x = if at_right { room - line.width() } else { 0.0 };
        Some((line, x))
    }

    /// Whether the credit of a photo can be pressed.
    pub(super) fn shows_credit(&self) -> bool {
        *self.browse.view() == View::Artists && self.in_reach() && self.names.records.link.is_some()
    }

    /// Where it is.
    pub(super) fn credit_rect(&self) -> Option<Rect> {
        self.names.records.link.filter(|_| self.shows_credit())
    }

    /// The whole of the credit for its hint, when the line has only a part of it.
    pub(super) fn credit_tip(&self) -> Option<SharedString> {
        let o = self.names.records.open.as_ref()?;
        let whole = self.names.records.credits.get(&(o.artist, None))?.as_ref()?;
        let text = sanitize_caption_line(&credit_text(self.credit_of(o.row)?)).into_owned();
        (self.credit_rect()?.w + 0.5 < whole.width()).then(|| text.into())
    }

    /// The records that are open, over the names of a list that is scrolled to
    /// `pos`. `view` and `fades` are the list's, in the window.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn records_elements(
        &mut self,
        f: &Frame,
        d: &Directory,
        pos: f32,
        scale: f32,
        view: (f32, f32),
        fades: (f32, f32),
        tokens: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        self.names.records.link = None;
        let open = self.names.records.open.is_some();
        let count = self.names.records.both().count();
        let mut out = Vec::with_capacity(count);
        for k in 0..count {
            let live = open && k + 1 == count;
            out.extend(self.records_element(live, f, d, pos, scale, view, fades, tokens, window, cx));
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn records_element(
        &mut self,
        live: bool,
        f: &Frame,
        d: &Directory,
        pos: f32,
        scale: f32,
        view: (f32, f32),
        fades: (f32, f32),
        tokens: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let r = &self.names.records;
        let o = if live { r.open.as_ref()? } else { r.leaving.as_ref()? };
        let (artist, row, chosen, shown, walking) = (o.artist, o.row, o.record, o.shown, o.walk.is_some());
        let hovered = o.hovered;
        let (top, h) = (d.span(row).0 - pos, d.row + d.gap_under(row));
        if top >= d.list.h || top + h <= 0.0 {
            return None;
        }
        let band = Band::new(&Directory::new(f));
        let records: Rc<[u32]> = self.records_of(o).into();
        let n = records.len();
        let ringed = live && self.names.focus.is_focused(window) && self.by_keyboard(window);
        let mut standing = self.standing(o, f, Instant::now());
        // On their way from the colours they are over each other: the chosen one last.
        standing.sort_by_key(|(i, _)| *i == chosen);

        let about = hovered.filter(|i| *i < n).unwrap_or(chosen);
        let mut caption_left = band.left;
        let mut cards = Vec::with_capacity(standing.len());
        let mut presses: Vec<AnyElement> = Vec::with_capacity(standing.len() + 1);
        for (i, (x, w)) in standing {
            let album: &AlbumRow = &self.snap.albums[records[i] as usize];
            let to = Rect { x: band.left + x, y: band.top, w, h: band.side };
            let at = between(colour_rect(d, i, n), to, shown);
            if i == about {
                caption_left = at.x;
            }
            let veil = match hovered {
                _ if i == chosen => 0.0,
                Some(over) if over == i => VEIL.1,
                _ => VEIL.0,
            };
            let missing = album.cover.is_none_or(|key| self.covers.is_missing(key));
            cards.push(Card {
                at,
                image: album.cover.and_then(|key| self.names.records.art.get(&key).cloned()),
                flat: album.palette.as_ref().map_or(MISSING_ART, |p| p.background),
                disc: missing,
                veil: veil * shown,
                ring: (ringed && i == chosen).then(|| hsla(tokens.focus_ring)),
            });
            if !live || shown < READY {
                continue;
            }
            let id = album.id;
            let words = facts(album.original_year.or(album.year), album.tracks.len());
            let mut press = div()
                .id(ElementId::NamedInteger("record".into(), id.0 as u64))
                .absolute()
                .left(px(at.x))
                .top(px(at.y))
                .w(px(at.w))
                .h(px(at.h))
                .role(Role::ListBoxOption)
                .aria_label(format!("{}, {words}", album.title))
                .aria_selected(i == chosen)
                .aria_position_in_set(i + 1)
                .aria_size_of_set(n)
                .cursor(CursorStyle::PointingHand)
                .on_hover(cx.listener(move |this, over: &bool, _, cx| this.hover_record(id, *over, cx)))
                .on_click(cx.listener(move |this, _, window, cx| this.press_record(id, window, cx)));
            if i == chosen {
                press = press.aria_active_descendant();
            }
            presses.push(press.into_any_element());
        }

        // The caption is about the one under the pointer: a narrow strip of a cover
        // does not say what it is.
        let album = *records.get(about)?;
        let (title, under) = self.record_words(album, f, scale, band.room, window);
        let width = (title.width() + ONWARD.0 + ONWARD.1).max(under.width()).min(band.room);
        let at = Rect {
            x: caption_left.min(band.left + band.room - width),
            y: band.caption,
            w: width,
            h: band.lines.0 + band.lines.1,
        };
        let on = self.names.records.pointed.filter(|_| live);
        let lit = matches!(on, Some(Words::Title | Words::Facts)) || hovered == Some(chosen);
        // It is set for where the caption will stand, and waits for one that is
        // still on its way over its place.
        let to = self.shelf_at(live, f, about).map_or(0.0, |x| x.min(band.room - width));
        let said = Rect { y: at.y + band.lines.0, w: under.width(), h: band.lines.1, ..at };
        let credit = self.credit_words(artist, row, f, band.room, (to, under.width()), window).map(|(line, x)| {
            let w = line.width();
            (line, Rect { x: band.left + x, w, ..said })
        });
        let credit = credit.filter(|(_, c)| c.x >= said.x + said.w || c.x + c.w <= said.x);
        let link = credit.as_ref().zip(self.credit_of(row)).map(|((_, at), c)| (*at, c.page.clone(), credit_text(c)));
        let caption = Caption {
            at,
            title,
            facts: under,
            height: band.lines.0,
            onward: if lit { 1.0 } else { ONWARD.2 },
            alpha: ((shown - READY) / (1.0 - READY)).max(0.0),
            credit,
            pointed: on == Some(Words::Credit),
        };
        if live && shown >= READY {
            let id = self.snap.albums[album as usize].id;
            #[cfg(test)]
            {
                let there = |r: Rect| Rect { x: d.list.x + r.x, y: d.list.y + top + r.y, ..r };
                self.names.records.said = [there(Rect { h: band.lines.0, ..at }), there(said)];
            }
            // Each line where its words are: beside the facts there may be a credit.
            for (words, at) in [(Words::Title, Rect { h: band.lines.0, ..at }), (Words::Facts, said)] {
                let press = div()
                    .id(if words == Words::Title { "record-title" } else { "record-facts" })
                    .absolute()
                    .left(px(at.x))
                    .top(px(at.y))
                    .w(px(at.w))
                    .h(px(at.h))
                    .cursor(CursorStyle::PointingHand)
                    .on_hover(cx.listener(move |this, over: &bool, _, cx| this.hover_words(words, *over, cx)))
                    .on_click(cx.listener(move |this, _, window, cx| this.press_record(id, window, cx)));
                presses.push(if words == Words::Title {
                    press.role(Role::Button).aria_label(format!("Open {}", self.snap.albums[album as usize].title)).into_any_element()
                } else {
                    press.into_any_element()
                });
            }
        }

        if let Some((at, page, text)) = link.filter(|(_, page, _)| live && shown >= READY && page.starts_with("https://")) {
            let at = Rect { h: at.h + LINK_UNDER, ..at };
            self.names.records.link = Some(Rect { x: d.list.x + at.x, y: d.list.y + top + at.y, ..at });
            let handle = self.handle(Tip::Credit);
            let mut press = div()
                .id("photo-credit")
                .absolute()
                .left(px(at.x))
                .top(px(at.y))
                .w(px(at.w))
                .h(px(at.h))
                .track_focus(&handle)
                .role(Role::Link)
                .aria_label(text)
                .cursor(CursorStyle::PointingHand)
                .on_hover(cx.listener(|this, over: &bool, _, cx| {
                    this.hover_words(Words::Credit, *over, cx);
                    this.hover_tip(Tip::Credit, *over, cx);
                }))
                .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&page)));
            if handle.is_focused(window) && self.by_keyboard(window) {
                press = press.children(focus_rings(flat::corner(3.0), hsla(tokens.focus_ring)));
            }
            presses.push(press.into_any_element());
        }

        let (still, corner) = (shown >= 1.0 && !walking, flat::corner(mix(CORNER.1, CORNER.0, shown)));
        let shade = flat::paper().unwrap_or(hex(0x05070A, 1.0));
        let paint = move |b: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
            for card in &cards {
                card.paint(b, corner, still, shade, window);
            }
            if caption.alpha > 0.0 {
                caption.paint(b, window, cx);
            }
        };
        let y = d.list.y + top;
        let name = &self.snap.artists[row].name;
        Some(
            div()
                .id(ElementId::NamedInteger("records".into(), artist.0 as u64))
                .absolute()
                .left(px(0.0))
                .top(px(top))
                .w(px(d.list.w))
                .h(px(h))
                .role(Role::ListBox)
                .aria_label(format!("Albums by {name}"))
                .aria_keyshortcuts("ArrowLeft ArrowRight Home End Enter Escape")
                .children(faded(paint, (y, y + h), view, fades, scale))
                .children(presses)
                .into_any_element(),
        )
    }

    /// Where the record at `i` stands on its shelf once it is there, as far as it
    /// shows.
    fn shelf_at(&self, live: bool, f: &Frame, i: usize) -> Option<f32> {
        let o = if live { &self.names.records.open } else { &self.names.records.leaving };
        let shelf = self.shelf(o.as_ref()?, f);
        Some(shelf.cut(shelf.span(i))?.0)
    }

    /// The pointer came over some of the words, or left them.
    fn hover_words(&mut self, words: Words, over: bool, cx: &mut Context<Self>) {
        let pointed = &mut self.names.records.pointed;
        if over {
            *pointed = Some(words);
        } else if *pointed == Some(words) {
            *pointed = None;
        }
        cx.notify();
    }

    /// The pointer came over the cover of `album`, or left it.
    fn hover_record(&mut self, album: AlbumId, over: bool, cx: &mut Context<Self>) {
        let at = self.record_at(album);
        let Some(o) = &mut self.names.records.open else { return };
        if over {
            o.hovered = at;
        } else if o.hovered == at {
            o.hovered = None;
        }
        cx.notify();
    }
}
