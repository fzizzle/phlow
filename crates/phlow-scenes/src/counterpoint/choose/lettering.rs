//! Lettering and stickers: what a print should not show.

use super::{clamp, round};

/// A change of tone this large is the edge of a stroke.
const STROKE: f64 = 0.13;
/// So much of the price for crowded strokes that may be lettering.
pub(super) const CROWDED: f64 = 0.25;
/// A slanting stroke has to be this clear, or mountains and engravings are words.
const STARK: f64 = 0.3;
/// The stroke of pale small print.
const FAINT: f64 = 0.06;
/// A barcode changes this much more along than across.
const BARS: f64 = 3.5;
/// Crowded strokes on this much of the cover are its pattern, not its title.
const PATTERN: f64 = 0.36;
/// The ends of a word are easily missed: so many heights are added on either side.
const REACH: i32 = 1;
/// Height, a third of the length.
const TYPE_SIZES: [[i32; 2]; 7] = [
    [3, 4],
    [5, 6],
    [8, 7],
    [8, 11],
    [13, 11],
    [19, 16],
    [27, 22],
];
/// Advisories, barcodes and label marks as they really come.
const MARK_SIZES: [[f64; 2]; 4] = [[0.11, 0.07], [0.16, 0.1], [0.2, 0.13], [0.13, 0.2]];
/// Average step of tone: denser than nearly any picture.
const MARK_EDGE: f64 = 0.2;
/// They are printed black on white.
const MARK_CHROMA: f64 = 0.045;

/// Sums over any box in four reads.
pub(super) struct Table {
    pub sums: Vec<f64>,
    w: i32,
    h: i32,
}

impl Table {
    pub fn new(src: &[f64], w: i32, h: i32) -> Self {
        let wide = w as usize + 1;
        let mut sums = vec![0.0; wide * (h as usize + 1)];
        for (y, row) in src.chunks_exact(w as usize).enumerate() {
            let mut run = 0.0;
            for (x, v) in row.iter().enumerate() {
                run += v;
                sums[(y + 1) * wide + x + 1] = sums[y * wide + x + 1] + run;
            }
        }
        Self { sums, w, h }
    }

    /// The mean of the part of the box that lies inside; 0 if nothing does.
    pub fn mean(&self, x0: i32, y0: i32, x1: i32, y1: i32) -> f64 {
        let (x0, y0) = (x0.max(0), y0.max(0));
        let (x1, y1) = (x1.min(self.w), y1.min(self.h));
        if x1 <= x0 || y1 <= y0 {
            return 0.0;
        }
        let at = |x: i32, y: i32| self.sums[(y * (self.w + 1) + x) as usize];
        (at(x1, y1) - at(x1, y0) - at(x0, y1) + at(x0, y0)) / f64::from((x1 - x0) * (y1 - y0))
    }
}

/// How the lines run in which lettering is looked for.
#[derive(Clone, Copy, PartialEq)]
enum Pass {
    Level,
    /// A spine carries its title on its side.
    Side,
    /// Pale small print.
    Faint,
    /// 11 degrees either way, which reaches 15.
    Slant(f64),
}

pub(super) struct Letters {
    pub out: Vec<f64>,
    /// Slanting and pale lettering, and the ends of the words.
    pub more: Vec<f64>,
    pub sure: f64,
    pub words: f64,
}

fn raise(to: &mut f64, v: f64) {
    if *to < v {
        *to = v;
    }
}

/// Lettering: a band in which light and dark take turns as quickly as strokes do, evenly along its
/// length and its height, with calm above or below. A face or a crowd changes more slowly.
pub(super) fn lettering(tone: &[f64], w: i32, h: i32) -> Letters {
    let n = (w * h) as usize;
    let (mut more, mut out, mut hint) = (vec![0.0; n], vec![0.0; n], vec![0.0; n]);
    let slants = [
        Pass::Level,
        Pass::Side,
        Pass::Faint,
        Pass::Slant(-0.2),
        Pass::Slant(0.2),
    ];
    for pass in slants {
        let (slant, faint) = (matches!(pass, Pass::Slant(_)), pass == Pass::Faint);
        let stroke = if slant {
            STARK
        } else if faint {
            FAINT
        } else {
            STROKE
        };
        let (wide, high) = if pass == Pass::Side { (h, w) } else { (w, h) };
        // Where the point x of the line y lies on the cover.
        let places: Vec<usize> = (0..high)
            .flat_map(|y| {
                (0..wide).map(move |x| match pass {
                    Pass::Side => x * w + y,
                    Pass::Slant(by) => {
                        let down = round(by * (f64::from(x) - f64::from(w) / 2.0)) as i32;
                        (y + down).min(h - 1).max(0) * w + x
                    }
                    _ => y * w + x,
                } as usize)
            })
            .collect();
        let at = |x: i32, y: i32| places[(y * wide + x) as usize];
        let mut turns = vec![0.0; n];
        for (line, turns) in places
            .chunks_exact(wide as usize)
            .zip(turns.chunks_exact_mut(wide as usize))
        {
            let mut low = tone[line[0]];
            let (mut top, mut way) = (low, 0);
            for (&at, turn) in line.iter().zip(turns).skip(1) {
                let v = tone[at];
                top = top.max(v);
                low = low.min(v);
                if way <= 0 && v - low > stroke {
                    (way, top, *turn) = (1, v, 1.0);
                } else if way >= 0 && top - v > stroke {
                    (way, low, *turn) = (-1, v, 1.0);
                }
            }
        }
        let table = Table::new(&turns, wide, high);
        let sum = |x0, y0, x1, y1| table.mean(x0, y0, x1, y1);
        let raw = &table.sums;
        let line = wide as usize + 1;
        for [size, long] in TYPE_SIZES {
            // No spine is wider; two eyes and a mouth are.
            if pass != Pass::Level && size > if faint { 5 } else { 8 } {
                break;
            }
            // Too small to tell from texture.
            if slant && size < 5 {
                continue;
            }
            // A large shape has to be clearer about it: heads and hands are as tall.
            let need = if size > 11 {
                0.4
            } else if slant {
                0.7
            } else {
                0.0
            };
            let tall = f64::from(size);
            let gap = (round(tall * 0.3) as i32).max(2);
            let half = size / 2;
            let step = if size > 5 { 2 } else { 1 };
            let all = 3 * long;
            let few = (1.2 + need) * f64::from(all) - 1e-6;
            let reach = if slant || size > 8 { 0 } else { REACH * size };
            for y in (1..high - size).step_by(step) {
                for x in (0..=wide - all).step_by(2) {
                    let p = y as usize * line + x as usize;
                    let q = p + size as usize * line;
                    let far = all as usize;
                    // Too few strokes in all: most bands end here.
                    if raw[q + far] - raw[p + far] - raw[q] + raw[p] < few {
                        continue;
                    }
                    let top = sum(x, y, x + all, y + half) * tall;
                    if top < 1.0 {
                        continue;
                    }
                    let low = sum(x, y + half, x + all, y + size) * tall;
                    if low < 1.0 {
                        continue;
                    }
                    let third = |i: i32| sum(x + i * long, y, x + (i + 1) * long, y + size);
                    let least = third(0).min(third(1)).min(third(2)) * tall;
                    if least < 1.2 + need {
                        continue;
                    }
                    let over = sum(x, y - gap, x + all, y) * tall;
                    let under = sum(x, y + size, x + all, y + size + gap) * tall;
                    // Stacked or slanting lettering has no calm around it, only crowded strokes.
                    // So has an engraving: a hint, no more.
                    let around = if slant {
                        over.min(under)
                    } else {
                        over.max(under)
                    };
                    let v = clamp((least - 0.9 - need - 1.6 * around) / 0.6);
                    let c = if pass == Pass::Level && size > 3 && size < 9 {
                        clamp((least.min(top).min(low) - 1.9) / 0.6)
                    } else {
                        0.0
                    };
                    if v <= 0.0 && c <= 0.0 {
                        continue;
                    }
                    let map = if slant || faint { &mut more } else { &mut out };
                    for j in y..y + size {
                        for i in x..x + all {
                            raise(&mut map[at(i, j)], v);
                            raise(&mut hint[at(i, j)], c);
                        }
                    }
                    // The ends count when a print is chosen, not when the lettering is measured.
                    for j in y..y + size {
                        for i in ((x - reach).max(0)..x).chain(x + all..(x + all + reach).min(wide))
                        {
                            raise(&mut more[at(i, j)], v);
                        }
                    }
                }
            }
        }
    }
    let (mut all, mut sure) = (0.0, 0.0);
    for (hint, out) in hint.iter().zip(&out) {
        all += hint / n as f64;
        sure += out / n as f64;
    }
    let crowded = CROWDED
        * if sure < 0.06 {
            clamp((PATTERN - all) / 0.15)
        } else {
            1.0
        };
    for (out, hint) in out.iter_mut().zip(&hint) {
        *out = out.max(crowded * hint);
    }
    Letters {
        out,
        more,
        sure,
        words: all,
    }
}

/// Stickers, barcodes and label marks: small, black on white, crowded, near the outside. 1 where
/// one is.
pub(super) fn stickers(lab: &[[f64; 3]], tone: &[f64], w: i32, h: i32) -> Vec<f64> {
    let n = (w * h) as usize;
    let wide = w as usize;
    let mut out = vec![0.0; n];
    let (mut across, mut down) = (vec![0.0; n], vec![0.0; n]);
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) as usize;
            if x > 0 && x < w - 1 {
                across[i] = (tone[i + 1] - tone[i - 1]).abs().min(0.6);
            }
            if y > 0 && y < h - 1 {
                down[i] = (tone[i + wide] - tone[i - wide]).abs().min(0.6);
            }
        }
    }
    let edge: Vec<f64> = across.iter().zip(&down).map(|(a, b)| a.max(*b)).collect();
    let chroma: Vec<f64> = lab
        .iter()
        .map(|[_, a, b]| (a * a + b * b).sqrt().min(0.12))
        .collect();
    let square: Vec<f64> = tone.iter().map(|v| v * v).collect();
    let [e, ex, ey, c, m, q] = [&edge[..], &across, &down, &chroma, tone, &square]
        .map(|src: &[f64]| Table::new(src, w, h));
    let side = f64::from(w.min(h));
    let (fw, fh) = (f64::from(w), f64::from(h));
    for [a, b] in MARK_SIZES {
        let (bw, bh) = (round(a * side) as i32, round(b * side) as i32);
        for y in 0..=h - bh {
            for x in 0..=w - bw {
                // Only along the edges.
                if f64::from(y + bh) > fh * 0.25
                    && f64::from(y) < fh * 0.75
                    && f64::from(x + bw) > fw * 0.25
                    && f64::from(x) < fw * 0.75
                {
                    continue;
                }
                let here = |t: &Table| t.mean(x, y, x + bw, y + bh);
                let inside = here(&e);
                if inside < MARK_EDGE || here(&c) > MARK_CHROMA {
                    continue;
                }
                let mean = here(&m);
                if here(&q) - mean * mean < 0.04 {
                    continue;
                }
                let g = 3;
                let area = f64::from((bw + 2 * g) * (bh + 2 * g));
                let own = f64::from(bw * bh);
                let rim = (e.mean(x - g, y - g, x + bw + g, y + bh + g) * area - inside * own)
                    / (area - own);
                // A barcode is one anywhere: all its bars run one way.
                if rim > inside * 0.42 && inside < 0.36 {
                    let (p, q) = (here(&ex), here(&ey));
                    if p.max(q) < BARS * p.min(q) || mean < 0.45 {
                        continue;
                    }
                }
                for j in y..y + bh {
                    out[(j * w + x) as usize..][..bw as usize].fill(1.0);
                }
            }
        }
    }
    out
}
