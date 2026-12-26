//! The artist directory: large names on one scroll surface with the colours of
//! their records beside them, and one of them the keyboard's.

use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, BorderStyle, Bounds, Context, Corners, CursorStyle, ElementId, FocusHandle, Hsla, InteractiveElement,
    IntoElement, MouseButton, ParentElement, Pixels, Role, ScrollEvent, SharedString,
    StatefulInteractiveElement, Styled, Window, div, fill, point, px, quad, size, transparent_black,
};
use phlow_library::{ArtistId, ArtistRow, CoverKey, PhotoCredit, Snapshot};
use phlow_theme::Tokens;

use super::discography::Discography;
use super::header_button::paint_inner_rings;
use super::inlay::{layer_with_app, paint_faded, wheel};
use super::queue::faded;
use super::stack::paint_flat;
use super::{Experiment, MISSING_ART, PhlowRoot, Tip, hex, white};
use crate::artists::{Directory, Picture, newest_cover, picture_of, sample, swatches};
use crate::caption::sanitize_caption_line;
use crate::discography::{Band, ease};
use crate::flat::{self, rim};
use crate::glass::{hsla, paint_bitmap};
use crate::icons::{Glyph, paint_glyph};
use crate::header::Rect;
use crate::inlay::ListScroll;
use crate::layout::Frame;
use crate::stack::MotionStyle;
use crate::state::{Key, KeyPress, ScopeOrigin, View};
use crate::text::{Line, Look, NAME_TRACKING, fit_line};

/// A name at rest.
const REST: (u32, f32) = (0xC6CFD1, 0xC4 as f32 / 255.0);
/// The light edge inside every colour, so that dark ones show.
const SWATCH_EDGE: f32 = 0x21 as f32 / 255.0;
/// Least space between a name and its colours.
const SWATCH_GAP: f32 = 16.0;
/// The mark of the keyboard's name: its left edge, width and height.
const MARK: (f32, f32, f32) = (8.0, 2.0, 32.0);
/// Lengths of the fades at the list's ends.
pub(super) const FADES: (f32, f32) = (24.0, 28.0);
/// Logical pixels per line of a notched wheel: a notch moves about one name.
const LINE: f32 = 28.0;
/// What the other names lose while the records of one are open.
const ASIDE: f32 = 0.35;
/// Names kept shaped beyond those on screen.
const KEPT: usize = 200;
/// How strong the picture of a name at rest is: it must not shout beside it.
const PICTURE_REST: f32 = 0.86;
/// How long a picture takes to show once it is there, and to come over another.
const PICTURE_IN: Duration = Duration::from_millis(120);
const PICTURE_SWAP: Duration = Duration::from_millis(160);
/// Corner of the sleeve of a record.
const SLEEVE_CORNER: f32 = 4.0;
/// The light edge inside every picture.
const PICTURE_EDGE: f32 = 0x21 as f32 / 255.0;
/// The artist's sign in a picture without art: its share of the side, and its ink.
const SIGN: (f32, [u8; 3]) = (0.5, [0xC6, 0xCF, 0xD1]);

/// What a name was shaped for: library, theme, scale, the list's width.
type Set = (u64, u64, f32, f32);

/// A name and its colours, ready to paint.
#[derive(Clone)]
struct Name {
    line: Line,
    colours: Rc<[Hsla]>,
}

pub(super) struct Names {
    /// Focus of the list: one stop, and the arrow keys walk the names.
    pub(super) focus: FocusHandle,
    pub(super) scroll: ListScroll,
    /// The list when last placed, and the height of a gap for records in it.
    placed: Option<(Directory, f32)>,
    /// Whether the directory was open before in this run.
    opened: bool,
    /// The records that are open under a name.
    pub(super) records: Discography,
    shaped: HashMap<usize, Name>,
    set: Option<Set>,
    pictures: Pictures,
}

/// The pictures of the rows in view.
#[derive(Default)]
struct Pictures {
    shown: HashMap<ArtistId, Shown>,
    frame: u64,
}

/// What a row shows, and what it showed before that, while it still goes.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Shown {
    is: Shows,
    was: Option<(Shows, Instant)>,
    /// The frame that it was last in view.
    frame: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shows {
    /// A colour in the place of the first picture, which is on its way.
    Nothing { photo: bool },
    /// The sign of an artist without any.
    Sign,
    /// The cover `key` made at `side` device pixels.
    Image { key: CoverKey, side: u32, photo: bool },
}

impl Shows {
    /// Whether it is a person, who is round, and not a record.
    fn photo(self) -> bool {
        match self {
            Self::Sign => true,
            Self::Nothing { photo } | Self::Image { photo, .. } => photo,
        }
    }

    fn same(self, other: Self) -> bool {
        matches!((self, other), (Self::Image { key: a, photo: p, .. }, Self::Image { key: b, photo: q, .. }) if (a, p) == (b, q))
    }

    /// How long another picture takes to come over it.
    fn gives_way(self) -> Duration {
        if matches!(self, Self::Nothing { .. }) { PICTURE_IN } else { PICTURE_SWAP }
    }
}

impl Names {
    pub(super) fn new(focus: FocusHandle) -> Self {
        Self { focus, scroll: ListScroll::default(), placed: None, opened: false, records: Discography::default(), shaped: HashMap::new(), set: None, pictures: Pictures::default() }
    }
}

/// One row as it is painted.
struct Face {
    name: Name,
    color: Hsla,
    current: bool,
    ring: Option<Hsla>,
    radius: f32,
    place: Directory,
    /// How strong its colours are: none are left while they are covers.
    colours: f32,
}

impl Face {
    fn paint(&self, b: Bounds<Pixels>, alpha: f32, window: &mut Window, cx: &mut App) {
        let scale = window.scale_factor();
        // Everything on whole device pixels, so that all marks are alike.
        let dev = |v: f32| (v * scale).round().max(1.0) / scale;
        let (left, right) = (f32::from(b.left()), f32::from(b.right()));
        let middle = f32::from(b.center().y);
        let bar = |x: f32, w: f32, h: f32| Bounds {
            origin: point(px(dev(x)), px(dev(middle - h / 2.0))),
            size: size(px(dev(w)), px(dev(h))),
        };
        if self.current {
            window.paint_quad(fill(bar(left + MARK.0, MARK.1, MARK.2), white(alpha)).corner_radii(px(1.0)));
        }
        if let Some(ring) = self.ring {
            paint_inner_rings(window, b, self.radius, ring.opacity(alpha));
        }
        let Directory { swatch: (w, h), gap, inset, text, .. } = self.place;
        let (step, end) = (dev(w) + dev(gap), dev(right - inset.1));
        let n = self.name.colours.len();
        let shine = alpha * self.colours;
        for (k, colour) in self.name.colours.iter().enumerate().filter(|_| shine > 0.0) {
            let at = bar(end - dev(w) - (n - 1 - k) as f32 * step, w, h);
            let edge = rim(SWATCH_EDGE * shine);
            window.paint_quad(quad(at, px(1.0), colour.opacity(shine), px(1.0), edge, BorderStyle::Solid));
        }
        let line = &self.name.line;
        let at = point(px(left + text), px(middle - line.height() / 2.0));
        let origin = window.pixel_snap_point(at);
        line.paint(origin, self.color.opacity(alpha), window, cx);
    }
}

impl PhlowRoot {
    pub(super) fn directory(&self) -> Directory {
        self.directory_in(&self.last_frame())
    }

    pub(super) fn last_frame(&self) -> Frame {
        let (w, h) = self.last_size;
        self.frame_now(w, h)
    }

    /// The row of the name at `i`, in window coordinates.
    pub(super) fn name_rect(&self, i: usize, f: &Frame) -> Rect {
        let d = self.directory_in(f);
        Rect { x: d.list.x, y: d.list.y + d.span(i).0 - self.names.scroll.pos(), w: d.list.w, h: d.row }
    }

    /// Sizes the list of `n` names for this frame. In another size, and with rows
    /// of another height, what was in its middle stays there, and the name in row
    /// `selected` stays in view. A glide goes on to the same names.
    pub(super) fn place_names(&mut self, d: &Directory, n: usize, selected: usize) {
        let base = d.parted([]);
        let gap = Band::new(&base).h;
        let open = !self.names.records.is_empty();
        let before = self.names.placed.replace((base, gap));
        let before = before.filter(|(b, g)| (b.row, b.list.h) != (base.row, base.list.h) || open && *g != gap);
        // The names have parted by then: the way there was for the other size.
        let before = before.map(|(b, g)| {
            let to = self.names.records.finish();
            let old = b.parted(self.names.records.gaps(g));
            if let Some(to) = to {
                self.names.scroll.extent(old.height(n), old.list.h);
                self.names.scroll.place(to);
            }
            self.names.records.resized();
            old
        });
        let d = base.parted(self.names.records.gaps(gap));
        let scroll = &mut self.names.scroll;
        let (pos, to, view) = (scroll.exact(), scroll.target(), scroll.view());
        scroll.extent(d.height(n), d.list.h);
        let Some(old) = before else { return };
        let h = f64::from(d.list.h);
        let now = |y: f64| if y > 0.0 { d.at(old.rows_to(y + view / 2.0)) - h / 2.0 } else { 0.0 };
        let (goal, top) = (now(to), old.top(selected));
        let shown = top >= to && top + f64::from(old.row) <= to + view;
        let by = if shown {
            let (top, bottom) = d.span(selected);
            let bottom = bottom + d.gap_under(selected);
            goal.max(f64::from(bottom + FADES.1) - h).min(f64::from(top - FADES.0)) - goal
        } else {
            0.0
        };
        scroll.carry(now(pos) + by, goal + by);
    }

    /// Advances the list once a frame. Returns whether it needs another.
    pub(super) fn advance_names(&mut self, f: &Frame, scale: f32, now: Instant) -> bool {
        if *self.browse.view() != View::Artists {
            self.names.pictures = Pictures::default();
            return false;
        }
        let full = self.motion_style() == MotionStyle::Full;
        let at = self.names.records.step(full, now);
        self.place_names(&Directory::new(f), self.snap.artists.len(), self.browse.artist_focus as usize);
        if let Some(at) = at {
            self.names.scroll.place(at);
        }
        let moving = self.names.scroll.step(now) | self.names.records.moving();
        self.advance_pictures(f, scale, full, now) || moving
    }

    /// The directory opens: on its artist, or with `back` where it was left, as
    /// long as the whole row of the artist is in view there.
    pub(super) fn enter_names(&mut self, back: bool) {
        // Its records may still be open, and then it is where it was left however
        // one comes back.
        let (from_records, back) = (back, back || self.experiment(Experiment::Artists));
        self.enter_records(from_records);
        let row = self.browse.artist_focus as usize;
        self.place_names(&self.directory(), self.snap.artists.len(), row);
        let d = self.directory();
        // The first time nobody has left it anywhere.
        let back = std::mem::replace(&mut self.names.opened, true) && back;
        let (pos, below, (top, bottom)) = (self.names.scroll.pos(), self.names.scroll.below(), d.span(row));
        let seen = if d.gap_under(row) > 0.0 {
            // It is about the records under the name.
            (pos - d.gap_under(row)..pos + d.list.h).contains(&(top + d.row / 2.0))
        } else {
            top >= pos + pos.min(FADES.0) && bottom <= pos + d.list.h - below.min(FADES.1)
        };
        self.names.scroll.place(if back && seen { pos } else { d.centre(row) });
    }

    /// The artist that the letters are about: the one that has the keyboard, or
    /// the one in the middle of the list once that one was scrolled away.
    pub(super) fn artist_in_view(&self) -> Option<&ArtistRow> {
        let (d, n) = (self.directory(), self.snap.artists.len());
        let (row, scroll) = (self.browse.artist_focus as usize, &self.names.scroll);
        let middle = d.span(row).0 + d.row / 2.0;
        let seen = |pos: f64| (pos as f32..pos as f32 + d.list.h).contains(&middle);
        // Keys bring it back into view: then the letters are there already.
        if seen(scroll.exact()) || seen(scroll.target()) {
            return self.snap.artists.get(row);
        }
        let i = d.visible(scroll.pos() + d.list.h / 2.0, n).start;
        self.snap.artists.get(i.min(n.saturating_sub(1)))
    }

    /// Another library, after `old`: the first name in view stays where it is.
    pub(super) fn keep_names(&mut self, old: &Snapshot) {
        let tip = |tip| matches!(tip, Tip::Name(_) | Tip::Photo(_));
        self.hovered = self.hovered.filter(|t| !tip(*t));
        self.hints.forget(tip);
        let n = old.artists.len();
        // The window may have changed since the names were last on screen.
        let on = self.snap.artists.get(self.browse.artist_focus as usize).and_then(|a| old.artist_by_id(a.id));
        self.place_names(&self.directory(), n, on.map_or(usize::MAX, |row| row as usize));
        if self.keep_records(old) {
            return;
        }
        let d = self.directory();
        let seen = d.visible(self.names.scroll.pos(), n);
        let still = |i: usize| self.snap.artist_by_id(old.artists[i].id).map(|j| j as usize);
        self.names.scroll.swap_rows(seen, still, d.row, d.height(self.snap.artists.len()));
    }

    // ------------------------------------------------------------ pictures

    /// What the picture of the artist at `row` is, of what can be read.
    pub(super) fn picture_at(&self, row: usize) -> Picture {
        picture_of(&self.snap, row, &self.photos, |key| self.covers.is_missing(key))
    }

    /// The covers of the rows near the screen, the ones in view first. Nothing
    /// while the directory is not shown.
    pub(super) fn name_pictures(&self, f: &Frame) -> Vec<CoverKey> {
        if *self.browse.view() != View::Artists {
            return Vec::new();
        }
        let (d, n) = (self.directory_in(f), self.snap.artists.len());
        let (near, pos) = (d.near(self.names.scroll.pos(), n), self.names.scroll.pos());
        let seen = d.visible(pos, n);
        let mut rows: Vec<usize> = near.collect();
        rows.sort_by_key(|i| i.saturating_sub(seen.end.saturating_sub(1)).max(seen.start.saturating_sub(*i)));
        let mut out: Vec<CoverKey> = Vec::with_capacity(rows.len());
        for i in rows {
            let (Picture::Photo(key) | Picture::Record(key)) = self.picture_at(i) else { continue };
            if !out.contains(&key) {
                out.push(key);
            }
        }
        out
    }

    /// Who made the photo of the artist at `row`, when it is one from the web.
    pub(super) fn credit_of(&self, row: usize) -> Option<&PhotoCredit> {
        let photo = self.photos.of(self.snap.artists.get(row)?.id)?;
        photo.credit.as_ref().filter(|_| !self.covers.is_missing(photo.cover))
    }

    /// Decides what each row in view shows, once a frame. A row keeps its picture
    /// until the next one is there at its size, and then goes over to it. Returns
    /// whether one still does.
    fn advance_pictures(&mut self, f: &Frame, scale: f32, full: bool, now: Instant) -> bool {
        let (d, n) = (self.directory_in(f), self.snap.artists.len());
        let pos = (self.names.scroll.pos() * scale).round() / scale;
        let frame = self.names.pictures.frame.wrapping_add(1);
        self.names.pictures.frame = frame;
        let mut moving = false;
        for i in d.visible(pos, n) {
            let id = self.snap.artists[i].id;
            let wanted = self.picture_at(i);
            let ready = |key: CoverKey, photo: bool| {
                let side = picture_side(&d, photo, scale);
                self.thumbs.ready(key, side).then_some(Shows::Image { key, side, photo })
            };
            let there = match wanted {
                Picture::Photo(key) => ready(key, true),
                Picture::Record(key) => ready(key, false),
                Picture::Sign => Some(Shows::Sign),
            };
            let had = self.names.pictures.shown.get(&id).copied();
            let mut next = had.unwrap_or_else(|| {
                // The row came in view. A cover that is there stands in for a photo
                // that is not.
                let missing = |key| self.covers.is_missing(key);
                let cover = matches!(wanted, Picture::Photo(_)).then(|| newest_cover(&self.snap, &self.snap.artists[i], missing));
                let first = there.or_else(|| ready(cover??, false));
                Shown { is: first.unwrap_or(Shows::Nothing { photo: matches!(wanted, Picture::Photo(_)) }), was: None, frame }
            });
            next.frame = frame;
            if let Some(there) = there.filter(|there| *there != next.is) {
                // The same picture at another size only gets sharp.
                next.was = (full && !next.is.same(there)).then_some((next.is, now));
                next.is = there;
            }
            next.was = next.was.filter(|(was, since)| full && now.saturating_duration_since(*since) < was.gives_way());
            moving |= next.was.is_some();
            self.names.pictures.shown.insert(id, next);
        }
        self.names.pictures.shown.retain(|_, shown| shown.frame == frame);
        moving
    }

    /// The picture of the row `i` with the artist, as elements: what it shows, and
    /// under that, while it goes, what it showed before.
    #[allow(clippy::too_many_arguments)]
    fn picture_elements(
        &mut self,
        i: usize,
        strength: f32,
        pos: f32,
        d: &Directory,
        scale: f32,
        view: (f32, f32),
        fades: (f32, f32),
        now: Instant,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // What is wanted is made meanwhile.
        match self.picture_at(i) {
            Picture::Photo(key) => drop(self.thumb(key, picture_side(d, true, scale), cx)),
            Picture::Record(key) => drop(self.thumb(key, picture_side(d, false, scale), cx)),
            Picture::Sign => {}
        }
        let shown = self.names.pictures.shown.get(&self.snap.artists[i].id).copied();
        let Shown { is, was, .. } = shown.unwrap_or(Shown { is: Shows::Nothing { photo: false }, was: None, frame: 0 });
        let over = was.map_or(1.0, |(was, since)| ease(since, was.gives_way(), now));
        let (over, under) = cross(strength, over, was.is_none_or(|(was, _)| was.photo() == is.photo()));
        let under = was.filter(|_| under > 0.0).map(|(was, _)| self.picture_layer(i, was, under, pos, d, scale, view, fades));
        let over = (over > 0.0).then(|| self.picture_layer(i, is, over, pos, d, scale, view, fades));
        div().absolute().size_full().children(under).children(over).into_any_element()
    }

    /// The key of the picture in row `i`, whether it is a round one, and whether it
    /// still comes over another.
    #[cfg(test)]
    pub(super) fn shows(&self, i: usize) -> (Option<CoverKey>, bool, bool) {
        let shown = self.names.pictures.shown[&self.snap.artists[i].id];
        let key = if let Shows::Image { key, .. } = shown.is { Some(key) } else { None };
        (key, shown.is.photo(), shown.was.is_some())
    }

    /// One picture of row `i`: a round one of a person, or the sleeve of a record.
    #[allow(clippy::too_many_arguments)]
    fn picture_layer(
        &mut self,
        i: usize,
        shows: Shows,
        strength: f32,
        pos: f32,
        d: &Directory,
        scale: f32,
        view: (f32, f32),
        fades: (f32, f32),
    ) -> AnyElement {
        let at = place_of(d, shows.photo());
        let radius = flat::corner(if shows.photo() { at.w / 2.0 } else { SLEEVE_CORNER });
        let image = match shows {
            Shows::Image { key, side, .. } => self.thumbs.made(key, side),
            _ => None,
        };
        let artist = &self.snap.artists[i];
        let of = if let Shows::Image { key, photo: false, .. } = shows { Some(key) } else { None };
        let tone = artist.albums.iter().map(|a| &self.snap.albums[*a as usize]).filter(|a| of.is_none() || a.cover == of);
        let tone = if shows == Shows::Sign { None } else { tone.filter_map(|a| a.palette.as_ref()).next().map(|p| p.background) };
        let tone = tone.unwrap_or(MISSING_ART);
        let paint = move |b: Bounds<Pixels>, window: &mut Window, _: &mut App| {
            let b = on_pixels(b, window);
            if let Some(image) = &image {
                paint_bitmap(window, b, b, Corners::all(px(radius)), image);
                let edge = rim(PICTURE_EDGE);
                window.paint_quad(quad(b, px(radius), transparent_black(), px(1.0), edge, BorderStyle::Solid));
                return;
            }
            paint_flat(window, b, radius, 1.0, tone, None);
            if shows == Shows::Sign {
                let side = f32::from(b.size.width) * SIGN.0;
                let mid = b.center() - point(px(side / 2.0), px(side / 2.0));
                let [r, g, bl] = SIGN.1;
                paint_glyph(window, Glyph::Person, mid, side, hex((r as u32) << 16 | (g as u32) << 8 | bl as u32, 0.8));
            }
        };
        let top = d.list.y + d.span(i).0 - pos + at.y;
        div()
            .absolute()
            .left(px(at.x))
            .top(px(at.y))
            .w(px(at.w))
            .h(px(at.h))
            .opacity(strength)
            .children(faded(paint, (top, top + at.h), view, fades, scale))
            .into_any_element()
    }

    // ------------------------------------------------------------ drawing

    pub(super) fn names_elements(
        &mut self,
        f: &Frame,
        scale: f32,
        tokens: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let n = self.snap.artists.len();
        if *self.browse.view() != View::Artists || n == 0 {
            return None;
        }
        let d = self.directory_in(f);
        let style = &self.theme.type_scale.set(self.compact(f)).artist_entry;
        let look = Look {
            family: SharedString::from(self.theme.fonts.display.clone()),
            weight: style.weight as f32,
            size: style.size,
            line: style.line,
            tracking: NAME_TRACKING,
        };
        let set = Some((self.snap.generation, self.theme_rev, scale, d.list.w));
        if self.names.set != set {
            self.names.set = set;
            self.names.shaped.clear();
        }

        // Whole device pixels, so every row keeps its place against the others.
        let snap = |v: f32| (v * scale).round() / scale;
        let pos = snap(self.names.scroll.pos());
        let view = (snap(d.list.y), snap(d.list.y + d.list.h));
        let fades = (snap(self.names.scroll.pos().min(FADES.0)), snap(self.names.scroll.below().min(FADES.1)));
        let seen = d.visible(pos, n);
        if self.names.shaped.len() > KEPT + seen.len() {
            self.names.shaped.retain(|i, _| seen.contains(i));
        }

        let current = self.browse.artist_focus as usize;
        let ringed = self.names.focus.is_focused(window) && self.by_keyboard(window);
        let pointed = self.under_pointer(&d, window);
        let open = self.names.records.row();
        let aside = 1.0 - ASIDE * self.names.records.shown();
        let rest = if self.is_flat() { hsla(tokens.text_secondary) } else { hex(REST.0, REST.1) };
        let mut rows: Vec<AnyElement> = Vec::with_capacity(seen.len());
        let now = Instant::now();
        for i in seen {
            let lit = i == current || pointed == Some(i);
            let picture = self.picture_elements(i, if lit { 1.0 } else { PICTURE_REST * aside }, pos, &d, scale, view, fades, now, cx);
            let artist = &self.snap.artists[i];
            let name = self.names.shaped.entry(i).or_insert_with(|| {
                let colour = |c: [u8; 3]| hex((c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32, 1.0);
                let colours: Rc<[Hsla]> = sample(&swatches(&self.snap, i as u32), d.most).into_iter().map(colour).collect();
                let k = colours.len() as f32;
                let beside = k * d.swatch.0 + (k - 1.0).max(0.0) * d.gap + SWATCH_GAP;
                let room = (d.list.w - d.text - d.inset.1 - beside).max(0.0);
                Name { line: fit_line(&sanitize_caption_line(&artist.name), &look, room, window), colours }
            });
            let aside = if lit { 1.0 } else { aside };
            let face = Face {
                name: name.clone(),
                color: if lit { white(1.0) } else { rest.opacity(aside) },
                current: i == current,
                // With its records open the keyboard is on one of those.
                ring: (ringed && i == current && open != Some(i)).then(|| hsla(tokens.focus_ring)),
                radius: self.theme.radii.row,
                place: d,
                colours: if d.gap_under(i) > 0.0 { 0.0 } else { aside },
            };
            let id = artist.id;
            let mut row = div()
                // By the artist, not the place: a press is about the name it went down on.
                .id(ElementId::NamedInteger("artist".into(), id.0 as u64))
                .absolute()
                .left(px(0.0))
                .top(px(d.span(i).0 - pos))
                .w(px(d.list.w))
                .h(px(d.row))
                .role(Role::ListBoxOption)
                .aria_label(artist.name.clone())
                .aria_description(if open == Some(i) { "Hide albums" } else { "Show albums" })
                .aria_selected(i == current)
                .aria_position_in_set(i + 1)
                .aria_size_of_set(n)
                .cursor(CursorStyle::PointingHand)
                .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                    // The photo in it says more.
                    if !*over || this.hovered != Some(Tip::Photo(i)) {
                        this.hover_tip(Tip::Name(i), *over, cx);
                    }
                }))
                .on_click(cx.listener(move |this, _, window, cx| this.press_name(id, window, cx)))
                .child(layer_with_app(move |b, window, cx| {
                    paint_faded(b, view, fades, window, cx, |alpha, window, cx| face.paint(b, alpha, window, cx));
                }));
            if i == current && open != Some(i) {
                row = row.aria_active_descendant();
            }
            row = row.child(picture);
            if self.credit_of(i).is_some() {
                let at = d.picture();
                row = row.child(
                    div()
                        .id(ElementId::NamedInteger("photo".into(), id.0 as u64))
                        .absolute()
                        .left(px(at.x))
                        .top(px(at.y))
                        .w(px(at.w))
                        .h(px(at.h))
                        .on_hover(cx.listener(move |this, over: &bool, _, cx| this.hover_tip(Tip::Photo(i), *over, cx))),
                );
            }
            rows.push(row.into_any_element());
        }

        let records = self.records_elements(f, &d, pos, scale, view, fades, tokens, window, cx);
        Some(
            div()
                .id("artists")
                .absolute()
                .left(px(d.list.x))
                .top(px(d.list.y))
                .w(px(d.list.w))
                .h(px(d.list.h))
                .overflow_hidden()
                .track_focus(&self.names.focus)
                .role(Role::ListBox)
                .accessibility_id("artists")
                .aria_label("Artists")
                .aria_keyshortcuts("ArrowUp ArrowDown PageUp PageDown Home End Enter")
                .on_scroll(cx.listener(|this, e: &ScrollEvent, _, cx| this.names_scroll(e, cx)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        this.hints.pointer_down();
                        this.keep_keyboard(window, cx);
                    }),
                )
                .children(rows)
                .children(records)
                .into_any_element(),
        )
    }

    /// The name under the pointer, also while the list moves under it. The keys
    /// are another way to point: with them no second name lights up.
    fn under_pointer(&self, d: &Directory, window: &Window) -> Option<usize> {
        if !self.in_reach() || !window.is_window_hovered() || window.last_input_was_keyboard() {
            return None;
        }
        let at = window.mouse_position();
        let (x, y) = (f32::from(at.x), f32::from(at.y));
        let y_in = self.names.scroll.pos() + y - d.list.y;
        let i = d.visible(y_in, self.snap.artists.len()).start;
        // Not between two names, where the records of one are.
        (d.list.contains(x, y) && y_in < d.span(i).1).then_some(i)
    }

    // ------------------------------------------------------------ input

    fn names_scroll(&mut self, e: &ScrollEvent, cx: &mut Context<Self>) {
        if e.modifiers.control {
            return;
        }
        let full = self.motion_style() == MotionStyle::Full;
        if wheel(&mut self.names.scroll, e, LINE, full, Instant::now()) {
            self.names.records.let_go();
            self.hints.forget(|tip| matches!(tip, Tip::Name(_) | Tip::Photo(_)));
            cx.notify();
        }
    }

    /// Shows the records of one artist. Back returns to this name.
    pub(super) fn open_name(&mut self, id: ArtistId, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.browse.view().clone();
        // Nothing is left to show for an artist that went away.
        if before == View::Artists && self.snap.artist_by_id(id).is_some() {
            self.browse.open_artist(id, ScopeOrigin::Directory, &self.snap);
            self.arrived(&before, window, cx);
        }
    }

    /// A key for the names.
    pub(super) fn names_key(&mut self, press: KeyPress, window: &mut Window, cx: &mut Context<Self>) {
        if self.records_key(press, window, cx) {
            return;
        }
        if !press.key.is_movement() && press.key != Key::Enter || matches!(press.key, Key::Left | Key::Right) {
            return;
        }
        let (before, row) = (self.browse.view().clone(), self.browse.artist_focus);
        self.browse.handle_key(press, &self.snap);
        if *self.browse.view() != before {
            self.arrived(&before, window, cx);
        } else if press.key != Key::Enter {
            let names = self.names.focus.clone();
            window.focus(&names, cx);
            if self.browse.artist_focus != row {
                self.show_name(cx);
            }
            cx.notify();
        }
    }

    /// The whole name in row `i`, while it is cut there.
    pub(super) fn cut_name(&self, i: usize) -> Option<SharedString> {
        self.names.shaped.get(&i).filter(|n| n.line.cut)?;
        Some(sanitize_caption_line(&self.snap.artists.get(i)?.name).into_owned().into())
    }

    /// Puts the keyboard on the name at `row`.
    pub(super) fn pick_name(&mut self, row: u32, cx: &mut Context<Self>) {
        self.browse.focus_artist(row, &self.snap);
        self.show_name(cx);
    }

    /// The keyboard is on another name: it comes to the middle of the list, and
    /// lights the room once it has stayed.
    fn show_name(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        let row = self.browse.artist_focus as usize;
        self.place_names(&self.directory(), self.snap.artists.len(), row);
        if !self.leave_records(row, now) {
            let full = self.motion_style() == MotionStyle::Full;
            self.names.scroll.go(self.directory().centre(row), full, now);
        }
        self.hints.pointer_down();
        // Only a name that is cut has more to say.
        if self.names.shaped.get(&row).is_some_and(|n| n.line.cut) {
            self.hints.focus(Tip::Name(row), true, now);
        }
        self.update_room(now, cx);
        cx.notify();
    }
}

/// `b` moved onto whole device pixels.
fn on_pixels(b: Bounds<Pixels>, window: &Window) -> Bounds<Pixels> {
    let scale = window.scale_factor();
    let dev = |v: Pixels| px((f32::from(v) * scale).round() / scale);
    Bounds { origin: point(dev(b.origin.x), dev(b.origin.y)), size: b.size }
}

/// Where the picture of a row stands in it. In flat both kinds are square, and as
/// large as one another.
fn place_of(d: &Directory, photo: bool) -> Rect {
    if photo || flat::on() { d.picture() } else { d.sleeve() }
}

/// The side of a picture in device pixels.
fn picture_side(d: &Directory, photo: bool, scale: f32) -> u32 {
    (place_of(d, photo).w * scale).round().max(1.0) as u32
}

/// How strong two pictures over each other are, of which the upper one is `t` of
/// the way in: together they are as strong as one alone, so nothing lights up or
/// sinks. Where their shapes differ the lower one has to go by itself.
fn cross(strength: f32, t: f32, alike: bool) -> (f32, f32) {
    let over = strength * t;
    let under = if over < 1.0 { (strength - over) / (1.0 - over) } else { 0.0 };
    (over, if alike { under } else { under * (1.0 - t * t) })
}
