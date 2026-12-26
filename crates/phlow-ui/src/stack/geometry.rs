//! Upright cover stack placement, veil opacity, paint order, and hit-testing.

use std::f32::consts::PI;

use phlow_theme::Coverflow;

use crate::header::Rect;
use crate::layout::{Frame, SizeClass};

/// Default cover corner radius in logical pixels (Glass theme `radii.cover`).
pub const DEFAULT_COVER_RADIUS: f32 = 8.0;

const COMPACT_SPAN_CAP: usize = 4;
const WIDE_SPAN_CAP: usize = 10;

/// Compute unsigned horizontal offset and scale for a cover at magnitude `|distance|`.
///
/// For `d = |distance|`, `t = min(d, 1)`, `b = max(d - 1, 0)`, `q = min(b, 3)`:
/// - `x = cover * (reach * t + lift * sin²(πt) + step * b)`
/// - `scale = 1 - near_shrink * t - far_shrink * q`
pub fn place(distance: f32, cover: f32, p: &Coverflow) -> (f32, f32) {
    let d = distance.abs();
    let t = d.min(1.0);
    let b = (d - 1.0).max(0.0);
    let q = b.min(3.0);
    let s = (PI * t).sin();
    let x = cover * (p.reach * t + p.lift * s * s + p.step * b);
    let scale = (1.0 - p.near_shrink * t - p.far_shrink * q).max(0.0);
    (x, scale)
}

/// Compute dim/grey veil opacity in `0..=veil_max` for a cover at magnitude `|distance|`.
pub fn veil(distance: f32, p: &Coverflow) -> f32 {
    let d = distance.abs();
    let t = d.min(1.0);
    let b = (d - 1.0).max(0.0);
    let q = b.min(3.0);
    (p.veil_near * t + p.veil_far * q)
        .min(p.veil_max)
        .clamp(0.0, 1.0)
}

/// Number of covers mounted on each side of `pos`, capped at 4 (compact) or 10 (wide).
pub fn mounted_span(w: f32, cover: f32, p: &Coverflow, class: SizeClass) -> usize {
    let cap = match class {
        SizeClass::Compact => COMPACT_SPAN_CAP,
        SizeClass::Wide => WIDE_SPAN_CAP,
    };
    if !w.is_finite() || !cover.is_finite() || cover <= 0.0 || !p.step.is_finite() || p.step <= 0.0
    {
        return 0;
    }
    let raw = ((w * 0.5 / cover + 0.5) / p.step).ceil();
    if !raw.is_finite() || raw <= 0.0 {
        return 0;
    }
    (raw as usize).min(cap)
}

/// Far-to-near paint order over the inclusive slot range `lo..=hi`.
///
/// Farthest slots come first; on an exact tie (e.g. a half step `3.5`), the
/// higher slot index is placed last (painted on top).
pub fn paint_order(lo: usize, hi: usize, pos: f64) -> Vec<usize> {
    if lo > hi {
        return Vec::new();
    }
    let mut order: Vec<usize> = (lo..=hi).collect();
    order.sort_by(|&a, &b| {
        let da = (a as f64 - pos).abs();
        let db = (b as f64 - pos).abs();
        db.total_cmp(&da).then_with(|| a.cmp(&b))
    });
    order
}

/// Geometry and optical state for one mounted, visible upright sleeve.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sleeve {
    /// Record slot index in the current browse order.
    pub slot: usize,
    /// Signed offset `slot as f64 - pos` (converted after `f64` subtraction).
    pub distance: f32,
    /// Snapped left edge of the upright square face in logical pixels.
    pub x: f32,
    /// Snapped top edge of the upright square face in logical pixels.
    pub y: f32,
    /// Snapped width of the upright square face in logical pixels.
    pub size: f32,
    /// Its snapped height: each edge rounds on its own, so a moving face may be
    /// one device pixel off square, but no edge ever steps back.
    pub height: f32,
    /// Scale factor relative to the front cover size `f.cover`.
    pub scale: f32,
    /// Scaled corner radius of the face in logical pixels.
    pub radius: f32,
    /// Opacity of the baked grey/darkened side face overlay (`0..=veil_max`).
    pub veil: f32,
    /// Top y-coordinate of the baked reflection below the face (`y + height + 2 * scale`).
    pub reflection_top: f32,
    /// Height of the baked reflection (`ref_h * scale`).
    pub reflection_h: f32,
    /// Opacity of the reflection (`1 - 0.75 * veil`).
    pub reflection_opacity: f32,
}

impl Sleeve {
    /// Hit-test `(x, y)` against this sleeve's rounded square face only.
    ///
    /// Shadows, reflections, and rounded corner cutouts never hit.
    pub fn contains(&self, px: f32, py: f32) -> bool {
        if !px.is_finite() || !py.is_finite() || self.size <= 0.0 {
            return false;
        }
        let left = self.x;
        let top = self.y;
        let right = left + self.size;
        let bottom = top + self.height;
        if px < left || px > right || py < top || py > bottom {
            return false;
        }
        let r = self.radius.clamp(0.0, self.size * 0.5);
        if r <= 0.0 {
            return true;
        }
        let dx = if px < left + r {
            (left + r) - px
        } else if px > right - r {
            px - (right - r)
        } else {
            0.0
        };
        let dy = if py < top + r {
            (top + r) - py
        } else if py > bottom - r {
            py - (bottom - r)
        } else {
            0.0
        };
        dx * dx + dy * dy <= r * r
    }
}

/// Immutable single-frame pose of the cover stack shared by paint and hit-testing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StackPose {
    /// Side length of the front cover in logical pixels, before snapping.
    pub cover: f32,
    /// Total number of records in the current browse order.
    pub count: usize,
    /// Continuous floating-point focus position.
    pub pos: f64,
    /// Nearest valid slot index (`None` when `count == 0`).
    pub nearest: Option<usize>,
    /// Viewport width in logical pixels.
    pub width: f32,
    /// Viewport height in logical pixels.
    pub height: f32,
    /// Visible mounted sleeves ordered far-to-near for painting.
    pub sleeves: Vec<Sleeve>,
}

/// The logical length nearest to `value` that is whole in device pixels.
pub(crate) fn snap(value: f32, scale_factor: f32) -> f32 {
    if scale_factor.is_finite() && scale_factor > 0.0 {
        (value * scale_factor).round() / scale_factor
    } else {
        value.round()
    }
}

impl StackPose {
    /// Build a cover-stack pose at `pos` for `n` records using logical 1x pixel snapping
    /// and the default 8 px cover corner radius.
    pub fn at(f: &Frame, n: usize, pos: f64, p: &Coverflow) -> Self {
        Self::at_scale(f, n, pos, p, 1.0, DEFAULT_COVER_RADIUS)
    }

    /// Build a cover-stack pose snapped to `scale_factor` device pixels with `cover_radius`.
    pub fn at_scale(
        f: &Frame,
        n: usize,
        pos: f64,
        p: &Coverflow,
        scale_factor: f32,
        cover_radius: f32,
    ) -> Self {
        if n == 0 || !pos.is_finite() {
            return Self {
                cover: f.cover,
                count: n,
                pos: if pos.is_finite() { pos } else { 0.0 },
                nearest: None,
                width: f.w,
                height: f.h,
                sleeves: Vec::new(),
            };
        }

        let max_slot = (n - 1) as f64;
        let nearest = Some(pos.round().clamp(0.0, max_slot) as usize);
        let span = mounted_span(f.w, f.cover, p, f.class);

        let lo_f = (pos - span as f64).ceil();
        let hi_f = (pos + span as f64).floor();
        let order = if hi_f < 0.0 || lo_f > max_slot || lo_f > hi_f {
            Vec::new()
        } else {
            let lo = lo_f.max(0.0) as usize;
            let hi = hi_f.min(max_slot) as usize;
            paint_order(lo, hi, pos)
        };

        let center_x = f.w * 0.5;
        let center_y = f.art_top + f.cover * 0.5;
        let mut sleeves = Vec::with_capacity(order.len());

        for slot in order {
            // Subtract in f64 before converting the small signed offset to f32.
            let signed_d = (slot as f64 - pos) as f32;
            let (ax, scale) = place(signed_d, f.cover, p);
            let offset_x = if signed_d == 0.0 {
                0.0
            } else {
                signed_d.signum() * ax
            };
            let half = f.cover * scale * 0.5;
            let x = snap(center_x + offset_x - half, scale_factor);
            let y = snap(center_y - half, scale_factor);
            let size = snap(center_x + offset_x + half, scale_factor) - x;
            let height = snap(center_y + half, scale_factor) - y;
            if size <= 0.0 || height <= 0.0 {
                continue;
            }

            // Skip sleeves completely outside the horizontal viewport.
            if x + size <= 0.0 || x >= f.w {
                continue;
            }

            let v = veil(signed_d, p);
            let reflection_top = snap(y + height + 2.0 * scale, scale_factor);
            let reflection_h = snap(f.ref_h * scale, scale_factor);
            let reflection_opacity = (1.0 - 0.75 * v).clamp(0.0, 1.0);

            sleeves.push(Sleeve {
                slot,
                distance: signed_d,
                x,
                y,
                size,
                height,
                scale,
                radius: cover_radius * scale,
                veil: v,
                reflection_top,
                reflection_h,
                reflection_opacity,
            });
        }

        Self {
            cover: f.cover,
            count: n,
            pos,
            nearest,
            width: f.w,
            height: f.h,
            sleeves,
        }
    }
}

/// Hit-test `(x, y)` in reverse paint order against the pose's visible, snapped, rounded faces.
///
/// Excludes the opaque window edges (`x <= 0` or `x >= width`), shadows, reflections, and gaps.
pub fn hit(pose: &StackPose, x: f32, y: f32) -> Option<usize> {
    if !x.is_finite() || !y.is_finite() || x <= 0.0 || x >= pose.width {
        return None;
    }
    pose.sleeves
        .iter()
        .rev()
        .find(|sleeve| sleeve.contains(x, y))
        .map(|sleeve| sleeve.slot)
}

/// Where the two lights of the draft's `#spot` fall: the beam over the front record
/// and the pool under it. Each rectangle holds one full ellipse.
pub fn spot_rects(f: &Frame) -> (Rect, Rect) {
    let w = f.cover
        * match f.class {
            SizeClass::Compact => 1.7,
            SizeClass::Wide => 2.1,
        };
    let h = f.art_top + 1.22 * f.cover;
    let ellipse = |cy: f32, rx: f32, ry: f32| Rect {
        x: f.w * 0.5 - rx * w,
        y: cy - ry * h,
        w: 2.0 * rx * w,
        h: 2.0 * ry * h,
    };
    (ellipse(0.06 * h, 0.42, 0.58), ellipse(h - 0.10 * f.cover, 0.34, 0.07))
}
