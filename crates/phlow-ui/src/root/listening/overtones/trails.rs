//! Two banks of native vector paths. Each edge of a thread is a quadratic
//! spline, so it stays smooth at device scale without a viewport-sized bitmap.
//! Motion is a function of song position, including after a seek or a pause.

use gpui::{PathBuilder, Pixels, Point, Window, linear_color_stop, linear_gradient, point, px};
use phlow_theme::{Rgba, from_lch, to_lch};

use super::Layout;
use super::ink::{Band, Sleeve};
use crate::glass::hsla;

// How calm the threads are. They sway and their loudness travels with the place
// in the song, so these are all there is to make them slower or quieter.
/// How fast the threads sway: the wide folds, and the finer ones on them.
const SWAY: (f32, f32) = (0.075, 0.12);
/// Seconds that the loudness of the song takes from the sleeve to the edge.
const RUN: f32 = 20.0;
/// Seconds of the song that what runs there is the mean of, so that no hit and no
/// bar is seen in it, only a phrase.
const SOFT: f32 = 3.0;
/// How fast the loudness ripples as it goes.
const RIPPLE: f32 = 0.6;
/// How far loud music spreads the threads, and how much of that ripples, both as a
/// part of their height.
const PUSH: (f32, f32) = (0.0117, 0.0037);

fn smooth(lo: f32, hi: f32, v: f32) -> f32 {
    let x = ((v - lo) / (hi - lo)).clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// The audio worker supplies one RMS value per 50 ms. What travels is their mean
/// over `SOFT` seconds, those in the middle counting most.
fn loudness(levels: &[f32], time: f32) -> f32 {
    const HALF: usize = (SOFT * 10.0) as usize;
    let block = (time * 20.0).max(0.0);
    let at = block.floor() as usize;
    let get = |n| levels.get(n).copied().unwrap_or_default();
    let (mut value, mut all) = (0.0, 0.0);
    for i in 0..=2 * HALF {
        let weight = (i.min(2 * HALF - i) + 1) as f32;
        let n = (at + i).saturating_sub(HALF);
        value += weight * (get(n) + (get(n + 1) - get(n)) * block.fract());
        all += weight;
    }
    (value / all * 3.5).clamp(0.0, 1.0).sqrt()
}

#[derive(Clone, Copy, Default, PartialEq)]
pub(super) struct Touch {
    pub x: f32,
    pub y: f32,
    pub lift: f32,
    pub pressure: f32,
}

impl Touch {
    /// Converge even when there is no further input to draw a frame.
    pub fn follow(&mut self, to: Self, dt: f32) -> bool {
        if self.pressure == 0.0 {
            self.x = to.x;
            self.y = to.y;
        }
        let by = 1.0 - (-15.0 * dt).exp();
        self.x += (to.x - self.x) * by;
        self.y += (to.y - self.y) * by;
        self.lift += (to.lift - self.lift) * by;
        self.pressure += (to.pressure - self.pressure) * by;
        if (self.pressure - to.pressure).abs() < 0.002
            && (to.pressure == 0.0 || (self.x - to.x).abs() + (self.y - to.y).abs() + (self.lift - to.lift).abs() < 0.1)
        {
            *self = to;
            return false;
        }
        true
    }
}

fn colour(ink: [u8; 3], dark: bool, print: bool) -> Rgba {
    let [r, g, b] = ink.map(|v| f32::from(v) / 255.0);
    let high = r.max(g).max(b);
    let grade = |v: f32| {
        if dark {
            // Lift only the deepest colours. Keep bright printing saturated.
            (v * 1.22 + 0.05 + (0.38 - high).max(0.0)).min(1.0)
        } else {
            v * 0.65
        }
    };
    if print {
        // The paper is nearly white, with a little of the blue-green of
        // reflected light. Keep the centre brighter than the extensions.
        return Rgba::new(grade(r) * 0.91, grade(g), grade(b) * 0.98, 1.0);
    }
    Rgba::new(grade(r), grade(g), grade(b), 1.0)
}

/// How much lighter than a dark ground a thread is at least, and darker than a light
/// one, in OKLCH. Most of a thread is thin and half transparent.
const APART: f32 = 0.32;

/// `colour` as it can be told from `ground`, in its own hue.
fn apart(colour: Rgba, ground: Rgba, dark: bool) -> Rgba {
    let [light, chroma, hue] = to_lch(colour);
    let under = to_lch(ground)[0];
    let to = if dark { light.max((under + APART).min(0.97)) } else { light.min((under - APART).max(0.0)) };
    if to == light { colour } else { from_lch([to, chroma, hue]) }
}

type Phase = (f32, f32);

// sin(x + y), with the horizontal component shared across all 80 threads.
fn wave(x: Phase, y: Phase) -> f32 {
    x.0 * y.1 + x.1 * y.0
}

#[derive(Clone, Copy, Default)]
struct Column {
    x: f32,
    spread: f32,
    body: f32,
    loose: f32,
    tension: f32,
    weight: f32,
    a: Phase,
    b: Phase,
    c: Phase,
    d: Phase,
    clearance: f32,
    energy: f32,
}

/// Half-width at a given distance from the print, before compensating for
/// slope. Narrow at the first turn, fuller where the threads cross, then thin.
fn weight(x: f32, print: bool) -> f32 {
    let join = if print { 3.2 } else { 1.34 };
    1.0 + (join - 1.0) * (1.0 - smooth(0.0, 0.135, x)) - 0.37 * smooth(0.09, 0.27, x) + 0.56 * smooth(0.27, 0.57, x)
        - 0.32 * smooth(0.57, 1.0, x)
}

/// Replace two smooth quadratics by one through the same endpoints and
/// midpoint. Splitting it in half changes the old controls by equal and
/// opposite amounts. Quadratic control weight 2t(1-t) never exceeds 1/2,
/// so the largest displacement is one quarter of |2a - start - control|.
fn combined(
    start: Point<Pixels>,
    a: Point<Pixels>,
    b: Point<Pixels>,
    end: Point<Pixels>,
    limit: Pixels,
) -> Option<Point<Pixels>> {
    let control = (a + b) - (start + end) * 0.5;
    let error = a * 2.0 - (start + control);
    (error.x.abs() + error.y.abs() <= limit * 4.0).then_some(control)
}

/// Keep every sample of both edges. On nearly parabolic stretches GPUI
/// needs to bin only one curve per pair, even at full device resolution.
fn edge(path: &mut PathBuilder, mut points: impl Iterator<Item = Point<Pixels>>, limit: Pixels) {
    let (Some(first), Some(mut a)) = (points.next(), points.next()) else { return };
    // The first quadratic has its control at the start. It is a straight line.
    let mut start = (first + a) * 0.5;
    path.line_to(start);
    let mut points = points.peekable();
    while let Some(b) = points.next() {
        if let Some(&next) = points.peek() {
            let end = (b + next) * 0.5;
            if let Some(control) = combined(start, a, b, end, limit) {
                path.curve_to(end, control);
                start = end;
                a = next;
                points.next();
                continue;
            }
        }
        start = (a + b) * 0.5;
        path.curve_to(start, a);
        a = b;
    }
    path.line_to(a);
}

#[derive(Clone, Copy)]
pub(super) struct Field {
    pub layout: Layout,
    pub time: f32,
    pub touch: Touch,
    pub seed: f32,
    pub caption_width: f32,
}

/// What sets one thread apart from the others, whatever the time, the touch and the layout are.
#[derive(Clone, Copy)]
struct Thread {
    tint: Rgba,
    alpha: f32,
    width: f32,
    phase: f32,
    offset: f32,
    p: f32,
    a: Phase,
    b: Phase,
    d: Phase,
    beat: Phase,
}

/// The threads of a sleeve on its ground, on either side.
pub(super) struct Threads {
    sides: [Vec<Thread>; 2],
    print: bool,
}

pub(super) fn threads(sleeve: &Sleeve, seed: f32, ground: Rgba, dark: bool) -> Threads {
    let print = sleeve.print.is_some();
    let sides = std::array::from_fn(|side| {
        // Stable variation in the print, independent of frame rate.
        let mut rng = 1041 + side as u32;
        let mut random = || {
            rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
            rng as f32 / u32::MAX as f32
        };
        let thread = |&Band { y, ink }: &Band| {
            let alpha = 0.58 + 0.42 * random();
            let width = 0.62 + 0.39 * random();
            let phase = std::f32::consts::TAU * random();
            let delay = random();
            let offset = (random() - 0.5) * 0.021;
            let p = 2.0 * y - 1.0;
            let body = (p * 3.2 + seed).sin();
            Thread {
                tint: apart(colour(ink, dark, print), ground, dark),
                alpha,
                width,
                phase,
                offset,
                p,
                a: (p * 1.49).sin_cos(),
                b: (-p * 2.7 + 0.28 * body).sin_cos(),
                d: (phase + 0.6 * body).sin_cos(),
                beat: (delay - p * 5.2 + std::f32::consts::FRAC_PI_2).sin_cos(),
            }
        };
        sleeve.sides[side].iter().map(thread).collect()
    });
    Threads { sides, print }
}

impl Field {
    /// What all threads of a side share at each step out from the sleeve, `dx` apart.
    fn columns(&self, side: usize, print: bool, levels: &[f32], dx: f32, out: &mut [Column]) {
        let art = self.layout.art;
        let steps = out.len() - 1;
        let k = SWAY.0 * self.time + self.seed;
        let sub = SWAY.1 * self.time + self.seed;
        let mix = smooth(16.0, 310.0, art.x);
        let amp = art.h * (0.32 + 0.68 * mix);
        let sign = if side == 0 { -1.0 } else { 1.0 };
        let start = art.x + art.w * 0.5 + sign * (art.w * 0.5 - 0.6);
        let lead = side as f32 * 2.73 + self.seed * 0.66;
        let tide = 0.38 * (k + lead).sin() + 0.34 * (k * 0.59 - lead).cos();
        let drift = 0.84 * (k * 0.87 + lead).sin() - 0.52 * (sub * 0.81 - lead).cos();
        for (j, point) in out.iter_mut().enumerate() {
            let x = j as f32 / steps as f32;
            let screen = start + sign * dx * j as f32;
            let distance = self.time - x * RUN;
            let tension = if self.touch.pressure > 0.0 {
                let r = (screen - self.touch.x) / (art.h * 0.34);
                self.touch.pressure * (-r * r).exp() * smooth(0.0, 0.085, x)
            } else {
                0.0
            };
            *point = Column {
                x: screen,
                spread: 1.0 - 0.71 * smooth(0.01, 0.7, x) * mix,
                body: amp * smooth(0.0, 0.53, x) * (1.0 - 0.24 * smooth(0.78, 1.0, x)),
                loose: amp * smooth(0.0, 0.35, x) * (0.79 + 0.21 * (7.0 * x).sin()),
                weight: weight(x, print),
                tension,
                a: (x * 4.88 + lead + tide).sin_cos(),
                b: (x * 9.38 - lead * 1.12 + drift).sin_cos(),
                c: (x * 15.1 - 0.52 * k + lead).sin_cos(),
                d: (x * 22.2 - 0.87 * sub).sin_cos(),
                clearance: 1.0 - smooth(0.0, 64.0, (screen - self.layout.width * 0.5).abs() - self.caption_width * 0.5),
                energy: loudness(levels, distance) * (PUSH.0 + PUSH.1 * (distance * RIPPLE + lead).sin()),
            };
        }
    }

    /// Where a thread is at each of those steps.
    fn heights(&self, thread: &Thread, columns: &[Column], ys: &mut [f32]) {
        let art = self.layout.art;
        let Thread { phase, offset, p, a, b, d, beat, .. } = *thread;
        let k = SWAY.0 * self.time + self.seed;
        let sub = SWAY.1 * self.time + self.seed;
        let arc = 0.04 * (0.71 * k - 1.13).sin();
        let mid = art.y + art.h * 0.5;
        let home = p * art.h * 0.5;
        let c = (3.32 * p + 0.19 * (phase + sub * 0.9).sin()).sin_cos();
        let pull = if self.touch.pressure > 0.0 {
            let distance = (home - self.touch.y) / (art.h * 0.43);
            (self.touch.lift + (self.touch.y - home) * 0.33) * (-distance * distance).exp()
        } else {
            0.0
        };
        for (column, pos) in columns.iter().zip(ys.iter_mut()) {
            let fold = 0.233 * wave(column.a, a) + 0.147 * wave(column.b, b) + 0.06 * wave(column.c, c) + arc;
            let grain = 0.011 * wave(column.d, d) + offset + column.energy * wave(column.d, beat);
            *pos = mid + home * column.spread + column.body * fold + column.loose * grain + pull * column.tension;
            // Leave a clear line around the first word of a wide title.
            if *pos > self.layout.title_y - 10.0 && column.clearance > 0.0 {
                *pos -= (*pos - self.layout.title_y + 10.0) * column.clearance;
            }
        }
    }

    pub fn paint(&self, threads: &Threads, levels: &[f32], window: &mut Window) {
        let art = self.layout.art;
        let margin = art.x;
        if margin < 1.0 || art.h < 1.0 {
            return;
        }
        let print = threads.print;
        let skin = (art.h / 405.0).clamp(0.65, 1.55);
        let steps = ((margin / 18.0).ceil() as usize).clamp(25, 52);
        let dx = (margin + 1.5) / steps as f32;
        let limit = px(1.0 / (32.0 * window.scale_factor()));
        let mut columns = [Column::default(); 53];
        let columns = &mut columns[..=steps];
        let mut ys = [0.0; 53];
        let ys = &mut ys[..=steps];
        let mut radii = [0.0; 53];
        let radii = &mut radii[..=steps];
        for (side, rows) in threads.sides.iter().enumerate() {
            self.columns(side, print, levels, dx, columns);
            for thread in rows {
                let Thread { tint, alpha, width, .. } = *thread;
                let radius = skin * width * 0.5;
                self.heights(thread, columns, ys);
                for j in 0..=steps {
                    let slope = if j == 0 { 0.0 } else { (ys[(j + 1).min(steps)] - ys[j - 1]) / (2.0 * dx) };
                    radii[j] = radius * columns[j].weight * (1.0 + slope * slope).sqrt();
                }
                let point_at = |i: usize, side: f32| point(px(columns[i].x), px(ys[i] + side * radii[i]));
                let mut path = PathBuilder::fill();
                path.move_to(point_at(0, -1.0));
                edge(&mut path, (0..=steps).map(|i| point_at(i, -1.0)), limit);
                path.line_to(point_at(steps, 1.0));
                edge(&mut path, (0..=steps).rev().map(|i| point_at(i, 1.0)), limit);
                path.close();
                if let Ok(path) = path.build() {
                    let stop = |a, x| linear_color_stop(hsla(tint.with_alpha(a * alpha)), x);
                    window.paint_path(path, linear_gradient(90.0 + 180.0 * (1 - side) as f32, stop(0.60, 0.0), stop(0.25, 1.0)));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joined_edges_stay_within_a_thirty_second_of_a_device_pixel() {
        let quadratic = |start: Point<Pixels>, control, end, t: f32| {
            start * ((1.0 - t) * (1.0 - t)) + control * (2.0 * t * (1.0 - t)) + end * (t * t)
        };
        let a = point(px(9.0), px(6.0));
        let b = point(px(27.0), px(10.0));
        let mid = (a + b) * 0.5;
        let start = point(px(0.0), px(6.0));
        for scale in [1.0, 2.0, 3.0] {
            let limit = px(1.0 / (32.0 * scale));
            for step in -32_i32..=32 {
                let end = point(px(36.0), px(14.0 + step as f32 / 128.0));
                let control = combined(start, a, b, end, limit);
                assert_eq!(control.is_some(), step.abs() as f32 * scale <= 32.0);
                let Some(control) = control else { continue };
                for tick in 0..=32 {
                    let t = tick as f32 / 32.0;
                    let before =
                        if tick <= 16 { quadratic(start, a, mid, t * 2.0) } else { quadratic(mid, b, end, t * 2.0 - 1.0) };
                    let after = quadratic(start, control, end, t);
                    assert_eq!(before.x, after.x);
                    assert!((before.y - after.y).abs() <= limit);
                }
            }
        }
    }

    #[test]
    fn a_thread_stands_out_from_any_ground_in_its_own_hue() {
        let grey = |v| Rgba::rgb8(v, v, v, 1.0);
        for (dark, grounds) in [(true, [Rgba::rgb8(0x7A, 0x30, 0x2A, 1.0), grey(0x4A)]), (false, [grey(0xF4), grey(0xD0)])] {
            for ground in grounds {
                for ink in [[0x72, 0x20, 0x22], [4, 4, 5], [0x48, 0xB2, 0xB4], [0xF0; 3]] {
                    let [light, chroma, hue] = to_lch(threads(&Sleeve::plain(ink), 0.0, ground, dark).sides[1][7].tint);
                    let off = light - to_lch(ground)[0];
                    assert!(if dark { off } else { -off } >= APART - 0.01, "{ink:?} on {}: {off}", ground.to_hex());
                    let own = to_lch(colour(ink, dark, false));
                    let turned = (hue - own[2]).rem_euclid(360.0);
                    assert!(chroma < 0.02 || turned.min(360.0 - turned) < 4.0, "{ink:?} turned by {turned}");
                }
            }
        }
    }

    #[test]
    fn the_envelope_moves_with_the_audio_and_stays_bounded() {
        let mut song = [0.0; 160];
        song[80] = 0.8;
        assert_eq!(loudness(&song, 2.4), 0.0);
        assert!(loudness(&song, 4.0) > loudness(&song, 4.025));
        assert!(loudness(&song, 4.025) > loudness(&song, 4.05));
        assert_eq!(loudness(&song, 5.6), 0.0);
        assert_eq!(loudness(&[1.0; 120], 2.0), 1.0);
        assert_eq!(loudness(&[], -1.0), 0.0);
    }

    /// Silence, the loudest there is, a hit, silence again.
    fn rough() -> Vec<f32> {
        (0..1200).map(|i| if (200..600).contains(&i) || i % 100 == 0 { 1.0 } else { 0.0 }).collect()
    }

    /// As far as a thread may go in a quarter of a second, as a part of the sleeve's height.
    const MOVES: f32 = 0.018;

    #[test]
    fn the_threads_have_no_fast_part() {
        let song = rough();
        let most = (0..1000).map(|i| i as f32 * 0.05).map(|t| (loudness(&song, t + 0.25) - loudness(&song, t)).abs());
        let most = most.fold(0.0, f32::max);
        // From nothing to all of it takes a second or more.
        assert!(most < 0.25, "the loudness changes by {most} in a quarter of a second");

        let sleeve = Sleeve::plain([200, 180, 90]);
        let threads = threads(&sleeve, 2.0, Rgba::rgb8(10, 10, 12, 1.0), true);
        let layout = Layout::new(1600.0, 800.0, 1.0, 0.0, None);
        let dx = (layout.art.x + 1.5) / 40.0;
        let place = |time: f32, side: usize| {
            let field = Field { layout, time, touch: Touch::default(), seed: 2.0, caption_width: 200.0 };
            let mut columns = [Column::default(); 41];
            field.columns(side, false, &song, dx, &mut columns);
            let mut all = Vec::new();
            for thread in &threads.sides[side] {
                let mut ys = [0.0; 41];
                field.heights(thread, &columns, &mut ys);
                all.extend(ys);
            }
            all
        };
        let mut most = 0.0f32;
        for side in 0..2 {
            for i in 0..600 {
                let (from, to) = (place(i as f32 * 0.1, side), place(i as f32 * 0.1 + 0.25, side));
                most = from.iter().zip(to).fold(most, |most, (a, b)| most.max((a - b).abs()));
            }
        }
        println!("furthest in a quarter of a second: {most} of {}", layout.art.h);
        assert!(most < layout.art.h * MOVES, "{most}");
    }

    #[test]
    fn the_threads_come_to_a_complete_stop_after_release() {
        let mut touch = Touch { x: 13.0, y: 80.0, pressure: 1.0, lift: 67.0 };
        let target = Touch { pressure: 0.0, lift: 0.0, ..touch };
        assert!(touch.follow(target, 0.04));
        for _ in 0..15 {
            touch.follow(target, 0.04);
        }
        assert!(!touch.follow(target, 0.04));
        assert!(touch == target);
    }
}
