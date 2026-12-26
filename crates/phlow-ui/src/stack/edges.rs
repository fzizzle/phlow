//! The stack's ends dissolve into the room.
//!
//! The design draft masks the rail with a horizontal fade, which GPUI cannot do. Instead
//! the room's own colour is painted over the covers at both window edges,
//! opaque at the edge and clear further in, in thin rows with native two-stop
//! gradients. Each row takes its colours from the same two fields, mix and
//! shade as the room behind, so it is invisible where there is no cover, even
//! while the room fades.

use image::RgbaImage;

use super::geometry::snap;
use crate::layout::SizeClass;

/// Height of a row in logical pixels where the room is calm, and the most rows
/// it is split into where the room is steep, as below the header.
const ROW: f32 = 4.0;

/// The part of the window's width each end fades over.
pub fn edge_ramp(class: SizeClass) -> f32 {
    match class {
        SizeClass::Compact => 0.07,
        SizeClass::Wide => 0.14,
    }
}

/// One room field to read colours from.
#[derive(Clone, Copy, Debug)]
pub enum Ground<'a> {
    Flat([f32; 3]),
    /// A field stretched over the window.
    Pixels(&'a RgbaImage),
}

/// The room behind the stack, as it is drawn this frame.
#[derive(Clone, Copy, Debug)]
pub struct Backdrop<'a> {
    pub from: Ground<'a>,
    /// The field fading in over `from`, and how far it has.
    pub to: Ground<'a>,
    pub mix: f32,
    /// The static shade on top, with straight alpha.
    pub shade: Option<&'a RgbaImage>,
    /// How strongly the fields show over the substrate, and its colour.
    pub strength: f32,
    pub under: [f32; 3],
}

/// One row of both fades. Colours run from the window edge inwards.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeBand {
    pub y: f32,
    pub h: f32,
    pub left: ([f32; 3], [f32; 3]),
    pub right: ([f32; 3], [f32; 3]),
}

/// Bilinear sample at `(u, v)` of the window, clamped at the edges, as the GPU
/// draws a stretched field.
fn sample(img: &RgbaImage, u: f32, v: f32) -> [f32; 4] {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return [0.0; 4];
    }
    let axis = |t: f32, n: u32| {
        let p = (t * n as f32 - 0.5).clamp(0.0, (n - 1) as f32);
        let i = p.floor() as u32;
        (i, (i + 1).min(n - 1), p - i as f32)
    };
    let (x0, x1, fx) = axis(u, w);
    let (y0, y1, fy) = axis(v, h);
    let [a, b, c, d] = [(x0, y0), (x1, y0), (x0, y1), (x1, y1)].map(|(x, y)| img.get_pixel(x, y).0);
    std::array::from_fn(|k| {
        let mix = |p: u8, q: u8, t: f32| p as f32 + (q as f32 - p as f32) * t;
        let (top, bottom) = (mix(a[k], b[k], fx), mix(c[k], d[k], fx));
        (top + (bottom - top) * fy) / 255.0
    })
}

impl Ground<'_> {
    fn at(&self, u: f32, v: f32) -> [f32; 3] {
        match self {
            Ground::Flat(c) => *c,
            Ground::Pixels(img) => {
                let [r, g, b, _] = sample(img, u, v);
                [r, g, b]
            }
        }
    }
}

impl Backdrop<'_> {
    fn at(&self, u: f32, v: f32) -> [f32; 3] {
        let (a, b) = (self.from.at(u, v), self.to.at(u, v));
        let s = self.shade.map_or([0.0; 4], |img| sample(img, u, v));
        std::array::from_fn(|k| {
            let field = a[k] + (b[k] - a[k]) * self.mix;
            let field = self.under[k] + (field - self.under[k]) * self.strength;
            field + (s[k] - field) * s[3]
        })
    }
}

/// The rows from `top` to `bottom` that fade both edges of a `window` into
/// `room` over `ramp` of its width. Where the room is steep a row is split, on
/// whole device pixels, so that no stair shows.
pub fn edge_bands(
    room: &Backdrop<'_>,
    (top, bottom): (f32, f32),
    window: (f32, f32),
    ramp: f32,
    scale: f32,
) -> Vec<EdgeBand> {
    let (top, bottom) = (top.max(0.0), bottom.min(window.1));
    if bottom <= top {
        return Vec::new();
    }
    let n = ((bottom - top) / ROW).ceil() as usize;
    let ends = |y: f32| [room.at(0.0, y / window.1), room.at(1.0, y / window.1)];
    let mut rows = Vec::with_capacity(n);
    let mut from = top;
    let mut above = ends(top);
    for i in 1..=n {
        let start = top + (i - 1) as f32 * ROW;
        let stop = (start + ROW).min(bottom);
        let below = ends(stop);
        let levels = above.iter().flatten().zip(below.iter().flatten()).map(|(a, b)| (a - b).abs() * 255.0);
        let parts = levels.fold(1.0, f32::max).round().min(ROW) as usize;
        for k in 1..=parts {
            let cut = snap(start + (stop - start) * k as f32 / parts as f32, scale);
            let to = if i == n && k == parts { bottom } else { cut.min(bottom) };
            if to > from {
                let v = (from + to) / 2.0 / window.1;
                rows.push(EdgeBand {
                    y: from,
                    h: to - from,
                    left: (room.at(0.0, v), room.at(ramp, v)),
                    right: (room.at(1.0, v), room.at(1.0 - ramp, v)),
                });
                from = to;
            }
        }
        above = below;
    }
    rows
}
