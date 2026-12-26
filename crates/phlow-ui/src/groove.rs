//! The sleeve as one long groove, without a window: where a moment of the album
//! is on it, what of it was heard, how it is cut from a cover, and where the
//! immersive listening view puts everything.
//!
//! Depth is 1 at the sleeve's edge and 0 in its middle. Its contours are squares
//! at the edge and circles in the middle, so that no cover loses its corners.
//! The time through the album runs evenly inwards, as on a real record.

use std::collections::HashMap;
use std::f32::consts::TAU;
use std::ops::Range;

use image::imageops::{FilterType, resize};
use image::{Rgba, RgbaImage};
use phlow_audio::QueueKey;
use phlow_library::TrackId;

use crate::header::Rect;
use crate::layout::{Frame, SizeClass};

// -------------------------------------------------------------------- geometry

/// What the groove leaves free in the middle.
const EYE: f32 = 0.055;
/// How far apart its turns are, in logical pixels: on a small sleeve and a large one.
const PITCH: (f32, f32) = (3.7, 4.7);
const SMALL_SLEEVE: f32 = 500.0;

/// The depth of a point of the sleeve, which reaches from -1 to 1 both ways.
pub fn depth(x: f32, y: f32) -> f32 {
    let (x, y) = (x.abs(), y.abs());
    let mut c = x.max(y).max(1e-5);
    // A contour of depth c is a square of that half-size with corners of radius
    // c * (1 - k). Newton's steps find the one through this point.
    for _ in 0..6 {
        let k = 0.985 * c.powf(1.7);
        let (r, slope) = (c * (1.0 - k), 1.0 - 2.7 * k);
        let (ex, ey) = (x - c + r, y - c + r);
        if ex.min(ey) <= 0.0 || r <= 0.0 {
            break;
        }
        let l = ex.hypot(ey);
        c += (l - r) / ((1.0 - slope) * (ex + ey) / l + slope);
    }
    c
}

/// Clockwise from the top, in turns.
fn turn(x: f32, y: f32) -> f32 {
    (x.atan2(-y) / TAU).rem_euclid(1.0)
}

/// How often the groove goes round a sleeve `side` logical pixels wide.
pub fn turns(side: f32) -> u32 {
    let pitch = if side < SMALL_SLEEVE { PITCH.0 } else { PITCH.1 };
    (side / 2.0 * (1.0 - EYE) / pitch).round().max(1.0) as u32
}

/// Where the groove is at `t`, from 0 at the start of the album to 1 at its end.
pub fn spot(t: f32, turns: u32) -> (f32, f32) {
    let n = turns as f32;
    let w = t.clamp(0.0, 1.0) * n;
    let (sin, cos) = (w.fract() * TAU).sin_cos();
    let wanted = 1.0 - (1.0 - EYE) * ((w + 0.5) / n).min(1.0);
    let (mut lo, mut hi) = (0.0f32, 1.45f32);
    for _ in 0..22 {
        let m = (lo + hi) / 2.0;
        if depth(sin * m, -cos * m) < wanted { lo = m } else { hi = m }
    }
    (sin * lo, -cos * lo)
}

/// The moment of the groove nearest to a point of the sleeve.
pub fn moment(x: f32, y: f32, turns: u32) -> f32 {
    let (n, phi) = (turns as f32, turn(x, y));
    let g = (1.0 - depth(x, y)) / (1.0 - EYE) * n - phi;
    ((g.floor() + phi) / n).clamp(0.0, 1.0)
}

// -------------------------------------------------------------------- the album

/// The songs of an album, one after the other on its groove.
#[derive(Clone, Debug, PartialEq)]
pub struct Timeline {
    /// Where each song begins, and the end of the last.
    marks: Vec<u64>,
}

impl Timeline {
    /// `None` for an album that says nothing about its length.
    pub fn new(lengths: impl IntoIterator<Item = u64>) -> Option<Self> {
        let mut marks = vec![0];
        for ms in lengths {
            marks.push(marks[marks.len() - 1] + ms);
        }
        (marks[marks.len() - 1] > 0).then_some(Self { marks })
    }

    fn total(&self) -> u64 {
        self.marks[self.marks.len() - 1]
    }

    pub fn length(&self, song: usize) -> u64 {
        self.marks[song + 1] - self.marks[song]
    }

    /// `ms` into `song`, as a part of the album.
    pub fn at(&self, song: usize, ms: u64) -> f32 {
        ((self.marks[song] + ms.min(self.length(song))) as f64 / self.total() as f64) as f32
    }

    /// The song at `t`, and how far into it that is.
    pub fn song(&self, t: f32) -> (usize, u64) {
        let ms = ((f64::from(t) * self.total() as f64) as u64).min(self.total() - 1);
        // Of songs without a length, the one after them.
        let song = self.marks.partition_point(|m| *m <= ms) - 1;
        (song, ms - self.marks[song])
    }

    /// What `song` has of the groove.
    pub fn band(&self, song: usize) -> Range<f32> {
        self.at(song, 0)..self.at(song, u64::MAX)
    }

    /// Where one song ends and the next begins.
    pub fn cuts(&self) -> Vec<f32> {
        (1..self.marks.len() - 1).map(|i| self.at(i, 0)).collect()
    }
}

// -------------------------------------------------------------------- what was heard

/// Parts the album is counted in: under a second of most.
pub const PARTS: usize = 8192;
const WORDS: usize = PARTS / 64;

/// A set of parts of the album.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parts([u64; WORDS]);

impl Default for Parts {
    fn default() -> Self {
        Self([0; WORDS])
    }
}

impl Parts {
    pub fn add(&mut self, t: Range<f32>) {
        let part = |t: f32| ((t * PARTS as f32) as usize).min(PARTS);
        for i in part(t.start)..part(t.end) {
            self.insert(i);
        }
    }

    fn insert(&mut self, i: usize) {
        self.0[i / 64] |= 1 << (i % 64);
    }

    pub fn has(&self, i: usize) -> bool {
        self.0[i / 64] >> (i % 64) & 1 != 0
    }

    pub fn meets(&self, other: &Self) -> bool {
        self.0.iter().zip(&other.0).any(|(a, b)| a & b != 0)
    }

    /// What is in one of the two and not in the other.
    pub fn differs(&self, other: &Self) -> Self {
        Self(std::array::from_fn(|i| self.0[i] ^ other.0[i]))
    }

    pub fn count(&self) -> usize {
        self.0.iter().map(|w| w.count_ones() as usize).sum()
    }
}

/// So close to a song's start or end counts as there: the engine speaks four
/// times a second, and not at the very end.
const NEAR_MS: u64 = 2_500;
/// Further on than this between two reports, somebody went there.
const STRIDE_MS: u64 = 3_000;
/// An album of which this much was heard was heard.
const WHOLE: f64 = 0.985;

#[derive(Clone, Copy, Debug)]
struct Run {
    key: QueueKey,
    track: TrackId,
    from: u64,
    to: u64,
    length: u64,
}

/// What was heard of each song since the player was opened.
#[derive(Debug, Default)]
pub struct Heard {
    songs: HashMap<TrackId, Vec<Range<u64>>>,
    run: Option<Run>,
}

impl Heard {
    /// The song `track` of `length` plays as `key`, and is at `ms`. Returns
    /// whether it begins here.
    pub fn plays(&mut self, key: QueueKey, track: TrackId, ms: u64, length: u64) -> bool {
        let mut begins = false;
        let run = match self.run {
            Some(run) if run.key == key && (run.to..=run.to + STRIDE_MS).contains(&ms) => Run { to: ms, length, ..run },
            before => {
                if let Some(old) = before.filter(|r| r.key != key && r.length.saturating_sub(r.to) <= NEAR_MS) {
                    self.add(old.track, old.from..old.length);
                }
                begins = ms <= NEAR_MS;
                Run { key, track, from: if begins { 0 } else { ms }, to: ms, length }
            }
        };
        self.run = Some(run);
        self.add(track, run.from..run.to);
        begins
    }

    /// Joins `new` with what it touches.
    fn add(&mut self, track: TrackId, new: Range<u64>) {
        if new.is_empty() {
            return;
        }
        let parts = self.songs.entry(track).or_default();
        let (mut from, mut to) = (new.start, new.end);
        parts.retain(|p| {
            let apart = p.end < from || p.start > to;
            if !apart {
                (from, to) = (from.min(p.start), to.max(p.end));
            }
            apart
        });
        parts.push(from..to);
    }

    /// What that is of the album of `songs`.
    pub fn of(&self, songs: &[TrackId], line: &Timeline) -> Parts {
        let mut out = Parts::default();
        for (i, song) in songs.iter().enumerate() {
            for p in self.songs.get(song).into_iter().flatten() {
                out.add(line.at(i, p.start)..line.at(i, p.end));
            }
        }
        out
    }

    /// Whether all of the album was heard.
    pub fn whole(&self, songs: &[TrackId], line: &Timeline) -> bool {
        self.of(songs, line).count() as f64 >= PARTS as f64 * WHOLE
    }

    /// The album starts anew.
    pub fn forget(&mut self, songs: &[TrackId]) {
        for song in songs {
            self.songs.remove(song);
        }
        self.run = None;
    }
}

// -------------------------------------------------------------------- cutting

/// Side of a piece of the picture, in device pixels. A step of the needle
/// changes one or two.
const PIECE: u32 = 128;
/// The brightest an engraved line gets, against the ink.
const LINE: (f32, f32) = (0.13, 0.62);
/// How much of the light is lost between two songs, and beside a song that is
/// pointed at.
const LAND: f32 = 0.42;
pub const ASIDE: f32 = 0.52;

/// One piece of the sleeve's picture.
pub struct Piece {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    /// The parts of the album that pass through it.
    pub parts: Parts,
}

/// A cover, cut as a groove for exactly `side` device pixels.
pub struct Cut {
    pub side: u32,
    pub turns: u32,
    pub pieces: Vec<Piece>,
    /// Blue, green and red of the cover, and how bright its engraving is.
    pixels: Vec<[u8; 4]>,
    /// The part of the album at each pixel.
    times: Vec<u16>,
    /// What the engraving looks like at each brightness, as a sprite's pixel.
    tones: Vec<[u8; 4]>,
}

fn smooth(from: f32, to: f32, v: f32) -> f32 {
    let t = ((v - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn light([r, g, b]: [f32; 3]) -> f32 {
    0.3 * r + 0.59 * g + 0.11 * b
}

/// The colours a record is engraved in, and the range of its cover's light.
struct Study {
    ink: [f32; 3],
    ground: [f32; 3],
    dark: f32,
    bright: f32,
}

fn study(src: &RgbaImage) -> Study {
    let small = resize(src, 24, 24, FilterType::Triangle);
    let (mut hue, mut plain, mut weight) = ([0.0f32; 3], [0.0f32; 3], 0.0f32);
    let mut lights: Vec<f32> = Vec::with_capacity(24 * 24);
    for p in small.pixels() {
        let c = [p[0], p[1], p[2]].map(|v| f32::from(v) / 255.0);
        let (hi, lo) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
        let vivid = if hi > 0.0 { (hi - lo) / hi } else { 0.0 };
        let k = vivid * vivid * hi + 0.0024;
        for i in 0..3 {
            hue[i] += c[i] * k;
            plain[i] += c[i] / 576.0;
        }
        weight += k;
        lights.push(light(c));
    }
    lights.sort_by(f32::total_cmp);
    let hue = hue.map(|v| v / weight);
    let top = hue.iter().copied().fold(0.02, f32::max);
    let most = plain.iter().copied().fold(0.1, f32::max);
    let dark = lights[14].min(0.5);
    Study {
        ink: hue.map(|v| 0.8 + 0.2 * v / top),
        ground: std::array::from_fn(|i| 0.03 + 0.075 * (0.35 * plain[i] / most + 0.65 * hue[i] / top).powf(1.6)),
        dark,
        bright: lights[561].max(dark + 0.25),
    }
}

/// Stands in for the cover of a record that has none: its colour, falling off.
pub fn blank(tone: [u8; 3]) -> RgbaImage {
    RgbaImage::from_fn(64, 64, |x, y| {
        let lift = 1.5 - 0.9 * (x + y) as f32 / 126.0;
        let c = tone.map(|c| ((f32::from(c) + 14.0) * lift).min(255.0) as u8);
        Rgba([c[0], c[1], c[2], 255])
    })
}

/// What `of` says for each pixel of `w` by `h`, row by row. The rows are shared
/// out to a few threads: half of what there are, so that the window and the
/// sound have theirs.
fn by_rows<T: Send>(w: u32, h: u32, of: impl Fn(u32, u32) -> T + Sync) -> Vec<T> {
    let hands = std::thread::available_parallelism().map_or(1, |n| n.get() as u32 / 2).clamp(1, 4);
    let band = h.div_ceil(hands).max(1);
    let rows = |rows: Range<u32>| -> Vec<T> { rows.flat_map(|y| (0..w).map(move |x| (x, y))).map(|(x, y)| of(x, y)).collect() };
    let rows = &rows;
    std::thread::scope(|s| {
        let bands: Vec<_> = (0..h).step_by(band as usize).map(|y| s.spawn(move || rows(y..(y + band).min(h)))).collect();
        bands.into_iter().flat_map(|band| band.join().expect("a band of rows has no reason to fail")).collect()
    })
}

/// Cuts `src` for `side` device pixels, `logical` of the window's. `cuts` is
/// where its songs meet. This takes a worker some tenths of a second.
pub fn cut(src: &RgbaImage, side: u32, logical: f32, cuts: &[f32]) -> Cut {
    let side = side.max(1);
    let turns = turns(logical);
    let n = turns as f32;
    let look = study(src);
    let cover = resize(src, side, side, FilterType::Triangle);
    // The engraving follows a soft picture, or its lines would be ragged.
    let grid = turns.clamp(8, 200);
    let coarse = resize(src, grid, grid, FilterType::Triangle);
    let coarse: Vec<f32> =
        coarse.pixels().map(|p| light([p[0], p[1], p[2]].map(|v| f32::from(v) / 255.0))).collect();
    let soft = |x: f32, y: f32| {
        let at = |v: f32| ((v * 0.5 + 0.5) * grid as f32 - 0.5).clamp(0.0, grid as f32 - 1.001);
        let (x, y) = (at(x), at(y));
        let (i, j) = (x as usize, y as usize);
        let g = |i: usize, j: usize| coarse[j.min(grid as usize - 1) * grid as usize + i.min(grid as usize - 1)];
        let (fx, fy) = (x.fract(), y.fract());
        mix(mix(g(i, j), g(i + 1, j), fx), mix(g(i, j + 1), g(i + 1, j + 1), fx), fy)
    };
    let place = |i: u32| (i as f32 + 0.5) / side as f32 * 2.0 - 1.0;
    // The contours are alike in all four corners.
    let half = side.div_ceil(2);
    let depths = by_rows(half, half, |x, y| depth(place(x), place(y)));
    let folded = |i: u32| i.min(side - 1 - i);

    let aa = 0.75 * (2.0 / side as f32) * n / (1.0 - EYE);
    let land = 0.8 / (logical / 2.0 * (1.0 - EYE));
    // All that the pixel at `x`, `y` needs of itself, so rows can be cut apart.
    let pixel = |x: u32, y: u32| {
        let (px, py) = (place(x), place(y));
        let d = depths[(folded(y) * half + folded(x)) as usize];
        let (u, phi) = ((1.0 - d) / (1.0 - EYE), turn(px, py));
        let g = u * n - phi;
        let (lap, f) = (g.floor(), g - g.floor());
        let t = ((lap + phi) / n).clamp(0.0, 1.0);
        // Its weight is the light of the cover along the middle of the line.
        let middle = 1.0 - (1.0 - EYE) * (lap + 0.5 + phi) / n;
        let k = (middle / d.max(1e-4)).clamp(0.0, 1.6);
        let l = ((soft(px * k, py * k) - look.dark) / (look.bright - look.dark)).clamp(0.0, 1.0);
        let wide = mix(0.045, 0.40, l.powf(0.8));
        let off = (f - 0.5).abs();
        let line = 1.0 - smooth(wide - aa, wide + aa, off);
        let wall = smooth(0.27, 0.5, off);
        // Cuts are in order: only the ones on either side can be near.
        let after = cuts.partition_point(|c| *c < u);
        let near = [after.checked_sub(1), Some(after)].into_iter().flatten().filter_map(|i| cuts.get(i));
        let gap = near.map(|c| (u - c).abs()).fold(f32::MAX, f32::min);
        let shade = 1.0 - LAND * (2.0 - gap / land).clamp(0.0, 1.0);
        let c = cover.get_pixel(x, y).0;
        let lit = |c: u8| ((f32::from(c) * (1.02 - 0.13 * wall) + 2.0 * (1.0 - wall)) * shade).clamp(0.0, 255.0) as u8;
        let engraved = (LINE.0 + LINE.1 * l) / (LINE.0 + LINE.1) * line * shade;
        let part = ((t * PARTS as f32) as usize).min(PARTS - 1) as u16;
        ([lit(c[2]), lit(c[1]), lit(c[0]), (engraved * 255.0) as u8], part)
    };
    let (pixels, times): (Vec<_>, Vec<u16>) = by_rows(side, side, pixel).into_iter().unzip();
    let tones = (0..=255u32)
        .map(|v| {
            let line = v as f32 / 255.0 * (LINE.0 + LINE.1);
            let c = |i: usize| ((look.ground[i] * 0.8 + look.ink[i] * line) * 255.0).clamp(0.0, 255.0) as u8;
            [c(2), c(1), c(0), 255]
        })
        .collect();

    // The last piece of a row takes what is left, so that none is too narrow
    // for the sleeve's corner.
    let count = (side / PIECE).max(1);
    let span = |i: u32| (i * PIECE, if i + 1 == count { side - i * PIECE } else { PIECE });
    let mut pieces = Vec::with_capacity((count * count) as usize);
    for j in 0..count {
        for i in 0..count {
            let ((x, w), (y, h)) = (span(i), span(j));
            let mut parts = Parts::default();
            for row in y..y + h {
                let at = (row * side + x) as usize;
                times[at..at + w as usize].iter().for_each(|t| parts.insert(usize::from(*t)));
            }
            pieces.push(Piece { x, y, w, h, parts });
        }
    }
    Cut { side, turns, pieces, pixels, times, tones }
}

impl Cut {
    /// Bytes of a sprite, blue first: the cover where the album was `heard`, and
    /// its engraving elsewhere. With `aimed`, those parts are lit and the others
    /// stand back.
    pub fn compose(&self, piece: &Piece, heard: &Parts, aimed: Option<&Parts>) -> RgbaImage {
        let mut out = Vec::with_capacity((piece.w * piece.h * 4) as usize);
        for row in piece.y..piece.y + piece.h {
            let at = (row * self.side + piece.x) as usize;
            let row = at..at + piece.w as usize;
            for (p, t) in self.pixels[row.clone()].iter().zip(&self.times[row]) {
                let t = usize::from(*t);
                let lit = aimed.is_some_and(|a| a.has(t));
                let c = if lit || heard.has(t) { [p[0], p[1], p[2], 255] } else { self.tones[usize::from(p[3])] };
                out.extend(if aimed.is_some() && !lit {
                    let back = |c: u8| (f32::from(c) * (1.0 - ASIDE)) as u8;
                    [back(c[0]), back(c[1]), back(c[2]), 255]
                } else {
                    c
                });
            }
        }
        RgbaImage::from_raw(piece.w, piece.h, out).expect("four bytes for each pixel")
    }
}

// -------------------------------------------------------------------- the view

/// Height of a song in the list, and of the line under the list.
pub const ROW: f32 = 38.0;
pub const FOOT: f32 = 44.0;
/// How much further that line is from the last song under the sleeve than its height gives:
/// it is no song, and has to be further from them than they are from each other.
const FOOT_CLEAR: f32 = 6.0;
/// The part of the height that the sleeve gets over its songs.
const SHARE: f32 = 0.548;
/// How wide the songs are under a small sleeve, and how far they reach past a larger one on
/// each side: their words and the button at their end are then inside its edges. A sleeve
/// that much narrower than they could be is a small one, or they would nearly be in line.
const COLUMN: f32 = 560.0;
const PAST: f32 = 9.0;
const SMALLER: f32 = 100.0;
/// Space over and under the song that plays, and the least of it.
const PAD: (f32, f32) = (16.0, 11.0);
const LARGEST: f32 = 920.0;
const SMALLEST: f32 = 128.0;

/// Where the immersive listening view puts the sleeve, the songs, and what
/// comes after them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stage {
    pub art: Rect,
    pub list: Rect,
    pub foot: Rect,
    /// The songs stand beside the sleeve, not under it.
    pub across: bool,
}

pub fn stage(f: &Frame) -> Stage {
    let wide = f.class == SizeClass::Wide;
    let (top, side_gap) = if wide { (28.0, 48.0) } else { (16.0, 16.0) };
    // Nothing can be pressed where the window is dragged.
    let top = f32::max(top, crate::layout::DRAG_HEIGHT);
    let room_h = (f.player_top - f.apart - top - if wide { 24.0 } else { 12.0 }).max(SMALLEST);
    let room_w = (f.w - 2.0 * side_gap).max(SMALLEST);
    let across = f.w >= 620.0 && f.w > 1.12 * f.h;
    if across {
        let gap = (f.w * 0.04).clamp(20.0, 72.0);
        let side = room_h.min(room_w * 0.6).min(LARGEST).floor();
        let col = (side * 0.62).clamp(280.0, 520.0).min(room_w - gap - side);
        let x = (f.w - side - gap - col) / 2.0;
        // Songs need some height even beside a small sleeve.
        let h = side.max(room_h.min(420.0));
        let art = Rect { x, y: top + (room_h - side) / 2.0, w: side, h: side };
        let col = Rect { x: x + side + gap, y: top + (room_h - h) / 2.0, w: col, h };
        return Stage {
            art,
            list: Rect { h: (col.h - FOOT).max(0.0), ..col },
            foot: Rect { y: col.y + (col.h - FOOT).max(0.0), h: FOOT, ..col },
            across,
        };
    }
    let side = room_w.min(room_h * SHARE).clamp(SMALLEST, LARGEST).floor();
    let x = (f.w - side) / 2.0;
    let small = room_w.min(COLUMN);
    let w = if small - side > SMALLER { small } else { (side + 2.0 * PAST).min(room_w) };
    let y = top + side + 12.0;
    let h = (top + room_h - y).max(FOOT);
    let col = Rect { x: (f.w - w) / 2.0, y, w, h };
    Stage {
        art: Rect { x, y: top, w: side, h: side },
        list: Rect { h: (h - FOOT - FOOT_CLEAR).max(0.0), ..col },
        foot: Rect { y: y + h - FOOT, h: FOOT, ..col },
        across,
    }
}

/// The songs of the record as a list. The one that plays has a larger place,
/// `block` high, among the others.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Roll {
    pub songs: usize,
    /// Without one, what plays stands over them all.
    pub playing: Option<usize>,
    pub block: f32,
}

impl Roll {
    /// The songs in the list of `s`, with a title `title` high. Where only some pixels are
    /// missing under the sleeve, the title gives them: a last song that is hardly cut looks
    /// whole, and the line under it like one more.
    pub fn new(songs: usize, playing: Option<usize>, title: f32, s: &Stage) -> Self {
        let whole = Self { songs, playing, block: title + 2.0 * PAD.0 };
        let (over, most) = (whole.height() - s.list.h, 2.0 * (PAD.0 - PAD.1));
        let gives = if !s.across && (0.0..=most).contains(&over) { over } else { 0.0 };
        Self { block: whole.block - gives, ..whole }
    }

    pub fn height(&self) -> f32 {
        let small = self.songs - usize::from(self.playing.is_some()).min(self.songs);
        small as f32 * ROW + self.block
    }

    /// Top of the place of what plays.
    pub fn block_top(&self) -> f32 {
        self.playing.map_or(0.0, |i| i as f32 * ROW)
    }

    /// Top and height of a song's place.
    pub fn row(&self, i: usize) -> (f32, f32) {
        match self.playing {
            Some(p) if i == p => (self.block_top(), self.block),
            Some(p) if i < p => (i as f32 * ROW, ROW),
            Some(_) => ((i - 1) as f32 * ROW + self.block, ROW),
            None => (i as f32 * ROW + self.block, ROW),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{frame, frame_apart, size_class};
    use crate::ribbon::foot;

    const THREE: [TrackId; 3] = [TrackId(1), TrackId(2), TrackId(3)];

    fn three() -> Timeline {
        Timeline::new([60_000, 30_000, 90_000]).unwrap()
    }

    #[test]
    fn a_moment_and_its_spot_on_the_sleeve_are_each_others() {
        for n in [turns(300.0), turns(820.0)] {
            for i in 1..200 {
                let t = i as f32 / 200.0;
                let (x, y) = spot(t, n);
                assert!(x.abs() <= 1.0 && y.abs() <= 1.0, "{t} is off the sleeve: {x} {y}");
                // At the top one turn ends and the next begins.
                assert!((moment(x, y, n) - t).abs() < 1.05 / n as f32, "{t} came back as {}", moment(x, y, n));
            }
        }
        assert!((depth(1.0, 1.0) - 1.0).abs() < 0.02, "the corners are the sleeve's too");
        assert!((depth(0.1, 0.0) - depth(0.0707, 0.0707)).abs() < 0.01, "and it is round in the middle");
    }

    #[test]
    fn songs_have_as_much_of_the_groove_as_they_last() {
        let line = three();
        assert_eq!(line.song(0.0), (0, 0));
        assert_eq!(line.song(0.4), (1, 12_000));
        assert_eq!(line.song(1.0).0, 2);
        assert_eq!(line.band(1), line.at(1, 0)..line.at(2, 0));
        assert_eq!(line.cuts().len(), 2);
        assert_eq!(Timeline::new([0, 0]), None);
        let gap = Timeline::new([0, 10_000, 0, 10_000, 0]).unwrap();
        assert_eq!((gap.song(0.0).0, gap.song(0.5).0, gap.song(1.0).0), (1, 3, 3));
    }

    #[test]
    fn only_what_played_was_heard() {
        let (mut heard, line) = (Heard::default(), three());
        let key = QueueKey(1);
        assert!(!heard.plays(key, THREE[0], 20_000, 60_000), "it was joined in the middle");
        for ms in (20_250..=30_000).step_by(250) {
            heard.plays(key, THREE[0], ms, 60_000);
        }
        // Somebody seeks, and what is in between stays silent.
        heard.plays(key, THREE[0], 50_000, 60_000);
        heard.plays(key, THREE[0], 58_000, 60_000);
        heard.plays(key, THREE[0], 59_000, 60_000);
        let parts = heard.of(&THREE, &line);
        let at = |ms: u64| parts.has((line.at(0, ms) * PARTS as f32) as usize);
        assert!(at(25_000) && at(58_500));
        assert!(!at(10_000) && !at(40_000) && !at(54_000));
        // The end of a song that runs into the next one is heard with it.
        assert!(heard.plays(QueueKey(2), THREE[1], 200, 30_000));
        let parts = heard.of(&THREE, &line);
        assert!(parts.has((line.at(0, 59_800) * PARTS as f32) as usize));
    }

    #[test]
    fn an_album_that_was_played_is_whole_until_it_starts_anew() {
        let (mut heard, line) = (Heard::default(), three());
        for (i, track) in THREE.into_iter().enumerate() {
            assert!(!heard.whole(&THREE, &line));
            for ms in (0..=line.length(i)).step_by(250) {
                heard.plays(QueueKey(i as u64), track, ms, line.length(i));
            }
        }
        assert!(heard.whole(&THREE, &line));
        heard.forget(&THREE);
        assert_eq!(heard.of(&THREE, &line).count(), 0);
    }

    #[test]
    fn colour_comes_back_where_it_was_heard_and_a_step_changes_little() {
        let line = three();
        let cover = RgbaImage::from_pixel(64, 64, Rgba([220, 40, 30, 255]));
        let cut = cut(&cover, 600, 600.0, &line.cuts());
        assert_eq!(cut.pieces.iter().map(|p| p.w * p.h).sum::<u32>(), 600 * 600, "the pieces cover it once");
        assert!(cut.pieces.iter().all(|p| p.w >= PIECE && p.h >= PIECE));
        let vivid = |heard: &Parts, aimed: Option<&Parts>| -> usize {
            let red = |p: &Rgba<u8>| p[2] > 120 && p[0] < 60;
            cut.pieces.iter().map(|p| cut.compose(p, heard, aimed).pixels().filter(|p| red(p)).count()).sum()
        };
        let (none, mut all) = (Parts::default(), Parts::default());
        all.add(0.0..1.0);
        assert_eq!(vivid(&none, None), 0, "nothing was heard, and nothing has its colour");
        assert!(vivid(&all, None) > 600 * 600 * 9 / 10);
        let mut second = Parts::default();
        second.add(line.band(1));
        let lit = vivid(&none, Some(&second));
        assert!(lit > 0 && lit < 600 * 600 / 2, "only that song is lit: {lit}");
        assert_eq!(vivid(&all, Some(&second)), lit, "and what was heard stands back");

        let mut step = all.clone();
        step.0 = [0; WORDS];
        step.add(0.5..0.5 + 0.5 / 2580.0);
        let touched = cut.pieces.iter().filter(|p| p.parts.meets(&step)).count();
        assert!((1..=4).contains(&touched), "half a second paints {touched} pieces anew");
    }

    #[test]
    fn everything_has_its_place_in_every_window() {
        for (w, h) in [(2560.0, 1440.0), (1600.0, 1000.0), (1100.0, 700.0), (900.0, 600.0), (840.0, 1400.0), (420.0, 880.0), (360.0, 520.0), (700.0, 460.0), (892.0, 1121.0), (320.0, 400.0)] {
            let f = frame(w, h);
            let s = stage(&f);
            for r in [s.art, s.list, s.foot] {
                assert!(r.y >= crate::layout::DRAG_HEIGHT, "{w}x{h}: {r:?} is where the window is dragged");
                assert!(r.x >= 0.0 && r.x + r.w <= w + 0.5, "{w}x{h}: {r:?}");
                assert!(r.y >= 0.0 && r.y + r.h <= f.player_top + 0.5, "{w}x{h}: {r:?} is under the deck");
            }
            assert!(s.list.h >= ROW, "{w}x{h}: no room for a song");
            let beside = s.list.x >= s.art.x + s.art.w;
            assert!(if s.across { beside } else { s.list.y >= s.art.y + s.art.h });
        }
    }

    /// Every window in which the songs stand under the sleeve, as it is with the drawn playbar.
    fn under() -> impl Iterator<Item = Frame> {
        let widths = (320..=1200).step_by(29).chain([892, 899]);
        let all = widths.flat_map(|w| (400..=1500).step_by(7).chain([1121]).map(move |h| (w as f32, h as f32)));
        all.map(|(w, h)| frame_apart(w, h, foot(size_class(w)), 0.0, if h < 640.0 { 0.0 } else { 8.0 })).filter(|f| !stage(f).across)
    }

    /// From the middle of the last song to the middle of the line about what comes next.
    #[test]
    fn what_comes_next_is_never_taken_for_a_song() {
        for f in under() {
            let s = stage(&f);
            assert!(s.list.h >= ROW, "{}x{}: no room for a song", f.w, f.h);
            for (songs, title) in (1..=16).flat_map(|n| (40..=170).step_by(13).map(move |t| (n, t as f32))) {
                let roll = Roll::new(songs, Some(0), title, &s);
                let away = s.foot.y + FOOT / 2.0 - (s.list.y + roll.height() - ROW / 2.0);
                // A list that goes on is cut through its words.
                let goes_on = roll.height() - s.list.h > 9.0;
                assert!(goes_on || away >= ROW + 8.9, "{}x{}, {songs} songs: {away}", f.w, f.h);
                assert!(roll.block >= title + 2.0 * PAD.1 - 0.01, "{}x{}: the title has no room", f.w, f.h);
            }
        }
    }

    /// The words begin 26 px into the column, and the mark of the button at its end is 13 px
    /// from its other side.
    #[test]
    fn the_songs_are_inside_the_edges_of_the_sleeve_or_clearly_past_them() {
        for f in under() {
            let s = stage(&f);
            let (left, right) = (s.list.x + 26.0 - s.art.x, s.art.x + s.art.w - (s.foot.x + s.foot.w - 13.0));
            let (inside, past) = (left >= 16.0 && right >= 3.5, left <= -20.0 && right <= -20.0);
            assert!(inside || past, "{}x{}: {left} and {right}", f.w, f.h);
            assert!(inside || s.art.w < 460.0, "{}x{}: the sleeve is as wide as the songs", f.w, f.h);
            assert!(s.list.x >= 16.0 - 0.01, "{}x{}", f.w, f.h);
        }
        let s = stage(&frame_apart(892.0, 1121.0, foot(SizeClass::Compact), 0.0, 8.0));
        assert_eq!(s.art.w, if crate::layout::DRAG_HEIGHT > 0.0 { 516.0 } else { 525.0 });
    }

    #[test]
    fn the_playing_song_makes_room_for_itself() {
        let roll = Roll { songs: 4, playing: Some(1), block: 120.0 };
        assert_eq!([0, 1, 2, 3].map(|i| roll.row(i)), [(0.0, ROW), (ROW, 120.0), (ROW + 120.0, ROW), (2.0 * ROW + 120.0, ROW)]);
        assert_eq!(roll.height(), 3.0 * ROW + 120.0);
        let other = Roll { playing: None, ..roll };
        assert_eq!((other.row(0).0, other.height()), (120.0, 4.0 * ROW + 120.0));
        assert_eq!(Roll { songs: 0, ..other }.height(), 120.0);
    }
}
