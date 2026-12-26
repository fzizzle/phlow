//! Read a sleeve once, on a worker. Usually a thread takes its colour from a
//! narrow strip on the rim. On line art with generous blank margins it can
//! continue the actual printed strokes. Recognition uses pixels alone.

use std::sync::Arc;

use gpui::RenderImage;
use image::{GrayImage, Luma, Rgba, RgbaImage, imageops};

use crate::art::to_render;
use crate::glass::pad_edges;

pub(super) const ROWS: usize = 80;

#[derive(Clone, Copy)]
pub(super) struct Band {
    /// Position along the edge, top to bottom.
    pub y: f32,
    pub ink: [u8; 3],
}

pub(super) struct Sleeve {
    pub sides: [[Band; ROWS]; 2],
    /// For a two-ink print only. Ordinary sleeves reuse the cover stream's sprite.
    pub print: Option<Arc<RenderImage>>,
}

impl Sleeve {
    pub fn plain(tone: [u8; 3]) -> Self {
        Self { sides: [std::array::from_fn(|i| Band { y: (i as f32 + 0.5) / ROWS as f32, ink: tone }); 2], print: None }
    }

    pub fn read(image: &RenderImage, dark: bool) -> Self {
        let size = image.size(0);
        let source = Pixels { data: image.as_bytes(0).unwrap_or_default(), w: size.width.0 as usize, h: size.height.0 as usize };
        if source.w < 2 || source.h < 2 || source.data.is_empty() {
            return Self::plain([128; 3]);
        }
        if dark && let Some(sleeve) = source.print() {
            return sleeve;
        }
        let sides = std::array::from_fn(|side| {
            std::array::from_fn(|i| {
                let y = (i as f32 + 0.5) / ROWS as f32;
                Band { y, ink: source.row(side, y) }
            })
        });
        Self { sides, print: None }
    }
}

struct Pixels<'a> {
    /// GPUI stores cover pixels in BGRA order.
    data: &'a [u8],
    w: usize,
    h: usize,
}

impl Pixels<'_> {
    fn rgb(&self, x: usize, y: usize) -> [u8; 3] {
        let at = (y * self.w + x) * 4;
        [self.data[at + 2], self.data[at + 1], self.data[at]]
    }

    fn grey(&self, x: usize, y: usize) -> f32 {
        let [r, g, b] = self.rgb(x, y).map(f32::from);
        (r + 2.0 * g + b) * 0.25
    }

    fn row(&self, side: usize, y: f32) -> [u8; 3] {
        // A little more weight to vivid ink so a stroke on black retains its
        // colour. Looking just in from the edge avoids the scanner's own line.
        let mut total = 0.0;
        let mut rgb = [0.0; 3];
        for dy in [-0.28, 0.0, 0.28] {
            let at = ((y + dy / ROWS as f32) * self.h as f32) as usize;
            for i in 1..=8 {
                let inset = (i * self.w / 400).max(1);
                let x = if side == 0 { inset } else { self.w - 1 - inset };
                let [r, g, b] = self.rgb(x, at).map(f32::from);
                let weight = 24.0 + r.max(g).max(b);
                total += weight;
                for (sum, ink) in rgb.iter_mut().zip([r, g, b]) {
                    *sum += weight * ink;
                }
            }
        }
        rgb.map(|sum| (sum / total).round() as u8)
    }

    /// Look for a single centred plate, with no text or other ink in its
    /// margins. Both outer edges must contain a long run of periodic strokes.
    fn print(&self) -> Option<Sleeve> {
        if self.w.min(self.h) < ROWS * 5 {
            return None;
        }
        let (mut left, mut top, mut right, mut bottom) = (self.w, self.h, 0, 0);
        let step = (self.w / 600).max(1);
        for y in (0..self.h).step_by(step) {
            for x in (0..self.w).step_by(step) {
                let [r, g, b] = self.rgb(x, y);
                if r.max(g).max(b) < 70 {
                    continue;
                }
                if x < self.w / 10
                    || x >= self.w * 9 / 10
                    || y < self.h / 10
                    || y >= self.h * 9 / 10
                    || r.max(g).max(b) - r.min(g).min(b) > 55
                {
                    return None;
                }
                left = left.min(x);
                top = top.min(y);
                right = right.max(x);
                bottom = bottom.max(y);
            }
        }
        if right <= left + self.w / 5 || bottom <= top + 2 * ROWS {
            return None;
        }
        let w = right - left + 1;
        let h = bottom - top + 1;
        if !(0.5..1.35).contains(&(w as f32 / h as f32)) {
            return None;
        }
        // Keep breathing space at the peaks. At the two edges step just
        // inside the ends of the ink, so there is no seam where a line leaves.
        let inset = (w / 84).max(1);
        let (left, right) = (left + inset, right - inset);
        let (top, bottom) = (top - h / 80, bottom + h / 80);
        let rows = |x: usize, sign: isize| {
            let n = (w / 25).max(1);
            let profile: Vec<_> = (top..=bottom)
                .map(|y| (0..n).map(|j| self.grey(x.wrapping_add_signed(sign * j as isize), y)).sum::<f32>() / n as f32)
                .collect();
            peaks(&profile)
        };
        let sides = [rows(left, 1)?, rows(right, -1)?];
        let dx = right - left + 1;
        let dy = bottom - top + 1;
        // A 500 px cover can leave fewer than 200 pixels across the print.
        // Reconstruct the luminance *before* extracting the edges, once on
        // this worker. Keep the original coordinates for the joining paths.
        let mut histogram = [0usize; 256];
        let plate = GrayImage::from_fn(dx as u32, dy as u32, |x, y| {
            let ink = self.grey(left + x as usize, top + y as usize) as u8;
            histogram[ink as usize] += 1;
            Luma([ink])
        });
        // Use the brightest 1% to estimate white ink even on a faded scan.
        let mut count = 0;
        let white = histogram.iter().rposition(|&n| {
            count += n;
            count > dx * dy / 100
        }).unwrap_or(255).max(82) as f32;
        // Bound the enlargement to a single Retina-sized sprite. Never
        // reduce a larger original or allocate a new mask per animation frame.
        let scale = 1536.0 / dx.max(dy) as f32;
        let plate = if scale > 1.0 {
            let w = (dx as f32 * scale).round() as u32;
            let h = (dy as f32 * scale).round() as u32;
            imageops::resize(&plate, w, h, imageops::FilterType::Lanczos3)
        } else {
            plate
        };
        let mask = RgbaImage::from_fn(plate.width(), plate.height(), |x, y| {
            // A short alpha ramp keeps antialiased edges and clears JPEG
            // noise between adjacent strokes on the transparent background.
            let ink = f32::from(plate.get_pixel(x, y)[0]) / white;
            let alpha = ((ink - 0.50) * (255.0 / 0.25)) as u8;
            Rgba([255, 255, 255, alpha])
        });
        // The sprite atlas may pack an opaque neighbour beside a transparent
        // corner. Extend the mask by a texel before sampling it at scale.
        Some(Sleeve { sides, print: Some(to_render(pad_edges(&mask))) })
    }
}

/// Follow the strongest ridge close to each expected centre. Local, subpixel
/// centroids accommodate slight drift on the two sides of a scan. Reject photos
/// and other pictures without a nearly complete set of distinct lines.
fn peaks(profile: &[f32]) -> Option<[Band; ROWS]> {
    let first = profile.iter().position(|v| *v > 82.0)?;
    let last = profile.iter().rposition(|v| *v > 82.0)?;
    if last - first < profile.len() * 4 / 5 {
        return None;
    }
    let count = profile.windows(3).filter(|v| v[1] > 78.0 && v[0] < v[1] && v[1] >= v[2]).count();
    if !(ROWS * 4 / 5..=ROWS * 9 / 8).contains(&count) {
        return None;
    }
    let step = (last - first) as f32 / (ROWS - 1) as f32;
    let mut found = 0;
    let mut bands = std::array::from_fn(|i| {
        let centre = first as f32 + i as f32 * step;
        let lo = (centre - step * 0.50).ceil() as usize;
        let hi = ((centre + step * 0.50).floor() as usize).min(profile.len() - 1);
        let (mut sum, mut weight, mut high, mut low) = (0.0, 0.0, 0.0f32, 255.0f32);
        for (dy, &v) in profile[lo..=hi].iter().enumerate() {
            let ink = (v - 50.0).max(0.0).powi(2);
            sum += ink * (lo + dy) as f32;
            weight += ink;
            high = high.max(v);
            low = low.min(v);
        }
        found += usize::from(high - low > 22.0);
        let peak = if weight > 0.0 { sum / weight } else { centre };
        Band { y: (peak + 0.5) / profile.len() as f32, ink: [high.max(155.0) as u8; 3] }
    });
    if found < ROWS * 3 / 4 {
        return None;
    }
    // Soften variations in brightness due solely to raster resolution.
    for band in &mut bands {
        band.ink = band.ink.map(|v| 155 + (v - 155) / 3);
    }
    Some(bands)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_colour_picture_keeps_both_edges_and_all_its_printing() {
        let image = to_render(RgbaImage::from_fn(512, 512, |x, y| {
            let green = if y >= 256 { 255 } else { 0 };
            if x < 128 { Rgba([255, green, 0, 255]) } else { Rgba([0, green, 255, 255]) }
        }));
        let read = Sleeve::read(&image, true);
        assert!(read.print.is_none());
        assert_eq!(read.sides[0][0].ink, [255, 0, 0]);
        assert_eq!(read.sides[0][70].ink, [255, 255, 0]);
        assert_eq!(read.sides[1][0].ink, [0, 0, 255]);
        assert_eq!(read.sides[1][70].ink, [0, 255, 255]);
    }

    #[test]
    fn continuations_start_at_the_measured_centres_of_the_print() {
        let image = to_render(RgbaImage::from_fn(640, 640, |x, y| {
            let line = (200..440).contains(&x) && (160..480).contains(&y) && (y - 160) % 4 == 0;
            if line { Rgba([230; 4]) } else { Rgba([10, 10, 10, 255]) }
        }));
        let read = Sleeve::read(&image, true);
        let print = read.print.unwrap();
        let h = print.size(0).height.0 - 2;
        assert!(h >= 1080, "a full-height Retina print only has {h} rows");
        let pitch = (print.size(0).width.0 * 4) as usize;
        let pixels = print.as_bytes(0).unwrap();
        let column = |y: i32| pixels[(y + 1) as usize * pitch + (pitch / 8) * 4 + 3];
        let mut strokes = 0;
        for y in 1..h {
            if column(y) > 190 && column(y - 1) <= 190 {
                strokes += 1;
            }
        }
        assert_eq!(strokes, 80);
        for (i, band) in read.sides[0].iter().enumerate() {
            // Compare the measured positions in the original 323-row crop.
            let centre = band.y * 323.0;
            assert!((centre - (3.5 + 4.0 * i as f32)).abs() < 0.1);
        }
        // On a pale background the intact dark square retains the contrast.
        assert!(Sleeve::read(&image, false).print.is_none());
    }

    #[test]
    fn a_plain_white_square_is_not_a_print() {
        let image = to_render(RgbaImage::from_fn(512, 512, |x, y| {
            let inside = (120..390).contains(&x) && (120..390).contains(&y);
            Rgba([if inside { 255 } else { 0 }; 4])
        }));
        assert!(Sleeve::read(&image, true).print.is_none());
    }
}
