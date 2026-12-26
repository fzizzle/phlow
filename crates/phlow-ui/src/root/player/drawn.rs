//! The drawn playbar in the window: the cover of the song that plays, and the song beside it
//! as separate lines, in the colours of its record as far as it has got. There is no panel.
//! It keeps its colours whatever record is being looked at.
//!
//! How tall each line is and its colour are worked out once per song on a worker, with
//! pictures of all lines at rest: a wide window has near a thousand, and most frames move
//! none of them. Only a pull, a touch or new lines place each one that is on screen.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, BorderStyle, Bounds, ContentMask, Context, CursorStyle, Edges, FontWeight, Hsla, InteractiveElement,
    IntoElement, MouseMoveEvent, ParentElement, PathBuilder, Pixels, Point, RenderImage, ScrollDelta, ScrollEvent, Stateful, Styled,
    Task, Window, div, fill, linear_color_stop, linear_gradient, point, px, quad, size,
};
use phlow_audio::{Loudness, QueueKey, RowsBuilder, SongRows};
use phlow_library::{CoverKey, Snapshot, TrackId};
use phlow_theme::{Rgba, Tokens};

use super::{Ending, Part, RailFace};
use crate::art::{from_render, to_render};
use crate::glass::{RoomSample, SCRIM, hsla, layer, paint_bitmap, words_shade};
use crate::header::Rect;
use crate::layout::{Frame, SizeClass, frame_apart, size_class};
use crate::player::{Parts, band, band_parts, parts, rail_level};
use crate::ribbon::{
    DIMMEST, FINER, Grid, LIGHTS, LOW, Lie, POINTS, Place, Pull, REST, art, colors, foot, heights, lights, pictures, place, quiet, time,
};
use crate::flat::{self, bubble, lifted};
use crate::root::header_button::paint_inner_rings;
use crate::root::{Experiment, MISSING_ART, PhlowRoot, RoomField, Tip, hex, shadow, white};
use crate::stack::Sprite;
use crate::text::{Look, fit_figures};
use crate::tooltip::even_digits;

/// How long the colours of one record take to become those of the next, and the lines to grow
/// to their heights.
const TURN: Duration = Duration::from_millis(300);
const GROW: Duration = Duration::from_millis(180);
/// A place this many pixels from where the song should be by now was jumped to.
const JUMP: f32 = 12.0;
/// Measuring works this long and then rests as long.
const WORK: Duration = Duration::from_millis(5);
const PAUSE: Duration = Duration::from_millis(7);
/// About 2 MiB of samples at 16 KiB per song. Failed reads count too.
const KEEP_LEVELS: usize = 128;
/// Songs whose rows are kept, at about 150 KB for each four minutes.
const KEEP_ROWS: usize = 6;
/// Percent of volume for one notch of a wheel, and pixels of a trackpad for one percent.
const NOTCH: f32 = 4.0;
const PIXELS: f32 = 5.0;
/// Size of what is said over a held ribbon, and how far it stays from the hand.
const HELD: (f32, f32) = (150.0, 58.0);
const CLEAR_OF_HAND: f32 = 26.0;
/// What the hint of the drawn song says.
pub(super) const FINER_HINT: &str = "Drag up for finer seeking";
/// Height of what the pointer over the song is told, and how far it stays over the words. It is
/// as wide as what a hand is told, which takes its place.
const POINTED: f32 = 40.0;
const CLEAR_OF_WORDS: f32 = 4.0;
/// What a band has over the cover in it, or over what lies under the buttons.
const FLOOR_CLEAR: f32 = 8.0;
/// How much higher lists and pages end over the bar of a compact window, and its band begins:
/// the cover in it is as far from them as from the side of the window.
const APART: f32 = 8.0;
/// How much further from the bar the letters of a compact window stand in flat: there its band
/// has an edge, and the line under a letter would stick to it.
const LETTERS_CLEAR: f32 = 8.0;

/// What the lines are of: another one of these comes in slowly.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Of {
    cover: Option<CoverKey>,
    tone: [u8; 3],
    /// The song, once its loudness is known.
    track: Option<TrackId>,
}

/// What the lines are made for.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Made {
    of: Of,
    grid: Grid,
    /// In flat, the ground that they have to be seen on, and its ink.
    flat: Option<(Rgba, Rgba)>,
    /// Height of the pictures in device pixels. None are made while the window is being
    /// resized.
    groove: Option<u32>,
}

/// All lines at rest, in pieces: as if all had played, and as if none had.
#[derive(Clone)]
struct Piece {
    played: Arc<RenderImage>,
    rest: Arc<RenderImage>,
}

/// The lines of a song, in the order of their [`Grid`].
#[derive(Clone)]
struct Lines {
    made: Made,
    /// The loudness that they show is that of a file that was replaced.
    stale: bool,
    /// The cover as they took their colours from it.
    art: Arc<image::RgbaImage>,
    heights: Arc<[f32]>,
    colors: Arc<[Hsla]>,
    lights: [[f32; 3]; LIGHTS],
    pieces: Vec<Piece>,
}

impl Lines {
    /// Its pictures, which it lets go of.
    fn clear(&mut self) -> impl Iterator<Item = Arc<RenderImage>> + use<> {
        std::mem::take(&mut self.pieces).into_iter().flat_map(|p| [p.played, p.rest])
    }

    /// How high the line at `t` is, and its colour. While the window is being resized these
    /// may still be the lines of another width.
    fn at(&self, t: f64) -> (f32, Hsla) {
        let i = self.made.grid.index(t).min(self.heights.len() - 1);
        (self.heights[i], self.colors[i])
    }
}

/// What a line to come is painted with: over glass, or on a ground of one colour with its ink.
fn rest_ink(flat: Option<(Rgba, Rgba)>) -> Rgba {
    flat.map_or(Rgba::white(REST), |(ground, ink)| ink.with_alpha(quiet(ink, ground)))
}

fn between(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// The colour that is `t` of the way from one to another.
fn blend(a: Hsla, b: Hsla, t: f32) -> Hsla {
    let (a, b) = (gpui::Rgba::from(a), gpui::Rgba::from(b));
    let mix = |a, b| between(a, b, t);
    gpui::Rgba { r: mix(a.r, b.r), g: mix(a.g, b.g), b: mix(a.b, b.b), a: mix(a.a, b.a) }.into()
}

/// Everything of the ribbon that lasts from frame to frame.
#[derive(Default)]
pub(super) struct Ribbon {
    pull: Option<Pull>,
    pulse: Option<Instant>,
    /// The pointer over the ribbon, while it does not hold it.
    aim: Option<f32>,
    zoom: Ease,
    near: Ease,
    /// How far the end of the colour still is from where it belongs, in pixels.
    off: f32,
    /// How far the lines are from where they lie at rest, after a fine pull.
    slip: f32,
    /// Where it belonged in the last frame, for which song and length, and when.
    last: Option<(Option<QueueKey>, f32, f32, Instant)>,
    lines: Option<Lines>,
    /// Since when these lines come in, and those before them if there were any.
    before: Option<(Option<Lines>, Instant)>,
    making: Option<Made>,
    loud: Measurements,
    /// Reuse recent envelopes for repeat plays. Trim on insertion, never
    /// on the per-frame read path. Invalidate extras on snapshot change.
    envelopes: HashMap<TrackId, Arc<[f32]>>,
    rows: Rows,
    /// The song that is being measured, and whether that makes its rows.
    measuring: Option<(TrackId, bool, Task<()>)>,
    /// The playing song, if another file has taken the place of the one that is heard. What was
    /// measured of it goes when it is over.
    replaced: Option<TrackId>,
    /// Part of a percent that a wheel has turned.
    turned: f32,
}

impl Ribbon {
    /// Forgets what was measured of other songs than those to `keep`.
    fn retain(&mut self, keep: impl Fn(TrackId) -> bool) {
        self.loud.retain(&keep);
        self.envelopes.retain(|id, _| keep(*id));
        self.rows.retain(&keep);
        self.making.take_if(|made| made.of.track.is_some_and(|id| !keep(id)));
        if let Some(lines) = &mut self.lines {
            lines.stale |= lines.made.of.track.is_some_and(|id| !keep(id));
        }
    }
}

/// One pass over the recording supplies both the ribbon and the artwork.
pub(in crate::root) struct Measurement {
    levels: Arc<[f32]>,
    envelope: Arc<[f32]>,
}

impl Measurement {
    pub(in crate::root) fn new(song: Loudness) -> Option<Self> {
        let levels = song.levels(POINTS);
        (!levels.is_empty()).then(|| Self { levels: levels.into(), envelope: song.into_envelope().into() })
    }
}

/// Evict in measurement order so looking up a song on every frame is read-only.
#[derive(Default)]
struct Measurements {
    levels: HashMap<TrackId, Option<Arc<[f32]>>>,
    order: VecDeque<TrackId>,
}

impl Measurements {
    fn remember(&mut self, track: TrackId, levels: Option<Arc<[f32]>>, playing: Option<TrackId>) {
        if self.levels.insert(track, levels).is_some() {
            self.order.retain(|t| *t != track);
        }
        self.order.push_back(track);
        if self.order.len() > KEEP_LEVELS {
            // Measuring the next song must never evict the one still playing.
            let oldest = usize::from(self.order.front().copied() == playing);
            if let Some(old) = self.order.remove(oldest) {
                self.levels.remove(&old);
            }
        }
    }

    fn retain(&mut self, keep: impl Fn(TrackId) -> bool) {
        self.levels.retain(|t, _| keep(*t));
        self.order.retain(|t| self.levels.contains_key(t));
    }
}

/// The rows of the last few songs, the newest last. None: they could not be measured.
#[derive(Default)]
struct Rows(VecDeque<(TrackId, Option<Arc<SongRows>>)>);

impl Rows {
    fn get(&self, track: TrackId) -> Option<&Option<Arc<SongRows>>> {
        self.0.iter().find(|(t, _)| *t == track).map(|(_, rows)| rows)
    }

    fn remember(&mut self, track: TrackId, rows: Option<Arc<SongRows>>, playing: Option<TrackId>) {
        self.0.retain(|(t, _)| *t != track);
        self.0.push_back((track, rows));
        if self.0.len() > KEEP_ROWS
            && let Some(oldest) = self.0.iter().position(|(t, _)| Some(*t) != playing)
        {
            self.0.remove(oldest);
        }
    }

    fn retain(&mut self, keep: impl Fn(TrackId) -> bool) {
        self.0.retain(|(t, _)| keep(*t));
    }
}

#[test]
fn ribbon_measurements_are_bounded_and_keep_the_playing_song() {
    let mut m = Measurements::default();
    let playing = TrackId(0);
    m.remember(playing, Some(Arc::from([0.75])), None);
    for i in 1..=KEEP_LEVELS as i64 * 2 {
        m.remember(TrackId(i), None, Some(playing));
    }
    assert_eq!(m.levels.len(), KEEP_LEVELS);
    assert_eq!(m.levels[&playing].as_deref(), Some([0.75].as_slice()));
    assert!(!m.levels.contains_key(&TrackId(1)));
    let last = TrackId(KEEP_LEVELS as i64 * 2);
    m.remember(last, Some(Arc::from([0.5])), Some(playing));
    assert_eq!(m.order.len(), KEEP_LEVELS);
    m.retain(|t| t == last);
    assert_eq!(m.order, [last]);
    assert_eq!(m.levels.len(), 1);
    assert_eq!(m.levels[&last].as_deref(), Some([0.5].as_slice()));
}

#[test]
fn rows_of_six_songs_are_kept() {
    let mut rows = Rows::default();
    let playing = TrackId(0);
    for i in 0..20 {
        rows.remember(TrackId(i), None, Some(playing));
    }
    assert_eq!(rows.0.iter().map(|(t, _)| t.0).collect::<Vec<_>>(), [0, 15, 16, 17, 18, 19]);
    rows.remember(TrackId(16), None, Some(playing));
    assert_eq!(rows.0.len(), KEEP_ROWS, "a song is there once");
    rows.retain(|t| t == playing);
    assert!(rows.get(playing).is_some() && rows.get(TrackId(19)).is_none());
}

/// A number that follows another. It starts where it is first sent.
#[derive(Clone, Copy, Debug, Default)]
struct Ease(Option<f32>);

/// One touch when play or pause takes effect. It runs outwards from the needle through the
/// lines, and moves neither the playhead nor the time under the pointer.
const PULSE: Duration = Duration::from_millis(460);
/// How far it gets, and how far it reaches from there.
const REACH: f32 = 220.0;
const CREST: f32 = 48.0;

impl super::Player {
    pub(in crate::root) fn reset_pulse(&mut self) {
        self.ribbon.pulse = None;
    }

    pub(super) fn pulse(&mut self, now: Instant) {
        self.ribbon.pulse = Some(now);
    }
}

impl Ease {
    fn at(self) -> f32 {
        self.0.unwrap_or_default()
    }

    /// `by` is how much of the way is left after this frame. Returns whether it goes on.
    fn go(&mut self, to: f32, by: f32) -> bool {
        let at = self.0.map_or(to, |at| to + (at - to) * by);
        let there = (at - to).abs() < 0.002;
        self.0 = Some(if there { to } else { at });
        !there
    }
}

impl Ribbon {
    pub(super) fn drop_pull(&mut self) {
        self.pull = None;
    }

    /// The next frame starts at the place it finds, and does not come from the last one.
    pub(super) fn forget_place(&mut self) {
        self.last = None;
    }

    /// Where in the window the pointer over the song is.
    pub(super) fn aim(&self) -> Option<f32> {
        self.aim
    }

    /// Whether it shows what it is going to show.
    pub(super) fn settled(&self) -> bool {
        self.making.is_none() && self.before.is_none()
    }
}

#[cfg(test)]
impl super::Player {
    /// The cover, the tone and the song that the lines are made of.
    pub(in crate::root) fn ribbon_of(&self) -> Option<(Option<CoverKey>, [u8; 3], Option<TrackId>)> {
        self.ribbon.lines.as_ref().map(|s| (s.made.of.cover, s.made.of.tone, s.made.of.track))
    }

    pub(in crate::root) fn ribbon_heights(&self) -> Option<Arc<[f32]>> {
        self.ribbon.lines.as_ref().map(|s| s.heights.clone())
    }

    /// Whether there are pictures of its lines.
    pub(in crate::root) fn pictured(&self) -> bool {
        self.ribbon.lines.as_ref().is_some_and(|l| !l.pieces.is_empty())
    }

    /// How far the needle still is from its place.
    pub(in crate::root) fn needle_off(&self) -> f32 {
        self.ribbon.off
    }

    /// How far the lines are from where they lie at rest.
    pub(in crate::root) fn slipped(&self) -> f32 {
        self.ribbon.slip
    }
}

/// How the ribbon is painted in this frame.
#[derive(Clone, Copy)]
struct Scene {
    grid: Grid,
    scale: f32,
    lie: Lie,
    /// How long the song is at rest.
    wide: f32,
    start: f32,
    end: f32,
    middle: f32,
    half: f32,
    /// Where the colour ends.
    x: f32,
    near: f32,
    held: f32,
    /// A line that is still to come.
    rest: Hsla,
    /// How far the lines have grown, and come to their colours.
    grown: f32,
    turned: f32,
    /// How far the touch of a play or a pause has run.
    pulse: Option<f32>,
}

fn bounds(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
    Bounds { origin: point(px(x), px(y)), size: size(px(w.max(0.0)), px(h.max(0.0))) }
}

impl Scene {
    /// How much a line at `x` has of the touch that runs out from the needle.
    fn touched(&self, x: f32) -> f32 {
        let Some(t) = self.pulse else { return 0.0 };
        let crest = REACH * (1.0 - (1.0 - t).powi(2));
        let off = ((x - self.x).abs() - crest) / CREST;
        (1.0 - off * off).max(0.0).powi(2) * (t * 6.0).min(1.0) * (1.0 - t).powf(1.2)
    }

    /// Device pixels of the loudest line.
    fn groove(&self) -> u32 {
        (2.0 * self.half * self.scale).round() as u32
    }

    /// The top of the loudest line, in device pixels. Lines of an odd width stand around the
    /// middle of a pixel.
    fn top(&self) -> i32 {
        (self.middle * self.scale).round() as i32 - (self.groove() / 2) as i32
    }

    /// Whether every line is at its place, as in the pictures.
    fn at_rest(&self) -> bool {
        self.grown >= 1.0 && self.turned >= 1.0 && self.pulse.is_none() && self.lie.x_of(0.0).round() == self.start.round()
            && self.lie.width == self.wide
    }

    /// The pictures of the lines, those that have played up to the needle.
    fn paint_pieces(&self, window: &mut Window, pieces: &[Piece]) {
        let (scale, top) = (self.scale, self.top() as f32 / self.scale);
        let mut from = (self.start * scale + 0.51).floor() / scale;
        let needle = (self.x * scale).round() / scale;
        for piece in pieces {
            let side = piece.rest.size(0);
            let whole = bounds(from, top, side.width.0 as f32 / scale, side.height.0 as f32 / scale);
            let to = from + side.width.0 as f32 / scale;
            for (image, a, b) in [(&piece.played, from, to.min(needle)), (&piece.rest, from.max(needle), to.min(self.end))] {
                if a < b {
                    let mask = ContentMask { bounds: bounds(a, top, b - a, side.height.0 as f32 / scale) };
                    window.with_content_mask(Some(mask), |w| paint_bitmap(w, whole, whole, Default::default(), image));
                }
            }
            from = to;
        }
    }

    /// The song in lines, all in one layer. `before` is what they come from.
    fn paint(&self, window: &mut Window, now: Option<&Lines>, before: Option<&Lines>) {
        if let Some(now) = now
            && self.at_rest()
            && now.made.grid == self.grid
            && !now.pieces.is_empty()
        {
            return self.paint_pieces(window, &now.pieces);
        }
        let (grid, scale, groove, top) = (self.grid, self.scale, self.groove(), self.top());
        let wide = grid.line as f32 / scale;
        let round = if flat::on() { 0.0 } else { wide / 2.0 };
        // GPUI cuts a round quad into five to save the shading of its inside. A clear border
        // that fills it leaves no inside, and it stays one.
        let border = Edges { left: px(round), right: px(round), ..Edges::default() };
        let line = |x: i32, tall: u32, color: Hsla| {
            let y = top + ((groove - tall.min(groove)) / 2) as i32;
            let at = bounds(x as f32 / scale, y as f32 / scale, wide, tall as f32 / scale);
            quad(at, px(round), color, border, gpui::transparent_black(), BorderStyle::Solid)
        };
        let end = self.x * scale;
        let still = self.grown >= 1.0 && self.turned >= 1.0;
        window.paint_layer(|window| {
            for spot in grid.spots(&self.lie, scale, self.start, self.end) {
                let (mut level, mut color) = now.map_or((LOW, self.rest), |l| l.at(spot.t));
                if !still {
                    let (from, was) = before.map_or((LOW, color), |l| l.at(spot.t));
                    level = between(from, level, self.grown);
                    color = blend(was, color, self.turned);
                }
                let touch = self.touched(spot.x as f32 / scale);
                let tall = grid.tall(level + 0.22 * touch, groove);
                // The line that the needle is at takes its colour as it is passed.
                let played = ((end - spot.x as f32) / grid.line as f32).clamp(0.0, 1.0);
                if played < 1.0 {
                    window.paint_quad(line(spot.x, tall, self.rest.opacity(spot.shown)));
                }
                if played > 0.0 && now.is_some() {
                    window.paint_quad(line(spot.x, tall, color.opacity(spot.shown * played)));
                }
                if touch > 0.01 {
                    window.paint_quad(line(spot.x, tall, white(0.6 * touch * spot.shown)));
                }
            }
        });
    }

    /// The light that the song throws on the floor as far as it has played.
    fn paint_light(&self, window: &mut Window, colors: &[[f32; 3]; LIGHTS]) {
        for (i, [r, g, b]) in colors.iter().enumerate() {
            let side = |i: usize| self.lie.x_of(i as f32 / LIGHTS as f32).clamp(self.start, self.x.max(self.start));
            let (from, to) = (side(i), side(i + 1));
            if to - from < 1.0 {
                continue;
            }
            let color: Hsla = gpui::Rgba { r: *r, g: *g, b: *b, a: 0.3 }.into();
            let glow = shadow(color, 2.0, 15.0, 0.0, false);
            window.paint_drop_shadows(bounds(from, self.middle - 6.0, to - from, 12.0), Default::default(), &[glow]);
        }
    }

    /// An upright mark over the lines at `x`, `wide` and `more` higher than they are to each
    /// side.
    fn paint_needle(&self, window: &mut Window, x: f32, wide: f32, more: f32, light: f32) {
        let scale = self.scale;
        let half = self.half + more;
        let w = (wide * scale).round().max(1.0) / scale;
        let x = ((x - w / 2.0) * scale).round() / scale;
        let at = bounds(x.clamp(self.start, (self.end - w).max(self.start)), self.middle - half, w, 2.0 * half);
        // In flat it is cut out of the lines instead.
        let apart = match flat::on() {
            true => shadow(hex(0x000000, 0.38), 0.0, 0.0, 2.0, false),
            false => shadow(hex(0x05070B, 0.6 * light), 0.0, 2.0, 0.5, false),
        };
        window.paint_drop_shadows(at, Default::default(), &[apart]);
        window.paint_quad(fill(at, white(light)).corner_radii(px(w / 2.0)));
    }

    /// The place that the song is at, which is what a hand takes.
    fn paint_end(&self, window: &mut Window) {
        self.paint_needle(window, self.x, 1.6 + 0.9 * self.near + 0.7 * self.held, 1.0 + self.near + self.held, 0.9 + 0.1 * self.near);
    }
}

/// The keyboard's ring around the ribbon.
pub(super) fn paint_ring(window: &mut Window, b: Bounds<Pixels>, face: RailFace) {
    if let Some(ring) = face.ring {
        paint_inner_rings(window, b, 8.0, ring);
    }
}

/// The volume: a wedge that is louder where it is higher.
pub(super) fn paint_wedge(window: &mut Window, b: Bounds<Pixels>, face: RailFace) {
    let (x, y) = (f32::from(b.left()), f32::from(b.center().y));
    let w = f32::from(b.size.width);
    let (low, high) = (1.5 + 0.5 * face.swell, 7.0 + 2.0 * face.swell);
    let mut path = PathBuilder::fill();
    let at = |dx: f32, dy: f32| point(px(x + dx), px(y + dy));
    path.move_to(at(low, -low));
    path.line_to(at(w - 3.0, -high));
    path.curve_to(at(w, 3.0 - high), at(w, -high));
    path.line_to(at(w, high - 3.0));
    path.curve_to(at(w - 3.0, high), at(w, high));
    path.line_to(at(low, low));
    path.curve_to(at(low, -low), at(-low, 0.0));
    path.close();
    let Ok(path) = path.build() else { return };
    let done = face.fill.unwrap_or(0) as f32 / window.scale_factor();
    let part = |from: f32, to: f32| ContentMask { bounds: bounds(x + from, y - 12.0, to - from, 24.0) };
    window.with_content_mask(Some(part(done, w)), |window| window.paint_path(path.clone(), face.rest));
    window.with_content_mask(Some(part(0.0, done)), |window| window.paint_path(path, face.done));
    if let Some(ring) = face.ring {
        if b.size.height >= px(44.0) {
            paint_inner_rings(window, b, flat::corner(12.0), ring);
        } else {
            paint_inner_rings(window, b.dilate(px(5.0)), 7.0, ring);
        }
    }
}

impl PhlowRoot {
    /// The layout of this window with the playbar in use: the drawn one stands higher.
    pub(in crate::root) fn frame_now(&self, w: f32, h: f32) -> Frame {
        if !self.experiment(Experiment::Playbar) {
            return frame_apart(w, h, 0.0, 0.0, 0.0);
        }
        let class = size_class(w);
        if class == SizeClass::Wide {
            return frame_apart(w, h, foot(class), 0.0, 0.0);
        }
        let with = |apart: f32, lift: f32| frame_apart(w, h, foot(class), lift, apart);
        let (apart, clear) = if self.is_flat() { (APART, LETTERS_CLEAR) } else { (0.0, 0.0) };
        // A window too low for one whole song has nothing to give.
        let f = with(APART, clear + apart);
        let f = if f.content_scrolls() { with(0.0, clear) } else { f };
        if self.is_flat() {
            return f;
        }
        // Without a band only the list gives the letters that room, never the cover.
        let up = with(APART, APART);
        if up.cover == f.cover && up.song_h >= 3.0 * up.row { up } else { f }
    }

    /// Where the drawn playbar goes, if it is the one in use.
    pub(in crate::root) fn bar_place(&self, f: &Frame) -> Option<Place> {
        self.experiment(Experiment::Playbar).then(|| {
            let mut bar = place(f);
            if self.one_key() {
                super::key::fit(f, &mut bar.parts);
            }
            bar
        })
    }

    /// Where the controls of the playbar in use go.
    pub(in crate::root) fn deck_parts(&self, f: &Frame) -> Parts {
        match self.bar_place(f) {
            Some(bar) => bar.parts,
            None if self.is_flat() => band_parts(f),
            None => parts(f),
        }
    }

    /// Where the band of the playbar in use begins, in flat. The cover and what lies under
    /// the buttons stay clear of its edge.
    pub(in crate::root) fn band_top(&self, f: &Frame) -> f32 {
        match self.bar_place(f) {
            Some(bar) => bar.top - FLOOR_CLEAR - f.apart,
            None => band(f).y,
        }
    }

    /// Another playbar takes over. A hand on the old one lets go of it as if it had not
    /// taken it.
    pub(super) fn change_bar(&mut self, cx: &mut Context<Self>) {
        self.let_go(Ending::Escaped, cx);
        self.graveyard.extend(self.player.ribbon.lines.iter_mut().flat_map(Lines::clear));
        // What was measured stays known.
        let ribbon = &mut self.player.ribbon;
        *ribbon = Ribbon {
            loud: std::mem::take(&mut ribbon.loud),
            envelopes: std::mem::take(&mut ribbon.envelopes),
            rows: std::mem::take(&mut ribbon.rows),
            replaced: ribbon.replaced,
            ..Ribbon::default()
        };
        cx.notify();
    }

    // ---------------------------------------------------------------- the hand

    /// The rail of `part` was pressed at `at`.
    pub(super) fn take_ribbon(&mut self, part: Part, at: Point<Pixels>, cx: &mut Context<Self>) {
        if part != Part::Seek || !self.holds(part) || !self.experiment(Experiment::Playbar) {
            return;
        }
        let held = self.player.key().and_then(|key| self.player.seek.shown(key));
        self.player.ribbon.pull = held.map(|ms| Pull::new(ms, (at.x.into(), at.y.into())));
        self.player.ribbon.aim = None;
        cx.notify();
    }

    /// The hand that holds the ribbon is at `to`. Returns the place in the song it has.
    pub(super) fn pull_ribbon(&mut self, part: Part, rail: Rect, to: Point<Pixels>) -> Option<u64> {
        let duration = self.player.duration();
        let ribbon = &mut self.player.ribbon;
        let zoom = ribbon.zoom.0.unwrap_or(1.0);
        let pull = ribbon.pull.as_mut().filter(|_| part == Part::Seek)?;
        pull.go((to.x.into(), to.y.into()), rail.x, rail.w, zoom, duration);
        Some(pull.ms())
    }

    /// What the pointer over the ribbon does before it takes it: it asks for the time there.
    pub(super) fn ribbon_hand(&self, d: Stateful<gpui::Div>, seeks: bool, cx: &mut Context<Self>) -> Stateful<gpui::Div> {
        if !seeks {
            return d;
        }
        let held = self.holds(Part::Seek);
        d.cursor(if held { CursorStyle::ClosedHand } else { CursorStyle::OpenHand }).on_mouse_move(cx.listener(
            |this, e: &MouseMoveEvent, _, cx| {
                let aim = (!this.player.held()).then_some(f32::from(e.position.x));
                if this.player.ribbon.aim != aim {
                    this.player.ribbon.aim = aim;
                    cx.notify();
                }
            },
        ))
    }

    /// A wheel over the volume turns it. Anywhere else in the bar it does nothing, since
    /// whoever scrolls the library may end up there.
    pub(super) fn volume_wheel(&self, d: Stateful<gpui::Div>, cx: &mut Context<Self>) -> Stateful<gpui::Div> {
        d.on_scroll(cx.listener(|this, e: &ScrollEvent, _, cx| {
            cx.stop_propagation();
            if this.player.held() {
                return;
            }
            let by = match e.delta {
                ScrollDelta::Lines(d) => d.y * NOTCH,
                ScrollDelta::Pixels(d) => f32::from(d.y) / PIXELS,
            };
            this.player.ribbon.turned += by;
            let whole = this.player.ribbon.turned.trunc();
            if whole != 0.0 {
                this.player.ribbon.turned -= whole;
                this.step_volume(whole as i32, cx);
                this.hints.focus(Tip::Deck(Part::Volume), true, Instant::now());
                this.digits_for_a_moment(Part::Volume, cx);
            }
        }))
    }

    // ---------------------------------------------------------------- making

    /// In flat, the ground that the lines are made for and the ink on it. The deck may still be
    /// on its way there. With nothing to hear it follows the page, and all pages are about as
    /// light as this one.
    fn lines_ground(&self, tokens: &Tokens) -> Option<(Rgba, Rgba)> {
        let quiet = || self.theme.sheet_on(self.theme.tokens.surface_base);
        self.is_flat().then(|| (self.heard_ground().unwrap_or_else(quiet), tokens.text_primary))
    }

    /// Has the lines made for the bar at `bar`, also while it is not drawn. Returns where
    /// they begin and end, and how they stand.
    pub(super) fn prepare_lines(&mut self, bar: &Place, scale: f32, tokens: &Tokens, now: Instant, cx: &mut Context<Self>) -> (f32, f32, Grid) {
        let seek = bar.parts.seek;
        // Without a song the lines wait all across the window, but for its margins.
        let start = if self.player.song().is_some() { seek.x } else { bar.parts.thumb.x };
        let end = seek.x + seek.w;
        let grid = Grid::new(end - start, scale);
        self.make_lines(grid, (2.0 * bar.half * scale).round() as u32, tokens, now, cx);
        (start, end, grid)
    }

    /// Has the lines worked out that this frame should have, one set at a time.
    fn make_lines(&mut self, grid: Grid, groove: u32, tokens: &Tokens, now: Instant, cx: &mut Context<Self>) {
        let song = self.player.song();
        let cover = song.and_then(|s| s.cover).filter(|k| !self.covers.is_missing(*k));
        let album = song.and_then(|s| s.album_id).and_then(|id| self.snap.album_by_id(id));
        let palette = album.and_then(|a| self.snap.albums[a as usize].palette.as_ref());
        let tone = palette.map_or(MISSING_ART, |p| p.accent);
        let levels = self.playing.and_then(|t| self.player.ribbon.loud.levels.get(&t)?.clone());
        let track = self.playing.filter(|_| levels.is_some());
        // The cover that is there is kept, even when the large one has been let go of.
        let last = self.player.ribbon.lines.as_ref();
        let kept = last.filter(|s| s.made.of.cover == cover && s.made.of.tone == tone).map(|s| s.art.clone());
        let source = cover.filter(|_| kept.is_none()).and_then(|k| self.covers.source(k));
        let cover = cover.filter(|_| kept.is_some() || source.is_some());
        let flat = self.lines_ground(tokens);
        let made = Made { of: Of { cover, tone, track }, grid, flat, groove: (!self.resizing(now)).then_some(groove) };
        if self.player.ribbon.making.is_some() || last.is_some_and(|s| s.made == made && !s.stale) {
            return;
        }
        self.player.ribbon.making = Some(made);
        let groove = made.groove;
        let task = cx.background_executor().spawn(async move {
            let art = kept.unwrap_or_else(|| Arc::new(art(source.and_then(|s| from_render(&s)).as_ref(), tone)));
            let heights = heights(levels.as_deref().unwrap_or_default(), &grid);
            let colors = colors(&art, &grid, flat);
            let picture = |groove: u32, played: bool| {
                let rest = rest_ink(flat);
                let look = |i: usize| (heights[i * FINER], if played { colors[i * FINER] } else { rest });
                pictures(&grid, groove, flat.is_some(), look).into_iter().map(to_render)
            };
            let pieces = groove.into_iter().flat_map(|g| picture(g, true).zip(picture(g, false)));
            let pieces = pieces.map(|(played, rest)| Piece { played, rest }).collect();
            Lines { made, stale: false, colors: colors.into_iter().map(hsla).collect(), heights: heights.into(), lights: lights(&art), art, pieces }
        });
        cx.spawn(async move |this, cx| {
            let lines = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.player.ribbon.making != Some(made) {
                    return;
                }
                let still = this.still();
                let ribbon = &mut this.player.ribbon;
                ribbon.making = None;
                this.first_paints += lines.pieces.iter().map(|p| p.played.bytes() + p.rest.bytes()).sum::<usize>();
                let mut old = ribbon.lines.replace(lines);
                this.graveyard.extend(old.iter_mut().flat_map(Lines::clear));
                if still {
                    ribbon.before = None;
                } else if old.as_ref().is_none_or(|old| old.made.of != made.of) {
                    ribbon.before = Some((old, Instant::now()));
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::root) fn listening_levels(&self) -> Option<Arc<[f32]>> {
        self.player.ribbon.envelopes.get(&self.playing?).cloned()
    }

    /// The library has changed since `old`. What was measured of songs that are gone, or whose
    /// file is another one now, goes. The song that plays is heard from the file that was there
    /// when it began, so what is known of it stays until it is over.
    pub(in crate::root) fn prune_measurements(&mut self, old: &Snapshot) {
        let file = |snap: &Snapshot, id| snap.track_by_id(id).map(|row| snap.tracks[row as usize].file);
        let same = |id| file(old, id) == file(&self.snap, id);
        let ribbon = &mut self.player.ribbon;
        ribbon.measuring.take_if(|(id, ..)| !same(*id));
        if let Some(playing) = self.playing.filter(|id| !same(*id)) {
            ribbon.replaced = Some(playing);
        }
        ribbon.retain(|id| Some(id) == self.playing || same(id) && self.snap.track_by_id(id).is_some());
    }

    /// The song that played is over, or plays once more. If its file was replaced meanwhile, the
    /// new one has yet to be measured.
    pub(super) fn forget_replaced(&mut self) {
        let ribbon = &mut self.player.ribbon;
        if let Some(gone) = ribbon.replaced.take() {
            ribbon.retain(|id| id != gone);
        }
    }

    /// What a song sounds like along its length. None: not measured yet, or not measurable.
    pub(in crate::root) fn song_rows(&self, track: TrackId) -> Option<Arc<SongRows>> {
        self.player.ribbon.rows.get(track)?.clone()
    }

    #[cfg(test)]
    pub(in crate::root) fn give_rows(&mut self, track: TrackId, rows: Arc<SongRows>) {
        self.player.ribbon.rows.remember(track, Some(rows), self.playing);
    }

    #[cfg(test)]
    pub(in crate::root) fn is_measured(&self, track: TrackId) -> bool {
        matches!(self.player.ribbon.loud.levels.get(&track), Some(Some(_)))
    }

    #[cfg(test)]
    pub(in crate::root) fn loudness(&self, track: TrackId) -> Option<Arc<[f32]>> {
        self.player.ribbon.loud.levels.get(&track)?.clone()
    }

    #[cfg(test)]
    pub(in crate::root) fn being_measured(&self) -> Option<(TrackId, bool)> {
        self.player.ribbon.measuring.as_ref().map(|(track, rows, _)| (*track, *rows))
    }

    pub(in crate::root) fn save_measurement(&mut self, track: TrackId, measured: Option<Measurement>) {
        let (items, cursor) = self.player.queue();
        let next = cursor.and_then(|i| items.get(i + 1)).map(|item| item.track);
        let ribbon = &mut self.player.ribbon;
        // What is drawn of a song that plays stays, though a later pass may read another file.
        let known = ribbon.loud.levels.get(&track).cloned().flatten();
        let levels = measured.map(|m| {
            // The line worker can finish after the ribbon measured the
            // same song. Keep the allocation already used by Overtones.
            ribbon.envelopes.entry(track).or_insert(m.envelope);
            known.unwrap_or(m.levels)
        });
        ribbon.loud.remember(track, levels, self.playing);
        let mut bytes = 0;
        let mut count = 0;
        for id in ribbon.loud.order.iter().rev() {
            if Some(*id) == self.playing || Some(*id) == next {
                continue;
            }
            if let Some(levels) = ribbon.envelopes.get(id) {
                bytes += size_of_val(levels.as_ref());
                count += 1;
                if count > 32 || bytes > 2 * 1024 * 1024 {
                    ribbon.envelopes.remove(id);
                }
            }
        }
        ribbon.envelopes.retain(|id, _| ribbon.loud.levels.contains_key(id));
    }

    /// Measures how loud the song that plays is, and then the one after it. It reads the file
    /// again beside the engine, a little at a time, and is dropped when something else plays.
    /// With `rows` the same pass makes the rows of the song.
    pub(in crate::root) fn measure_songs(&mut self, rows: bool, cx: &mut Context<Self>) {
        let (items, cursor) = self.player.queue();
        let lines = self.line_by_line_on();
        let detailed = self.overtones_on() || lines;
        let ribbon = &mut self.player.ribbon;
        let Some(at) = cursor.filter(|_| self.playing.is_some()) else {
            ribbon.measuring = None;
            ribbon.envelopes.clear();
            return;
        };
        let pair = items.iter().skip(at).take(2);
        let next = pair.clone().find(|i| {
            // The line worker feeds both analyses in one pass. It defers the
            // next song until playback resumes, so let its meter wait too.
            if lines && self.line_by_line.will_measure(i.track) {
                return false;
            }
            match ribbon.loud.levels.get(&i.track) {
                None => true,
                Some(None) => false,
                Some(Some(_)) => {
                    detailed && !ribbon.envelopes.contains_key(&i.track) || rows && ribbon.rows.get(i.track).is_none()
                }
            }
        });
        let Some(item) = next else {
            ribbon.measuring = None;
            return;
        };
        let rows = rows && ribbon.rows.get(item.track).is_none();
        if ribbon.measuring.as_ref().is_some_and(|(track, makes, _)| *track == item.track && (*makes || !rows)) {
            return;
        }
        let (track, path) = (item.track, item.path.clone());
        let timer = cx.background_executor().clone();
        let work = cx.background_executor().spawn(async move {
            let mut song = Loudness::open(&path).ok()?;
            let mut builder = rows.then(|| RowsBuilder::new(song.spec()));
            let mut feed = |samples: &[f32]| {
                builder.iter_mut().for_each(|b| b.feed(samples));
                Ok(())
            };
            while !song.step_with(WORK, &mut feed).ok()? {
                timer.timer(PAUSE).await;
            }
            let made = builder.and_then(RowsBuilder::finish).map(Arc::new);
            Some((Measurement::new(song)?, made))
        });
        let task = cx.spawn(async move |this, cx| {
            let (measurement, made) = work.await.unzip();
            let _ = this.update(cx, |this, cx| {
                let playing = this.playing;
                let ribbon = &mut this.player.ribbon;
                // A pass for the rows alone that fails takes nothing away.
                let known = rows && matches!(ribbon.loud.levels.get(&track), Some(Some(_)));
                if rows {
                    ribbon.rows.remember(track, made.flatten(), playing);
                }
                if measurement.is_some() || !known {
                    this.save_measurement(track, measurement);
                }
                // This is the task that ends here.
                if let Some((_, _, done)) = this.player.ribbon.measuring.take_if(|(of, ..)| *of == track) {
                    done.detach();
                }
                cx.notify();
            });
        });
        self.player.ribbon.measuring = Some((track, rows, task));
    }

    // ---------------------------------------------------------------- drawing

    /// The ribbon for this frame, without its words. Asks for another frame while something
    /// moves by itself.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn ribbon_elements(
        &mut self,
        f: &Frame,
        bar: &Place,
        scale: f32,
        room: &RoomSample,
        held: &[RoomField],
        tokens: &Tokens,
        now: Instant,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        self.measure_songs(self.rows_on(), cx);
        let seek = bar.parts.seek;
        let has_song = self.player.song().is_some();
        let (start, end, grid) = self.prepare_lines(bar, scale, tokens, now, cx);
        let still = self.still();
        let (key, duration) = (self.player.key(), self.player.duration());
        let at = self.player.position(now).filter(|_| duration > 0).map(|ms| (ms as f32 / duration as f32).min(1.0));
        let hovered = self.hovered == Some(Tip::Deck(Part::Seek));

        let ribbon = &mut self.player.ribbon;
        let pull = ribbon.pull;
        // Where the pointer is now, also when it has not moved since it came or let go.
        ribbon.aim = (hovered && pull.is_none()).then(|| window.mouse_position().x.into());
        let pulse = ribbon.pulse.map(|start| now.saturating_duration_since(start));
        if still || hovered || pull.is_some() || !has_song || pulse.is_some_and(|age| age >= PULSE) {
            ribbon.pulse = None;
        }
        let goal = match pull {
            Some(pull) => pull.x.clamp(seek.x, end),
            None => seek.x + at.unwrap_or(0.0) * seek.w,
        };
        let shown = pull.map_or(at.unwrap_or(0.0), |p| (p.at / duration.max(1) as f64) as f32);
        let passed = ribbon.last.map_or(0.0, |(.., then)| now.saturating_duration_since(then).as_secs_f32());
        let dt = passed.min(0.05);
        let left = |rate: f32| if still { 0.0 } else { (-rate * dt).exp() };
        if let Some((k, was, w, _)) = ribbon.last
            && k == key
            && w == seek.w
            && !still
        {
            let run = if self.sounding && pull.is_none() { passed * 1000.0 / duration.max(1) as f32 * w } else { 0.0 };
            let gap = was - goal;
            if (gap + run).abs() > JUMP {
                ribbon.off += gap;
            }
        } else {
            (ribbon.off, ribbon.slip) = (0.0, 0.0);
        }
        // A fine pull leaves the lines beside their places. They go back once it ends.
        ribbon.slip = if pull.is_some() { goal - (seek.x + shown * seek.w) } else { ribbon.slip * left(18.0) };
        if ribbon.slip.abs() < 0.2 {
            ribbon.slip = 0.0;
        }
        ribbon.off *= left(18.0);
        if ribbon.off.abs() < 0.2 || pull.is_some_and(|p| p.moved) {
            ribbon.off = 0.0;
        }
        ribbon.last = Some((key, goal, seek.w, now));
        let mut moving = ribbon.off != 0.0 || pull.is_none() && ribbon.slip != 0.0 || ribbon.pulse.is_some();
        moving |= ribbon.zoom.go(pull.map_or(1.0, |p| p.zoom()), left(18.0));
        moving |= ribbon.near.go(if hovered || pull.is_some() { 1.0 } else { 0.0 }, left(14.0));
        let turn = ribbon.before.as_ref().map(|(_, since)| now.saturating_duration_since(*since));
        if turn.is_some_and(|t| still || t >= TURN) {
            ribbon.before = None;
        }
        let ribbon = &self.player.ribbon;
        moving |= ribbon.before.is_some();
        if moving {
            window.request_animation_frame();
        }

        let x = if has_song { (goal + ribbon.off).clamp(seek.x, end) } else { start };
        // On a whole device pixel, or the lines would be rounded one way and the needle another.
        let middle = (bar.middle * scale).round() / scale;
        let part = |of: Duration| turn.filter(|_| ribbon.before.is_some()).map_or(1.0, |t| (t.as_secs_f32() / of.as_secs_f32()).min(1.0));
        let (grown, turned) = (part(GROW), part(TURN));
        let scene = Scene {
            grid,
            scale,
            lie: match (has_song, pull) {
                (false, _) => Lie { x: start, at: 0.0, width: end - start },
                (_, Some(_)) => Lie { x: goal, at: shown, width: seek.w * ribbon.zoom.at() },
                _ => Lie { x: goal + ribbon.slip, at: shown, width: seek.w * ribbon.zoom.at() },
            },
            wide: end - start,
            start,
            end,
            middle,
            half: bar.half,
            x,
            near: ribbon.near.at(),
            held: if pull.is_some() { 1.0 } else { 0.0 },
            rest: hsla(rest_ink(self.lines_ground(tokens))),
            grown: 1.0 - (1.0 - grown).powi(3),
            turned: turned * turned * (3.0 - 2.0 * turned),
            pulse: pulse.filter(|_| ribbon.pulse.is_some()).map(|t| t.as_secs_f32() / PULSE.as_secs_f32()),
        };
        let (lines, before) = (ribbon.lines.clone(), ribbon.before.clone().and_then(|(l, _)| l));

        // The floor under the bar, from nothing: just enough shade for the lines to come, which
        // is more than its words need.
        let band = (bar.top / f.h.max(1.0), 1.0);
        let shade = words_shade(&self.behind(room, held, band, tokens), band, DIMMEST, 3.0).clamp(0.16, 0.85);
        let scrim = hsla(SCRIM);
        let (w, top, bottom) = (f.w, bar.top, f.h);
        let light = lines.as_ref().filter(|_| has_song).map(|l| {
            let from = before.as_ref().map_or(l.lights, |b| b.lights);
            let light: [[f32; 3]; LIGHTS] =
                std::array::from_fn(|i| std::array::from_fn(|k| between(from[i][k], l.lights[i][k], scene.turned)));
            light
        });
        let sheet = || div().absolute().left(px(0.0)).top(px(0.0)).w(px(f.w)).h(px(f.h));
        let floor = sheet().child(layer(move |window, _| {
            let rise = 36.0;
            let fade = linear_gradient(
                180.0,
                linear_color_stop(scrim.opacity(0.0), 0.0),
                linear_color_stop(scrim.opacity(shade), 1.0),
            );
            window.paint_quad(fill(bounds(0.0, top - rise, w, rise), fade));
            window.paint_quad(fill(bounds(0.0, top, w, bottom - top), scrim.opacity(shade)));
            if let Some(light) = &light {
                scene.paint_light(window, light);
            }
        }));
        let floor = if self.is_flat() {
            let top = self.band_top(f);
            self.deck_band(Rect { x: 0.0, y: top, w, h: bottom - top }, tokens)
        } else {
            floor.into_any_element()
        };
        let mut out = vec![floor];
        let aim = ribbon.aim.filter(|_| pull.is_none() && duration > 0);
        let song = layer(move |window, _| {
            scene.paint(window, lines.as_ref(), before.as_ref());
            if let Some(aim) = aim {
                scene.paint_needle(window, aim, 1.4, 2.0, 0.85);
            }
            if has_song && duration > 0 {
                scene.paint_end(window);
            }
        });
        out.push(sheet().child(song).into_any_element());
        out
    }

    /// The times at the ribbon, and what is said over it while a hand has it.
    pub(super) fn ribbon_times(&self, f: &Frame, bar: &Place, tokens: &Tokens, now: Instant, window: &Window) -> Vec<AnyElement> {
        let Some(at) = self.player.position(now) else { return Vec::new() };
        let duration = self.player.duration();
        let seek = bar.parts.seek;
        let ribbon = &self.player.ribbon;
        let near = self.hovered == Some(Tip::Deck(Part::Seek)) || ribbon.pull.is_some();
        let color = hsla(if near { tokens.text_primary } else { tokens.text_secondary });
        let look = Look {
            family: self.theme.fonts.body.clone().into(),
            weight: 600.0,
            size: 12.0,
            line: 14.0,
            tracking: 0.0,
        };
        let aimed = ribbon.aim.filter(|_| ribbon.pull.is_none() && duration > 0).and_then(|x| {
            let part = rail_level(x, seek.x, seek.w)?;
            Some((x, time((part as f64 * duration as f64) as u64, false)))
        });
        let mut words: Vec<(f32, f32, crate::text::Line, Hsla)> = Vec::with_capacity(3);
        let end = (duration > 0).then(|| time(duration, false));
        match (bar.elapsed, &aimed) {
            (Some(elapsed), aimed) => {
                let gone = fit_figures(&time(at, false), &look, elapsed.w, window);
                let mut all = vec![(elapsed.x, gone, color)];
                if let Some(end) = end {
                    let end = fit_figures(&end, &look, bar.total.w, window);
                    all.push((bar.total.x + bar.total.w - end.width(), end, color));
                }
                if let Some((x, text)) = aimed {
                    let line = fit_figures(text, &look, elapsed.w, window);
                    let (w, last) = (line.width(), bar.total.x + bar.total.w);
                    let x = (x - w / 2.0).clamp(elapsed.x, last - w);
                    // The time under the pointer takes the place of one that it comes too close to.
                    all.retain(|(at, line, _)| at + line.width() + 10.0 < x || x + w + 10.0 < *at);
                    all.push((x, line, white(1.0)));
                }
                words.extend(all.into_iter().map(|(x, line, color)| (x, elapsed.y, line, color)));
            }
            // The time under the pointer is said over it, and this one goes on.
            (None, _) => {
                let gone = time(at, false);
                let text = end.map_or(gone.clone(), |end| format!("{gone} / {end}"));
                let line = fit_figures(&text, &look, bar.total.w, window);
                words.push((bar.total.x + bar.total.w - line.width(), bar.total.y, line, color));
            }
        }
        let mut out: Vec<AnyElement> = words
            .into_iter()
            .map(|(x, y, line, color)| {
                let (w, h) = (line.width().ceil() + 1.0, line.height());
                div().absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h)).child(super::words_layer(line, color)).into_any_element()
            })
            .collect();
        out.extend(aimed.filter(|_| self.ribbon_points(f)).map(|(x, text)| self.pointed_words(f, bar, x, text)));
        out.extend(ribbon.pull.map(|pull| self.held_words(f, bar, &pull)));
        out
    }

    /// Whether the pointer over the song has its time over it. In a wide window there is room
    /// for that beside the other times.
    pub(in crate::root) fn ribbon_points(&self, f: &Frame) -> bool {
        let ribbon = &self.player.ribbon;
        self.experiment(Experiment::Playbar)
            && f.class == SizeClass::Compact
            && self.hovered == Some(Tip::Deck(Part::Seek))
            && ribbon.aim.is_some()
            && ribbon.pull.is_none()
            && self.player.duration() > 0
    }

    /// Its ground and its ink. The letters of the index lie under it, and none shows through.
    pub(in crate::root) fn ribbon_bubble_colours(&self) -> (Hsla, Hsla) {
        if self.is_flat() { bubble() } else { (hex(0x11151B, 1.0), white(1.0)) }
    }

    /// The box that is said something in over the place `x` of the song.
    fn ribbon_bubble(&self, f: &Frame, x: f32, y: f32, h: f32) -> (gpui::Div, Hsla) {
        let w = HELD.0;
        let x = (x - w / 2.0).clamp(12.0, (f.w - w - 12.0).max(12.0));
        let (ground, ink) = self.ribbon_bubble_colours();
        let d = div()
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(w))
            .h(px(h))
            .rounded(px(if self.is_flat() { 4.0 } else { 12.0 }))
            .bg(ground)
            .shadow(lifted(vec![shadow(hex(0x05070B, 0.45), 6.0, 10.0, 0.0, false)]))
            .font_family(self.theme.fonts.body.clone())
            .font_features(even_digits())
            .whitespace_nowrap()
            .flex()
            .items_center();
        (d, ink)
    }

    /// The time that a click at `x` goes to, in place of the letters and clear of the words, and
    /// what else a hand can do there.
    fn pointed_words(&self, f: &Frame, bar: &Place, x: f32, text: String) -> AnyElement {
        let (d, ink) = self.ribbon_bubble(f, x, (bar.top - POINTED - CLEAR_OF_WORDS).max(12.0), POINTED);
        let line = |size: f32, line: f32, weight: f32, ink: Hsla| {
            div().text_size(px(size)).line_height(px(line)).font_weight(FontWeight(weight)).text_color(ink)
        };
        d.flex_col()
            .justify_center()
            .child(line(14.0, 18.0, 650.0, ink).child(text))
            .child(line(11.5, 15.0, 500.0, ink.opacity(0.76)).child(FINER_HINT))
            .into_any_element()
    }

    /// The time that a hand has hold of, close above it, and how fine it seeks by now.
    fn held_words(&self, f: &Frame, bar: &Place, pull: &Pull) -> AnyElement {
        let zoom = self.player.ribbon.zoom.at();
        let h = HELD.1;
        // It goes up with the hand. At rest it is clear of the bar, and in flat of its band.
        let under = if self.is_flat() { self.band_top(f) - 8.0 } else { bar.top - 10.0 };
        let y = (under - h).min(pull.y - h - CLEAR_OF_HAND).max(12.0);
        let (d, ink) = self.ribbon_bubble(f, pull.x, y, h);
        // The doublings that it has come to.
        let steps = zoom.max(1.0).log2().round() as usize;
        let fine = steps > 0;
        let ladder = (0..4).rev().map(|i| {
            let lit = if i <= steps { 0.95 } else { 0.24 };
            div().w(px(5.0 + 3.0 * i as f32)).h(px(3.0)).rounded(px(1.5)).bg(ink.opacity(lit))
        });
        let hint = if fine { format!("{}× finer", 1 << steps) } else { "Pull up for finer".to_owned() };
        d.gap(px(12.0))
            .px(px(13.0))
            .child(div().flex().flex_col().w(px(14.0)).gap(px(4.0)).children(ladder))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_size(px(22.0))
                            .line_height(px(25.0))
                            .font_weight(FontWeight(650.0))
                            .text_color(ink)
                            .child(time(pull.ms(), fine)),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .line_height(px(15.0))
                            .font_weight(FontWeight(500.0))
                            .text_color(ink.opacity(0.76))
                            .child(hint),
                    ),
            )
            .into_any_element()
    }
}
