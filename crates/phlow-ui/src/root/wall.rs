//! The wall over the Songs table in the window, for the Songs experiment: the
//! covers of all songs in the order of the table, as a strip or in full. A
//! click takes the table to a song, and a drag or a label keeps a part of it.
//! What was kept is taken back one step at a time.
//!
//! The wall is baked into one picture on a worker, so a window at rest paints
//! one image for it, however many songs there are.

mod lens;

use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, Bounds, Context, Corners, CursorStyle, DispatchPhase, Hsla, InteractiveElement, IntoElement,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, RenderImage, Role, ScrollEvent,
    SharedString, StatefulInteractiveElement, Styled, Toggled, Window, canvas, div, fill, point, px, size,
};
use image::RgbaImage;
use phlow_library::{CoverKey, CoverRequest, VariantSize};
use phlow_theme::Tokens;

use super::header_button::{inner_rings, pressed_shadows};
use super::inlay::layer_with_app;
use super::songs::Ground;
use super::{Experiment, PhlowRoot, RoomField, Tip, white};
use crate::art::to_render;
use crate::caption::sanitize_caption_line;
use crate::flat::{self, light};
use crate::glass::{HOVER_FILL, PRESSED_FILL, RoomSample, hsla, icon_white, layer, paint_bitmap};
use crate::header::Rect;
use crate::icons::{Glyph, icon};
use crate::layout::Frame;
use crate::songs::{Sheet, SongsTable, Stand};
use crate::stack::{MotionStyle, Sprite};
use crate::state::{Key, KeyPress, View};
use crate::text::{BODY_TRACKING, Line, Look, fit_line, full_line};
use crate::wall::{Grid, LENS_HEIGHT, LENS_OVER, Place, Tiles, grouped, labels_that_fit, paint, part_at, songs, stretch_name, variant};

/// How long a new picture takes to fade in over the old one.
const FADE: Duration = Duration::from_millis(180);
/// A press that moves less than this, in logical pixels, is a click.
const DRAG: f32 = 4.0;
/// Covers asked for at once: the library holds 256 with those of the window.
const BATCH: usize = 96;
/// Records whose covers are fetched. Beyond that a record is hardly wider than
/// a pixel, and its colour says as much.
const MOST_COVERS: usize = 2000;
/// While covers come in, the wall is baked anew once half of them are new, and
/// after this long at the latest. A bake for every batch would put the whole
/// picture in the GPU's memory some twenty times for two thousand records.
const STALE: Duration = Duration::from_secs(1);
/// Bytes of covers kept beyond those that show.
const KEPT_BYTES: usize = 48 * 1024 * 1024;
/// How dark it is around what is pointed at.
const AROUND: f32 = 0.62;
/// Beside a label's word, to the edge of what takes a press, and between two.
const LABEL_PAD: f32 = 6.0;
const LABEL_GAP: f32 = 4.0;
/// The bars of the sign for the colours: hue in turns.
const RAINBOW: [f32; 5] = [0.0, 0.09, 0.36, 0.58, 0.8];

/// Between the names of the two ends of a stretch.
const BETWEEN: &str = " – ";

/// What can be done with the covers, while they have nothing else to say.
const HOW: &str = "Drag across the covers to keep a part";

/// What takes the keyboard on the wall, from the left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WallPart {
    Back,
    Colour,
    Size,
    Covers,
}

impl WallPart {
    pub(super) const ALL: [Self; 4] = [Self::Back, Self::Colour, Self::Size, Self::Covers];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pointed {
    Song(usize),
    Part(usize),
}

/// A press on the covers.
#[derive(Clone, Copy, Debug)]
pub(super) struct Sweep {
    /// Where it went down, and the songs there and under the pointer.
    at: (f32, f32),
    from: usize,
    to: usize,
    /// In the lens: how many songs from the left it went down.
    start: f32,
    /// It has moved, and so it is not a click.
    on: bool,
    /// The table that these are rows of.
    rev: u64,
}

impl Sweep {
    pub(super) fn range(&self) -> Range<usize> {
        self.from.min(self.to)..self.from.max(self.to) + 1
    }
}

/// What a picture was baked for: the sort, the covers there were, its size and
/// the slices in it.
pub(super) type PictureKey = (u64, u64, (u32, u32), usize);

pub(super) struct Picture {
    pub(super) key: PictureKey,
    image: Arc<RenderImage>,
    since: Instant,
}

/// A label of a part, ready to paint, and its place from the left.
struct Label {
    part: usize,
    x: f32,
    line: Line,
}

/// What the labels were shaped for: the sort, the theme, the scale, their room.
type LabelSet = (u64, u64, f32, f32);

#[derive(Default)]
pub(super) struct Wall {
    /// Whether it was opened. It shows as a strip where there is no room.
    open: bool,
    pub(super) tiles: Tiles,
    /// Grows when the wall is to be baked with the covers that came in.
    pub(super) tiles_rev: u64,
    /// Covers that came in since then.
    fresh: usize,
    asked: Vec<CoverRequest>,
    failed: HashSet<CoverRequest>,
    /// The covers of the table in its order, and the sort they are of.
    wanted: Option<(u64, Rc<[CoverKey]>)>,
    /// Nothing is missing for this sort, this size and these covers.
    complete: Option<(u64, VariantSize, u64)>,
    pub(super) picture: Option<Picture>,
    /// The one before it, which it fades in over.
    under: Option<Arc<RenderImage>>,
    baking: bool,
    labels: Option<(LabelSet, Rc<[Label]>)>,
    surface: Option<(Ground, f32)>,
    pointed: Option<Pointed>,
    /// The part that the arrows are on.
    walked: Option<usize>,
    pub(super) sweep: Option<Sweep>,
    pub(super) glass: lens::Glass,
    /// Where the table goes back to once its sort is there.
    back: Option<Stand>,
}

/// A place of the wall in the window, with the slices on it.
pub(super) struct Spot {
    table: Arc<SongsTable>,
    art: Rect,
    grid: Grid,
    /// It is the strip, and not the open wall.
    strip: bool,
}

impl Spot {
    pub(super) fn row(&self, x: f32, y: f32, near: bool) -> Option<usize> {
        self.grid.at(x - self.art.x, y - self.art.y, near)
    }

    /// The covers with `by` around them.
    fn reach(&self, by: f32) -> Rect {
        let Rect { x, y, w, h } = self.art;
        Rect { x: x - by, y: y - by, w: w + 2.0 * by, h: h + 2.0 * by }
    }
}

/// Whether the wall is baked again before all of its covers are there: `fresh`
/// of the `there` ones are not on its picture, which is of `old` ago.
pub(super) fn worth_a_bake(fresh: usize, there: usize, old: Option<Duration>) -> bool {
    fresh > 0 && (fresh * 2 >= there || old.is_some_and(|old| old >= STALE))
}

impl PhlowRoot {
    /// The Songs experiment was turned on, or off. Off, the table shows all of
    /// its songs by its headers again, at the place it had before.
    pub(super) fn experiment_changed_songs(&mut self, enabled: bool, _: &mut Window, cx: &mut Context<Self>) {
        self.cancel_sweep(cx);
        if !enabled {
            let stand = self.browse.songs.widen(true);
            self.wall.back = stand.or(self.wall.back.take());
            self.browse.songs.forget_wall();
            let gone = std::mem::take(&mut self.wall);
            self.graveyard.extend(gone.picture.map(|p| p.image).into_iter().chain(gone.under));
            self.graveyard.extend(gone.glass.into_images());
            self.wall.back = gone.back;
        }
        self.sort_songs(cx);
        cx.notify();
    }

    // ------------------------------------------------------------ place

    pub(super) fn wall_place(&self, f: &Frame) -> Option<Place> {
        self.experiment(Experiment::Songs).then(|| Place::over(&Sheet::new(f), self.wall.open)).flatten()
    }

    /// What the wall takes from the top of the table.
    pub(super) fn wall_room(&self, f: &Frame) -> f32 {
        self.wall_place(f).map_or(0.0, |place| place.room())
    }

    fn wall_spot(&self, f: &Frame) -> Option<Spot> {
        let place = self.wall_place(f)?;
        let art = place.art.filter(|_| self.shows_table())?;
        // A table from before the experiment has not been counted.
        let table = self.browse.songs.table().filter(|t| t.records() > 0)?.clone();
        let grid = Grid::new(table.len(), table.records(), art.w, art.h);
        Some(Spot { table, art, grid, strip: place.labels.is_none() })
    }

    pub(super) fn wall_here(&self) -> Option<Spot> {
        let (w, h) = self.last_size;
        self.wall_spot(&self.frame_now(w, h))
    }

    /// Whether `part` is in this window.
    pub(super) fn shows_wall(&self, part: WallPart) -> bool {
        let (w, h) = self.last_size;
        self.wall_rect(part, &self.frame_now(w, h)).is_some()
    }

    /// `part` in window coordinates.
    pub(super) fn wall_rect(&self, part: WallPart, f: &Frame) -> Option<Rect> {
        let place = self.wall_place(f).filter(|_| self.shows_table())?;
        match part {
            WallPart::Back => (!self.browse.songs.kept().is_empty()).then(|| place.button(None)),
            WallPart::Colour => Some(place.button(Some(usize::from(place.opens)))),
            WallPart::Size => place.opens.then(|| place.button(Some(0))),
            WallPart::Covers => place.art,
        }
    }

    /// What the hint of `part` says. The covers say it over themselves.
    pub(super) fn wall_tip(&self, part: WallPart) -> Option<SharedString> {
        let kept = self.browse.songs.kept();
        Some(match part {
            WallPart::Back => match kept.len() {
                0 | 1 => "Back to all songs".into(),
                n => format!("Back to {}", sanitize_caption_line(&kept[n - 2].label)).into(),
            },
            WallPart::Colour if self.browse.songs.by_colour() => "Sort as before".into(),
            WallPart::Colour => "Sort by colour".into(),
            WallPart::Size if self.wall.open => "Smaller covers".into(),
            WallPart::Size => "Larger covers".into(),
            WallPart::Covers => return None,
        })
    }

    // ------------------------------------------------------------ covers

    /// Notes which covers the wall is waiting for. Returns whether they are
    /// others than the library was asked for.
    pub(super) fn wall_demand(&mut self, f: &Frame, scale: f32) -> bool {
        let Some(spot) = self.wall_spot(f) else {
            self.wall.asked.clear();
            return false;
        };
        let rev = spot.table.rev();
        // Sharp enough for the lens too, which shows the same covers larger.
        let size = if spot.strip {
            variant(&Grid { h: LENS_HEIGHT, ..spot.grid }, scale, spot.table.records())
        } else {
            variant(&spot.grid, scale, spot.table.records())
        };
        let wall = &mut self.wall;
        if wall.wanted.as_ref().is_none_or(|(of, _)| *of != rev) {
            let mut seen = HashSet::new();
            let covers = (0..spot.table.len()).filter_map(|row| spot.table.album(row).cover);
            let wanted: Rc<[CoverKey]> = covers.filter(|key| seen.insert(*key)).take(MOST_COVERS).collect();
            wall.wanted = Some((rev, wanted));
            wall.asked.clear();
        }
        let now = Some((rev, size, wall.tiles_rev));
        if !wall.asked.is_empty() || wall.complete == now {
            return false;
        }
        let wanted = wall.wanted.as_ref().map(|(_, wanted)| wanted.clone()).unwrap_or_default();
        // A picture smaller than what was asked for is all there is of it.
        let missing = |key: &CoverKey| match wall.tiles.get(key) {
            Some((side, _)) => *side < size.px(),
            None => true,
        };
        let requests = wanted.iter().filter(|key| missing(key)).map(|key| CoverRequest { key: *key, size });
        wall.asked = requests.filter(|r| !wall.failed.contains(r)).take(BATCH).collect();
        if wall.asked.is_empty() {
            // These were the last.
            wall.tiles_rev += u64::from(std::mem::take(&mut wall.fresh) > 0);
            wall.complete = Some((rev, size, wall.tiles_rev));
        }
        !wall.asked.is_empty()
    }

    /// The covers that the wall waits for.
    pub(super) fn wall_covers(&self) -> &[CoverRequest] {
        &self.wall.asked
    }

    /// A cover arrived, or with none it failed. The wall is baked again when all
    /// that it asked for has been answered, and enough of it is new.
    pub(super) fn wall_cover(&mut self, key: CoverKey, size: VariantSize, image: Option<&Arc<RgbaImage>>) {
        let (wall, request) = (&mut self.wall, CoverRequest { key, size });
        let Some(at) = wall.asked.iter().position(|r| *r == request) else { return };
        wall.asked.swap_remove(at);
        match image {
            Some(image) => {
                wall.tiles.insert(key, (size.px(), image.clone()));
                wall.fresh += 1;
            }
            None => {
                wall.failed.insert(request);
            }
        }
        if wall.asked.is_empty() {
            if worth_a_bake(wall.fresh, wall.tiles.len(), wall.picture.as_ref().map(|p| p.since.elapsed())) {
                wall.fresh = 0;
                wall.tiles_rev += 1;
            }
            let bytes: usize = wall.tiles.values().map(|(_, image)| image.as_raw().len()).sum();
            if bytes > KEPT_BYTES
                && let Some((_, wanted)) = &wall.wanted
            {
                let wanted: HashSet<CoverKey> = wanted.iter().copied().collect();
                wall.tiles.retain(|key, _| wanted.contains(key));
            }
        }
    }

    /// The library has changed: covers that failed may be there now.
    pub(super) fn retry_wall(&mut self) {
        self.wall.failed.clear();
        self.wall.complete = None;
    }

    /// Whether everything on the wall is as it will stay.
    pub(super) fn wall_settled(&self) -> bool {
        self.wall.asked.is_empty() && !self.wall.baking && self.wall.under.is_none()
    }

    /// Ends what has come to its end: the fade of a picture, and the way of the
    /// lens. Returns whether one goes on.
    pub(super) fn advance_wall(&mut self, now: Instant) -> bool {
        self.advance_lens(now) | self.advance_fade(now)
    }

    /// The table went out of sight, and the pointer with it.
    pub(super) fn leave_wall(&mut self) {
        (self.wall.pointed, self.wall.glass.shown) = (None, None);
    }

    fn advance_fade(&mut self, now: Instant) -> bool {
        if self.wall.under.is_none() {
            return false;
        }
        let since = self.wall.picture.as_ref().map(|p| p.since);
        let on = since.is_some_and(|since| now.saturating_duration_since(since) < FADE);
        if !on {
            self.graveyard.extend(self.wall.under.take());
        }
        on
    }

    /// Has the picture baked that this frame should have, one at a time.
    fn bake_wall(&mut self, spot: &Spot, scale: f32, cx: &mut Context<Self>) {
        let pixels = |v: f32| (v * scale).round().max(1.0) as u32;
        let size = (pixels(spot.art.w), pixels(spot.art.h));
        let key: PictureKey = (spot.table.rev(), self.wall.tiles_rev, size, spot.grid.per);
        if self.wall.baking || self.wall.picture.as_ref().is_some_and(|p| p.key == key) {
            return;
        }
        self.wall.baking = true;
        let (table, grid, tiles) = (spot.table.clone(), spot.grid.scaled(scale), self.wall.tiles.clone());
        let task = cx.background_executor().spawn(async move { to_render(paint(&table, &grid, size, &tiles)) });
        cx.spawn(async move |this, cx| {
            let image = task.await;
            let _ = this.update(cx, |this, cx| {
                this.wall.baking = false;
                if !this.experiment(Experiment::Songs) {
                    return;
                }
                this.first_paints += image.bytes();
                let old = this.wall.picture.replace(Picture { key, image, since: Instant::now() });
                this.graveyard.extend(this.wall.under.take());
                // Another size is the same picture, and would only blur.
                let fades = this.motion_style() != MotionStyle::Off && old.as_ref().is_some_and(|p| p.key.2 == size);
                let old = old.map(|p| p.image);
                if fades {
                    this.wall.under = old
                } else {
                    this.graveyard.extend(old)
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ------------------------------------------------------------ narrowing

    /// Keeps the rows of `ranges`, and leaves out the rest.
    fn keep_songs(&mut self, label: &str, ranges: &[Range<usize>], cx: &mut Context<Self>) {
        let scroll = self.songs.scroll.exact();
        if !self.browse.songs.keep(label, ranges, scroll) {
            return;
        }
        (self.wall.pointed, self.wall.back) = (None, None);
        self.wall.walked = self.wall.walked.map(|_| 0);
        self.show_from_selection();
        self.sort_songs(cx);
        cx.notify();
    }

    fn keep_part(&mut self, part: usize, cx: &mut Context<Self>) {
        let table = self.browse.songs.table().cloned();
        if let Some(part) = table.as_ref().and_then(|t| t.parts().get(part)) {
            self.keep_songs(&part.label, &part.ranges, cx);
        }
    }

    /// Takes back the last of what was kept. Returns whether there was any.
    pub(super) fn widen_songs(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(stand) = self.browse.songs.widen(false) else { return false };
        self.wall.back = Some(stand);
        self.wall.pointed = None;
        self.wall.walked = self.wall.walked.map(|_| 0);
        self.sort_songs(cx);
        cx.notify();
        true
    }

    /// The table shows another sort. Where the way back led to it, it has its
    /// place from before again. Returns whether it does.
    pub(super) fn wall_sorted(&mut self, s: &Sheet, cx: &mut Context<Self>) -> bool {
        self.leave_wall();
        self.wall.sweep = None;
        let table = self.browse.songs.table().cloned();
        if table.as_ref().is_some_and(|t| t.is_empty() && t.of() > 0) && !self.browse.songs.kept().is_empty() {
            // All that was kept has gone from the library.
            self.wall.back = self.browse.songs.widen(true);
            self.sort_songs(cx);
            return false;
        }
        if !self.browse.songs.kept().is_empty()
            && self.browse.songs.selected.is_none()
            && let Some(table) = table.as_ref().filter(|t| !t.is_empty())
        {
            // Enter and the Songs tab should both refer to a visible song.
            self.browse.songs.select(table.song(0).id);
        }
        let Some(stand) = self.wall.back.take() else { return false };
        self.place_table(s);
        self.browse.songs.selected = stand.selected.filter(|id| table.is_some_and(|t| t.row(*id).is_some()));
        if self.browse.songs.stands_as(&stand) {
            self.songs.scroll.place(stand.scroll);
        } else {
            self.centre_selection();
        }
        true
    }

    /// Esc: a drag that is under way ends, or else the table widens by a step.
    pub(super) fn escape_wall(&mut self, cx: &mut Context<Self>) -> bool {
        *self.browse.view() == View::Songs && (self.cancel_sweep(cx) || self.widen_songs(cx))
    }

    // ------------------------------------------------------------ input

    /// Lets go of the covers, and keeps nothing.
    pub(super) fn cancel_sweep(&mut self, cx: &mut Context<Self>) -> bool {
        let held = self.wall.sweep.take().is_some();
        if held {
            cx.notify();
        }
        held
    }

    fn press_wall(&mut self, x: f32, y: f32, cx: &mut Context<Self>) {
        let Some(spot) = self.wall_here() else { return };
        self.wall.walked = None;
        let row = self.aim_lens(&spot, x, cx).or_else(|| spot.row(x, y, false));
        let start = self.wall.glass.open().map_or(0.0, |lens| lens.song(x - spot.art.x));
        let rev = spot.table.rev();
        self.wall.sweep = row.map(|row| Sweep { at: (x, y), from: row, to: row, start, on: false, rev });
        cx.notify();
    }

    /// The pointer moved while the covers are held, with its button `down` or not.
    fn sweep_to(&mut self, x: f32, y: f32, down: bool, cx: &mut Context<Self>) {
        let Some(mut sweep) = self.wall.sweep else { return };
        let spot = self.wall_here().filter(|s| down && s.table.rev() == sweep.rev);
        let on = sweep.on || (x - sweep.at.0).hypot(y - sweep.at.1) >= DRAG;
        let ends = spot.and_then(|s| match self.sweep_lens(&s, sweep.start, x, cx) {
            // Until it is a drag it is the song where it went down.
            Some(kept) => Some(if on { (kept.start, kept.end - 1) } else { (sweep.from, sweep.to) }),
            None => Some((sweep.from, s.row(x, y, true)?)),
        });
        let Some((from, to)) = ends else {
            // The release went somewhere else, or the songs are others now.
            self.cancel_sweep(cx);
            return;
        };
        if (from, to, on) != (sweep.from, sweep.to, sweep.on) {
            (sweep.from, sweep.to, sweep.on) = (from, to, on);
            self.wall.sweep = Some(sweep);
            cx.notify();
        }
    }

    fn release_wall(&mut self, x: f32, y: f32, cx: &mut Context<Self>) {
        let Some(sweep) = self.wall.sweep.take() else { return };
        cx.notify();
        if !self.wall_here().is_some_and(|spot| spot.reach(LENS_OVER).contains(x, y)) {
            // It was only held open.
            self.point_at_wall(None, cx);
            self.close_lens(cx);
        }
        let Some(table) = self.browse.songs.table().filter(|t| t.rev() == sweep.rev).cloned() else { return };
        if sweep.on {
            let range = sweep.range();
            let name = self.swept_name(&table, &range);
            self.keep_songs(&name, &[range], cx);
        } else {
            self.browse.songs.select(table.song(sweep.from).id);
            self.glide_to_selection();
        }
    }

    fn point_at_wall(&mut self, pointed: Option<Pointed>, cx: &mut Context<Self>) {
        if self.wall.pointed != pointed {
            self.wall.pointed = pointed;
            cx.notify();
        }
    }

    /// A key while the covers have the keyboard: the arrows go from part to
    /// part, and Enter keeps one. Returns whether it was one of these.
    pub(super) fn wall_key(&mut self, press: KeyPress, cx: &mut Context<Self>) -> bool {
        let Some(table) = self.browse.songs.table().cloned() else { return false };
        let (parts, last) = (table.parts(), table.parts().len().saturating_sub(1));
        if !matches!(press.key, Key::Left | Key::Right | Key::Home | Key::End | Key::Enter) {
            return false;
        }
        if parts.is_empty() {
            return true;
        }
        let at = self.wall_walked(&table).unwrap_or(0);
        match press.key {
            Key::Enter if press.repeat => {}
            Key::Enter => {
                return {
                    self.keep_part(at, cx);
                    true
                };
            }
            Key::Left => self.wall.walked = Some(at.saturating_sub(1)),
            Key::Right => self.wall.walked = Some((at + 1).min(last)),
            Key::Home => self.wall.walked = Some(0),
            _ => self.wall.walked = Some(last),
        }
        self.wall.pointed = None;
        self.close_lens(cx);
        cx.notify();
        true
    }

    /// The part that the arrows are on: at first the one that the table shows.
    fn wall_walked(&self, table: &SongsTable) -> Option<usize> {
        let at = self.wall.walked.filter(|at| *at < table.parts().len());
        at.or_else(|| part_at(table.parts(), self.browse.songs.first.min(table.len().checked_sub(1)?)))
    }

    fn use_wall(&mut self, part: WallPart, cx: &mut Context<Self>) {
        match part {
            WallPart::Back => {
                self.widen_songs(cx);
            }
            WallPart::Colour => {
                self.wall.back = None;
                self.browse.songs.turn_colour();
                self.show_from_selection();
                self.sort_songs(cx);
            }
            WallPart::Size => {
                let shown = self.selection_shows();
                self.wall.open = !self.wall.open;
                if shown {
                    self.reveal_selection();
                }
            }
            WallPart::Covers => {}
        }
        cx.notify();
    }

    // ------------------------------------------------------------ drawing

    fn wall_look(&self, f: &Frame) -> (Look, Look) {
        let set = self.theme.type_scale.set(self.compact(f));
        let look = |weight: f32| Look {
            family: SharedString::from(self.theme.fonts.body.clone()),
            weight,
            size: set.player_subtitle.size,
            line: set.player_subtitle.line,
            tracking: BODY_TRACKING,
        };
        (look(600.0), look(set.artist_line.weight as f32))
    }

    /// What a drag over `range` keeps, while it is held and afterwards.
    fn swept_name(&self, table: &SongsTable, range: &Range<usize>) -> String {
        let songs = &self.browse.songs;
        stretch_name(table, &songs.keys, songs.by_colour(), range)
    }

    /// What the wall says over the covers: the part that is meant, or the songs
    /// there are, and more about it.
    pub(super) fn wall_words(&self, table: &SongsTable, walked: Option<usize>) -> (String, String) {
        let count = |n: usize| format!("{} of {}", grouped(n), songs(table.len()));
        if let Some(sweep) = self.wall.sweep.filter(|s| s.on && s.rev == table.rev()) {
            let range = sweep.range();
            return (songs(range.len()), self.swept_name(table, &range));
        }
        let part = |i: usize| table.parts().get(i).map(|p| (p.label.to_string(), count(p.count)));
        let says = match self.wall.pointed {
            Some(Pointed::Song(row)) if row < table.len() => {
                let song = table.song(row);
                Some((song.title.to_string(), format!("{}, {}", song.artist, table.album(row).title)))
            }
            Some(Pointed::Part(i)) => part(i),
            _ => walked.and_then(part),
        };
        says.unwrap_or_else(|| {
            let kept: Vec<&str> = self.browse.songs.kept().iter().map(|k| &*k.label).collect();
            if kept.is_empty() {
                (songs(table.len()), HOW.into())
            } else {
                (kept.join(" · "), format!("{} of {}", grouped(table.len()), songs(table.of())))
            }
        })
    }

    /// The labels under the covers, as many as there is room for.
    fn wall_labels(&mut self, table: &SongsTable, f: &Frame, scale: f32, room: f32, window: &Window) -> Rc<[Label]> {
        let set = (table.rev(), self.theme_rev, scale, room);
        if let Some((of, labels)) = &self.wall.labels
            && *of == set
        {
            return labels.clone();
        }
        let look = self.wall_look(f).1;
        let parts = table.parts();
        // Of a great many names only those with the most songs have a chance.
        let mut shaped: Vec<usize> = (0..parts.len()).collect();
        shaped.sort_by_key(|i| std::cmp::Reverse(parts[*i].count));
        shaped.truncate(120);
        shaped.sort_unstable();
        let lines: Vec<Line> =
            shaped.iter().map(|i| full_line(&sanitize_caption_line(&parts[*i].label), &look, window)).collect();
        let widths: Vec<f32> = lines.iter().map(|line| line.width() + 2.0 * LABEL_PAD).collect();
        let counts: Vec<usize> = shaped.iter().map(|i| parts[*i].count).collect();
        // Their words begin where the covers do.
        let mut x = -LABEL_PAD;
        let fit = labels_that_fit(&widths, &counts, LABEL_GAP, room + 2.0 * LABEL_PAD);
        let labels: Rc<[Label]> = fit
            .into_iter()
            .map(|i| {
                let label = Label { part: shaped[i], x, line: lines[i].clone() };
                x += widths[i] + LABEL_GAP;
                label
            })
            .collect();
        self.wall.labels = Some((set, labels.clone()));
        labels
    }

    /// The wall for this frame, over the table.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn wall_elements(
        &mut self,
        table: &Arc<SongsTable>,
        f: &Frame,
        scale: f32,
        room: &RoomSample,
        held: &[RoomField],
        tokens: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(place) = self.wall_place(f) else { return Vec::new() };
        let ground = self.raised_ground(place.panel, f, room, held, tokens, self.wall.surface);
        self.wall.surface = Some(ground);
        let mut out = vec![self.raised_surface("songs-wall", place.panel, ground.1, tokens).into_any_element()];

        let covers = self.handle(Tip::Wall(WallPart::Covers));
        let ringed = covers.is_focused(window) && self.by_keyboard(window);
        let walked = if ringed { self.wall_walked(table) } else { None };
        let (strong, quiet) = self.wall_words(table, walked);
        let says: SharedString = if quiet.is_empty() { strong.clone() } else { format!("{strong}, {quiet}") }.into();
        out.push(self.wall_head(&place, f, &strong, &quiet, &says, tokens, window));
        for part in [WallPart::Back, WallPart::Colour, WallPart::Size] {
            out.extend(self.wall_button(part, f, tokens, window, cx));
        }
        let Some(spot) = self.wall_spot(f) else { return out };
        self.bake_wall(&spot, scale, cx);
        let lens = self.lens_elements(&spot, tokens, cx);
        // The lens is taller than the strip, and the ends are hit from beyond them.
        let over = self.wall.glass.fits(&spot).map_or(0.0, |_| LENS_OVER);
        out.push(self.wall_art(&spot, over, lens, says, walked, ringed, tokens, cx));
        if let Some(row) = place.labels {
            let labels = self.wall_labels(table, f, scale, row.w, window);
            let lit = match self.wall.pointed {
                Some(Pointed::Part(i)) => Some(i),
                _ => walked,
            };
            out.extend(labels.iter().map(|label| wall_label(label, table, row, lit == Some(label.part), tokens, cx)));
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn wall_head(
        &self,
        place: &Place,
        f: &Frame,
        strong: &str,
        quiet: &str,
        says: &SharedString,
        tokens: &Tokens,
        window: &Window,
    ) -> AnyElement {
        let edge = |part: WallPart| self.wall_rect(part, f);
        let left = edge(WallPart::Back).map_or(place.panel.x + 14.0, |r| r.x + r.w + 6.0);
        let right = edge(WallPart::Colour).map_or(place.panel.x + place.panel.w, |r| r.x) - 12.0;
        let (heavy, light) = self.wall_look(f);
        let all = (right - left).max(0.0);
        let quiet_line = sanitize_caption_line(quiet);
        // What is short beside a long name keeps its place, as the count does.
        let short = full_line(&quiet_line, &light, window).width() + 10.0;
        let least = if quiet != HOW && short <= all / 2.0 { short } else { 0.0 };
        let first = fit_ends(&sanitize_caption_line(strong), &heavy, all - least, window);
        // It may be cut to a hair less than its room.
        let rest = (all - first.width() - 10.0).max(least - 10.0);
        let second = (!quiet.is_empty() && (rest > 40.0 || least > 0.0)).then(|| fit_ends(&quiet_line, &light, rest, window));
        // Half an instruction is none.
        let second = second.filter(|line| quiet != HOW || !line.cut);
        let colours = (hsla(tokens.text_primary), hsla(tokens.text_secondary));
        div()
            .id("wall-words")
            .absolute()
            .left(px(left))
            .top(px(place.panel.y))
            .w(px(all))
            .h(px(crate::wall::HEAD))
            .role(Role::Status)
            .aria_label(says.clone())
            .child(layer_with_app(move |b, window, cx| {
                let paint = |line: &Line, x: f32, colour: Hsla, window: &mut Window, cx: &mut App| {
                    let at = point(b.left() + px(x), b.center().y - px(line.height() / 2.0));
                    line.paint(window.pixel_snap_point(at), colour, window, cx);
                };
                paint(&first, 0.0, colours.0, window, cx);
                if let Some(second) = &second {
                    paint(second, first.width() + 10.0, colours.1, window, cx);
                }
            }))
            .into_any_element()
    }

    fn wall_button(
        &self,
        part: WallPart,
        f: &Frame,
        tokens: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (rect, tip) = (self.wall_rect(part, f)?, Tip::Wall(part));
        let (handle, over) = (self.handle(tip), self.hovered == Some(tip));
        let pressed = part == WallPart::Colour && self.browse.songs.by_colour();
        let ink = icon_white(true, pressed, over);
        let r = self.theme.radii.row;
        let (id, sign) = match part {
            WallPart::Back => ("wall-back", icon(Glyph::Back, 18.0, white(ink)).into_any_element()),
            WallPart::Size if self.wall.open => {
                ("wall-size", icon(Glyph::Ascending, 18.0, white(ink)).into_any_element())
            }
            WallPart::Size => ("wall-size", icon(Glyph::Descending, 18.0, white(ink)).into_any_element()),
            _ => ("wall-colour", rainbow(ink)),
        };
        let mut button = div()
            .id(id)
            .absolute()
            .left(px(rect.x))
            .top(px(rect.y))
            .w(px(rect.w))
            .h(px(rect.h))
            .rounded(px(r))
            .flex()
            .items_center()
            .justify_center()
            .cursor(CursorStyle::PointingHand)
            .track_focus(&handle)
            .role(Role::Button)
            .accessibility_id(id)
            .aria_label(self.wall_tip(part).unwrap_or_default())
            .on_hover(cx.listener(move |this, over: &bool, _, cx| this.hover_tip(tip, *over, cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.hints.pointer_down();
                    this.keep_keyboard(window, cx);
                }),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.use_wall(part, cx)))
            .child(sign);
        button = match (part, pressed) {
            (_, true) => button.aria_toggled(Toggled::True).bg(white(PRESSED_FILL.0)).shadow(pressed_shadows()),
            (WallPart::Colour, _) => button.aria_toggled(Toggled::False).hover(|s| s.bg(white(HOVER_FILL))),
            _ => button.hover(|s| s.bg(white(HOVER_FILL))),
        };
        if handle.is_focused(window) && self.by_keyboard(window) {
            button = button.children(inner_rings(r, hsla(tokens.focus_ring)));
        }
        Some(button.into_any_element())
    }

    /// The covers, what is meant on them, and what the table shows of them. They
    /// take the pointer from `over` around them, and `lens` lies on them.
    #[allow(clippy::too_many_arguments)]
    fn wall_art(
        &self,
        spot: &Spot,
        over: f32,
        lens: Vec<AnyElement>,
        says: SharedString,
        walked: Option<usize>,
        ringed: bool,
        tokens: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Spot { table, art, grid, .. } = spot;
        let (art, grid, n) = (*art, *grid, table.len());
        let now = Instant::now();
        let picture = self.wall.picture.as_ref();
        let shown = match (&self.wall.under, picture) {
            (Some(_), Some(p)) => (now.saturating_duration_since(p.since).as_secs_f32() / FADE.as_secs_f32()).min(1.0),
            _ => 1.0,
        };
        let sprite = |image: &Arc<RenderImage>, alpha: f32| {
            let image = image.clone();
            div()
                .absolute()
                .size_full()
                .opacity(alpha)
                .child(layer(move |window, b| paint_bitmap(window, b, b, Corners::default(), &image)))
        };
        let under = self.wall.under.as_ref().map(|image| sprite(image, 1.0 - shown * shown * shown));
        let top = picture.map(|p| sprite(&p.image, shown));

        // ---- the marks
        let sweep = self.wall.sweep.filter(|s| s.on && s.rev == table.rev()).map(|s| vec![s.range()]);
        let part = match self.wall.pointed {
            Some(Pointed::Part(i)) => Some(i),
            _ => walked,
        };
        let lit = sweep.or_else(|| table.parts().get(part?).map(|p| p.ranges.clone()));
        let dark: Vec<Rect> = lit.iter().flat_map(|lit| others(lit, n)).flat_map(|r| grid.pieces(&r)).collect();
        let first = self.browse.songs.first.min(n);
        let seen = first..(first + self.browse.songs.page + 1).min(n);
        let seen = if seen.len() < n { grid.pieces(&seen) } else { Vec::new() };
        let slice = |row: usize| {
            let at = grid.slice(row);
            let w = at.w.max(5.0);
            Rect { x: (at.x + (at.w - w) / 2.0).clamp(0.0, (art.w - w).max(0.0)), w, ..at }
        };
        let pointed = match self.wall.pointed {
            Some(Pointed::Song(row)) if row < n && lit.is_none() && !self.lens_shows() => Some(slice(row)),
            _ => None,
        };
        let playing = self.playing.and_then(|id| table.row(id)).map(slice);
        let playing_ink = hsla(tokens.playing);
        let marks = layer(move |window, b| {
            let at = |r: Rect| Bounds {
                origin: window.pixel_snap_point(point(b.left() + px(r.x), b.top() + px(r.y))),
                size: size(px(r.w), px(r.h)),
            };
            let line = |r: Rect| Rect { y: r.y + r.h + 1.0, h: 2.0, w: r.w.max(3.0), ..r };
            let mut quads: Vec<(Bounds<Pixels>, Hsla)> =
                dark.iter().map(|r| (at(*r), gpui::black().opacity(AROUND))).collect();
            quads.extend(seen.iter().map(|r| (at(line(*r)), white(0.62))));
            quads.extend(playing.map(|r| (at(line(r)), playing_ink)));
            if let Some(r) = pointed {
                let edges = |by: f32| Rect { x: r.x - by, y: r.y - by, w: r.w + 2.0 * by, h: r.h + 2.0 * by };
                for (by, colour) in [(2.0, gpui::black().opacity(0.7)), (1.0, light(1.0))] {
                    let Rect { x, y, w, h } = edges(by);
                    let sides = [
                        Rect { x, y, w, h: 1.0 },
                        Rect { x, y: y + h - 1.0, w, h: 1.0 },
                        Rect { x, y, w: 1.0, h },
                        Rect { x: x + w - 1.0, y, w: 1.0, h },
                    ];
                    quads.extend(sides.map(|side| (at(side), colour)));
                }
            }
            for (bounds, colour) in quads {
                window.paint_quad(fill(bounds, colour));
            }
        });

        let view = cx.entity();
        let handle = self.handle(Tip::Wall(WallPart::Covers));
        let around = spot.reach(over);
        let covers = div()
            .absolute()
            .left(px(over))
            .top(px(over))
            .w(px(art.w))
            .h(px(art.h))
            .children(under)
            .children(top)
            .child(marks)
            .children(lens)
            .children(ringed.then(|| inner_rings(0.0, hsla(tokens.focus_ring))).into_iter().flatten());
        div()
            .id("wall-covers")
            .debug_selector(|| "wall-covers".into())
            .absolute()
            .left(px(around.x))
            .top(px(around.y))
            .w(px(around.w))
            .h(px(around.h))
            .cursor(CursorStyle::Crosshair)
            .track_focus(&handle)
            .role(Role::Group)
            .accessibility_id("wall-covers")
            .aria_label(format!("Covers of the songs. {says}"))
            .aria_keyshortcuts("ArrowLeft ArrowRight Home End Enter")
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                if this.wall.sweep.is_none() {
                    this.point_over_wall(e.position.x.into(), e.position.y.into(), cx);
                }
            }))
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                // While they are held the pointer may go anywhere.
                if !over && this.wall.sweep.is_none() {
                    this.point_at_wall(None, cx);
                    this.close_lens(cx);
                }
            }))
            .on_scroll(cx.listener(|this, e: &ScrollEvent, _, cx| this.songs_scroll(e, cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, window, cx| {
                    this.hints.pointer_down();
                    this.keep_keyboard(window, cx);
                    this.press_wall(e.position.x.into(), e.position.y.into(), cx);
                }),
            )
            .child(covers)
            .child(
                // Moves and releases count wherever the pointer is.
                canvas(
                    |_, _, _| {},
                    move |_, _, window, _| {
                        let moved = view.clone();
                        window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                            if phase == DispatchPhase::Capture {
                                let down = e.pressed_button == Some(MouseButton::Left);
                                moved.update(cx, |this, cx| {
                                    this.sweep_to(e.position.x.into(), e.position.y.into(), down, cx);
                                });
                            }
                        });
                        window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                            if phase == DispatchPhase::Capture && e.button == MouseButton::Left {
                                view.update(cx, |this, cx| {
                                    this.release_wall(e.position.x.into(), e.position.y.into(), cx);
                                });
                            }
                        });
                    },
                )
                .absolute()
                .size_0(),
            )
            .into_any_element()
    }
}

/// Shapes `text` to fit `room`. Of a stretch from one name to another both are cut,
/// so that where it ends can still be read.
fn fit_ends(text: &str, look: &Look, room: f32, window: &Window) -> Line {
    let line = fit_line(text, look, room, window);
    let Some((from, to)) = text.split_once(BETWEEN).filter(|_| line.cut) else { return line };
    let width = |text: &str| full_line(text, look, window).width();
    let room_for_names = room - width(BETWEEN);
    let half = room_for_names / 2.0;
    let share = |own: &str, other: &str| {
        let room = half.max(room_for_names - width(other));
        fit_line(own, look, room, window).says(own).to_string()
    };
    fit_line(&format!("{}{BETWEEN}{}", share(from, to), share(to, from)), look, room, window)
}

/// The rows of `n` that are not in `ranges`, which are in order.
fn others(ranges: &[Range<usize>], n: usize) -> Vec<Range<usize>> {
    let mut from = 0;
    let mut out = Vec::with_capacity(ranges.len() + 1);
    for r in ranges {
        out.push(from..r.start);
        from = r.end;
    }
    out.push(from..n);
    out.retain(|r| !r.is_empty());
    out
}

/// The sign for the colours of the covers: slices in the order of the rainbow.
fn rainbow(ink: f32) -> AnyElement {
    let bars = RAINBOW.map(|hue| div().w(px(3.0)).h(px(16.0)).bg(gpui::hsla(hue, 0.72, 0.62, ink)));
    div().flex().gap(px(1.0)).children(bars).into_any_element()
}

fn wall_label(
    label: &Label,
    table: &SongsTable,
    row: Rect,
    lit: bool,
    tokens: &Tokens,
    cx: &mut Context<PhlowRoot>,
) -> AnyElement {
    let (part, line) = (label.part, label.line.clone());
    let about = &table.parts()[part];
    let colour = if lit { hsla(tokens.text_primary) } else { hsla(tokens.text_secondary) };
    div()
        .id(("wall-label", part))
        .absolute()
        .left(px(row.x + label.x))
        .top(px(row.y + 2.0))
        .w(px(line.width() + 2.0 * LABEL_PAD))
        .h(px(row.h - 6.0))
        .rounded(px(if flat::on() { 2.0 } else { 6.0 }))
        .cursor(CursorStyle::PointingHand)
        .role(Role::Button)
        .aria_label(format!("Keep {}, {}", about.label, songs(about.count)))
        .hover(|s| s.bg(white(HOVER_FILL)))
        .on_hover(cx.listener(move |this, over: &bool, _, cx| {
            let here = Some(Pointed::Part(part));
            if *over {
                this.point_at_wall(here, cx);
            } else if this.wall.pointed == here {
                this.point_at_wall(None, cx);
            }
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| {
                this.hints.pointer_down();
                this.keep_keyboard(window, cx);
            }),
        )
        .on_click(cx.listener(move |this, _, _, cx| this.keep_part(part, cx)))
        .child(layer_with_app(move |b, window, cx| {
            let at = point(b.left() + px(LABEL_PAD), b.center().y - px(line.height() / 2.0));
            line.paint(window.pixel_snap_point(at), colour, window, cx);
        }))
        .into_any_element()
}
