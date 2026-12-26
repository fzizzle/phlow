//! The picture of Line by Line: a cover with a line of the song on it every few
//! rows, each as high as the song is there. It is painted once, on a worker, in
//! pieces that the window can put together anew in every frame without another upload.
//!
//! First comes the *field*: the cover at the size it has in the window, and its
//! colours in the room around it. The *bed* is the field with every line lying flat
//! on it. Over it stand the *ridges*, what rises above a line, cut where they are
//! lowest. A ridge is made higher or lower by stretching it up from its line. The
//! lines are painted from the top down, so each hides what stands behind it.
//!
//! A ridge shows the field as well. At its foot that is the row it stands on, so it
//! has no seam however high it is. Down from its crest the rows follow each other as
//! they do on the cover, so what is seen of a ridge goes on in the next one.

use std::ops::Range;
use std::sync::Arc;

use gpui::RenderImage;
use image::{Frame as Picture, Rgba, RgbaImage};

use super::pulse::Ruled;
use super::work::{Off, apart, hands, share};

/// Pieces that a line is cut into: half beats, for most songs.
pub(super) const PIECES: usize = 16;
/// The most columns and rows of the bed.
const WIDEST: u32 = 3840;
const TALLEST: u32 = 2160;
/// Pixels in all ridges together, for each pixel of the bed, and at most.
const RIDGES: (f32, f32) = (2.6, 9.0e6);

type Rgb = [f32; 3];

fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// A colour, channel by channel. Millions of these are made, also without an optimiser.
#[inline(always)]
fn each(of: impl Fn(usize) -> f32) -> Rgb {
    [of(0), of(1), of(2)]
}

fn blend(a: Rgb, b: Rgb, t: f32) -> Rgb {
    each(|k| mix(a[k], b[k], t))
}

pub(super) fn step(from: f32, to: f32, x: f32) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn light(c: Rgb) -> f32 {
    0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]
}

/// A byte of a picture. `at` spreads the rounding, or a dark ground shows its steps.
fn byte(v: f32, (x, y): (usize, usize)) -> u8 {
    let n = (0.067_110_56 * x as f32 + 0.005_837_15 * y as f32).fract();
    // A conversion to a byte stops at its ends by itself.
    (v * 255.0 + (52.982_918 * n).fract()) as u8
}

// ----------------------------------------------------------------- the cover

/// What a cover is drawn on, if it is a drawing on a card.
struct Face {
    /// How much of it is bare card, as dark as the room: such a cover is brought closer.
    bare: f32,
    /// Where on it there is more than card, across and down.
    drawn: Option<[(f32, f32); 2]>,
    card: Rgb,
}

impl Face {
    /// Looks at a few thousand of the pixels of a square.
    fn look(side: usize, at: impl Fn(usize, usize) -> Rgb) -> Self {
        if side < 16 {
            return Self { bare: 0.0, drawn: None, card: [1.0; 3] };
        }
        let margin = side / 100 + 1;
        let every = (side / 128).max(1);
        let card = at(margin, margin);
        let (mut x, mut y) = ((side, 0), (side, 0));
        for r in (margin..side - margin).step_by(every) {
            for c in (margin..side - margin).step_by(every) {
                let p = at(c, r);
                if (0..3).map(|k| (p[k] - card[k]).abs()).sum::<f32>() > 0.35 {
                    (x, y) = ((x.0.min(c), x.1.max(c)), (y.0.min(r), y.1.max(r)));
                }
            }
        }
        let drawn = (x.1.saturating_sub(x.0)).max(y.1.saturating_sub(y.0)) as f32 / side as f32;
        let dark = 1.0 - step(0.12, 0.25, light(card));
        // One colour all over is no picture on a card.
        let bare = if drawn == 0.0 { 0.0 } else { ((0.86 - drawn) / 0.26).clamp(0.0, 1.0) * dark };
        let drawn = (drawn > 0.0).then(|| [x, y].map(|(a, b)| (a as f32 / side as f32, b as f32 / side as f32)));
        Self { bare, drawn, card }
    }
}

/// How much of a cover is bare card. Looks at a sprite, blue first.
pub(super) fn bare(bytes: &[u8], w: usize, h: usize) -> f32 {
    let side = w.min(h);
    if bytes.len() < w * h * 4 {
        return 0.0;
    }
    let (left, top) = ((w - side) / 2, (h - side) / 2);
    let at = |x: usize, y: usize| {
        let i = ((top + y) * w + left + x) * 4;
        [bytes[i + 2], bytes[i + 1], bytes[i]].map(|v| f32::from(v) / 255.0)
    };
    Face::look(side, at).bare
}

/// The square in the middle of a cover, which is all that a sheet is drawn from. It is
/// read where it already is. A copy for each sheet left its room behind on every
/// worker that had made one.
pub(super) struct Cover {
    image: Arc<RenderImage>,
    /// Pixels in a row of the image, the first one of the square, and its side.
    wide: usize,
    first: usize,
    side: usize,
}

impl Cover {
    /// Takes a sprite, blue first, without its outermost `margin` pixels.
    pub(super) fn new(image: Arc<RenderImage>, margin: usize) -> Option<Self> {
        let (w, h) = (image.size(0).width.0.max(0) as usize, image.size(0).height.0.max(0) as usize);
        let side = w.min(h).checked_sub(2 * margin).filter(|side| *side > 0)?;
        if image.as_bytes(0)?.len() < w * h * 4 {
            return None;
        }
        // As if the margin were cut off first.
        let (left, top) = (margin + (w - 2 * margin - side) / 2, margin + (h - 2 * margin - side) / 2);
        Some(Self { image, wide: w, first: top * w + left, side })
    }

    /// Reads the pixel at `x`, `y` of the square.
    fn pixels(&self) -> impl Fn(usize, usize) -> Rgb + '_ {
        let bytes = self.image.as_bytes(0).unwrap_or(&[]);
        move |x, y| {
            let i = (self.first + y * self.wide + x) * 4;
            [bytes[i + 2], bytes[i + 1], bytes[i]].map(|v| f32::from(v) / 255.0)
        }
    }
}

/// A record without a cover: its colour, and a disc in it.
pub(super) fn blank(tone: [u8; 3]) -> Cover {
    const SIDE: usize = 512;
    let tone = tone.map(|c| f32::from(c) / 255.0 + 0.05);
    let mut raw = apart(SIDE * SIDE * 4);
    for (i, pixel) in raw.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let part = |at: usize| (at as f32 + 0.5) / SIDE as f32 - 0.5;
        let (u, v) = (part(i % SIDE), part(i / SIDE));
        let far = u.hypot(v);
        let on = |r: f32| 1.0 - step(r - 0.004, r + 0.004, far);
        // The light on a record lies in two fans.
        let fans = (2.0 * v.atan2(u) + 0.9).cos().max(0.0).powi(4);
        let l = mix(1.15 - 0.5 * (v + 0.5), mix(0.42, 2.1, fans), on(0.40));
        let l = mix(mix(l, 2.3, on(0.14)), 0.3, on(0.022));
        let c = tone.map(|c| ((c * l).min(1.0) * 255.0) as u8);
        *pixel = [c[2], c[1], c[0], 255];
    }
    let disc = RgbaImage::from_raw(SIDE as u32, SIDE as u32, raw).expect("a disc has the size of its picture");
    let image = Arc::new(RenderImage::new(vec![Picture::new(disc)]));
    Cover { image, wide: SIDE, first: 0, side: SIDE }
}

// ----------------------------------------------------------------- the place

/// Where everything of the picture is, in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Plan {
    pub(super) w: f32,
    pub(super) h: f32,
    pub(super) scale: f32,
    /// Design pixels: larger in a large window.
    pub(super) u: f32,
    /// The cover's corner and its side.
    pub(super) cover: (f32, f32, f32),
    /// The first line and the end of the last.
    pub(super) zone: (f32, f32),
    /// The left end of the lines and their length.
    pub(super) span: (f32, f32),
    /// Where the picture fades into the ground under it.
    pub(super) fade: (f32, f32),
    reach: f32,
    bare: f32,
}

impl Plan {
    /// `foot` is where the playbar begins.
    pub(super) fn new(w: f32, h: f32, foot: f32, scale: f32, bare: f32) -> Self {
        let slim = w < 760.0;
        let u = if slim { (w / 400.0).clamp(0.85, 1.25) } else { (w / 1280.0).min(h / 800.0).clamp(0.72, 2.4) };
        // A Mac window is dragged by its top: the cover begins under that.
        let (top, bottom) = ((14.0 * u).max(crate::layout::DRAG_HEIGHT), (foot - 8.0 * u).max(60.0));
        let room = (bottom - top).max(40.0);
        let side = w.min(room) * (1.0 + 0.4 * bare);
        let y = top + (room - side) * if slim { 0.4 } else { 0.5 };
        let from = (y + side * 0.08).max((58.0 * u).min(room * 0.2));
        let to = (y + side * 0.97).min(bottom - 24.0 * u * bare - 6.0 * u).max(from + 20.0);
        Self {
            w,
            h,
            scale,
            u,
            cover: ((w - side) / 2.0, y, side),
            zone: (from, to),
            span: if slim { (-w * 0.06, w * 1.12) } else { (w * 0.03, w * 0.94) },
            fade: (bottom - 10.0 * u * bare, bottom + 34.0 * u),
            reach: if slim { ((room - side) * 0.62 / side).max(0.07) } else { 0.07 },
            bare,
        }
    }

    /// As many lines as can still be told apart.
    pub(super) fn most(&self) -> usize {
        ((self.zone.1 - self.zone.0) / 5.0).max(4.0) as usize
    }

    pub(super) fn pitch(&self, lines: usize) -> f32 {
        (self.zone.1 - self.zone.0) / lines as f32
    }

    /// The height of the highest ridge at the line that plays.
    pub(super) fn high(&self, lines: usize) -> f32 {
        let u = self.u;
        (self.pitch(lines) * 7.0).clamp(34.0 * u, 76.0 * u) * mix(0.86, 1.05, self.bare)
    }

    /// How high the lines stand away from the music.
    pub(super) fn rest(&self) -> f32 {
        mix(0.5, 0.86, self.bare)
    }

    /// The line, and as its fraction the place along it, that `x`, `y` points at.
    pub(super) fn line_at(&self, x: f32, y: f32, lines: usize) -> f32 {
        let line = ((y - self.zone.0) / self.pitch(lines) + 0.35).clamp(0.0, lines as f32 - 0.001).floor();
        line + ((x - self.span.0) / self.span.1).clamp(0.0, 0.999)
    }
}

/// What the lines are drawn on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Ground {
    pub(super) color: Rgb,
    /// The dark colour that the record gives a room, also where the ground is the theme's.
    pub(super) tinge: Rgb,
    /// Ink on paper, instead of light in a dark room.
    pub(super) paper: bool,
}

// ----------------------------------------------------------------- the sheet

/// What rises above one line, in one of its pieces.
#[derive(Clone, Copy, Debug)]
pub(super) struct Ridge {
    pub(super) piece: usize,
    /// Its columns of the bed.
    pub(super) cols: (u32, u32),
    /// Whether it lies down into the cover while the music rests. Those beside the cover
    /// stay, and so do those that are the drawing on it.
    pub(super) lies: bool,
    /// The height that it was painted for, against that of the line that plays.
    pub(super) drawn: f32,
    /// How high its picture is at that height, in device pixels, and the row under it.
    pub(super) tall: f32,
    pub(super) below: f32,
    /// How much of a drum's lift it takes alone, so that no step shows at its ends.
    pub(super) give: f32,
    /// Which pictures of its line are this ridge, and the light on it.
    pub(super) face: usize,
    pub(super) glow: usize,
}

pub(super) struct Row {
    pub(super) image: Option<Arc<RenderImage>>,
    pub(super) ridges: Vec<Ridge>,
    /// The device row that the ridges stand on.
    pub(super) foot: f32,
}

/// A frame of the bed. The next row on either side is included for bilinear
/// sampling when the window stretches a sheet during a resize. Only the rows
/// in `body` are ever shown, so the two neighbours never blend twice.
pub(super) struct Strip {
    pub(super) body: Range<usize>,
    pub(super) stored: Range<usize>,
}

fn strip(rows: usize, count: usize, i: usize) -> Strip {
    let body = i * rows / count..(i + 1) * rows / count;
    let stored = body.start.saturating_sub(1)..(body.end + 1).min(rows);
    Strip { body, stored }
}

pub(super) struct Sheet {
    pub(super) plan: Plan,
    pub(super) ruled: Ruled,
    pub(super) bed: Arc<RenderImage>,
    /// The size of the bed in the window, in device pixels, and its columns.
    pub(super) size: (f32, f32),
    pub(super) cols: u32,
    pub(super) rows: Vec<Row>,
    /// Where along a line the highest point of each piece is.
    pub(super) peaks: [f32; PIECES],
    relief: Relief,
}

impl Sheet {
    pub(super) fn bed_rows(&self) -> usize {
        (self.size.1 as u32).min(TALLEST) as usize
    }

    pub(super) fn strips(&self) -> impl Iterator<Item = Strip> {
        let rows = self.bed_rows();
        let count = self.bed.frame_count();
        (0..count).map(move |i| strip(rows, count, i))
    }

    pub(super) fn images(&self) -> impl Iterator<Item = Arc<RenderImage>> + '_ {
        std::iter::once(self.bed.clone()).chain(self.rows.iter().filter_map(|r| r.image.clone()))
    }

    /// How high the crest of `ridge` is painted at `line`, in parts of its picture.
    pub(super) fn crest(&self, ridge: &Ridge, line: f32) -> f32 {
        let (i, x) = (line as usize, self.relief.span.0 + self.relief.span.1 * line.fract());
        self.relief.at(&self.ruled, i, x, ridge.drawn) / ridge.tall
    }

    /// How far above its foot a line that lies flat is drawn, in device pixels.
    pub(super) fn thread(&self) -> f32 {
        self.relief.thread
    }

    /// How bright the picture is around `x`, `y`, from 0 to 1. In device pixels, like its size.
    pub(super) fn light_at(&self, x: f32, y: f32) -> f32 {
        let (rows, wide) = (self.bed_rows(), self.size.0 / self.cols as f32);
        let tall = self.size.1 / rows as f32;
        let at = |x: f32, y: f32| {
            let (col, row) = (((x / wide).max(0.0) as usize).min(self.cols as usize - 1), ((y / tall).max(0.0) as usize).min(rows - 1));
            let (i, strip) = self.strips().enumerate().find(|(_, s)| s.body.contains(&row))?;
            let from = ((row - strip.stored.start) * self.cols as usize + col) * 4;
            let p = self.bed.as_bytes(i)?.get(from..from + 3)?;
            Some(light([p[2], p[1], p[0]].map(|v| f32::from(v) / 255.0)))
        };
        // Points enough that no single line or letter decides.
        let near = 5.0 * self.plan.u * self.plan.scale;
        let step = |i: usize| (i as f32 - 2.0) * near / 2.0;
        (0..25).filter_map(|i| at(x + step(i % 5), y + step(i / 5))).sum::<f32>() / 25.0
    }

    /// Bytes of all its pictures.
    #[cfg(test)]
    pub(super) fn bytes(&self) -> usize {
        let of = |i: &RenderImage| (0..i.frame_count()).map(|n| i.size(n).width.0 as usize * i.size(n).height.0 as usize * 4).sum::<usize>();
        self.images().map(|i| of(&i)).sum()
    }
}

// ----------------------------------------------------------------- the field

/// Along one side of the field, which source pixels make each of its pixels, and how
/// much of each: a cubic, as wide as the cover is made smaller.
struct Taps {
    many: usize,
    from: Vec<isize>,
    much: Vec<f32>,
}

impl Taps {
    /// For `len` pixels whose middles are at `at` in the source, `per` source pixels apart.
    fn new(len: usize, per: f32, at: impl Fn(usize) -> f32) -> Self {
        let wide = per.max(1.0);
        let many = (4.0 * wide).ceil() as usize;
        let mut out = Self { many, from: Vec::with_capacity(len), much: Vec::with_capacity(len * many) };
        for i in 0..len {
            let middle = at(i) - 0.5;
            let from = (middle - 2.0 * wide).floor() as isize + 1;
            let all = (0..many as isize).map(|k| cubic(((from + k) as f32 - middle) / wide));
            let sum: f32 = all.clone().sum();
            out.much.extend(all.map(|v| v / sum));
            out.from.push(from);
        }
        out
    }

    /// The pixel `i` of a row or column of `side` source pixels. A larger picture has
    /// no light or dark rims that the smaller one does not have.
    #[inline(always)]
    fn take(&self, i: usize, side: usize, of: impl Fn(usize) -> Rgb) -> Rgb {
        let (mut sum, mut low, mut high) = ([0.0f32; 3], [1.0f32; 3], [0.0f32; 3]);
        for (k, much) in self.much[i * self.many..][..self.many].iter().enumerate() {
            let c = of((self.from[i] + k as isize).clamp(0, side as isize - 1) as usize);
            for n in 0..3 {
                sum[n] += c[n] * much;
                low[n] = low[n].min(c[n]);
                high[n] = high[n].max(c[n]);
            }
        }
        each(|n| sum[n].clamp(low[n], high[n]))
    }
}

/// Catmull and Rom's curve through the pixels.
fn cubic(x: f32) -> f32 {
    let x = x.abs();
    if x < 1.0 {
        (1.5 * x - 2.5) * x * x + 1.0
    } else if x < 2.0 {
        ((-0.5 * x + 2.5) * x - 4.0) * x + 2.0
    } else {
        0.0
    }
}

/// The colours of a cover without any of its shapes, also some way past its edges.
struct Mood(Vec<Rgb>);

impl Mood {
    /// Points along a side, and how far past the cover they go, in parts of its side.
    const SIDE: usize = 24;
    const PAST: f32 = 0.3;

    fn new(cover: &Cover) -> Self {
        const SMALL: usize = 24;
        let (at, side) = (cover.pixels(), cover.side);
        let small: Vec<Rgb> = (0..SMALL * SMALL)
            .map(|i| {
                let part = |n: usize| n * side / SMALL..((n + 1) * side / SMALL).max(n * side / SMALL + 1).min(side);
                let every = (side / SMALL / 8).max(1);
                let (rows, cols) = (part(i / SMALL), part(i % SMALL));
                mean(rows.step_by(every).flat_map(|y| cols.clone().step_by(every).map(move |x| (x, y))).map(|(x, y)| at(x, y)))
            })
            .collect();
        let near = |point: usize, n: usize| {
            let at = point as f32 / (Self::SIDE - 1) as f32 * (1.0 + 2.0 * Self::PAST) - Self::PAST;
            let far = ((n as f32 + 0.5) / SMALL as f32 - at.clamp(0.0, 1.0)) / 0.15;
            (-0.5 * far * far).exp()
        };
        let point = |i: usize| {
            let (mut sum, mut all) = ([0.0; 3], 0.0);
            for (n, c) in small.iter().enumerate() {
                let much = near(i % Self::SIDE, n % SMALL) * near(i / Self::SIDE, n / SMALL);
                sum = each(|k| sum[k] + c[k] * much);
                all += much;
            }
            sum.map(|v| v / all)
        };
        Self((0..Self::SIDE * Self::SIDE).map(point).collect())
    }

    /// At `u`, `v` of the cover, which are 0 and 1 at its edges.
    fn at(&self, u: f32, v: f32) -> Rgb {
        let last = (Self::SIDE - 1) as f32;
        let at = |x: f32| ((x + Self::PAST) / (1.0 + 2.0 * Self::PAST) * last).clamp(0.0, last - 0.001);
        let ((x, y), row) = ((at(u), at(v)), |y: usize| y * Self::SIDE);
        let across = |y: usize| blend(self.0[row(y) + x as usize], self.0[row(y) + x as usize + 1], x.fract());
        blend(across(y as usize), across(y as usize + 1), y.fract())
    }
}

fn mean(all: impl Iterator<Item = Rgb>) -> Rgb {
    let (sum, n) = all.fold(([0.0; 3], 0.0f32), |(s, n), c| (each(|k| s[k] + c[k]), n + 1.0));
    sum.map(|v| v / n.max(1.0))
}

// ----------------------------------------------------------------- the lines

/// How high the lines stand, wherever that is asked.
#[derive(Clone, Debug)]
struct Relief {
    /// The left end of the lines and their length, in device pixels.
    span: (f32, f32),
    /// Where the cover begins and ends. Nothing is raised right there, so that its
    /// edge stays straight.
    clear: (f32, f32),
    /// How long a line takes to come up from there.
    slack: f32,
    /// The highest ridge.
    high: f32,
    /// What a line that lies flat takes of the rows above its own.
    thread: f32,
    /// How much of its height the first line has room for, and how much more each line
    /// after it: on the cover, up to the edge of that, and beside it, up to the window's.
    room: [(f32, f32); 2],
    /// On a drawing of lines ours move where its own do: how much, in each column of the
    /// field, and how wide those are.
    moves: Option<Arc<[f32]>>,
    wide: f32,
}

impl Relief {
    fn new(plan: &Plan, clear: (f32, f32), lines: usize, moves: Option<Arc<[f32]>>, wide: f32) -> Self {
        let scale = plan.scale;
        // At the music, with a drum under it.
        let tallest = plan.high(lines) * 1.4;
        let room = |above: f32| (above / tallest, plan.pitch(lines) / tallest);
        Self {
            span: (plan.span.0 * scale, plan.span.1 * scale),
            clear,
            slack: 40.0 * plan.u * scale,
            high: plan.high(lines) * scale,
            thread: 2.0 * hair(scale),
            room: [room(plan.zone.0 - plan.cover.1.max(0.0)), room(plan.zone.0)],
            moves,
            wide,
        }
    }

    /// The height of a line at `x` device pixels, with its thread. `of` is that of
    /// the line that plays.
    fn at(&self, ruled: &Ruled, line: usize, x: f32, of: f32) -> f32 {
        let along = (x - self.span.0) / self.span.1;
        let ends = step(0.0, 0.2, along) * (1.0 - step(0.8, 1.0, along));
        let near = (x - self.clear.0).abs().min((x - self.clear.1).abs());
        let calm = ends * step(0.0, self.slack, near);
        if calm <= 0.0 {
            return self.thread;
        }
        let beside = x < self.clear.0 || x > self.clear.1;
        let (first, more) = self.room[usize::from(beside)];
        let room = (first + more * line as f32).min(1.0);
        let moves = self.moves.as_ref().filter(|_| !beside).and_then(|m| m.get((x / self.wide) as usize));
        let own = moves.map_or(1.0, |m| 0.2 + 1.1 * m);
        let h = ruled.height(line, along).max(0.0) * calm * room * own * of * self.high;
        // What is hardly a ridge lies flat, so that none begins with a step.
        let least = 1.4 * self.thread;
        self.thread + h - least * (1.0 - (-h / least).exp())
    }
}

/// Device pixels that a hairline is wide.
fn hair(scale: f32) -> f32 {
    (scale * 0.7).round().max(1.0)
}

/// The picture of a ridge, and that of the light on it.
type Canvas = [RgbaImage; 2];

/// One column of a ridge.
struct Slice {
    /// Its column of the field.
    c: usize,
    column: Column,
    /// How high it is, how steep, and how much of the way down is away from the crest.
    h: f32,
    slope: f32,
    lean: f32,
    hold: f32,
    /// 0 for a line that lies flat, 1 for one that stands.
    rise: f32,
    /// Whether it is on a drawing of lines.
    drawn: bool,
    /// The colour of its crest, and how soft that has to be: no finer than its picture.
    ink: Rgb,
    soft: f32,
}

impl Slice {
    /// How much of what makes it a ridge is left `d` under its crest. At its foot that is
    /// nothing: there the bed begins.
    fn stay(&self, d: f32) -> f32 {
        self.rise * (1.0 - (d / self.h).min(1.0).powi(3))
    }
}

/// What a column is to the lines.
#[derive(Clone, Copy, Default)]
struct Column {
    /// Whether the cover is there.
    clear: bool,
    /// How much of a line is seen.
    seen: f32,
}

/// The dark card of a drawing. The room takes its place, so that the drawing is all
/// there is.
struct Card {
    color: Rgb,
    /// The device rows that are drawn on.
    drawn: (f32, f32),
    /// Whether it is lines itself, as on Unknown Pleasures. Ours take their place, in their
    /// ink and with nothing but the room below.
    lined: bool,
}

/// How much the lines of a drawing move, from its left to its right, or None if it is
/// not one of lines: those change all the time on the way down, and little across.
fn lined(cover: &Cover, [(left, right), (top, bottom)]: [(f32, f32); 2]) -> Option<Vec<f32>> {
    let at = |x: f32| ((x * cover.side as f32) as usize).min(cover.side - 2);
    let (cols, rows) = (at(left)..at(right), at(top)..at(bottom));
    let pixel = cover.pixels();
    let l = |x, y| light(pixel(x, y));
    let of = |f: &dyn Fn(usize, usize) -> f32, x: usize| rows.clone().map(|y| f(x, y)).sum::<f32>() / rows.len().max(1) as f32;
    let across: Vec<f32> = cols.clone().map(|x| of(&|x, y| (l(x + 1, y) - l(x, y)).abs(), x)).collect();
    let down: f32 = cols.map(|x| of(&|x, y| (l(x, y + 1) - l(x, y)).abs(), x)).sum::<f32>() / across.len().max(1) as f32;
    let mean = across.iter().sum::<f32>() / across.len().max(1) as f32;
    if across.len() < 32 || down < 0.08 || down < 1.6 * mean {
        return None;
    }
    let reach = across.len() / 24;
    let near = |i: usize| &across[i.saturating_sub(reach)..(i + reach + 1).min(across.len())];
    let soft: Vec<f32> = (0..across.len()).map(|i| near(i).iter().sum::<f32>() / near(i).len() as f32).collect();
    let (least, most) = soft[reach..soft.len() - reach].iter().fold((1.0f32, 0.0f32), |(a, b), v| (a.min(*v), b.max(*v)));
    Some(soft.into_iter().map(|v| ((v - least) / (most - least).max(1e-3)).clamp(0.0, 1.0)).collect())
}

struct Painter<'a> {
    plan: &'a Plan,
    ruled: &'a Ruled,
    ground: Ground,
    relief: Relief,
    cols: usize,
    rows: usize,
    /// Device pixels to a column, and to a row.
    wide: f32,
    tall: f32,
    /// In device pixels: the first line, and from one to the next.
    top: f32,
    pitch: f32,
    hair: f32,
    /// The colour of a line where the cover has none.
    hue: Rgb,
    /// For a drawing on a card.
    card: Option<Card>,
    columns: Vec<Column>,
    /// The cover and the room, blue first.
    field: Vec<u8>,
}

impl<'a> Painter<'a> {
    fn new(cover: &Cover, ruled: &'a Ruled, plan: &'a Plan, ground: Ground, (cols, tall): (usize, f32), off: &Off) -> Option<Self> {
        let (lines, scale) = (ruled.lines(), plan.scale);
        // A very tall window has a field of fewer rows, stretched.
        let rows = (tall as usize).clamp(1, TALLEST as usize);
        let (x, y, side) = (plan.cover.0 * scale, plan.cover.1 * scale, (plan.cover.2 * scale).round());
        let place = (x.round(), y.round(), side);
        let wide = plan.w * scale / cols as f32;
        let face = Face::look(cover.side, cover.pixels());
        // A drawing on a card that is as dark as the room has no edge but its own.
        let on_card = face.drawn.filter(|_| plan.bare > 0.5);
        let moves: Option<Arc<[f32]>> = on_card.and_then(|drawn| {
            let (moves, (from, to)) = (lined(cover, drawn)?, drawn[0]);
            let along = |c: usize| (((c as f32 + 0.5) * wide - place.0) / side - from) / (to - from);
            let last = moves.len() - 1;
            let at = |x: f32| mix(moves[x as usize], moves[(x as usize + 1).min(last)], x.fract());
            Some((0..cols).map(|c| at((along(c) * moves.len() as f32 - 0.5).clamp(0.0, last as f32))).collect())
        });
        let card = on_card.map(|[_, (from, to)]| Card {
            color: face.card,
            drawn: (place.1 + side * (from - 0.004), place.1 + side * (to + 0.012)),
            lined: moves.is_some(),
        });
        let clear = match face.drawn {
            Some([(from, to), _]) if card.is_some() => (place.0 + side * (from - 0.003), place.0 + side * (to + 0.003)),
            _ => (place.0, place.0 + side),
        };
        let clear = (((clear.0 / wide).round() * wide), ((clear.1 / wide).round() * wide));
        let column = |c: usize| {
            let x = (c as f32 + 0.5) * wide;
            let out = (clear.0 - x).max(x - clear.1);
            Column { clear: out < 0.0, seen: if out < 0.0 { 1.0 } else { 1.0 - 0.85 * step(0.0, 0.6 * side, out) } }
        };
        let most = ground.tinge.into_iter().fold(0.001, f32::max);
        let mut out = Self {
            plan,
            ruled,
            ground,
            relief: Relief::new(plan, clear, lines, moves, wide),
            cols,
            rows,
            wide,
            tall: tall / rows as f32,
            top: plan.zone.0 * scale,
            pitch: plan.pitch(lines) * scale,
            hair: hair(scale),
            hue: ground.tinge.map(|v| mix(v / most, 1.0, 0.45)),
            card,
            columns: (0..cols).map(column).collect(),
            field: Vec::new(),
        };
        out.field = out.paint_field(cover, place, off)?;
        Some(out)
    }

    /// The cover in its place in the window, and around it a room in its colours.
    fn paint_field(&self, cover: &Cover, (left, top, side): (f32, f32, f32), off: &Off) -> Option<Vec<u8>> {
        let per = cover.side as f32 / side;
        let inside = |from: f32, each: f32, n: usize| {
            let first = |x: f32| ((x / each - 0.5).ceil().max(0.0) as usize).min(n);
            first(from)..first(from + side)
        };
        let (xs, ys) = (inside(left, self.wide, self.cols), inside(top, self.tall, self.rows));
        let place = |from: f32, each: f32, first: usize| move |i: usize| (((first + i) as f32 + 0.5) * each - from) * per;
        let across = Taps::new(xs.len(), per * self.wide, place(left, self.wide, xs.start));
        let down = Taps::new(ys.len(), per * self.tall, place(top, self.tall, ys.start));

        // First as wide as in the window, then as high. In between there is room for
        // more than a byte holds.
        const FINE: f32 = 65_280.0;
        let mut hands = vec![(); hands()];
        let mut half = apart::<[u16; 3]>(xs.len() * cover.side);
        let at = cover.pixels();
        share(&mut half, xs.len(), &mut hands, off, |_, y, row| {
            for (i, out) in row.iter_mut().enumerate() {
                *out = across.take(i, cover.side, |x| at(x, y)).map(|v| (v * FINE + 0.5) as u16);
            }
        })?;

        let mood = Mood::new(cover);
        let mut field = apart(self.cols * self.rows * 4);
        share(&mut field, self.cols * 4, &mut hands, off, |_, y, row| {
            let py = (y as f32 + 0.5) * self.tall;
            let low = 1.0 - step(self.plan.fade.0 * self.plan.scale, self.plan.fade.1 * self.plan.scale, py);
            // The light in the room goes on into the ground without an end.
            let dusk = 1.0 - step(0.3 * self.plan.h, self.plan.fade.1, py / self.plan.scale);
            let v = (py - top) / side;
            for (x, pixel) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let u = ((x as f32 + 0.5) * self.wide - left) / side;
                let room = || self.room(&mood, u, v, dusk);
                // A drawing of lines ends a few pixels past where it was found, and what is
                // left beside ours would be a dotted row.
                let past = self.card.as_ref().is_some_and(|c| c.lined) && !self.columns[x].clear;
                let c = if !past && xs.contains(&x) && ys.contains(&y) {
                    let c = down.take(y - ys.start, cover.side, |n| half[n * xs.len() + x - xs.start].map(f32::from));
                    let c = c.map(|v| v / FINE);
                    self.card.as_ref().map_or(c, |card| {
                        let room = room();
                        each(|k| mix(room[k], 1.0, ((c[k] - card.color[k]) / (1.0 - card.color[k])).max(0.0)))
                    })
                } else {
                    room()
                };
                let c = blend(self.ground.color, c, low);
                let q = |v: f32| byte(v, (x, y));
                *pixel = [q(c[2]), q(c[1]), q(c[0]), 255];
            }
        })?;
        Some(field)
    }

    /// The room at `u`, `v` of a drawing on a card, darkest behind it.
    fn around(&self, u: f32, v: f32) -> Rgb {
        let far = (u - 0.5).hypot(v - 0.5);
        self.ground.color.map(|c| c * (0.70 + 0.30 * step(0.2, 0.9, far)))
    }

    /// The room at `u`, `v` of a cover with the colours `mood`. `dusk` is how much of
    /// the cover's light is left there.
    fn room(&self, mood: &Mood, u: f32, v: f32, dusk: f32) -> Rgb {
        let ground = self.ground.color;
        if self.card.is_some() {
            return self.around(u, v);
        }
        let far = (-u).max(u - 1.0).max(0.0).hypot((-v).max(v - 1.0).max(0.0));
        let near = (-(far / 0.42).powf(1.25)).exp() * dusk;
        // A bright cover lights the room, but is brighter than it. What is white on it
        // gives light and leaves the colour to the others.
        let most = |c: Rgb| c.into_iter().fold(0.001, f32::max);
        let mood = mood.at(u, v);
        let much = most(mood);
        if self.ground.paper {
            // Paper only takes a tint, and hardly one from the dark.
            let tint = 0.4 * near * mix(0.2, 1.0, much);
            return each(|k| ground[k] * (1.0 - tint * (1.0 - mood[k] / much)));
        }
        let own = 1.0 - mood.into_iter().fold(1.0, f32::min) / much;
        let hue = blend(ground.map(|v| v / most(ground)), mood.map(|v| v / much), step(0.05, 0.6, own) * 0.75);
        let shadow = 1.0 - 0.4 * (-far / 0.022).exp();
        let lit = hue.map(|v| v * mix(0.06, 0.40, much.powf(0.8)));
        // Light makes a bright page no darker.
        blend(ground, each(|k| lit[k].max(0.9 * ground[k])), near).map(|v| v * shadow)
    }

    /// The field in the column `c`, at `row` rows from the top.
    #[inline(always)]
    fn sample(&self, c: usize, row: f32) -> Rgb {
        let row = (row - 0.5).clamp(0.0, (self.rows - 1) as f32);
        let at = |y: usize| -> Rgb {
            let i = (y.min(self.rows - 1) * self.cols + c) * 4;
            [self.field[i + 2], self.field[i + 1], self.field[i]].map(|v| f32::from(v) / 255.0)
        };
        blend(at(row as usize), at(row as usize + 1), row.fract())
    }

    /// The room alone in the column `c` at a device row, under a drawing.
    fn empty(&self, c: usize, at: f32) -> Rgb {
        if self.card.is_none() {
            return self.ground.color;
        }
        let (x, y, side) = self.plan.cover;
        let part = |at: f32, from: f32| (at / self.plan.scale - from) / side;
        self.around(part((c as f32 + 0.5) * self.wide, x), part(at, y))
    }

    /// The two halves of a line on `base` where it lies flat: a thread, lit from above,
    /// and its shadow. On a dark cover one sees the one, on a bright cover the other,
    /// and neither is brighter or darker for it.
    #[inline(always)]
    fn thread(&self, base: Rgb, column: Column) -> [Rgb; 2] {
        let Column { clear, seen } = column;
        // Over and under a drawing there is only the room.
        let clear = clear && self.card.is_none();
        let l = light(base);
        if self.on_paper(column) {
            return [base.map(|v| v + 0.06 * (1.0 - l)), base.map(|v| v * (1.0 - 0.3 * seen * l))];
        }
        let glow = if clear { 0.085 } else { 0.17 } * seen * (1.0 - l).powi(2);
        let deep = if clear { 0.05 + 0.13 * l } else { 0.16 } * seen;
        // Light over what is there, which shows less the brighter that is: grey stays grey.
        [each(|k| base[k] * (1.0 + 0.10 * seen) + self.hue[k] * glow * (1.0 - base[k])), base.map(|v| v * (1.0 - deep))]
    }

    /// Whether the device row `at` is on a drawing of lines.
    fn on_lines(&self, at: f32) -> bool {
        self.card.as_ref().is_some_and(|c| c.lined && (c.drawn.0..c.drawn.1).contains(&at))
    }

    /// The foot of a line, on a whole row of the field.
    fn foot(&self, line: isize) -> f32 {
        ((self.top + line as f32 * self.pitch) / self.tall).round() * self.tall
    }

    /// How high the lines stand in the columns of the field, painted for `of` the
    /// height of the line that plays: on the cover, and beside it.
    fn heights(&self, line: usize, of: [f32; 2], out: &mut [f32]) {
        for (c, (out, column)) in out.iter_mut().zip(&self.columns).enumerate() {
            let of = if column.clear { of[0] } else { of[1] };
            *out = self.relief.at(self.ruled, line, (c as f32 + 0.5) * self.wide, of);
        }
    }

    fn slope(&self, heights: &[f32], c: usize) -> f32 {
        let (a, b) = (c.saturating_sub(1), (c + 1).min(heights.len() - 1));
        (heights[b] - heights[a]) / ((b - a).max(1) as f32 * self.wide)
    }

    /// The field with every line lying flat on it.
    fn bed(&self, off: &Off) -> Option<Arc<RenderImage>> {
        // GPUI uploads one frame on its first use. About 2.5 MiB each gives a dozen
        // uploads across a 4K wipe. Paint straight into the final frames.
        let (rows, stride) = (self.rows, self.cols * 4);
        let count = (rows * stride).div_ceil(2560 * 1024);
        let mut frames: Vec<_> = (0..count)
            .map(|i| {
                let height = strip(rows, count, i).stored.len();
                let raw = apart(height * stride);
                RgbaImage::from_raw(self.cols as u32, height as u32, raw).expect("a row has the length of the bed")
            })
            .collect();

        // Share row references once across all strips, gutters included.
        let mut scanlines = Vec::with_capacity(rows + 2 * (count - 1));
        for (i, frame) in frames.iter_mut().enumerate() {
            scanlines.extend(strip(rows, count, i).stored.zip(frame.chunks_exact_mut(stride)));
        }
        share(&mut scanlines, 1, &mut vec![(); hands()], off, |_, _, part| {
            let (y, row) = &mut part[0];
            self.bed_row(*y, row);
        })?;
        let frames: Vec<_> = frames.into_iter().map(Picture::new).collect();
        Some(Arc::new(RenderImage::new(frames)))
    }

    /// The bed's row `y`.
    fn bed_row(&self, y: usize, row: &mut [u8]) {
        row.copy_from_slice(&self.field[y * self.cols * 4..][..self.cols * 4]);
        let from = y as f32 * self.tall;
        // The line that this row is just above of.
        let line = ((from - self.top) / self.pitch).round() as isize;
        let part = |half: f32| {
            let end = self.foot(line) - half * self.hair;
            ((from + self.tall).min(end) - from.max(end - self.hair)).max(0.0) / self.tall
        };
        let (shadow, lit) = (part(0.0), part(1.0));
        let drawn = self.on_lines(from);
        if shadow + lit <= 0.0 && !drawn {
            return;
        }
        // Past the first and the last line they fade.
        let past = (-line).max(line - self.ruled.lines() as isize).max(0) as f32;
        let past = (1.0 - step(0.0, 10.0, past)) * (1.0 - step(self.plan.fade.0, self.plan.fade.1, from / self.plan.scale));
        for (x, pixel) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let column = self.columns[x];
            if drawn && column.clear {
                // Here our lines are the drawing, as wide as where they rise.
                let c = blend(self.empty(x, from), self.ink(x, self.foot(line), 0.0), lit + 0.8 * shadow);
                *pixel = [byte(c[2], (x, y)), byte(c[1], (x, y)), byte(c[0], (x, y)), 255];
                continue;
            }
            if shadow + lit <= 0.0 {
                continue;
            }
            let base = [pixel[2], pixel[1], pixel[0]].map(|v| f32::from(v) / 255.0);
            let [a, b] = self.thread(base, Column { seen: column.seen * past, ..column });
            let c: Rgb = each(|k| base[k] + (a[k] - base[k]) * lit + (b[k] - base[k]) * shadow);
            let q = |v: f32| byte(v, (x, y));
            *pixel = [q(c[2]), q(c[1]), q(c[0]), 255];
        }
    }

    /// Empty pictures for a ridge in the columns `cols`, `tall` rows high, and for the
    /// light on it. One more column on each side and a row below, so that no neighbour
    /// in the atlas shines in. The row on top is empty and is not shown either.
    fn canvas(cols: (u32, u32), tall: u32) -> Canvas {
        let (w, rows) = (cols.1 - cols.0 + 2, tall + 1);
        [RgbaImage::new(w, rows), RgbaImage::new(w.div_ceil(2), rows.div_ceil(2))]
    }

    /// How far the shadow of a crest reaches over what is behind it.
    fn gloom(&self) -> f32 {
        (0.65 * self.pitch).max(3.0 * self.hair)
    }

    /// Paints the ridge of `line` from the column `from` on, and the light on it.
    /// Its picture is `squeeze` as high as it stands in the window.
    fn ridge(&self, line: usize, h: &[f32], from: u32, squeeze: f32, [face, glow]: &mut Canvas) {
        let (w, rows) = face.dimensions();
        let (foot, gloom) = (self.foot(line as isize), self.gloom());
        let drawn = self.on_lines(foot);
        let alone = self.card.as_ref().is_some_and(|c| c.lined);
        let slices: Vec<Slice> = (0..w as usize)
            .map(|x| {
                let c = (from as usize + x).saturating_sub(1).min(self.cols - 1);
                let (column, h, slope) = (self.columns[c], h[c], self.slope(h, c));
                let lean = 1.0 / (1.0 + slope * slope).sqrt();
                Slice {
                    c,
                    column,
                    h,
                    slope,
                    lean,
                    // How much the picture stays where it is while the line rises.
                    hold: if column.clear { 0.9 } else { 1.0 },
                    rise: step(0.0, 0.9 * self.pitch, h - self.relief.thread),
                    drawn: drawn && column.clear,
                    ink: self.ink(c, foot, h),
                    soft: 0.5 * (lean / (squeeze * self.hair)).max(1.0),
                }
            })
            .collect();
        let empty: Vec<Rgb> = slices.iter().map(|s| self.empty(s.c, foot)).collect();
        let up = |y: f32| ((rows - 1) as f32 - y) / squeeze;
        let row = |s: &Slice, d: f32| {
            // Rows follow each other as on the cover at the crest, and meet it at the foot.
            let left = (1.0 - d / s.h).clamp(0.0, 1.0);
            (foot - s.hold * s.h * left.powf(1.0 / s.hold)) / self.tall
        };
        let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        let soft = 0.5 * (1.0f32).max(1.0 / squeeze);
        for (x, y, pixel) in face.enumerate_pixels_mut() {
            let s = &slices[x as usize];
            let d = s.h - up(y as f32 + 0.5);
            if d < -gloom {
                continue;
            }
            let cover = step(-soft, soft, d * s.lean);
            // A crest leaves a shadow on what is behind it.
            const DEEP: f32 = 0.2;
            let behind = DEEP * s.rise * (1.0 + d.min(0.0) / gloom).powi(2);
            let all = cover + behind * (1.0 - cover);
            let d = d.max(0.0);
            // Between the lines of a drawing there is nothing but the room.
            let base = if alone { empty[x as usize] } else { self.sample(s.c, row(s, d)) };
            let p = self.shade(base, s, d);
            // Where only its shadow is seen, that is black. Over a low ridge there is hardly
            // one, and black would come out as a rim of dots when the picture is stretched.
            let ink = (cover / all.max(1e-4)).max(1.0 - 3.0 * behind / DEEP);
            *pixel = Rgba([q(p[2] * ink), q(p[1] * ink), q(p[0] * ink), q(all)]);
        }
        let (kx, ky) = (w as f32 / glow.width() as f32, rows as f32 / glow.height() as f32);
        let half = glow.width() as f32 / 2.0;
        for (x, y, pixel) in glow.enumerate_pixels_mut() {
            let s = &slices[(((x as f32 + 0.5) * kx) as usize).min(w as usize - 1)];
            let d = (s.h - up((y as f32 + 0.5) * ky)) * s.lean;
            let near = step(-1.2 * self.hair, 0.6 * self.hair, d) * (-(d.max(0.0) / (self.pitch * 0.5)).powi(2)).exp();
            let much = near * (0.12 + 0.88 * (s.h / self.relief.high).min(1.0)) * s.column.seen;
            // The next piece may have no light, and that is not to be seen as a step.
            let much = much * step(0.0, 0.4, 1.0 - ((x as f32 + 0.5) / half - 1.0).abs());
            let p = if self.on_paper(s.column) { s.ink.map(|v| v * 0.5) } else { blend(s.ink, self.hue, 0.35) };
            *pixel = Rgba([q(p[2]), q(p[1]), q(p[0]), q(much)]);
        }
    }

    /// Whether the lines are ink there, and not light.
    fn on_paper(&self, column: Column) -> bool {
        self.ground.paper && !column.clear
    }

    /// The colour of a crest `h` high in the column `c`.
    fn ink(&self, c: usize, foot: f32, h: f32) -> Rgb {
        let column = self.columns[c];
        let base = self.sample(c, (foot - 0.6 * h) / self.tall);
        if self.card.as_ref().is_some_and(|c| c.lined) {
            if !column.clear {
                return blend(base, self.hue, 0.72 * column.seen * column.seen);
            }
            // A drawing goes on in its own ink, wherever that is near.
            let reach = (1.5 * self.pitch) as usize;
            let near = (0..2 * reach).map(|n| self.sample(c, (foot + reach as f32 - n as f32) / self.tall));
            let ink = near.fold([0.0; 3], |m: Rgb, v| each(|k| m[k].max(v[k])));
            return blend(blend(base, self.hue, 0.6), ink, step(0.15, 0.45, light(ink)));
        }
        if self.on_paper(column) {
            return base.map(|v| v * (1.0 - 0.45 * column.seen));
        }
        let much = if column.clear { 0.36 } else { 0.55 * column.seen };
        each(|k| base[k] + (self.hue[k] - base[k]).max(0.0) * much)
    }

    /// The colour `d` under the crest of a slice, where the field has the colour `base`.
    fn shade(&self, base: Rgb, s: &Slice, d: f32) -> Rgb {
        let (clear, rise) = (s.column.clear, s.rise);
        let stay = s.stay(d);
        let deep = if self.on_paper(s.column) { 0.14 } else if clear { 0.26 } else { 0.30 };
        // Each crest is round, with the light from the left, and darkest a little below.
        let x = d / (1.1 * self.pitch);
        let lit = 1.0 + 0.3 * s.slope.clamp(-1.2, 1.2) * stay * (-1.4 * x).exp();
        let body = base.map(|v| v * lit * (1.0 - deep * stay * x * (1.0 - x).exp()));

        let down = d * s.lean / self.hair;
        let part = |from: f32| 1.0 - step(from - s.soft, from + s.soft, down);
        // Where the lines are the drawing, one that lies flat is seen as well, and all of them
        // are drawn with a stronger hand.
        let [a, b] = if s.drawn { [s.ink, base] } else { self.thread(base, s.column) };
        let wide = if s.drawn { 1.8 } else { 1.0 + 0.4 * rise };
        let under = blend(body, blend(b, body, rise), part(2.0));
        blend(under, blend(a, s.ink, rise), part(wide)).map(|v| v.clamp(0.0, 1.0))
    }
}

/// Where to cut the lines, as parts of their length: near the half beats, where
/// all of them together are lowest, and at the edges of the cover, which are `clear`.
/// And where they are highest in between.
fn cuts(ruled: &Ruled, clear: [f32; 2]) -> ([f32; PIECES + 1], [f32; PIECES]) {
    use super::pulse::POINTS;
    let mut sum = vec![0.0f32; POINTS];
    for row in ruled.heights.as_chunks::<POINTS>().0 {
        sum.iter_mut().zip(row).for_each(|(s, h)| *s += h);
    }
    let cut = |i: usize| match i {
        0 => 0,
        PIECES => POINTS,
        _ => {
            // Just before the beat, which itself is on the half beat.
            let near = POINTS * i / PIECES - POINTS / 80;
            let reach = POINTS / PIECES / 3;
            // The nearest of equals.
            let cost = |c: usize| sum[c] * (1.0 + (c as f32 - near as f32).abs() * 0.01) + c.abs_diff(near) as f32 * 1e-4;
            (near - reach..near + reach).min_by(|a, b| cost(*a).total_cmp(&cost(*b))).unwrap_or(near)
        }
    };
    let part = |c: usize| c as f32 / POINTS as f32;
    let mut at: [f32; PIECES + 1] = std::array::from_fn(|i| part(cut(i)));
    for edge in clear.into_iter().filter(|x| (0.0..1.0).contains(x)) {
        let nearest = (1..PIECES).min_by(|a, b| (at[*a] - edge).abs().total_cmp(&(at[*b] - edge).abs()));
        at[nearest.unwrap_or(1)] = edge;
    }
    let points = |i: usize| (at[i] * POINTS as f32) as usize..(at[i + 1] * POINTS as f32) as usize;
    let peak = |i: usize| points(i).max_by(|a, b| sum[*a].total_cmp(&sum[*b])).unwrap_or(points(i).start);
    (at, std::array::from_fn(|i| part(peak(i)) + 0.5 / POINTS as f32))
}

/// Paints a song on a cover. This takes a worker some tenths of a second. None if
/// it was called `off` meanwhile.
pub(super) fn paint(cover: &Cover, ruled: Ruled, plan: Plan, ground: Ground, off: &Off) -> Option<Sheet> {
    let scale = plan.scale;
    let wide = (plan.w * scale).round().max(1.0);
    let cols = (wide as u32).min(WIDEST);
    let tall = (plan.fade.1.min(plan.h) * scale).ceil().max(1.0);
    let lines = ruled.lines();
    let p = Painter::new(cover, &ruled, &plan, ground, (cols as usize, tall), off)?;
    let relief = p.relief.clone();
    // As high as they stand away from the music. Only there each row of the cover is seen
    // once and in its place: a ridge that is pressed together shows what the next one shows
    // as well, and small letters run into each other. A drum lifts them all a little.
    let drawn = [plan.rest().max(0.55), plan.rest()];
    let along = |x: f32| (x - relief.span.0) / relief.span.1;
    let (parts, peaks) = cuts(&ruled, [along(relief.clear.0), along(relief.clear.1)]);
    let mut hands = vec![(); hands()];
    let mut heights = apart(if ruled.heights.is_empty() { 0 } else { lines * cols as usize });
    share(&mut heights, cols as usize, &mut hands, off, |_, i, out| p.heights(i, drawn, out))?;
    let at = parts.map(|x| ((relief.span.0 + relief.span.1 * x) / p.wide).round().clamp(0.0, cols as f32) as u32);

    // How large the ridges are says how finely they can be painted.
    let above = p.gloom();
    let pieces = |h: &[f32]| -> Vec<(usize, f32)> {
        let high = |k: usize| h.get(at[k] as usize..at[k + 1] as usize).unwrap_or(&[]).iter().copied().fold(0.0, f32::max);
        (0..PIECES).map(|k| (k, high(k))).filter(|(_, high)| *high > relief.thread + 1.2 * scale).collect()
    };
    let area = |(k, high): (usize, f32)| (at[k + 1] - at[k] + 2) as f32 * (high + above + 2.0);
    let area: f32 = heights.chunks_exact(cols as usize).flat_map(pieces).map(area).sum();
    let room = (RIDGES.0 * (p.cols * p.rows) as f32).min(RIDGES.1);
    // Finer than the window where there is room: at the music they are stretched.
    let squeeze = (room / area.max(1.0)).clamp(0.4, 1.2);

    // This thread makes all the pictures, and the others only paint in them. What they
    // made themselves would come from any heap.
    let mut rows: Vec<(Vec<Ridge>, Vec<Canvas>)> = (0..lines)
        .map(|i| {
            let Some(h) = heights.chunks_exact(cols as usize).nth(i) else { return Default::default() };
            let ridge = |(n, (k, high)): (usize, (usize, f32))| {
                let cols = (at[k], at[k + 1]);
                let clear = p.columns[((cols.0 + cols.1) / 2) as usize].clear;
                let lies = clear && p.card.as_ref().is_none_or(|c| !c.lined);
                let drawn = drawn[usize::from(!clear)];
                let rows = ((high + above + 1.0) * squeeze).ceil().max(1.0) as u32;
                let side = |c: u32| h[(c as usize).min(h.len() - 1)] - relief.thread;
                // The next piece may be lifted by another drum. A step of a pixel is not seen.
                let valley = side(cols.0).max(side(cols.1)) / drawn;
                let give = (0.5 * scale / (0.5 * valley).max(1e-3)).min(1.0);
                let ridge = Ridge { piece: k, cols, lies, drawn, tall: rows as f32 / squeeze, below: 1.0 / squeeze, give, face: 2 * n, glow: 2 * n + 1 };
                (ridge, Painter::canvas(cols, rows))
            };
            pieces(h).into_iter().enumerate().map(ridge).unzip()
        })
        .collect();
    share(&mut rows, 1, &mut hands, off, |_, i, row| {
        let (Some(h), [(ridges, pictures)]) = (heights.chunks_exact(cols as usize).nth(i), row) else { return };
        for (ridge, two) in ridges.iter().zip(pictures) {
            p.ridge(i, h, ridge.cols.0, squeeze, two);
        }
    })?;
    let row = |(i, (ridges, pictures)): (usize, (Vec<Ridge>, Vec<Canvas>))| {
        let pictures: Vec<Picture> = pictures.into_iter().flatten().map(Picture::new).collect();
        let image = (!pictures.is_empty()).then(|| Arc::new(RenderImage::new(pictures)));
        Row { image, ridges, foot: p.foot(i as isize) }
    };
    let rows = rows.into_iter().enumerate().map(row).collect();
    let bed = p.bed(off)?;
    drop(p);
    Some(Sheet { plan, ruled, bed, size: (wide, tall), cols, rows, peaks, relief })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A cover of `w` by `h` pixels with another edge of `margin` around it, which is
    /// of a colour that none of it has.
    fn cover(w: u32, h: u32, margin: u32) -> Arc<RenderImage> {
        let picture = RgbaImage::from_fn(w + 2 * margin, h + 2 * margin, |x, y| {
            if x < margin || y < margin || x >= w + margin || y >= h + margin {
                return Rgba([255; 4]);
            }
            let (x, y) = (x - margin, y - margin);
            Rgba([(x ^ y) as u8 & 127, (y % 120) as u8, (x % 110) as u8, 255])
        });
        Arc::new(RenderImage::new(vec![Picture::new(picture)]))
    }

    #[test]
    fn a_cover_is_the_square_in_its_middle_and_not_a_copy() {
        for (w, h, margin) in [(40, 40, 1), (61, 40, 1), (40, 75, 2), (1024, 1025, 0)] {
            let image = cover(w, h, margin);
            let cover = Cover::new(image.clone(), margin as usize).unwrap();
            assert!(Arc::ptr_eq(&cover.image, &image));
            let (at, side) = (cover.pixels(), w.min(h));
            assert_eq!(cover.side, side as usize);
            for (x, y) in [(0, 0), (side - 1, 0), (7, side - 1), (side - 1, side - 1)] {
                let (ax, ay) = (x + (w - side) / 2, y + (h - side) / 2);
                let red_last = [ax % 110, ay % 120, (ax ^ ay) & 127].map(|v| v as f32 / 255.0);
                assert_eq!(at(x as usize, y as usize), red_last, "{w} x {h}: {x} {y}");
            }
        }
        for (w, h, margin) in [(2, 9, 1), (0, 5, 0), (3, 3, 2)] {
            assert!(Cover::new(cover(w, h, 0), margin).is_none());
        }
    }

    /// Black on the left and white on the right.
    fn halves(side: u32) -> Cover {
        let picture = RgbaImage::from_fn(side, side, |x, _| Rgba([if x < side / 2 { 40 } else { 200 }, 90, 90, 255]));
        Cover::new(Arc::new(RenderImage::new(vec![Picture::new(picture)])), 0).unwrap()
    }

    /// Drums on 50 lines.
    fn drums() -> Ruled {
        use super::super::pulse::POINTS;
        let heights = (0..50 * POINTS).map(|i| (-((i % (POINTS / 4)) as f32) / 26.0).exp()).collect();
        Ruled { edges: (0..=50).map(|i| i as f32 * 2.0).collect(), heights, seconds: 100.0 }
    }

    const DARK: Ground = Ground { color: [0.02; 3], tinge: [0.02; 3], paper: false };

    #[test]
    fn a_cover_in_the_field_has_a_straight_edge_and_no_rims_around_what_is_on_it() {
        let ruled = drums();
        for source in [60, 200, 1500] {
            let plan = Plan::new(700.0, 380.0, 330.0, 1.0, 0.0);
            let p = Painter::new(&halves(source), &ruled, &plan, DARK, (700, 331.0), &Off::new(false)).unwrap();
            let (x, y, side) = plan.cover;
            let row = |at: usize| (0..700).map(move |c| (p.field[(at * 700 + c) * 4 + 2], c));
            let blue: Vec<(u8, usize)> = row((y + side / 2.0) as usize).collect();
            let (from, to) = (x.round() as usize, (x.round() + side.round()) as usize);
            assert!(blue[from..to].windows(2).all(|p| p[0].0 <= p[1].0 + 1), "{source}: it goes up once and never back");
            assert!(blue[from].0.abs_diff(90) <= 1 || blue[from].0.abs_diff(40) <= 1);
            assert!(blue[to - 1].0 > blue[to].0 + 40, "{source}: the room is darker right beside it");
        }
    }

    #[test]
    fn a_ridge_meets_the_bed_at_its_foot_at_any_height() {
        let ruled = drums();
        let plan = Plan::new(700.0, 380.0, 330.0, 1.0, 0.0);
        let cover = Cover::new(cover(200, 200, 1), 1).unwrap();
        let p = Painter::new(&cover, &ruled, &plan, DARK, (700, 331.0), &Off::new(false)).unwrap();
        let mut h = vec![0.0; 700];
        p.heights(20, [0.8, 0.6], &mut h);
        let mut two = Painter::canvas((200, 500), h.iter().copied().fold(0.0, f32::max) as u32 + 9);
        p.ridge(20, &h, 200, 1.0, &mut two);
        let last = two[0].height() - 2;
        for x in 1..301 {
            let (c, foot) = (199 + x as usize, p.foot(20) as usize);
            // Where nothing rises, or a drum goes straight up, the line itself is there.
            if h[c] < p.relief.thread + 12.0 || p.slope(&h, c).abs() > 1.0 {
                continue;
            }
            let row = |y: usize| &p.field[(y * 700 + c) * 4..][..3];
            let (above, under, seen) = (row(foot - 1), row(foot), two[0].get_pixel(x, last).0);
            for k in 0..3 {
                let between = above[k].min(under[k]).saturating_sub(9)..=above[k].max(under[k]).saturating_add(9);
                assert!(between.contains(&seen[k]), "{c}: {above:?} {seen:?} {under:?}");
            }
        }
    }

    #[test]
    fn a_line_that_lies_flat_changes_neither_a_bright_cover_nor_a_dark_one() {
        let ruled = drums();
        for tone in [8u8, 60, 128, 200, 250] {
            let picture = RgbaImage::from_pixel(64, 64, Rgba([tone, tone, tone, 255]));
            let cover = Cover::new(Arc::new(RenderImage::new(vec![Picture::new(picture)])), 0).unwrap();
            let plan = Plan::new(700.0, 700.0, 620.0, 1.0, 0.0);
            let p = Painter::new(&cover, &ruled, &plan, DARK, (700, 660.0), &Off::new(false)).unwrap();
            let mut row = vec![0; 2800];
            let mean = (100..500).map(|y| (p.bed_row(y, &mut row), f32::from(row[350 * 4])).1).sum::<f32>() / 400.0;
            assert!((mean - f32::from(tone)).abs() < 5.0, "{tone} became {mean}");
        }
    }

    /// The printed lines of a drawing fade out past where they are found. Nothing of that is
    /// left beside our own.
    #[test]
    fn nothing_is_left_of_a_drawing_of_lines_beside_our_own() {
        let (ruled, plan) = (drums(), Plan::new(700.0, 380.0, 330.0, 1.0, 1.0));
        let field = |faint: u8| {
            let picture = RgbaImage::from_fn(400, 400, |x, y| {
                let up = 14.0 * (-((x as f32 - 200.0) / 16.0).powi(2)).exp();
                let row = (90..310).contains(&y) && (y as f32 + up).rem_euclid(8.0) < 3.0;
                if row && (110..290).contains(&x) {
                    Rgba([240; 4])
                } else if row && ((105..110).contains(&x) || (290..295).contains(&x)) {
                    Rgba([faint, faint, faint, 255])
                } else {
                    Rgba([4, 6, 8, 255])
                }
            });
            let cover = Cover::new(Arc::new(RenderImage::new(vec![Picture::new(picture)])), 0).unwrap();
            let p = Painter::new(&cover, &ruled, &plan, DARK, (700, 331.0), &Off::new(false)).unwrap();
            assert!(p.card.as_ref().is_some_and(|c| c.lined));
            let beside = |x: &usize| !p.columns[*x].clear;
            (0..p.rows).flat_map(|y| (0..p.cols).filter(&beside).map(move |x| (y * 700 + x) * 4)).map(|i| p.field[i]).collect::<Vec<_>>()
        };
        assert!(field(30) == field(4));
    }

    /// Behind a drawing on a card the room is darkest, and still not black.
    #[test]
    fn the_room_behind_a_drawing_is_not_black() {
        let tokens = phlow_theme::builtin_glass().tokens;
        let ground = crate::ground::even(None, None, &tokens);
        let color = [ground.r, ground.g, ground.b];
        let ruled = drums();
        let plan = Plan::new(700.0, 380.0, 330.0, 1.0, 0.0);
        let ground = Ground { color, tinge: color, paper: false };
        let p = Painter::new(&halves(64), &ruled, &plan, ground, (700, 331.0), &Off::new(false)).unwrap();
        let [r, g, b] = p.around(0.5, 0.5);
        let light = phlow_theme::to_lch(phlow_theme::Rgba { r, g, b, a: 1.0 })[0];
        assert!(light >= 0.17, "{light}");
    }

    #[test]
    fn a_sheet_that_is_called_off_is_none() {
        let ruled = super::super::pulse::even(100.0, 40);
        let (plan, ground) = (Plan::new(400.0, 300.0, 250.0, 1.0, 0.0), DARK);
        assert!(paint(&blank([90, 60, 30]), ruled, plan, ground, &Off::new(true)).is_none());
    }
}
