//! What the hand does: turns a measured song into the strokes that are laid while it plays.
//! The same song on the same record always gives the same strokes, those of
//! `reference/planner.cjs`.

use std::f64::consts::FRAC_PI_2;

use phlow_audio::{ROWS_PER_SECOND, Row, SongRows};

use super::calm;
use super::palette::{Colour, Lab64, Palette, blend, clamp, mix, rgb};
use super::place;
use crate::colour::hash;
use crate::{Layout, Space};

const RATE: f64 = ROWS_PER_SECOND as f64;

/// The window measured in sleeves: the unit is the square root of the sleeve's area.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Wall {
    pub w: f32,
    pub h: f32,
    /// The middle of the sleeve, as a share of the height.
    pub cy: f32,
    pub sw: f32,
    pub sh: f32,
}

impl Wall {
    pub fn new(layout: &Layout, ratio: f32) -> Self {
        let size = layout.size.map(|v| v.max(1.0));
        let sleeve = place(&Space {
            size,
            bar: layout.bar,
            ratio,
        })
        .sleeve;
        let unit = (sleeve.w * sleeve.h).sqrt();
        Self {
            w: size[0] / unit,
            h: size[1] / unit,
            cy: (sleeve.y + sleeve.h / 2.0) / size[1],
            sw: sleeve.w / unit,
            sh: sleeve.h / unit,
        }
    }
}

/// Places and lengths are in units of the wall, from the middle of the sleeve. Colours are
/// encoded sRGB, times are seconds of the song.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Stroke {
    pub from: [f32; 2],
    pub to: [f32; 2],
    pub bend: f32,
    pub width: f32,
    pub dry: f32,
    pub body: f32,
    pub a: [f32; 3],
    pub band: f32,
    pub b: [f32; 3],
    pub seed: f32,
    pub start: f32,
    pub lasts: f32,
    pub knife: f32,
    pub veil: f32,
}

impl Stroke {
    /// As the card gets it.
    pub fn floats(&self) -> [f32; 20] {
        let Self { from, to, a, b, .. } = *self;
        [
            from[0], from[1], to[0], to[1], //
            self.bend, self.width, self.dry, self.body, //
            a[0], a[1], a[2], self.band, //
            b[0], b[1], b[2], self.seed, //
            self.start, self.lasts, self.knife, self.veil,
        ]
    }

    /// The share of the wall that its whole strip covers.
    pub fn area(&self, wall: &Wall) -> f32 {
        let length = (self.to[0] - self.from[0]).hypot(self.to[1] - self.from[1]);
        (self.width + 0.028) * (length + 0.1) / (wall.w * wall.h)
    }

    /// How much of it is down at a second of the song.
    pub fn share(&self, at: f32) -> f32 {
        ((at - self.start) / self.lasts).clamp(0.0, 1.0)
    }
}

/// The rows of a song in the order of `Row::ALL`, and where its parts start.
pub(crate) struct Heard<'a> {
    pub rows: [&'a [u8]; 10],
    pub parts: &'a [f32],
}

impl<'a> Heard<'a> {
    pub fn of(rows: &'a SongRows) -> Self {
        Self {
            rows: Row::ALL.map(|row| rows.row(row)),
            parts: rows.parts(),
        }
    }

    fn row(&self, row: Row) -> &'a [u8] {
        self.rows[row as usize]
    }
}

pub(crate) struct Plan {
    /// Sorted by their start.
    pub strokes: Vec<Stroke>,
    /// 0 for a driving song, 1 for a still one.
    pub calm: f32,
}

struct Dice(u32);

impl Dice {
    fn roll(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x6D2B_79F5);
        let s = self.0;
        let mut t = (s ^ (s >> 15)).wrapping_mul(1 | s);
        t = t.wrapping_add((t ^ (t >> 7)).wrapping_mul(61 | t)) ^ t;
        f64::from(t ^ (t >> 14)) / 4_294_967_296.0
    }
}

struct Noise(Vec<f64>);

impl Noise {
    fn new(seed: u32) -> Self {
        let mut dice = Dice(seed);
        // The reference keeps them as `f32`.
        Self(
            (0..1024)
                .map(|_| f64::from((dice.roll() * 2.0 - 1.0) as f32))
                .collect(),
        )
    }

    fn at(&self, x: f64, y: f64) -> f64 {
        let (i, j) = (x.floor(), y.floor());
        let ease = |v: f64| v * v * (3.0 - 2.0 * v);
        let (u, v) = (ease(x - i), ease(y - j));
        let (i, j) = (i as i32, j as i32);
        let g =
            |a: i32, b: i32| self.0[((a.wrapping_mul(73) ^ b.wrapping_mul(179)) & 1023) as usize];
        mix(
            mix(g(i, j), g(i + 1, j), u),
            mix(g(i, j + 1), g(i + 1, j + 1), u),
            v,
        )
    }
}

/// The mean of a row from frame `a` to before `b`, 0 to 1. 0 outside the row.
fn mean(row: &[u8], a: f64, b: f64) -> f64 {
    let end = (b.ceil().max(0.0) as usize).min(row.len());
    let start = (a.max(0.0) as usize).min(end);
    if start == end {
        return 0.0;
    }
    let sum: u64 = row[start..end].iter().map(|&v| u64::from(v)).sum();
    sum as f64 / (end - start) as f64 / 255.0
}

fn whole(row: &[u8]) -> f64 {
    mean(row, 0.0, row.len() as f64)
}

/// A stroke by its middle.
struct Hand {
    x: f64,
    y: f64,
    turn: f64,
    length: f64,
    width: f64,
    a: Lab64,
    b: Lab64,
    bend: f64,
    dry: f64,
    body: f64,
    band: f64,
    seed: f64,
    start: f64,
    lasts: f64,
    knife: bool,
    veil: f64,
}

impl Hand {
    fn stroke(self) -> Stroke {
        let (dx, dy) = (
            self.turn.cos() * self.length / 2.0,
            self.turn.sin() * self.length / 2.0,
        );
        Stroke {
            from: [(self.x - dx) as f32, (self.y - dy) as f32],
            to: [(self.x + dx) as f32, (self.y + dy) as f32],
            bend: self.bend as f32,
            width: self.width as f32,
            dry: self.dry as f32,
            body: self.body as f32,
            a: rgb(self.a),
            band: self.band as f32,
            b: rgb(self.b),
            seed: self.seed as f32,
            start: self.start as f32,
            lasts: self.lasts as f32,
            knife: if self.knife { 1.0 } else { 0.0 },
            veil: self.veil as f32,
        }
    }
}

struct Ground<'a> {
    dice: Dice,
    noise: Noise,
    palette: &'a Palette,
    wall: [f64; 4],
    tilt: f64,
    dark: Lab64,
    out: Vec<Stroke>,
}

/// Broad, thin, dry strokes in the record's own colours, so that the wall is never bare.
/// All are down before second 0.
pub(crate) fn ground(record: &str, palette: &Palette, wall: &Wall) -> Vec<Stroke> {
    let seed = hash(record);
    let mut dice = Dice(seed);
    let tilt = (dice.roll() - 0.5) * 1.2;
    let dark = palette
        .colours
        .iter()
        .map(|c| c.lab)
        .reduce(|a, b| if b[0] < a[0] { b } else { a });
    let mut g = Ground {
        dice,
        noise: Noise::new(seed.wrapping_add(5)),
        palette,
        wall: [wall.w, wall.h, wall.cy, wall.sw].map(f64::from),
        tilt,
        dark: dark.unwrap_or(palette.mean),
        out: Vec::with_capacity(90),
    };
    // Broad planes first, then the record's real colours over them, held back a little.
    for _ in 0..2 {
        g.cover(6, 5, |g, x, y, turn, here| {
            let shade = blend(palette.mean, g.dark, 0.3);
            let mut p = palette.pigment(blend(here, shade, 0.5));
            p[0] *= 0.88;
            let (length, width) = (1.0 + g.dice.roll() * 0.6, 0.42 + g.dice.roll() * 0.22);
            let q = [p[0] * (0.84 + g.dice.roll() * 0.3), p[1], p[2]];
            g.add([x, y, turn, length, width], [p, q], [0.55, 0.2, 0.95]);
        });
    }
    g.cover(6, 4, |g, x, y, turn, here| {
        if g.dice.roll() < 0.25 {
            return;
        }
        let near = nearest(palette, here);
        let mut p = palette.pigment(blend(near, palette.mean, 0.30 * g.dice.roll()));
        let mut q = palette.pigment(blend(near, g.dark, 0.25));
        p[0] *= 0.93;
        q[0] *= 0.95;
        let turn = turn + (g.dice.roll() - 0.5) * 0.5;
        let (length, width) = (0.6 + g.dice.roll() * 0.6, 0.2 + g.dice.roll() * 0.24);
        let dry = 0.5 + 0.4 * g.dice.roll();
        g.add([x, y, turn, length, width], [p, q], [0.85, dry, 0.88]);
    });
    let accent = palette.colours[palette.accent].lab;
    for side in [-1.0, 1.0] {
        let [w, h, cy, sw] = g.wall;
        let x = side * mix(sw * 0.5 + 0.15, w * 0.5, g.dice.roll());
        let y = (g.dice.roll() - cy) * h;
        let mut p = palette.pigment(accent);
        p[0] *= 0.9;
        let turn = g.noise.at(x, y) * 1.7 + g.tilt;
        let (length, width) = (0.5 + g.dice.roll() * 0.4, 0.16 + g.dice.roll() * 0.14);
        let q = palette.pigment(blend(accent, palette.mean, 0.35));
        g.add([x, y, turn, length, width], [p, q], [0.8, 0.8, 0.9]);
    }
    g.out
}

impl Ground<'_> {
    /// One stroke for each cell of the wall, in a random order.
    fn cover(
        &mut self,
        nx: usize,
        ny: usize,
        mut make: impl FnMut(&mut Self, f64, f64, f64, Lab64),
    ) {
        let mut cells = Vec::with_capacity(nx * ny);
        for j in 0..ny {
            for i in 0..nx {
                cells.push((i, j, self.dice.roll()));
            }
        }
        cells.sort_by(|p, q| p.2.total_cmp(&q.2));
        let [w, h, cy, _] = self.wall;
        for (i, j, _) in cells {
            let u = (i as f64 + self.dice.roll()) / nx as f64;
            let v = (j as f64 + self.dice.roll()) / ny as f64;
            let (x, y) = ((u - 0.5) * w, (v - cy) * h);
            let turn = self.noise.at(x * 0.55, y * 0.55) * 1.7 + self.tilt;
            let here = self.palette.at(u, v);
            make(self, x, y, turn, here);
        }
    }

    fn add(
        &mut self,
        [x, y, turn, length, width]: [f64; 5],
        [a, b]: [Lab64; 2],
        [body, dry, veil]: [f64; 3],
    ) {
        let start = -100.0 + self.out.len() as f64 * 0.01;
        let bend = (self.dice.roll() - 0.5) * 0.35;
        let band = self.dice.roll();
        let seed = self.dice.roll() * 100.0;
        let knife = false;
        let hand = Hand {
            x,
            y,
            turn,
            length,
            width,
            a,
            b,
            bend,
            dry,
            body,
            band,
            seed,
            start,
            lasts: 1.0,
            knife,
            veil,
        };
        self.out.push(hand.stroke());
    }
}

/// The colour of the palette that stands for `here`; a large one is taken a little earlier.
fn nearest(palette: &Palette, here: Lab64) -> Lab64 {
    let (mut best, mut out) = (f64::INFINITY, here);
    for c in &palette.colours {
        let d = apart(c.lab, here, 1.5) - c.share.sqrt() * 0.3;
        if d < best {
            (best, out) = (d, c.lab);
        }
    }
    out
}

fn apart(p: Lab64, q: Lab64, colour: f64) -> f64 {
    let d = [p[0] - q[0], colour * (p[1] - q[1]), colour * (p[2] - q[2])];
    (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
}

/// A moment in which a stroke begins: when, how strong, how loud the song is there.
#[derive(Clone, Copy)]
struct Start {
    t: f64,
    v: f64,
    l: f64,
}

/// On something that starts. Where nothing starts, slow ones follow the swell.
fn starts(heard: &Heard, end: f64, calm: f64, own: impl Fn(f64) -> Dice) -> Vec<Start> {
    let (onset, loud) = (heard.row(Row::Onset), heard.row(Row::Loudness));
    let mut hits: Vec<Start> = Vec::new();
    let mut last = -2.0;
    for i in 3..onset.len().saturating_sub(3) {
        if onset[i] < 60 || onset[i] < onset[i - 1] || onset[i] <= onset[i + 1] {
            continue;
        }
        let (t, v) = (i as f64 / RATE, f64::from(onset[i]) / 255.0);
        let l = mean(loud, i as f64, i as f64 + 30.0);
        let [loud_gap, quiet_gap] = calm::GAP;
        let gap = mix(quiet_gap, loud_gap, clamp((l - 0.5) / 0.4))
            * mix(calm::GAP_CALM[0], calm::GAP_CALM[1], calm);
        if t - last >= gap * mix(1.2, 0.85, v) {
            hits.push(Start { t, v, l });
            last = t;
        } else if let Some(before) = hits.last_mut()
            && v > before.v * 1.5
            && t - before.t < 0.3
        {
            *before = Start { t, v, l };
            last = t;
        }
    }
    let mut out = Vec::with_capacity(hits.len());
    let mut from = 0.3;
    for s in hits.into_iter().chain([Start {
        t: end,
        v: 0.0,
        l: 0.0,
    }]) {
        // Behind the last row nothing is loud enough for a stroke.
        while s.t - from > calm::FILL_AFTER && from * RATE < loud.len() as f64 {
            from += calm::FILL_EVERY + own((from * RATE).round()).roll() * calm::FILL_SPREAD;
            if s.t - from > 2.0 {
                let l = mean(loud, from * RATE, from * RATE + 60.0);
                if l > 0.16 {
                    out.push(Start { t: from, v: 0.1, l });
                }
            }
        }
        if s.t < end - 0.5 {
            out.push(s);
        }
        from = s.t;
    }
    out
}

/// Where a part of the song is working, and which colours it loves.
struct Heart {
    x: f64,
    y: f64,
    turn: f64,
    love: Vec<f64>,
}

/// `nth` is the song's place on its record, from 0.
pub(crate) fn song(
    seed: &str,
    record: &str,
    nth: usize,
    length: f64,
    heard: &Heard,
    palette: &Palette,
    wall: &Wall,
) -> Plan {
    let seed = hash(seed);
    let mut dice = Dice(seed);
    // Each stroke throws its own, so that one hit more or less leaves the others in place.
    let own = |n: f64| Dice(seed ^ ((n as i64 + 1) as u32).wrapping_mul(0x9E37_79B1));
    let noise = Noise::new(seed.wrapping_add(9));
    let end = if length.is_finite() {
        length.max(0.0)
    } else {
        0.0
    };
    let [ww, wh, cy, sw, sh] = [wall.w, wall.h, wall.cy, wall.sw, wall.sh].map(f64::from);
    let brightness = heard.row(Row::Brightness);
    let bright = whole(brightness);

    // What kind of song it is sets the size of the brush, the pace and the thickness.
    let calm = clamp(
        (205.0 / 255.0 - whole(heard.row(Row::Loudness))) * 2.55
            + clamp((20.0 / 255.0 - whole(heard.row(Row::Onset))) * 11.6) * 0.5,
    );
    let dusk = clamp((bright * 255.0 - 125.0) / 62.0);
    let scale = mix(0.70, 1.85, calm);
    let starts = starts(heard, end, calm, own);

    // The song's own handwriting.
    let lean = nth as f64 * 1.94 + dice.roll() * 0.8;
    let curl = mix(0.12, 1.5, dice.roll().powf(1.3)) * mix(0.7, 1.3, whole(heard.row(Row::Width)));
    let reach = mix(0.85, 1.25, calm) * (0.8 + 0.5 * dice.roll());
    let swirl = if dice.roll() < 0.5 { -1.0 } else { 1.0 };
    let orbit = dice.roll().powi(2) * 0.95;
    let knives = ((bright - 0.6) * 2.2 + (dice.roll() - 0.35) * 0.6).clamp(0.05, 0.45);

    // Two or three of the record's colours lead, and the next song on the record takes others.
    let colours = &palette.colours;
    let far = |p: &Colour, q: &Colour| apart(p.lab, q.lab, 1.5);
    let mut leads: Vec<usize> = (0..colours.len())
        .filter(|&i| colours[i].share > 0.035)
        .collect();
    if leads.is_empty() {
        leads.push(0);
    }
    let step = nth * 2 + usize::from(nth * 2 >= leads.len() && leads.len().is_multiple_of(2));
    let first = leads[(hash(record) as usize % 7 + step) % leads.len()];
    // From the middle on a second colour comes in against the first.
    let (mut second, mut best) = (first, f64::NEG_INFINITY);
    for &i in leads.iter().filter(|&&i| i != first) {
        let score = far(&colours[i], &colours[first]) + dice.roll() * 0.25;
        if score > best {
            (second, best) = (i, score);
        }
    }
    // The approved planner looks for a part near the middle, but starts its search at the exact
    // middle, which no part can beat.
    let turn = end * 0.5;
    let lead: Vec<f64> = (0..colours.len())
        .map(|i| {
            if i == first {
                1.0
            } else {
                (0.75 - far(&colours[i], &colours[first]) * 2.2).max(0.0)
            }
        })
        .collect();
    let against: Vec<f64> = (0..colours.len())
        .map(|i| {
            if i == second {
                1.0
            } else {
                (0.6 - far(&colours[i], &colours[second]) * 2.4).max(0.0)
            }
        })
        .collect();
    // A sleeve of one colour stays that colour.
    let most = colours.iter().map(|c| c.share).fold(0.0, f64::max);
    let one = mix(1.0, 0.3, clamp((most - 0.5) / 0.35));

    let all: Vec<f64> = heard
        .parts
        .iter()
        .map(|&p| f64::from(p))
        .chain([end + 1.0])
        .collect();
    let parts: Vec<f64> = (0..all.len())
        .filter(|&i| i == 0 || all[i] - all[i - 1] > 7.0)
        .map(|i| all[i])
        .collect();
    let heart = |part: usize| {
        let mut dice = own(1e6 + part as f64);
        let mut roll = || dice.roll();
        Heart {
            x: (roll() - 0.5) * ww,
            y: (roll() - cy) * wh,
            turn: (roll() - 0.5) * 0.9,
            love: colours.iter().map(|_| roll()).collect(),
        }
    };

    let places = (dice.roll() * 50.0).floor();
    let (mut part, mut five, mut within) = (0, -1.0, 0.0);
    let mut here = heart(0);
    let mut last_accent = -9.0;
    let mut strokes = Vec::with_capacity(starts.len());
    for (k, s) in starts.iter().enumerate() {
        while parts.get(part + 1).is_some_and(|&next| next <= s.t) {
            part += 1;
            here = heart(part);
        }
        let i = s.t * RATE;
        let mut dice = own(i.round());
        let mut roll = || dice.roll();
        let g = (s.t / 5.0).floor();
        within = if g == five { within + 1.0 } else { 0.0 };
        five = g;

        // The band that rises most lays the stroke.
        let (mut band, mut best) = (0, f64::NEG_INFINITY);
        for (j, row) in heard.rows[Row::Sub as usize..=Row::Air as usize]
            .iter()
            .enumerate()
        {
            let (now, was) = (mean(row, i, i + 16.0), mean(row, i - 24.0, i - 2.0));
            let rise = now - 0.55 * was + 0.1 * now + roll() * 0.12;
            if rise > best {
                (band, best) = (j, rise);
            }
        }
        let f = band as f64 / 5.0;
        let hold = (starts.get(k + 1).map_or(end, |n| n.t) - s.t).clamp(0.4, 5.0);

        // Where: spread evenly, drawn a little towards where this part is working. The even
        // sequence starts again every five seconds.
        let mut tries = 0.0;
        let (x, y) = loop {
            let q = places + g * 42.0 + within + 977.0 * tries;
            let x = ((q * 0.7548776662 + 0.13) % 1.0 - 0.5) * ww * 1.04;
            let y = ((q * 0.5698402910 + 0.37) % 1.0 - cy) * wh * 1.04;
            let (x, y) = (mix(x, here.x, 0.22 * roll()), mix(y, here.y, 0.22 * roll()));
            if tries >= 8.0 || x.abs() >= sw * 0.5 || y.abs() >= sh * 0.5 {
                break (x, y);
            }
            tries += 1.0;
        };
        let around = y.atan2(x) + FRAC_PI_2 * swirl;
        let loose = lean + here.turn + noise.at(x * 0.8 + 7.0, y * 0.8) * curl;
        let w = clamp(1.0 - (x.hypot(y) - 0.5) / 1.1) * orbit;
        let mut dir = (loose.sin() * (1.0 - w) + around.sin() * w)
            .atan2(loose.cos() * (1.0 - w) + around.cos() * w);
        let cross = if roll() < 0.3 { 1.5 } else { 0.35 };
        dir += (roll() - 0.5) * cross;

        let quiet = clamp((0.80 - s.l) / 0.28).max((calm - 0.35) * 1.1);
        let knife = roll() < knives * (1.0 - 0.8 * quiet);
        let width = mix(0.40, 0.062, f.powf(0.7))
            * mix(0.8, 1.2, s.v)
            * (1.0 + 0.7 * quiet)
            * (0.75 + 0.5 * roll())
            * if knife { 0.85 } else { 1.0 }
            * scale;
        let length = (mix(0.72, 0.17, f)
            * reach
            * mix(0.8, 1.9, clamp(hold / 3.5))
            * (1.0 + 0.35 * quiet)
            * mix(0.8, 1.35, calm)
            * (0.8 + 0.5 * roll()))
        .max(width * if knife { 1.2 } else { 1.6 })
        .min(1.9);

        // Which colour: what the cover has there, pulled to one of its real ones. Bright sounds
        // take light ones, and each part of a song keeps to a family.
        let spot = palette.at(x / ww + 0.5, y / wh + cy);
        let sound = clamp(mean(brightness, i, i + 20.0) * 0.6 + f * 0.4);
        let light = mix(0.08, 1.0, clamp(sound * 1.1 - 0.5 + 0.45 * dusk));
        let late = if end > 0.0 {
            clamp((s.t - turn) / (end * 0.12))
        } else {
            0.0
        };
        let (mut pick, mut score) = (0, f64::INFINITY);
        for (j, c) in colours.iter().enumerate() {
            let want = (c.lab[0] - light).abs() * 0.5 * (1.0 - quiet * 0.7)
                + apart(c.lab, spot, 1.6) * mix(0.7, 0.95, quiet)
                - c.share.sqrt() * mix(0.62, 0.34, one)
                - one * (mix(0.42, 0.20, late) * lead[j] + 0.34 * late * against[j])
                - 0.24 * here.love[j]
                + roll() * 0.20;
            if want < score {
                (pick, score) = (j, want);
            }
        }
        // The rare colour is for what stands out.
        if s.v > 0.5 && s.t - last_accent > 7.0 && roll() < 0.3 {
            pick = palette.accent;
            last_accent = s.t;
        }
        let main = colours[pick].lab;
        let mut near: Vec<Lab64> = colours.iter().map(|c| c.lab).collect();
        near.sort_by(|p, q| apart(*p, main, 1.0).total_cmp(&apart(*q, main, 1.0)));
        let to = 1 + (roll() * (near.len() - 1).min(2) as f64).floor() as usize;
        let other = near.get(to).copied().unwrap_or(main);
        let share = if pick == palette.accent {
            0.2
        } else {
            0.25 + 0.45 * roll()
        };
        let (mut a, mut b) = (
            palette.pigment(main),
            palette.pigment(blend(main, other, share)),
        );
        let lift = 1.0 + (roll() - 0.5) * 0.16;
        a[0] *= lift;
        b[0] *= lift;

        let hand = Hand {
            x,
            y,
            turn: dir,
            length,
            width,
            a,
            b,
            bend: noise.at(x + 3.0, y - 5.0) * 0.55 * curl * swirl * if knife { 0.7 } else { 1.0 },
            band: f,
            start: s.t,
            lasts: (hold * 1.5).clamp(calm::LASTS[0], calm::LASTS[1]) * mix(1.0, 1.4, quiet),
            dry: clamp(0.15 + 0.6 * roll() + 0.2 * quiet),
            body: mix(0.6, 1.05, s.v) * mix(1.0, 0.5, quiet) * mix(0.85, 1.1, s.l),
            seed: roll() * 100.0,
            knife,
            veil: mix(1.0, 0.62, quiet) * (0.9 + 0.1 * roll()),
        };
        strokes.push(hand.stroke());
    }
    Plan {
        strokes,
        calm: calm as f32,
    }
}

#[cfg(test)]
pub(super) mod tests;
