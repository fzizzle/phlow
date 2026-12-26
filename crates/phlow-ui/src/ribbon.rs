//! The drawn playbar without a window: where its parts go, how a pull seeks,
//! and its lines. The song runs beside the cover of the record that plays, as far as its time
//! does, as separate upright lines that are as tall as it is loud there.

use image::RgbaImage;
use image::imageops::{FilterType, resize};
use phlow_theme::{Rgba, contrast};

use crate::header::Rect;
use crate::layout::{Frame, SizeClass};
use crate::player::{HIT, Parts, RAIL};

const BLACK: Rgba = Rgba::new(0.0, 0.0, 0.0, 1.0);

// -------------------------------------------------------------------- places

/// Where the drawn playbar goes, in window coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub parts: Parts,
    /// The top of the whole bar.
    pub top: f32,
    /// The line in the middle of the ribbon, and half of the height of its loudest line.
    pub middle: f32,
    pub half: f32,
    /// The time that has gone, or both times in one where there is less room.
    pub elapsed: Option<Rect>,
    pub total: Rect,
}

/// The volume's wedge at its longest, and the least that can be aimed at.
const WEDGE: f32 = 108.0;
const WEDGE_LEAST: f32 = 56.0;
/// Below this window width the lower row goes closer to the edges.
const TIGHT: f32 = 380.0;
/// From the cover to the first line of the song, which the words are in line with.
const BESIDE: f32 = 12.0;
/// From the cover, and from the end of the song and of its time, to the window's edge. The
/// header and the panels begin there too.
const MARGIN: f32 = 16.0;
const WIDE_MARGIN: f32 = 32.0;

/// What the bar needs under it beyond the other decks, so that its lowest part, with what
/// lies under its buttons, ends 16 px above the window's edge.
pub fn foot(class: SizeClass) -> f32 {
    match class {
        SizeClass::Compact => 18.0,
        SizeClass::Wide => 12.0,
    }
}

pub fn place(f: &Frame) -> Place {
    let hit = |x: f32, middle: f32| Rect { x, y: middle - HIT / 2.0, w: HIT, h: HIT };
    let bar = |x: f32, middle: f32, w: f32| Rect { x, y: middle - RAIL / 2.0, w, h: RAIL };
    match f.class {
        SizeClass::Wide => {
            let top = f.player_top - 6.0;
            let thumb = Rect { x: 32.0, y: top + 14.0, w: 76.0, h: 76.0 };
            let (row, middle, half) = (top + 26.0, top + 74.0, 16.0);
            let start = thumb.x + thumb.w + BESIDE;
            let play = hit(f.w / 2.0 - HIT / 2.0, row);
            let previous = hit(play.x - 8.0 - HIT, row);
            let expand = hit(f.w - 22.0 - HIT, row);
            let queue = hit(expand.x - 4.0 - HIT, row);
            let volume = bar(queue.x - 12.0 - WEDGE, row, WEDGE);
            let labels = Rect { x: start, y: top + 8.0, w: previous.x - 24.0 - start, h: 22.0 };
            let digits = |x: f32| Rect { x, y: top + 92.0, w: 72.0, h: 14.0 };
            Place {
                parts: Parts {
                    thumb,
                    title: labels,
                    subtitle: Some(Rect { y: top + 30.0, h: 20.0, ..labels }),
                    previous: Some(previous),
                    play,
                    next: hit(play.x + HIT + 8.0, row),
                    seek: Rect { x: start, y: middle - 19.0, w: f.w - WIDE_MARGIN - start, h: 38.0 },
                    speaker: Some(hit(volume.x - 4.0 - HIT, row)),
                    volume: Some(volume),
                    queue,
                    expand,
                },
                top,
                middle,
                half,
                elapsed: Some(digits(start)),
                total: digits(f.w - WIDE_MARGIN - 72.0),
            }
        }
        SizeClass::Compact => {
            let top = f.player_top - 4.0;
            let thumb = Rect { x: MARGIN, y: top, w: 56.0, h: 56.0 };
            let (row, middle, half) = (top + 88.0, top + 46.0, 10.0);
            let start = thumb.x + thumb.w + BESIDE;
            let side = if f.w < TIGHT { 6.0 } else { 10.0 };
            let play = hit(f.w / 2.0 - HIT / 2.0, row);
            let previous = hit(play.x - HIT, row);
            let expand = hit(f.w - side - HIT, row);
            let speaker = hit(side, row);
            let room = previous.x - 10.0 - (speaker.x + HIT + 4.0);
            let total = Rect { x: f.w - MARGIN - 88.0, y: top - 2.0, w: 88.0, h: 16.0 };
            let x = start;
            Place {
                parts: Parts {
                    thumb,
                    // Its capitals begin 1 px under the top of the cover, which leaves the
                    // artist clear of the loudest line.
                    title: Rect { x, y: top - 5.0, w: (total.x - 8.0 - x).max(0.0), h: 20.0 },
                    subtitle: Some(Rect { x, y: top + 14.0, w: (f.w - MARGIN - x).max(0.0), h: 18.0 }),
                    previous: Some(previous),
                    play,
                    next: hit(play.x + HIT, row),
                    seek: Rect { x: start, y: middle - 11.0, w: (f.w - MARGIN - start).max(0.0), h: 27.0 },
                    speaker: Some(speaker),
                    volume: (room >= WEDGE_LEAST).then(|| bar(speaker.x + HIT + 4.0, row, room.min(WEDGE))),
                    queue: hit(expand.x - HIT, row),
                    expand,
                },
                top,
                middle,
                half,
                elapsed: None,
                total,
            }
        }
    }
}

// -------------------------------------------------------------------- pulling

/// The most that a pull divides the hand's way by, as a power of two.
const FINEST: f32 = 3.0;
/// How far up the hand goes before the pull gets finer, and then for each
/// doubling.
const SLACK: f32 = 24.0;
const DOUBLING: f32 = 32.0;
/// The hand has to go this far to count as a pull.
const STILL: f32 = 3.0;

/// The pointer that holds the ribbon.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pull {
    /// The place in the song it holds, in milliseconds.
    pub at: f64,
    /// Where the pointer is.
    pub x: f32,
    pub y: f32,
    from: (f32, f32),
    /// Whether it went anywhere.
    pub moved: bool,
    /// Once it was fine, the place follows the hand's way and not where it is, so that
    /// letting it down again does not jump.
    fine: bool,
}

impl Pull {
    pub fn new(at: u64, (x, y): (f32, f32)) -> Self {
        Self { at: at as f64, x, y, from: (x, y), moved: false, fine: false }
    }

    /// How much finer than the ribbon at rest it seeks at this height: 1 to 8.
    pub fn zoom(&self) -> f32 {
        ((self.from.1 - self.y - SLACK) / DOUBLING).clamp(0.0, FINEST).exp2()
    }

    /// The pointer is at `to`. `zoom` is what the ribbon shows by now, which follows
    /// [`Self::zoom`].
    pub fn go(&mut self, to: (f32, f32), left: f32, width: f32, zoom: f32, duration_ms: u64) {
        if !self.moved && (to.0 - self.from.0).hypot(to.1 - self.from.1) < STILL {
            return;
        }
        self.moved = true;
        let way = to.0 - self.x;
        (self.x, self.y) = to;
        self.fine |= self.zoom() > 1.0;
        let (duration, width) = (duration_ms as f64, width.max(1.0) as f64);
        let at = if self.fine {
            self.at + way as f64 / (width * zoom.max(1.0) as f64) * duration
        } else {
            (to.0 - left) as f64 / width * duration
        };
        self.at = at.clamp(0.0, duration);
    }

    pub fn ms(&self) -> u64 {
        self.at.round() as u64
    }
}

/// How the ribbon lies in this frame: the place `at` in the song, from 0 to 1, is
/// under `x`, and the whole song would be `width` long.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lie {
    pub x: f32,
    pub at: f32,
    pub width: f32,
}

impl Lie {
    pub fn x_of(&self, t: f32) -> f32 {
        self.x + (t - self.at) * self.width
    }

    pub fn at_x(&self, x: f32) -> f32 {
        if self.width > 0.0 { (self.at + (x - self.x) / self.width).clamp(0.0, 1.0) } else { 0.0 }
    }
}

/// `ms` as minutes and seconds, and tenths where they can be aimed at.
pub fn time(ms: u64, tenths: bool) -> String {
    let clock = crate::songs::format_duration(ms - ms % 1000);
    if tenths { format!("{clock}.{}", ms / 100 % 10) } else { clock }
}

// -------------------------------------------------------------------- lines

/// Width of a line, and of the gap between two.
const LINE: f32 = 2.0;
/// How many times more lines there are once a pull is at its finest.
pub const FINER: usize = 1 << FINEST as usize;

/// The lines of a song on the window's pixels while nobody pulls.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    /// Device pixels of a line, and from one to the next.
    pub line: u32,
    pub pitch: u32,
    /// How many whole ones there is room for, and the part of the song from one to the next.
    pub count: usize,
    pub cell: f64,
}

/// One line in a frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    /// Its left edge, in device pixels.
    pub x: i32,
    /// The place in the song that it begins at.
    pub t: f64,
    /// How much of it is there already: it comes in as the gap opens for it.
    pub shown: f32,
}

impl Grid {
    /// For a song that is `width` logical pixels long.
    pub fn new(width: f32, scale: f32) -> Self {
        let line = (LINE * scale).round().max(1.0) as u32;
        let (pitch, width) = (2 * line, (width * scale).max(1.0) as f64);
        let cell = pitch as f64 / width;
        let count = (((width + 1e-3) as u32 + pitch - line) / pitch).max(1) as usize;
        Self { line, pitch, count, cell }
    }

    /// The whole lines between `from` and `to` for a ribbon that lies like `lie`. At each
    /// doubling of the zoom those that came in between the others are lines like them.
    pub fn spots(&self, lie: &Lie, scale: f32, from: f32, to: f32) -> impl Iterator<Item = Spot> + use<> {
        let (scale, pitch) = (scale as f64, self.pitch as f64);
        let whole = |v: f64| if (v - v.round()).abs() < 1e-3 { v.round() } else { v };
        let zoom = whole(lie.width as f64 * scale * self.cell / pitch).max(1.0);
        let level = zoom.log2().floor().min(FINEST as f64);
        let gap = zoom / level.exp2() - 1.0;
        // Not before there is some gap for them.
        let coming = if level < FINEST as f64 { ((gap - 0.4) / 0.6).clamp(0.0, 1.0) } else { 0.0 };
        let coming = (coming * coming * (3.0 - 2.0 * coming)) as f32;
        let parts = (level + if coming > 0.0 { 1.0 } else { 0.0 }).exp2();
        let (cell, way) = (self.cell / parts, whole(zoom * pitch / parts));
        // Counted from the line at the hand. A place just at half a pixel stays on one side.
        let near = (lie.at as f64 / cell).round();
        let start = lie.x as f64 * scale + (near * cell - lie.at as f64) * pitch * zoom / self.cell;
        let start = (start + 0.51).floor();
        let (from, to) = ((from as f64 * scale).round(), (to as f64 * scale).round());
        let first = (near + ((from - start) / way).ceil()).max(0.0) as i64;
        let last = (near + ((to - self.line as f64 - start) / way).floor() + 1.0).min((1.0 / cell).ceil()) as i64;
        let news = coming > 0.0;
        (first..last).map(move |i| Spot {
            x: (start + (i as f64 - near) * way).round() as i32,
            t: i as f64 * cell,
            shown: if news && i % 2 == 1 { coming } else { 1.0 },
        })
    }

    /// The parts of the song that lines stand for, from the first to the last at the finest. A
    /// line that is there at rest stands for all up to the next one, and one that comes in
    /// later for as much less, so that none changes when others come.
    fn cells(&self) -> impl Iterator<Item = (f64, f64)> + '_ {
        let fine = self.cell / FINER as f64;
        (0..self.places()).map(move |i| {
            let wide = 1usize << i.trailing_zeros().min(FINEST as u32);
            (i as f64 * fine, (i + wide) as f64 * fine)
        })
    }

    /// How many [`Self::cells`] there are. They go on past the last whole line at rest, for
    /// what a pull shows of the end.
    fn places(&self) -> usize {
        (1.0 / self.cell).ceil() as usize * FINER
    }

    /// Which of [`Self::cells`] begins at `t`.
    pub fn index(&self, t: f64) -> usize {
        (t / self.cell * FINER as f64).round() as usize
    }

    /// The height of a line in device pixels, from a dot to the `groove`. It is odd where the
    /// line's width is, so that its round ends are whole.
    pub fn tall(&self, level: f32, groove: u32) -> u32 {
        let steps = groove.saturating_sub(self.line) / 2;
        self.line + 2 * (steps as f32 * level.clamp(0.0, 1.0)).round() as u32
    }
}

/// The most device pixels in a row of one picture.
const PIECE: u32 = 2048;

/// Pictures of the lines at rest, side by side from the first: `groove` device pixels high,
/// each line of the level and colour that `look` gives for its number. They are what GPUI
/// makes of a round quad, or of a `square` one, pixel for pixel. A window that shows many
/// hundred lines paints these, and quads only while the lines move.
pub fn pictures(grid: &Grid, groove: u32, square: bool, look: impl Fn(usize) -> (f32, Rgba)) -> Vec<RgbaImage> {
    let each = (PIECE / grid.pitch).max(1) as usize;
    let radius = if square { 0.0 } else { grid.line as f32 / 2.0 };
    let mut out = Vec::with_capacity(grid.count.div_ceil(each));
    for from in (0..grid.count).step_by(each) {
        let to = (from + each).min(grid.count);
        let mut picture = RgbaImage::new((to - from) as u32 * grid.pitch, groove);
        for i in from..to {
            let (level, color) = look(i);
            let tall = grid.tall(level, groove);
            let (left, top) = ((i - from) as u32 * grid.pitch, (groove - tall) / 2);
            for (x, y) in (0..tall).flat_map(|y| (0..grid.line).map(move |x| (x, y))) {
                let from_end = (y as f32 + 0.5).min(tall as f32 - y as f32 - 0.5);
                let off = (x as f32 + 0.5 - grid.line as f32 / 2.0).hypot((radius - from_end).max(0.0));
                let shown = if square { 1.0 } else { (radius - off + 0.5).clamp(0.0, 1.0) };
                let c = [color.r, color.g, color.b, color.a * shown].map(byte);
                picture.put_pixel(left + x, top + y, image::Rgba(c));
            }
        }
        out.push(picture);
    }
    out
}

/// Points of a song that its loudness is known at: enough for the lines of a common window
/// when they are at their finest.
pub const POINTS: usize = 4096;
/// The level of all lines of a song that is not measured.
pub const LOW: f32 = 0.14;

/// How high each line of `grid` is, from 0 to 1, in the order of its cells. New records are
/// almost equally loud all along, so each song is spread over its own range. Lines are not
/// smoothed: what makes them a picture of the song is how they differ.
pub fn heights(levels: &[f32], grid: &Grid) -> Vec<f32> {
    if levels.is_empty() || !levels.iter().all(|v| v.is_finite()) {
        return vec![LOW; grid.places()];
    }
    let n = levels.len();
    let mut sums = Vec::with_capacity(n + 1);
    sums.push(0.0f64);
    sums.extend(levels.iter().scan(0.0, |sum, v| {
        *sum += (*v as f64).powi(2);
        Some(*sum)
    }));
    let loud: Vec<f32> = grid
        .cells()
        .map(|(from, to)| {
            let from = ((from * n as f64 + 1e-6) as usize).min(n - 1);
            let to = ((to * n as f64 + 1e-6) as usize).clamp(from + 1, n);
            ((sums[to] - sums[from]).max(0.0) / (to - from) as f64).sqrt() as f32
        })
        .collect();
    let mut sorted: Vec<f32> = loud.iter().copied().step_by(FINER).collect();
    sorted.sort_unstable_by(f32::total_cmp);
    let part = |p: f32| sorted[((sorted.len() - 1) as f32 * p) as usize];
    // A few clicks in a silence are the song's loud places too.
    let high = part(0.97).max(0.5 * part(1.0));
    if high <= 1e-4 {
        return vec![0.0; loud.len()];
    }
    let low = (part(0.05) * 0.6).min(0.9 * high);
    loud.into_iter().map(|v| ((v - low) / (high - low)).clamp(0.0, 1.0).powf(1.25)).collect()
}

// -------------------------------------------------------------------- colours

/// Colours taken along the song for the light under it.
pub const LIGHTS: usize = 8;
/// The cover as the lines take their colours: its columns are blurred along the song.
const ART: (u32, u32) = (72, 96);
/// What a line needs against its ground, and one that has played, so that it stands out from
/// those to come.
const SEEN: f32 = 3.0;
const PLAYED: f32 = 5.4;
/// White over the floor of glass that a line to come has, and what that is on the lightest
/// floor there may be. The floor under the bar is made dark enough for it.
pub const REST: f32 = 0.36;
pub const DIMMEST: Rgba = Rgba::new(0.488, 0.488, 0.488, 1.0);
/// The least that a line which has played on glass has against black: the first for one of a
/// clear colour, which tells it from the grey ones to come, up to the second for a grey one,
/// which has nothing but its light.
const COLOURED: f32 = 9.0;
const GREY: f32 = 14.0;

/// The contrast with black that a line in the colour `c` needs on glass.
fn lift(c: [f32; 3]) -> f32 {
    let clear = c.into_iter().fold(0.0, f32::max) - c.into_iter().fold(1.0, f32::min);
    GREY + (COLOURED - GREY) * (clear / 0.3).min(1.0)
}

/// How much of `ink` a line to come needs on `ground`.
pub fn quiet(ink: Rgba, ground: Rgba) -> f32 {
    let more = (18..50).map(|i| i as f32 / 50.0);
    more.into_iter().find(|a| contrast(ink.with_alpha(*a), ground) >= SEEN + 0.1).unwrap_or(1.0)
}

/// The cover, small, and lifted so that it can be seen in the dark.
pub fn art(cover: Option<&RgbaImage>, tone: [u8; 3]) -> RgbaImage {
    let tone = lit(tone.map(|c| c as f32 / 255.0));
    let mut out = match cover {
        // Down to a few columns first: the lines have the colours, not the drawing.
        Some(c) if c.width() > 0 && c.height() > 0 => {
            let narrow = resize(c, ART.0 / 3, ART.1, FilterType::Triangle);
            resize(&narrow, ART.0, ART.1, FilterType::CatmullRom)
        }
        _ => RgbaImage::from_pixel(ART.0, ART.1, image::Rgba([0, 0, 0, 255])),
    };
    for p in out.pixels_mut() {
        let c = [p.0[0], p.0[1], p.0[2]].map(|c| c as f32 / 255.0);
        let l = lum(c);
        let c = c.map(|c| (l + (c - l) * 1.4).max(0.0));
        let short = (0.5 - lum(c)).max(0.0) * 1.1;
        let [r, g, b] = std::array::from_fn(|i| byte(c[i] + tone[i] * short));
        p.0 = [r, g, b, 255];
    }
    out
}

fn lum([r, g, b]: [f32; 3]) -> f32 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn byte(c: f32) -> u8 {
    (c.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// A colour light enough to lift a black sleeve with.
fn lit(c: [f32; 3]) -> [f32; 3] {
    let short = (0.62 - lum(c)).max(0.0) / (1.0 - lum(c)).max(0.01);
    c.map(|c| c + (1.0 - c) * short)
}

/// The colour of each column of `art`, from the end of the song to its start. What is grey in
/// it counts little, or most covers would come out as mud.
fn columns(art: &RgbaImage) -> Vec<[f32; 3]> {
    let column = |x: u32| {
        let (mut sum, mut all) = ([0.0; 3], 0.0);
        for y in 0..art.height() {
            let c = art.get_pixel(x, y).0;
            let c = [c[0], c[1], c[2]].map(|c| c as f32 / 255.0);
            let weight = 0.12 + c.into_iter().fold(0.0, f32::max) - c.into_iter().fold(1.0, f32::min);
            (0..3).for_each(|i| sum[i] += c[i] * weight);
            all += weight;
        }
        sum.map(|c| c / all)
    };
    (0..art.width()).map(column).collect()
}

/// The colour of each line of `grid` once it has played, in the order of its cells: the cover
/// from its right edge, where the song begins beside it, to its left. On a surface of one
/// colour, `flat` is that and the ink on it.
pub fn colors(art: &RgbaImage, grid: &Grid, flat: Option<(Rgba, Rgba)>) -> Vec<Rgba> {
    let seen: Vec<Rgba> = columns(art)
        .into_iter()
        .map(|[r, g, b]| {
            let c = Rgba::new(r, g, b, 1.0);
            let (ink, ground, least) = match flat {
                Some((ground, ink)) => (ink, ground, PLAYED),
                None => (Rgba::white(1.0), BLACK, lift([r, g, b])),
            };
            (0..=20).map(|i| ink.with_alpha(i as f32 / 20.0).over(c)).find(|c| contrast(*c, ground) >= least).unwrap_or(ink)
        })
        .collect();
    let last = seen.len() - 1;
    grid.cells()
        .map(|(t, _)| {
            let at = ((1.0 - t as f32) * seen.len() as f32 - 0.5).clamp(0.0, last as f32);
            let (a, b) = (seen[at as usize], seen[(at as usize + 1).min(last)]);
            b.with_alpha(at.fract()).over(a)
        })
        .collect()
}

/// The colours that the lines throw on the floor along the song. White sleeves are held
/// back, or the words would be hard to read.
pub fn lights(art: &RgbaImage) -> [[f32; 3]; LIGHTS] {
    let columns = columns(art);
    std::array::from_fn(|i| {
        let c = columns[((1.0 - (i as f32 + 0.5) / LIGHTS as f32) * columns.len() as f32) as usize];
        let held = (0.42 / lum(c).max(0.01)).min(1.0);
        c.map(|c| c * held)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::frame;

    fn boxes(p: &Place) -> Vec<Rect> {
        let q = &p.parts;
        let mut all = vec![q.play, q.next, q.queue, q.expand];
        all.extend([q.previous, q.speaker, q.volume].into_iter().flatten());
        all
    }

    #[test]
    fn nothing_in_the_bar_overlaps_or_leaves_the_window() {
        for (w, h) in [(320.0, 400.0), (360.0, 640.0), (390.0, 844.0), (420.0, 740.0), (720.0, 900.0), (899.0, 700.0),
            (900.0, 700.0), (979.0, 560.0), (1440.0, 900.0), (3840.0, 2160.0)]
        {
            let p = place(&frame(w, h));
            let mut all = boxes(&p);
            // The ribbon's own target may touch the row under it, not the ribbon itself.
            all.push(Rect { x: p.parts.thumb.x, y: p.middle - p.half, w: w - p.parts.thumb.x, h: 2.0 * p.half });
            for (i, a) in all.iter().enumerate() {
                assert!(a.x >= 0.0 && a.x + a.w <= w + 0.01 && a.y + a.h <= h, "{w}: {a:?}");
                for b in &all[i + 1..] {
                    let apart = a.x + a.w <= b.x + 0.01 || b.x + b.w <= a.x + 0.01 || a.y + a.h <= b.y || b.y + b.h <= a.y;
                    assert!(apart, "{w}: {a:?} and {b:?}");
                }
            }
            let (title, under) = (p.parts.title, p.parts.subtitle.unwrap());
            assert!(title.w >= 100.0, "{w}: {title:?}");
            assert!(under.y + under.h <= p.middle - p.half, "{w}");
            assert_eq!(p.parts.seek.x + p.parts.seek.w, p.total.x + p.total.w, "the song ends where its time does");
            assert_eq!(w - p.parts.seek.x - p.parts.seek.w, if w < 900.0 { 16.0 } else { 32.0 });
            assert_eq!(p.parts.thumb.x, frame(w, h).header_inset(), "{w}: it begins where the header does");
            assert_eq!(p.parts.seek.x, p.parts.thumb.x + p.parts.thumb.w + 12.0);
            // What lies under the buttons goes 4 px beyond them.
            let (up, down) = (p.parts.play.y - 4.0, p.parts.play.y + p.parts.play.h + 4.0);
            assert!((up - p.middle).abs().min((p.middle - down).abs()) - p.half >= 5.0, "{w}: the lines touch it");
            assert!(2.0 * p.half >= if w < 900.0 { 20.0 } else { 32.0 });
            assert_eq!(p.parts.thumb.y + p.parts.thumb.h, p.middle + p.half, "the cover stands on the ribbon's line");
            assert!(p.parts.volume.is_some() || w < 400.0, "{w}");
        }
    }

    #[test]
    fn a_level_pull_follows_the_pointer_and_a_high_one_is_eight_times_finer() {
        let mut p = Pull::new(50_000, (300.0, 500.0));
        p.go((301.0, 499.0), 100.0, 800.0, 1.0, 200_000);
        assert!(!p.moved, "a hand that shakes pulls nothing");
        assert_eq!(p.ms(), 50_000);
        p.go((500.0, 500.0), 100.0, 800.0, 1.0, 200_000);
        assert_eq!((p.ms(), p.zoom()), (100_000, 1.0));
        p.go((500.0, 380.0), 100.0, 800.0, 1.0, 200_000);
        assert_eq!((p.ms(), p.zoom()), (100_000, 8.0), "going up alone moves nothing");
        p.go((580.0, 380.0), 100.0, 800.0, 8.0, 200_000);
        assert_eq!(p.ms(), 102_500);
        // Back down it goes on from there.
        p.go((580.0, 500.0), 100.0, 800.0, 1.0, 200_000);
        assert_eq!((p.ms(), p.zoom()), (102_500, 1.0));
        p.go((9000.0, 500.0), 100.0, 800.0, 1.0, 200_000);
        assert_eq!(p.ms(), 200_000);
    }

    #[test]
    fn the_groove_opens_around_the_pointer() {
        let lie = Lie { x: 500.0, at: 0.5, width: 8000.0 };
        assert!(lie.x_of(0.5) == 500.0 && (lie.x_of(0.51) - 580.0).abs() < 0.01);
        assert!((lie.at_x(580.0) - 0.51).abs() < 1e-6);
        assert_eq!(lie.at_x(-9000.0), 0.0);
    }

    #[test]
    fn times_have_tenths_where_they_can_be_aimed_at() {
        assert_eq!((time(197_460, true), time(197_460, false)), ("3:17.4".into(), "3:17".into()));
    }

    /// The lines at a zoom, with `at` of the song under `x`.
    fn spots(grid: &Grid, width: f32, scale: f32, zoom: f32, (at, x): (f32, f32)) -> Vec<Spot> {
        grid.spots(&Lie { x, at, width: width * zoom }, scale, 82.0, 82.0 + width).collect()
    }

    #[test]
    fn lines_stand_on_whole_pixels() {
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let width = 758.0;
            let grid = Grid::new(width, scale);
            assert_eq!((grid.line, grid.pitch), ((2.0 * scale).round() as u32, 2 * grid.line));
            // Wherever the song is, they stay where they are.
            let rest = spots(&grid, width, scale, 1.0, (0.0, 82.0));
            assert_eq!(rest.len(), grid.count, "{scale}");
            assert_eq!(rest[0].x, (82.0 * scale + 0.51).floor() as i32);
            for at in [0.1234, 0.37, 0.5, 0.99, 1.0] {
                assert_eq!(spots(&grid, width, scale, 1.0, (at, 82.0 + at * width)), rest, "{scale} {at}");
            }
            for zoom in [1.0, 2.0, 4.0, 8.0] {
                let all = spots(&grid, width, scale, zoom, (0.4, 82.0 + 0.4 * width));
                assert!(all.len() + 1 >= grid.count, "{scale} {zoom}");
                let end = ((82.0 + width) * scale).round() as i32;
                assert!(all.iter().all(|s| s.x + grid.line as i32 <= end), "{scale} {zoom}: one is cut");
                assert!(all.windows(2).all(|w| w[1].x - w[0].x == grid.pitch as i32), "{scale} {zoom}");
                assert!(all.iter().all(|s| s.shown == 1.0));
            }
            for level in [0.0, 0.3, 0.77, 1.0] {
                let tall = grid.tall(level, (32.0 * scale) as u32);
                assert!((tall - grid.line).is_multiple_of(2) && tall >= grid.line && tall as f32 <= 32.0 * scale, "{scale} {level}: {tall}");
            }
        }
        // The widest window has them all.
        assert_eq!(Grid::new(3720.0, 1.0).count, 930);
    }

    #[test]
    fn the_pictures_have_the_lines_of_the_grid() {
        for (width, scale, square) in [(3720.0, 1.0, false), (758.0, 1.5, false), (3720.0, 2.0, true)] {
            let (grid, groove) = (Grid::new(width, scale), (32.0 * scale) as u32);
            let level = |i: usize| (i * 7919 % 101) as f32 / 100.0;
            let all = pictures(&grid, groove, square, |i| (level(i), Rgba::white(0.5)));
            assert_eq!(all.iter().map(|p| p.width()).sum::<u32>(), grid.count as u32 * grid.pitch);
            let each = (all[0].width() / grid.pitch) as usize;
            for i in 0..grid.count {
                let (picture, left) = (&all[i / each], (i % each) as u32 * grid.pitch);
                let column = |x: u32| (0..groove).filter(|y| picture.get_pixel(left + x, *y).0[3] > 0).count() as u32;
                assert!((0..grid.line).all(|x| column(x) == grid.tall(level(i), groove)), "{width} {i}");
                assert!((grid.line..grid.pitch).all(|x| column(x) == 0), "{width} {i}");
            }
            let end = all[0].get_pixel(0, (groove - grid.tall(level(0), groove)) / 2).0[3];
            assert_eq!(end == 128, square, "the ends are round: {end}");
        }
    }

    /// Levels of the lines at rest.
    fn rest(levels: &[f32], grid: &Grid) -> Vec<f32> {
        heights(levels, grid).into_iter().step_by(FINER).collect()
    }

    #[test]
    fn a_loud_place_is_taller_than_a_quiet_one() {
        let grid = Grid::new(800.0, 1.0);
        let song: Vec<f32> = (0..POINTS).map(|i| if i < POINTS / 2 { 0.5 } else { 0.6 }).collect();
        let lines = rest(&song, &grid);
        assert_eq!(lines.len(), grid.places() / FINER);
        assert!(lines[150] - lines[50] > 0.3, "{} {}", lines[50], lines[150]);
        assert!(grid.tall(lines[150], 32) > grid.tall(lines[50], 32));
        assert_eq!(grid.tall(1.0, 32), 32, "the whole groove");
        // Silence is dots, and what cannot be measured is even.
        assert!(rest(&[0.0; 900], &grid).iter().all(|v| grid.tall(*v, 32) == 2));
        for unknown in [vec![], vec![f32::NAN; 4]] {
            assert!(rest(&unknown, &grid).iter().all(|v| *v == LOW));
        }
    }

    #[test]
    fn lines_keep_their_neighbours_apart() {
        // Any width, also one with more lines than there are points.
        for (width, points) in [(300.0, POINTS), (1340.0, POINTS), (3720.0, POINTS), (1340.0, 1000)] {
            let grid = Grid::new(width, 1.0);
            for noise in [0.0, 0.002] {
                let mut song = vec![noise; points];
                song[points / 3] = 0.8;
                let lines = rest(&song, &grid);
                let tall: Vec<usize> = (0..lines.len()).filter(|i| lines[*i] > 0.5).collect();
                assert_eq!(tall.len(), 1, "{width} {noise}: {tall:?}");
                assert!((tall[0] as f32 / lines.len() as f32 - 1.0 / 3.0).abs() < 0.02);
                assert!(lines[tall[0] - 1] < 0.02 && lines[tall[0] + 1] < 0.02);
            }
        }
    }

    #[test]
    fn zooming_keeps_the_place_under_the_hand() {
        let (width, scale) = (1320.0, 1.5);
        let grid = Grid::new(width, scale);
        for at in [0.02, 0.4, 0.971] {
            let x = 82.0 + at * width;
            for i in 0..=30 {
                let zoom = (i as f32 / 10.0).exp2();
                let all = spots(&grid, width, scale, zoom, (at, x));
                let near = all.iter().min_by(|a, b| (a.t - at as f64).abs().total_cmp(&(b.t - at as f64).abs())).unwrap();
                // Its line is where it says, to the pixel.
                let is = x + (near.t as f32 - at) * width * zoom;
                assert!((near.x as f32 / scale - is).abs() < 1.0, "{at} {zoom}: {} and {is}", near.x as f32 / scale);
            }
        }
    }

    #[test]
    fn no_line_jumps_at_a_doubling() {
        let (width, scale) = (1320.0, 1.0);
        let grid = Grid::new(width, scale);
        let song: Vec<f32> = (0..POINTS).map(|i| (i * 7919 % 101) as f32 / 101.0).collect();
        let tall = heights(&song, &grid);
        for doubling in [2.0, 4.0, 8.0] {
            let [under, over] = [doubling - 0.004, doubling].map(|zoom| spots(&grid, width, scale, zoom, (0.4, 610.0)));
            let there = |all: &[Spot]| -> Vec<Spot> { all.iter().copied().filter(|s| s.shown > 0.02).collect() };
            let (under, over) = (there(&under), there(&over));
            assert!(under.len().abs_diff(over.len()) <= 2, "{doubling}: {} and {}", under.len(), over.len());
            for a in &under {
                let Some(b) = over.iter().find(|b| (a.t - b.t).abs() < 1e-9) else { continue };
                assert!((a.x - b.x).abs() <= 2 && (a.shown - b.shown).abs() < 0.01, "{doubling}: {a:?} {b:?}");
                assert_eq!(tall[grid.index(a.t)], tall[grid.index(b.t)]);
            }
        }
        // New ones come in slowly, and not before there is a gap for them.
        let half = |zoom| spots(&grid, width, scale, zoom, (0.4, 610.0)).iter().map(|s| s.shown).fold(1.0, f32::min);
        assert_eq!(half(1.3), 1.0);
        assert!(half(1.5) < 0.2 && half(1.9) > 0.8, "{} {}", half(1.5), half(1.9));
    }

    #[test]
    fn the_lines_are_the_cover_from_right_to_left() {
        let cover = RgbaImage::from_fn(90, 90, |x, _| image::Rgba(if x < 45 { [220, 20, 20, 255] } else { [20, 20, 220, 255] }));
        let (art, grid) = (art(Some(&cover), [200; 3]), Grid::new(400.0, 1.0));
        let colors = colors(&art, &grid, None);
        assert_eq!(colors.len(), heights(&[], &grid).len());
        let (start, end) = (colors[20], colors[colors.len() - 20]);
        assert!(start.b > start.r && end.r > end.b, "{start:?} {end:?}");
    }

    #[test]
    fn every_line_shows_on_its_ground() {
        let grid = Grid::new(400.0, 1.0);
        let grey = |v: f32| Rgba::new(v, v, v, 1.0);
        let lightest = grey(0.2);
        assert!(contrast(DIMMEST, lightest) < SEEN + 0.1, "what the floor is shaded for");
        assert!(REST + (1.0 - REST) * lightest.r >= DIMMEST.r - 0.001);
        for cover in [[0, 0, 0], [255, 255, 255], [128, 0, 0], [0, 0, 160], [90, 90, 90]] {
            let art = art(Some(&RgbaImage::from_pixel(8, 8, image::Rgba([cover[0], cover[1], cover[2], 255]))), [30; 3]);
            // On the lightest that the floor may be on glass, and on darker ones, a line that
            // has played stands out from those to come.
            for ground in [lightest, grey(0.1), grey(0.04)] {
                let rest = contrast(Rgba::white(REST), ground);
                assert!((SEEN..3.4).contains(&rest), "{rest}");
                for c in colors(&art, &grid, None) {
                    let played = contrast(c, ground);
                    assert!(played >= PLAYED - 0.05 && played >= 1.7 * rest, "{cover:?}: {played} and {rest}");
                }
            }
            // Flat, dark and on paper, in the record's own colour.
            for (ground, ink) in [(Rgba::new(0.3, 0.1, 0.1, 1.0), grey(1.0)), (Rgba::new(0.75, 0.8, 0.9, 1.0), grey(0.08))] {
                let played = colors(&art, &grid, Some((ground, ink)));
                assert!(played.iter().all(|c| contrast(*c, ground) >= PLAYED - 0.05), "{cover:?}");
                let rest = quiet(ink, ground);
                assert!(contrast(ink.with_alpha(rest), ground) >= SEEN && rest < 0.8, "{rest}");
            }
        }
        assert!(lights(&art(Some(&RgbaImage::from_pixel(8, 8, image::Rgba([255; 4]))), [30; 3])).iter().all(|c| lum(*c) <= 0.421));
    }
}
