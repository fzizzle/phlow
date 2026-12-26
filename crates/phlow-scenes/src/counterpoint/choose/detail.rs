//! The part of the cover that is printed. Sizes are in short sides of the cover.

use super::lettering::{CROWDED, Table, lettering, stickers};
use super::{clamp, ease, round};

/// Six of the seven tables lie in .41 to .60; the seventh is a small picture.
const SCALES: [f64; 4] = [0.38, 0.45, 0.52, 0.6];
/// Under this a 500 pixel cover prints as a blur.
const SMALLEST: f64 = 0.27;
/// A cover smaller than this many pixels is enlarged less.
const COARSE: i32 = 96;
/// Window positions a side; a finer search never changed the choice visibly.
const STEPS: i32 = 17;
/// What the shader shows: centre and half size of the sleeve and of the two outer sheets, times
/// scale.
const SHEETS: [[f64; 3]; 3] = [[0.0, 0.0, 0.40], [-0.26, -0.083, 0.23], [0.26, 0.083, 0.23]];
/// Price of a cut-off piece of a word, however small.
const FRAGMENT: f64 = 0.5;
/// No window better than this: the cover has no picture.
const BARE: f64 = 0.45;
/// More of the cover than this, and the lettering is small print again.
const LARGEST_TYPE: f64 = 0.54;
/// For showing what differs from the cover's edges: the subject.
const PRAISE_ODD: f64 = 0.2;
/// For a thing in each sheet: something that differs from what is around it.
const PRAISE_THING: f64 = 0.6;
/// Share of the strongest thing on the cover that earns half the praise.
const THING: f64 = 0.4;
/// What lies at the rim counts against it: a whole thing, not a piece of one.
const WHOLE: f64 = 0.5;
/// The part of a sheet in which the thing should lie.
const HEART: f64 = 0.6;
/// Half sizes in short sides: a small figure, a head.
const THING_SIZES: [f64; 2] = [0.025, 0.07];
/// Share of that praise in the sleeve: the cover and the hole hide most of it.
const IN_SLEEVE: f64 = 0.3;
/// Lettering stands out too, but it is not a thing.
const NOT_WORDS: f64 = 0.7;
/// The sleeve hides the inner edge of an outer sheet: its visible middle lies further out.
const OUTWARD: f64 = 0.3;
/// A print is never stretched further than this, or grain and JPEG show.
const SPAN: f64 = 0.45;
/// For a larger piece of the cover: it stays sharper and easier to recognise.
const PRAISE_SIZE: f64 = 0.26;
/// No sheet can be worth more: a window that needs more is skipped.
const MOST: f64 = 1.9;
/// A spread of .035: flat to the eye once it is printed.
const FLAT: f64 = 0.0012;
/// A spread of .033: JPEG and a scanner's shading, not a picture.
const MARGIN: f64 = 0.0011;
/// Lettering has to be this much better than a picture to be printed.
const PRICE_TYPE: f64 = 2.0;
/// A sticker is never worth it.
const PRICE_MARK: f64 = 6.0;
/// Cutting into a frame or a margin.
const PRICE_EDGE: f64 = 0.9;
/// Leaving the middle, where most covers keep their subject.
const PRICE_AWAY: f64 = 3.6;

/// Left, top, right, bottom. In a cover of one point they cross.
type Box4 = [i32; 4];

/// Margins: rows and columns of one flat colour, from the outside in.
fn content(lab: &[[f64; 3]], w: i32, h: i32) -> Box4 {
    let flat = |first: i32, step: i32, count: i32| {
        let at = |i: i32| lab[(first + i * step) as usize];
        let (mut m, mut q) = ([0.0; 3], 0.0);
        for i in 0..count {
            for (m, v) in m.iter_mut().zip(at(i)) {
                *m += v / f64::from(count);
            }
        }
        for i in 0..count {
            for (m, v) in m.iter().zip(at(i)) {
                q += (v - m).powi(2) / f64::from(count);
            }
        }
        q < MARGIN
    };
    let (fw, fh) = (f64::from(w), f64::from(h));
    let (mut l, mut r, mut t, mut b) = (0, w, 0, h);
    while f64::from(l) < fw * 0.45 && flat(l, w, h) {
        l += 1;
    }
    while f64::from(r) > fw * 0.55 && flat(r - 1, w, h) {
        r -= 1;
    }
    while f64::from(t) < fh * 0.45 && flat(t * w, 1, w) {
        t += 1;
    }
    while f64::from(b) > fh * 0.55 && flat((b - 1) * w, 1, w) {
        b -= 1;
    }
    [l, t, r, b]
}

/// Where the print is black and where it is bare paper. A dim or a pale picture is developed
/// longer.
fn levels(tone: &[f64], w: i32, area: Box4) -> [f64; 2] {
    let mut bins = [0.0; 64];
    let few = 0.01 * f64::from((area[2] - area[0]) * (area[3] - area[1]));
    for y in area[1]..area[3] {
        for x in area[0]..area[2] {
            bins[((tone[(y * w + x) as usize] * 64.0) as usize).min(63)] += 1.0;
        }
    }
    // How many bins from the outside hold less than a hundredth.
    let skip = |bins: &mut dyn Iterator<Item = &f64>| {
        let mut sum = 0.0;
        bins.take_while(|&&bin| {
            sum += bin;
            sum < few
        })
        .count() as f64
    };
    let lo = skip(&mut bins.iter());
    let hi = 63.0 - skip(&mut bins.iter().rev());
    let lo = (lo / 64.0 - 0.03).max(0.04);
    let hi = ((hi + 1.0) / 64.0 + 0.03).min(0.94);
    if hi - lo < SPAN {
        let m = ((lo + hi) / 2.0).clamp(0.04 + SPAN / 2.0, 0.94 - SPAN / 2.0);
        return [m - SPAN / 2.0, m + SPAN / 2.0];
    }
    [lo, hi]
}

/// Things: places whose average colour differs from a ring around them, at two sizes.
fn things(lab: &[[f64; 3]], w: i32, h: i32, side: f64) -> Vec<f64> {
    let mut out = vec![0.0f64; lab.len()];
    let tables = [0, 1, 2].map(|c| {
        let one: Vec<f64> = lab.iter().map(|lab| lab[c]).collect();
        Table::new(&one, w, h)
    });
    for size in THING_SIZES {
        let r = (round(size * side) as i32).max(1);
        let far = round(f64::from(r) * 2.4) as i32;
        for y in (0..h).step_by(2) {
            for x in (0..w).step_by(2) {
                let around = |t: &Table, r: i32| t.mean(x - r, y - r, x + r + 1, y + r + 1);
                let [l, a, b] = tables
                    .each_ref()
                    .map(|t| (around(t, r) - around(t, far)).powi(2));
                let v = (l + 3.0 * a + 3.0 * b).sqrt();
                for j in y..h.min(y + 2) {
                    for i in x..w.min(x + 2) {
                        let out = &mut out[(j * w + i) as usize];
                        *out = out.max(v);
                    }
                }
            }
        }
    }
    out
}

/// The sums that say what a sheet would show.
struct Prints {
    w: i32,
    h: i32,
    mean: Table,
    mean2: Table,
    kind: Table,
    firm: Table,
    mark: Table,
    thing: Table,
    peak: f64,
    fragment: f64,
}

impl Prints {
    /// One sheet: broad shapes, no dead areas, little lettering. What it is worth, and what it
    /// would be without the thing in it.
    fn sheet(&self, cx: f64, cy: f64, half: f64, price: f64, page: usize) -> (f64, f64) {
        let line = |c: f64, most: i32| -> [i32; 5] {
            std::array::from_fn(|i| {
                (round(c + (i as f64 / 2.0 - 1.0) * half) as i32)
                    .min(most)
                    .max(0)
            })
        };
        let (xs, ys) = (line(cx, self.w), line(cy, self.h));
        let read = |table: &Table| -> [f64; 25] {
            std::array::from_fn(|p| table.sums[(ys[p / 5] * (self.w + 1) + xs[p % 5]) as usize])
        };
        let (one, two) = (read(&self.mean), read(&self.mean2));
        let area = f64::from(((xs[4] - xs[0]) * (ys[4] - ys[0])).max(1));
        let all = (one[24] - one[20] - one[4] + one[0]) / area;
        let (mut broad, mut dead, mut fine) = (0.0, 0.0, 0.0);
        for j in 0..4 {
            for i in 0..4 {
                let cells = (xs[i + 1] - xs[i]) * (ys[j + 1] - ys[j]);
                if cells <= 0 {
                    dead += 1.0 / 16.0;
                    continue;
                }
                let (cells, p) = (f64::from(cells), j * 5 + i);
                let of = |t: &[f64; 25]| (t[p + 6] - t[p + 5] - t[p + 1] + t[p]) / cells;
                let m = of(&one);
                let v = (of(&two) - m * m).max(0.0);
                broad += (m - all).powi(2) / 16.0;
                fine += v.sqrt() / 16.0;
                if v < FLAT {
                    dead += 1.0 / 16.0;
                }
            }
        }
        let broad = f64::sqrt(broad);
        let here = |t: &Table| t.mean(xs[0], ys[0], xs[4], ys[4]);
        let some = here(&self.firm);
        let said = here(&self.kind).max(self.fragment * some / (some + 0.04));
        let stuck = here(&self.mark);
        let plain = 1.3 * (0.6 * broad / (broad + 0.06) + 0.4 * fine / (fine + 0.05))
            - 0.5 * dead * dead
            - (price * said + PRICE_MARK * stuck);
        // The thing in it.
        let mx = cx + OUTWARD * half * [0.0, -1.0, 1.0][page];
        let core = HEART * half;
        let near = |v: f64| round(v) as i32;
        let heart = self.thing.mean(
            near(mx - core),
            near(cy - core),
            near(mx + core),
            near(cy + core),
        );
        let it = (heart - WHOLE * here(&self.thing)).max(0.0) / (1.0 - WHOLE);
        let praise = if page > 0 { 1.0 } else { IN_SLEEVE } * PRAISE_THING;
        let worth = 1.3
            * (0.6 * broad / (broad + 0.06) * fine / (fine + 0.03) * 1.4
                + 0.4 * fine / (fine + 0.05))
            + praise * it / (it + THING * self.peak)
            - 0.5 * dead * dead
            - price * said
            - PRICE_MARK * stuck;
        (worth, plain)
    }
}

pub(super) struct Detail {
    pub x: f64,
    pub y: f64,
    pub scale: f64,
    pub tones: [f64; 2],
}

pub(super) fn detail(lab: &[[f64; 3]], tone: &[f64], w: i32, h: i32) -> Detail {
    let n = lab.len();
    let side = f64::from(w.min(h));
    let area = content(lab, w, h);
    let (bw, bh) = (area[2] - area[0], area[3] - area[1]);
    let inner = f64::from(bw.min(bh));
    let tones = levels(tone, w, area);
    let relief: Vec<f64> = tone
        .iter()
        .map(|v| ease((v - tones[0]) / (tones[1] - tones[0])))
        .collect();
    let square: Vec<f64> = relief.iter().map(|r| r * r).collect();
    let letters = lettering(tone, w, h);
    let marks = stickers(lab, tone, w, h);
    // The subject differs from what surrounds it.
    let small = inner < side * 0.62;
    let around = if small { [0, 0, w, h] } else { area };
    let (mut ring, mut count) = ([0.0; 3], 0);
    for y in around[1]..around[3] {
        for x in around[0]..around[2] {
            let deep = [x - around[0], around[2] - x, y - around[1], around[3] - y];
            if deep.iter().all(|&d| f64::from(d) > side * 0.06) {
                continue;
            }
            for (ring, v) in ring.iter_mut().zip(lab[(y * w + x) as usize]) {
                *ring += v;
            }
            count += 1;
        }
    }
    let ring = ring.map(|v| v / f64::from(count.max(1)));
    let odd: Vec<f64> = lab
        .iter()
        .map(|lab| {
            let [l, a, b] = [0, 1, 2].map(|c| (lab[c] - ring[c]).powi(2));
            clamp((l + 3.0 * a + 3.0 * b).sqrt() / 0.4)
        })
        .collect();
    let both = |of: fn(f64) -> f64| -> Vec<f64> {
        let pairs = letters.out.iter().zip(&letters.more);
        pairs.map(|(&v, &more)| of(v).max(more)).collect()
    };
    let words = both(|v| v);
    let sure = both(|v| if v > CROWDED { v } else { 0.0 });
    let mut saliency = things(lab, w, h, side);
    for (v, word) in saliency.iter_mut().zip(&words) {
        *v *= 1.0 - NOT_WORDS * clamp(word / CROWDED);
    }
    let table = |src: &[f64]| Table::new(src, w, h);
    let subject = table(&odd);
    let prints = Prints {
        w,
        h,
        mean: table(&relief),
        mean2: table(&square),
        kind: table(&words),
        firm: table(&sure),
        mark: table(&marks),
        thing: table(&saliency),
        peak: saliency.iter().fold(0.05, |peak, &v| peak.max(v)),
        // Where words are everywhere, one more is no fault.
        fragment: FRAGMENT * clamp((0.24 - letters.words) / 0.06),
    };

    let smallest = if side < f64::from(COARSE) {
        0.5
    } else {
        SMALLEST
    };
    let [left, top, right, bottom] = area.map(f64::from);
    let (fw, fh, bw, bh) = (f64::from(w), f64::from(h), f64::from(bw), f64::from(bh));
    // Eyes sit above the middle.
    let home = [(left + right) / 2.0, (top + bottom) / 2.0 - 0.04 * bh];
    let enough = BARE + 0.45 * letters.sure;
    let sizes = if small {
        [0.75, 0.85, 0.95]
            .map(|v| f64::min(0.6, smallest.max(v * inner / side)))
            .to_vec()
    } else {
        SCALES.to_vec()
    };

    struct Best {
        score: f64,
        x: f64,
        y: f64,
        scale: f64,
    }
    let mut best: Option<Best> = None;
    let mut most = -9.0;
    for scale in sizes {
        if scale < smallest {
            continue;
        }
        let u = scale * side;
        for j in 0..=STEPS {
            'windows: for i in 0..=STEPS {
                let along = |i: i32| 0.18 + 0.64 * f64::from(i) / f64::from(STEPS);
                let cx = left + bw * along(i);
                let cy = top + bh * along(j);
                let over = ((left - (cx - 0.49 * u)).max(0.0)
                    + (cx + 0.49 * u - right).max(0.0)
                    + (top - (cy - 0.4 * u)).max(0.0)
                    + (cy + 0.4 * u - bottom).max(0.0))
                    / u;
                let (dx, dy) = ((cx - home[0]) / bw, (cy - home[1]) / bh);
                let near = |v: f64| round(v) as i32;
                let what = subject.mean(
                    near(cx - 0.4 * u),
                    near(cy - 0.4 * u),
                    near(cx + 0.4 * u),
                    near(cy + 0.4 * u),
                );
                let rest = PRAISE_ODD * what + PRAISE_SIZE * scale
                    - PRICE_EDGE * over
                    - PRICE_AWAY * (dx * dx + dy * dy);
                let settled = best.as_ref().filter(|_| most >= enough);
                // It cannot win any more.
                if settled.is_some_and(|best| MOST + rest <= best.score) {
                    continue;
                }
                let (mut least, mut sum, mut dull, mut all) = (9.0, 0.0, 9.0, 0.0);
                for (k, [sx, sy, half]) in SHEETS.into_iter().enumerate() {
                    let (v, plain) =
                        prints.sheet(cx + sx * u, cy + sy * u, half * u, PRICE_TYPE, k);
                    sum += v / 3.0;
                    least = f64::min(least, v);
                    all += plain / 3.0;
                    dull = f64::min(dull, plain);
                    let left = (2 - k) as f64;
                    let can = 0.55 * (sum + left * MOST / 3.0) + 0.45 * least + rest;
                    if settled.is_some_and(|best| can <= best.score) {
                        continue 'windows;
                    }
                }
                let score = 0.55 * sum + 0.45 * least + rest;
                most = f64::max(most, 0.55 * all + 0.45 * dull);
                // The first of equals. In a very narrow cover a score is no number: then the first
                // of all.
                if best.as_ref().is_none_or(|best| score > best.score + 1e-9) {
                    best = Some(Best {
                        score,
                        x: cx / fw,
                        y: cy / fh,
                        scale,
                    });
                }
            }
        }
    }
    let best = best.expect("the largest size is always tried");
    let mut found = Detail {
        x: best.x,
        y: best.y,
        scale: best.scale,
        tones,
    };

    // Nothing but lettering on it: then the lettering is the picture. Print it as large as it
    // stays whole.
    if most < enough {
        let (mut sum, mut mx, mut my, mut wide) = (0.0, 0.0, 0.0, 0.0);
        // No lettering either: whatever is there.
        for pass in 0..2 {
            if sum >= 0.004 * n as f64 {
                break;
            }
            (sum, mx, my, wide) = (0.0, 0.0, 0.0, 0.0);
            for i in 0..n {
                // A title may look like a sticker, but not down there.
                let q = if marks[i] > 0.0 && i as f64 > 0.6 * n as f64 {
                    0.0
                } else if pass == 1 {
                    odd[i].powi(2)
                } else {
                    letters.out[i]
                };
                let x = (i % w as usize) as f64 + 0.5;
                sum += q;
                mx += q * x;
                my += q * ((i / w as usize) as f64 + 0.5);
                wide += q * x * x;
            }
        }
        if sum > 0.0 {
            mx /= sum;
            my /= sum;
            // Of an even band with this spread.
            let width = 3.46 * (wide / sum - mx * mx).max(0.0).sqrt();
            let scale = LARGEST_TYPE.min(smallest.max(width / side / 0.8));
            let u = scale * side;
            let hold = |v: f64, half: f64, size: f64| {
                if half * 2.0 >= size {
                    size / 2.0
                } else {
                    v.max(half).min(size - half)
                }
            };
            found.x = hold(mx, 0.49 * u, fw) / fw;
            found.y = hold(my, 0.42 * u, fh) / fh;
            found.scale = scale;
        }
    }
    found
}
