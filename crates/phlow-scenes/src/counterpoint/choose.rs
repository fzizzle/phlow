//! The five colours and the printed detail, read from the cover: `choose.js` of the approved page,
//! function by function and with its names.
//!
//! Plain arithmetic in `f64`: no state, no randomness. Lightness, chroma and hue are OKLCH. The
//! numbers inside the functions are the widths of soft thresholds: they stop two nearly equal
//! covers from getting two different answers, and none of them is critical.

mod colours;
mod detail;
mod lettering;

use crate::kit::Levels;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Look {
    /// Ground, midtone, warm ink, reflected light, cool ink.
    pub inks: [[u8; 3]; 5],
    /// The centre of the detail, 0 to 1 across and down the cover, its size in short sides of the
    /// cover, and how much light the printed stock gives back.
    pub crop: [f64; 4],
    /// The tones of the cover, 0 to 1, that print as full black and as bare paper.
    pub tones: [f64; 2],
}

/// Dark paper to white paper, as in the tables.
const STOCK: [f64; 2] = [0.64, 0.9];

/// The longer side of what [`choose`] reads.
const LONGEST: f64 = 128.0;

/// `rgba` is the whole cover, averaged by area to at most 128 points a side.
pub(crate) fn choose(rgba: &[u8], w: usize, h: usize) -> Look {
    let linear: Vec<f64> = (0..256).map(|i| linear(f64::from(i) / 255.0)).collect();
    let pixels = &rgba.as_chunks::<4>().0[..w * h];
    let lab: Vec<[f64; 3]> = pixels
        .iter()
        .map(|&[r, g, b, _]| colours::to_lab([r, g, b].map(|v| linear[usize::from(v)])))
        .collect();
    // The shader prints with these weights.
    let tone: Vec<f64> = pixels
        .iter()
        .map(|&[r, g, b, _]| {
            let [r, g, b] = [r, g, b].map(|v| f64::from(v) / 255.0);
            0.29 * r + 0.57 * g + 0.14 * b
        })
        .collect();
    let c = colours::colours(&lab);
    let d = detail::detail(&lab, &tone, w as i32, h as i32);
    // Dark sleeves get dark stock, or the prints would outshine the cover.
    let reflect = mix(
        STOCK[0],
        STOCK[1],
        clamp((c.light - 0.25) / 0.4).max(0.75 * c.vivid),
    );
    let two = |v: f64| round(v * 100.0) / 100.0;
    Look {
        inks: c.list.map(colours::to_bytes),
        crop: [d.x, d.y, d.scale, reflect].map(two),
        tones: d.tones.map(two),
    }
}

/// The cover as [`choose`] wants it, never enlarged.
pub(crate) fn reduce(picture: &Levels) -> (Vec<u8>, usize, usize) {
    let [w, h] = picture.size.map(|side| side as usize);
    let k = (LONGEST / w.max(h) as f64).min(1.0);
    let [to_w, to_h] = [w, h].map(|side| (round(side as f64 * k) as usize).max(1));
    let from = &picture.levels[0].as_chunks::<4>().0;
    let part = |i: usize, side: usize, to: usize| {
        let start = i * side / to;
        start..((i + 1) * side / to).max(start + 1)
    };
    let mut to = Vec::with_capacity(to_w * to_h * 4);
    for y in 0..to_h {
        let down = part(y, h, to_h);
        for x in 0..to_w {
            let across = part(x, w, to_w);
            let mut sum = [0u32; 3];
            for j in down.clone() {
                for pixel in &from[j * w..][across.clone()] {
                    for (sum, &value) in sum.iter_mut().zip(pixel) {
                        *sum += u32::from(value);
                    }
                }
            }
            let n = (across.len() * down.len()) as f64;
            to.extend(sum.map(|sum| (f64::from(sum) / n).round_ties_even() as u8));
            to.push(255);
        }
    }
    (to, to_w, to_h)
}

/// As JavaScript does it: halves go up.
fn round(v: f64) -> f64 {
    (v + 0.5).floor()
}

fn clamp(v: f64) -> f64 {
    v.clamp(0.0, 1.0)
}

fn mix(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

fn ease(t: f64) -> f64 {
    let t = clamp(t);
    t * t * (3.0 - 2.0 * t)
}

fn linear(v: f64) -> f64 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}
