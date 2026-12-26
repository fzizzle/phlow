//! Pure off-thread image bakes for side faces, reflections, room light,
//! missing-art placeholders and the static room shade. No GPUI dependency.

use fast_image_resize::images::{Image, ImageRef};
use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};
use image::{Rgba, RgbaImage};

const DIM_SIZE: u32 = 224;
const REFLECTION_W: u32 = 128;
const REFLECTION_H: u32 = 24;
const ROOM_W: u32 = 160;
const ROOM_H: u32 = 100;
const ROOM_BIG_W: u32 = 208;
const ROOM_BIG_H: u32 = 128;
const ROOM_OFFSET_X: u32 = 24;
const ROOM_OFFSET_Y: u32 = 14;
const ROOM_BLUR_SIGMA: f32 = 13.0;
const ROOM_BLUR_RADIUS: usize = 39; // ceil(3 * 13)

/// Triangle (bilinear) resize using SIMD-accelerated `fast_image_resize`.
fn resize_triangle(src: &RgbaImage, dst_w: u32, dst_h: u32) -> RgbaImage {
    if src.width() == dst_w && src.height() == dst_h {
        return src.clone();
    }
    if src.width() == 0 || src.height() == 0 || dst_w == 0 || dst_h == 0 {
        return RgbaImage::new(dst_w, dst_h);
    }
    let src_view = ImageRef::new(src.width(), src.height(), src.as_raw(), PixelType::U8x4)
        .expect("RgbaImage raw buffer matches width * height * 4");
    let mut dst = Image::new(dst_w, dst_h, PixelType::U8x4);
    let opts = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Bilinear));
    Resizer::new().resize(&src_view, &mut dst, &opts).expect("U8x4 resize");
    RgbaImage::from_raw(dst_w, dst_h, dst.into_vec()).expect("buffer size matches")
}

/// Side-face cover bake: 224x224 Triangle resize, 88% luminance greyscale mix,
/// 0.26 brightness, and final 0.94 contrast about mid-grey (the draft's `grayscale(.88)
/// brightness(.26) contrast(.94)`).
pub fn bake_dim(src: &RgbaImage) -> RgbaImage {
    if src.width() == 0 || src.height() == 0 {
        return RgbaImage::from_pixel(DIM_SIZE, DIM_SIZE, Rgba([0x14, 0x19, 0x1E, 255]));
    }
    let mut dim = resize_triangle(src, DIM_SIZE, DIM_SIZE);
    for p in dim.pixels_mut() {
        let [r, g, b, a] = p.0;
        let [r, g, b] = dim_tone([r, g, b]);
        p.0 = [r, g, b, a];
    }
    dim
}

/// One colour as the side-face bake darkens and greys it.
pub fn dim_tone([r, g, b]: [u8; 3]) -> [u8; 3] {
    let (rf, gf, bf) = (r as f32, g as f32, b as f32);
    let l = 0.299 * rf + 0.587 * gf + 0.114 * bf;
    [rf, gf, bf].map(|c| {
        let v = (c * 0.12 + l * 0.88) * 0.26;
        ((v - 127.5) * 0.94 + 127.5).clamp(0.0, 255.0).round() as u8
    })
}

/// A white disc that fades outwards: alpha `stops` (position from 0 at the
/// centre to 1 at the sprite's edge, 8-bit alpha). Stretched to an ellipse it
/// is a CSS radial gradient, so one bake serves every size.
pub fn light_disc(size: u32, stops: &[(f32, u8)]) -> RgbaImage {
    let r = size as f32 / 2.0;
    let alpha = |d: f32| {
        let after = stops.iter().position(|(t, _)| *t > d);
        match after {
            Some(0) => stops[0].1 as f32,
            Some(i) => {
                let ((t0, a0), (t1, a1)) = (stops[i - 1], stops[i]);
                a0 as f32 + (a1 as f32 - a0 as f32) * (d - t0) / (t1 - t0)
            }
            None => stops.last().map_or(0.0, |s| s.1 as f32),
        }
    };
    RgbaImage::from_fn(size, size, |x, y| {
        let d = (x as f32 + 0.5 - r).hypot(y as f32 + 0.5 - r) / r;
        Rgba([255, 255, 255, alpha(d).round() as u8])
    })
}

/// Short faded reflection under a cover: mirrors the bottom `max(1, floor(0.10 * h))`
/// rows into 128x24 with alpha stops `0.26 / 0.10 / 0.025 / 0` at `0 / 0.3 / 0.7 / 1`.
pub fn bake_reflection(src: &RgbaImage) -> RgbaImage {
    let (w, h) = src.dimensions();
    if w == 0 || h == 0 {
        return RgbaImage::new(REFLECTION_W, REFLECTION_H);
    }
    let sh = ((h as f32 * 0.10).floor() as u32).max(1).min(h);
    let row_bytes = (w as usize) * 4;
    let src_raw = src.as_raw();
    let mut flipped_raw = vec![0u8; row_bytes * sh as usize];
    for dy in 0..sh {
        let sy = h - 1 - dy;
        let s_off = sy as usize * row_bytes;
        let d_off = dy as usize * row_bytes;
        flipped_raw[d_off..d_off + row_bytes]
            .copy_from_slice(&src_raw[s_off..s_off + row_bytes]);
    }
    let flipped = RgbaImage::from_raw(w, sh, flipped_raw).expect("strip size matches");
    let mut mirror = resize_triangle(&flipped, REFLECTION_W, REFLECTION_H);

    let mut row_alpha = [0.0f32; REFLECTION_H as usize];
    for (y, slot) in row_alpha.iter_mut().enumerate() {
        let t = y as f32 / (REFLECTION_H - 1) as f32;
        *slot = if t < 0.3 {
            0.26 - 0.16 * (t / 0.3)
        } else if t < 0.7 {
            0.10 - 0.075 * ((t - 0.3) / 0.4)
        } else {
            0.025 * (1.0 - (t - 0.7) / 0.3)
        };
    }

    let raw = mirror.as_mut();
    let stride = REFLECTION_W as usize * 4;
    for (y, &alpha_stop) in row_alpha.iter().enumerate() {
        let row = &mut raw[y * stride..(y + 1) * stride];
        for px in row.as_chunks_mut::<4>().0 {
            px[3] = ((px[3] as f32) * alpha_stop).clamp(0.0, 255.0) as u8;
        }
    }
    mirror
}

/// Room light field: 160x100.
///
/// When `src` is `None`, returns a flat opaque field filled with `bg`.
/// When `src` is `Some`, resizes to 208x128 with Triangle, overlays at `(-24, -14)`
/// over `bg`, applies a separable Gaussian blur (σ = 13), boosts Rec.709 saturation
/// to 1.55, and scales brightness by `0.66` (when `light`) or `0.96`. What is then
/// brighter than [`light_ceiling`] is dimmed to it, so white text reads on any cover.
pub fn bake_room(src: Option<&RgbaImage>, bg: [u8; 3], light: bool) -> RgbaImage {
    let Some(img) = src else {
        return RgbaImage::from_pixel(ROOM_W, ROOM_H, Rgba([bg[0], bg[1], bg[2], 255]));
    };
    if img.width() == 0 || img.height() == 0 {
        return RgbaImage::from_pixel(ROOM_W, ROOM_H, Rgba([bg[0], bg[1], bg[2], 255]));
    }

    let big = resize_triangle(img, ROOM_BIG_W, ROOM_BIG_H);
    let w = ROOM_W as usize;
    let h = ROOM_H as usize;
    let big_w = ROOM_BIG_W as usize;
    let big_raw = big.as_raw();
    let bg_f = [bg[0] as f32, bg[1] as f32, bg[2] as f32];

    // Overlay 208x128 at (-24, -14) onto 160x100 bg canvas (planar f32 RGB for fast SIMD blur).
    let n = w * h;
    let mut r0 = vec![0.0f32; n];
    let mut g0 = vec![0.0f32; n];
    let mut b0 = vec![0.0f32; n];
    for y in 0..h {
        let sy = y + ROOM_OFFSET_Y as usize;
        let dst_row = y * w;
        let src_row = (sy * big_w + ROOM_OFFSET_X as usize) * 4;
        for x in 0..w {
            let si = src_row + x * 4;
            let a = big_raw[si + 3];
            let di = dst_row + x;
            if a == 255 {
                r0[di] = big_raw[si] as f32;
                g0[di] = big_raw[si + 1] as f32;
                b0[di] = big_raw[si + 2] as f32;
            } else {
                let af = a as f32 / 255.0;
                let inv = 1.0 - af;
                r0[di] = big_raw[si] as f32 * af + bg_f[0] * inv;
                g0[di] = big_raw[si + 1] as f32 * af + bg_f[1] * inv;
                b0[di] = big_raw[si + 2] as f32 * af + bg_f[2] * inv;
            }
        }
    }

    // Separable Gaussian kernel for σ = 13.0, radius 39 (symmetric).
    let weights = gaussian_half_kernel();

    // Horizontal pass into transposed/row-major intermediates.
    let mut r1 = vec![0.0f32; n];
    let mut g1 = vec![0.0f32; n];
    let mut b1 = vec![0.0f32; n];
    blur_horizontal(&r0, &mut r1, w, h, &weights);
    blur_horizontal(&g0, &mut g1, w, h, &weights);
    blur_horizontal(&b0, &mut b1, w, h, &weights);

    // Vertical pass (reuse r0/g0/b0 as output).
    blur_vertical(&r1, &mut r0, w, h, &weights);
    blur_vertical(&g1, &mut g0, w, h, &weights);
    blur_vertical(&b1, &mut b0, w, h, &weights);

    // Rec.709 saturation 1.55, brightness 0.96 (normal) / 0.66 (pale), and the ceiling.
    let k = if light { 0.66f32 } else { 0.96f32 };
    let mut out_raw = vec![0u8; n * 4];
    for y in 0..h {
        let v = (y as f32 + 0.5) / h as f32;
        let most = light_ceiling(v);
        for i in y * w..(y + 1) * w {
            let (r, g, b) = (r0[i], g0[i], b0[i]);
            let l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            let c = [r, g, b].map(|c| ((l + (c - l) * 1.55) * k).clamp(0.0, 255.0));
            let c = under_ceiling(c, most);
            let o = i * 4;
            // Cut, not rounded, so that no pixel ends above the ceiling.
            out_raw[o..o + 4].copy_from_slice(&[c[0] as u8, c[1] as u8, c[2] as u8, 255]);
        }
    }
    RgbaImage::from_raw(ROOM_W, ROOM_H, out_raw).expect("room size matches")
}

/// The most luminance a room has at fraction `v` of its height. It falls from
/// behind the header, where glass lies over the room, to what the caption and
/// the songs need on any cover, and has no edge that could show as a band.
pub fn light_ceiling(v: f32) -> f32 {
    0.058 + 0.044 * (1.0 - v).powi(6)
}

/// `c`, sRGB in 0 to 255, dimmed in linear light to the luminance `most`. Its
/// hue stays, and a colour under `most` is left alone.
fn under_ceiling(c: [f32; 3], most: f32) -> [f32; 3] {
    let linear = c.map(|c| {
        let c = c / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    });
    let y = 0.2126 * linear[0] + 0.7152 * linear[1] + 0.0722 * linear[2];
    if y <= most {
        return c;
    }
    let dim = most / y;
    linear.map(|l| {
        let l = l * dim;
        255.0 * if l <= 0.0031308 { l * 12.92 } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 }
    })
}

/// Half Gaussian kernel `[w_0, w_1, ..., w_R]` normalized so `w_0 + 2 * sum(w_1..=w_R) = 1`.
fn gaussian_half_kernel() -> [f32; ROOM_BLUR_RADIUS + 1] {
    let mut w = [0.0f32; ROOM_BLUR_RADIUS + 1];
    let inv_two_sigma2 = 1.0 / (2.0 * ROOM_BLUR_SIGMA * ROOM_BLUR_SIGMA);
    w[0] = 1.0;
    let mut sum = 1.0f32;
    for (k, slot) in w.iter_mut().enumerate().skip(1) {
        let kf = k as f32;
        let v = (-kf * kf * inv_two_sigma2).exp();
        *slot = v;
        sum += 2.0 * v;
    }
    let inv_sum = 1.0 / sum;
    for slot in &mut w {
        *slot *= inv_sum;
    }
    w
}

fn blur_horizontal(src: &[f32], dst: &mut [f32], w: usize, h: usize, weights: &[f32; ROOM_BLUR_RADIUS + 1]) {
    let r = ROOM_BLUR_RADIUS;
    // Pad each row by `r` clamped edge pixels on both sides so the inner loop has no bounds checks.
    let mut padded = vec![0.0f32; w + 2 * r];
    for y in 0..h {
        let row = &src[y * w..(y + 1) * w];
        padded[..r].fill(row[0]);
        padded[r..r + w].copy_from_slice(row);
        padded[r + w..].fill(row[w - 1]);

        let out_row = &mut dst[y * w..(y + 1) * w];
        let w0 = weights[0];
        for (x, out) in out_row.iter_mut().enumerate() {
            let c = x + r;
            let mut acc = padded[c] * w0;
            for k in 1..=r {
                acc += (padded[c - k] + padded[c + k]) * weights[k];
            }
            *out = acc;
        }
    }
}

fn blur_vertical(src: &[f32], dst: &mut [f32], w: usize, h: usize, weights: &[f32; ROOM_BLUR_RADIUS + 1]) {
    let w0 = weights[0];
    for y in 0..h {
        let out_row = &mut dst[y * w..(y + 1) * w];
        let center_row = &src[y * w..(y + 1) * w];
        for x in 0..w {
            out_row[x] = center_row[x] * w0;
        }
        for (k, &wk) in weights.iter().enumerate().skip(1) {
            let y_lo = y.saturating_sub(k);
            let y_hi = (y + k).min(h - 1);
            let row_lo = &src[y_lo * w..(y_lo + 1) * w];
            let row_hi = &src[y_hi * w..(y_hi + 1) * w];
            for x in 0..w {
                out_row[x] += (row_lo[x] + row_hi[x]) * wk;
            }
        }
    }
}

/// Missing-art placeholder: `#35434B` background with a centred 32 px outline disc in `#C6CFD1`.
pub fn missing_art(size: u32) -> RgbaImage {
    if size == 0 {
        return RgbaImage::new(0, 0);
    }
    let bg = [0x35u8, 0x43, 0x4B, 255];
    let fg = [0xC6u8, 0xCF, 0xD1, 255];
    let mut img = RgbaImage::from_pixel(size, size, Rgba(bg));

    let s = size as f32;
    let cx = s * 0.5;
    let cy = s * 0.5;
    let outer_r = 16.0f32.min(s * 0.42);
    let half_stroke = 1.1f32.min(outer_r * 0.2).max(0.5);
    let r_mid = (outer_r - 1.0).max(0.0);
    let aa_limit = half_stroke + 0.5;

    let max_r = (r_mid + aa_limit).ceil();
    let x0 = (cx - max_r).floor().max(0.0) as u32;
    let x1 = (cx + max_r).ceil().min(s) as u32;
    let y0 = (cy - max_r).floor().max(0.0) as u32;
    let y1 = (cy + max_r).ceil().min(s) as u32;

    for y in y0..y1 {
        let dy = (y as f32 + 0.5) - cy;
        for x in x0..x1 {
            let dx = (x as f32 + 0.5) - cx;
            let dist = dx.hypot(dy);
            let delta = (dist - r_mid).abs();
            if delta < aa_limit {
                let cov = (aa_limit - delta).clamp(0.0, 1.0);
                let inv = 1.0 - cov;
                let mix = |a: u8, b: u8| (a as f32 * inv + b as f32 * cov).round() as u8;
                img.put_pixel(
                    x,
                    y,
                    Rgba([mix(bg[0], fg[0]), mix(bg[1], fg[1]), mix(bg[2], fg[2]), 255]),
                );
            }
        }
    }
    img
}

/// Premultiplied RGBA pixel helper for CSS gradient compositing.
#[derive(Clone, Copy)]
struct PmRgba {
    r: f32,
    g: f32,
    b: f32,
    a: f32,
}

impl PmRgba {
    const TRANSPARENT: Self = Self { r: 0.0, g: 0.0, b: 0.0, a: 0.0 };

    const fn from_u8(r: u8, g: u8, b: u8, a: u8) -> Self {
        let af = a as f32 / 255.0;
        Self {
            r: (r as f32 / 255.0) * af,
            g: (g as f32 / 255.0) * af,
            b: (b as f32 / 255.0) * af,
            a: af,
        }
    }

    fn lerp(self, other: Self, t: f32) -> Self {
        let inv = 1.0 - t;
        Self {
            r: self.r * inv + other.r * t,
            g: self.g * inv + other.g * t,
            b: self.b * inv + other.b * t,
            a: self.a * inv + other.a * t,
        }
    }

    fn scale(self, t: f32) -> Self {
        Self { r: self.r * t, g: self.g * t, b: self.b * t, a: self.a * t }
    }

    /// Porter-Duff Source-Over: composite `self` over `dst`.
    fn over(self, dst: Self) -> Self {
        let inv = 1.0 - self.a;
        Self {
            r: self.r + dst.r * inv,
            g: self.g + dst.g * inv,
            b: self.b + dst.b * inv,
            a: self.a + dst.a * inv,
        }
    }

    fn to_straight_u8(self) -> [u8; 4] {
        if self.a <= 1e-6 {
            return [0, 0, 0, 0];
        }
        let inv_a = 1.0 / self.a;
        let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        [q(self.r * inv_a), q(self.g * inv_a), q(self.b * inv_a), q(self.a)]
    }
}

/// Static transparent room shade from `#dim` in the draft's `style.css`:
///
/// 1. Top layer: vertical linear gradient `#0D061942 @ 0`, `#120A1A0D @ 0.38`,
///    `#09071B63 @ 0.63`, `#0609184A @ 1.0`.
/// 2. Middle layer: white radial ellipse `60% 48%` at `(50%, 30%)`,
///    `#FFFFFF0C @ 0` to `transparent @ 0.70`.
/// 3. Bottom layer: purple radial vignette (`ellipse farthest-corner` at `(50%, 35%)`),
///    `transparent @ 0.25` to `#090A2042 @ 1.0`.
pub fn room_shade(w: u32, h: u32) -> RgbaImage {
    if w == 0 || h == 0 {
        return RgbaImage::new(w, h);
    }

    const LIN_STOPS: [(f32, PmRgba); 4] = [
        (0.00, PmRgba::from_u8(0x0D, 0x06, 0x19, 0x42)),
        (0.38, PmRgba::from_u8(0x12, 0x0A, 0x1A, 0x0D)),
        (0.63, PmRgba::from_u8(0x09, 0x07, 0x1B, 0x63)),
        (1.00, PmRgba::from_u8(0x06, 0x09, 0x18, 0x4A)),
    ];
    const WHITE_GLOW: PmRgba = PmRgba::from_u8(0xFF, 0xFF, 0xFF, 0x0C);
    const VIGNETTE_COLOR: PmRgba = PmRgba::from_u8(0x09, 0x0A, 0x20, 0x42);

    // Ellipse semi-axes in normalized [0, 1] space.
    // Layer 2: ellipse 60% 48% at (50%, 30%).
    const INV_GLOW_RX: f32 = 1.0 / 0.60;
    const INV_GLOW_RY: f32 = 1.0 / 0.48;
    // Layer 3: ellipse farthest-corner at (50%, 35%):
    // dx = max(0.5, 0.5) = 0.5, dy = max(0.35, 0.65) = 0.65;
    // farthest-corner axes are (dx * sqrt(2), dy * sqrt(2)).
    const INV_VIG_RX: f32 = 1.0 / (0.50 * std::f32::consts::SQRT_2);
    const INV_VIG_RY: f32 = 1.0 / (0.65 * std::f32::consts::SQRT_2);

    let wf = w as f32;
    let hf = h as f32;
    let mut raw = vec![0u8; (w as usize) * (h as usize) * 4];

    // Precompute x-dependent terms once.
    let mut glow_dx2 = vec![0.0f32; w as usize];
    let mut vig_dx2 = vec![0.0f32; w as usize];
    for x in 0..w as usize {
        let u = (x as f32 + 0.5) / wf;
        let dgx = (u - 0.50) * INV_GLOW_RX;
        let dvx = (u - 0.50) * INV_VIG_RX;
        glow_dx2[x] = dgx * dgx;
        vig_dx2[x] = dvx * dvx;
    }

    for y in 0..h as usize {
        let v = (y as f32 + 0.5) / hf;
        let lin = eval_linear_stops(&LIN_STOPS, v);

        let dgy = (v - 0.30) * INV_GLOW_RY;
        let glow_dy2 = dgy * dgy;
        let dvy = (v - 0.35) * INV_VIG_RY;
        let vig_dy2 = dvy * dvy;

        let row = &mut raw[y * w as usize * 4..(y + 1) * w as usize * 4];
        for x in 0..w as usize {
            // Layer 3: purple vignette (transparent 25% -> #090A2042 100%).
            let dv = (vig_dx2[x] + vig_dy2).sqrt();
            let vig = if dv <= 0.25 {
                PmRgba::TRANSPARENT
            } else if dv >= 1.0 {
                VIGNETTE_COLOR
            } else {
                VIGNETTE_COLOR.scale((dv - 0.25) / 0.75)
            };

            // Layer 2: white ellipse (#FFFFFF0C 0% -> transparent 70%).
            let dg = (glow_dx2[x] + glow_dy2).sqrt();
            let over_vig = if dg < 0.70 {
                WHITE_GLOW.scale(1.0 - dg / 0.70).over(vig)
            } else {
                vig
            };

            // Layer 1: vertical linear stops over the radial layers.
            let out = lin.over(over_vig).to_straight_u8();
            let o = x * 4;
            row[o..o + 4].copy_from_slice(&out);
        }
    }

    RgbaImage::from_raw(w, h, raw).expect("shade size matches")
}

fn eval_linear_stops(stops: &[(f32, PmRgba); 4], v: f32) -> PmRgba {
    if v <= stops[0].0 {
        return stops[0].1;
    }
    for pair in stops.windows(2) {
        let (t0, c0) = pair[0];
        let (t1, c1) = pair[1];
        if v <= t1 {
            let t = (v - t0) / (t1 - t0);
            return c0.lerp(c1, t);
        }
    }
    stops[3].1
}

/// Hands a straight-alpha RGBA bake to GPUI: swaps to BGRA in place (GPUI's
/// sprite format) and wraps it as a one-frame `RenderImage`. Call it on the
/// worker that baked the image, never on the UI thread.
pub fn to_render(mut img: RgbaImage) -> std::sync::Arc<gpui::RenderImage> {
    for px in img.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    std::sync::Arc::new(gpui::RenderImage::new(vec![image::Frame::new(img)]))
}

/// The picture behind a [`to_render`] sprite, for another bake.
pub fn from_render(img: &gpui::RenderImage) -> Option<RgbaImage> {
    let s = img.size(0);
    let mut raw = img.as_bytes(0)?.to_vec();
    for px in raw.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    RgbaImage::from_raw(s.width.0.max(0) as u32, s.height.0.max(0) as u32, raw)
}


/// The same straight-alpha shade over an opaque field, on the bake worker.
/// Preserve the shade's grid and the original field for edge sampling. Only for a field
/// that is no finer than the shade: a finer one would be blurred, and its dither lost.
pub(crate) fn shade_field(field: &RgbaImage, shade: &RgbaImage) -> RgbaImage {
    let mut out = resize_triangle(field, shade.width(), shade.height());
    for (dst, src) in out.pixels_mut().zip(shade.pixels()) {
        let alpha = u32::from(src[3]);
        for i in 0..3 {
            dst[i] = ((u32::from(dst[i]) * (255 - alpha) + u32::from(src[i]) * alpha + 127) / 255) as u8;
        }
    }
    out
}

#[test]
fn room_shade_composites_once_and_keeps_field_opaque() {
    let field = RgbaImage::from_pixel(1, 1, Rgba([200, 80, 40, 255]));
    let shade = RgbaImage::from_fn(3, 1, |x, _| Rgba([10, 0, 40, [0, 128, 255][x as usize]]));
    let baked = shade_field(&field, &shade);
    assert_eq!(baked.get_pixel(0, 0), field.get_pixel(0, 0));
    assert_eq!(baked.get_pixel(1, 0).0, [105, 40, 40, 255]);
    assert_eq!(baked.get_pixel(2, 0).0, [10, 0, 40, 255]);
}
