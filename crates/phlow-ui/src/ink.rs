//! Ink: how a record looks that cannot play now. Its cover in two tones, set in
//! dots as the first Macintosh did, so that it differs in texture and not only
//! in colour. Also the blank record that stands there while nothing is read yet.

use image::imageops::{FilterType, resize};
use image::{Rgba, RgbaImage};

use crate::art::dim_tone;

/// Dots along a side of a cover.
const DOTS: u32 = 168;
/// Pixels along a side of a dot, in front and on the darker side face.
const DOT: (u32, u32) = (3, 2);
/// The two tones: ink, and the paper it is on.
pub const INK: [u8; 3] = [0x14, 0x19, 0x1E];
pub const PAPER: [u8; 3] = [0xB9, 0xC0, 0xC4];
/// Stands in for a cover whose ink is not there yet.
pub const WET: [u8; 3] = [0x3C, 0x43, 0x48];

/// A cover in ink, as the stack shows it: in front, and on its side face.
pub struct Inked {
    pub face: RgbaImage,
    pub dim: RgbaImage,
}

/// `cover` in ink.
pub fn ink(cover: &RgbaImage) -> Inked {
    let small = if cover.width() == 0 || cover.height() == 0 {
        RgbaImage::from_pixel(DOTS, DOTS, Rgba([0, 0, 0, 255]))
    } else {
        resize(cover, DOTS, DOTS, FilterType::Triangle)
    };
    let dots = dither(&light(&small), DOTS as usize);
    Inked { face: print(&dots, DOT.0, INK, PAPER), dim: print(&dots, DOT.1, dim_tone(INK), dim_tone(PAPER)) }
}

/// The blank record, in ink and in the two tones of `colour`: the same dots, so
/// that one can take the place of the other from the bottom up.
pub fn blank_record(colour: [u8; 3]) -> (RgbaImage, RgbaImage) {
    let dots = dither(&record(DOTS as usize), DOTS as usize);
    let deep = colour.map(|c| (c as f32 * 0.16) as u8);
    (print(&dots, DOT.0, INK, PAPER), print(&dots, DOT.0, deep, colour))
}

/// How light each pixel is, from 0 to 1, over the whole range: a cover that is
/// dark all over would be nothing but ink otherwise.
fn light(img: &RgbaImage) -> Vec<f32> {
    let mut v: Vec<f32> = img
        .pixels()
        .map(|p| (0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32) / 255.0)
        .collect();
    let mut sorted = v.clone();
    sorted.sort_unstable_by(f32::total_cmp);
    let (low, high) = (sorted[v.len() / 50], sorted[v.len() - 1 - v.len() / 50]);
    // A cover of one tone keeps it: there is nothing to stretch.
    if high - low > 0.04 {
        for x in &mut v {
            *x = ((*x - low) / (high - low)).clamp(0.0, 1.0);
        }
    }
    v
}

/// Atkinson's dither. It gives away a quarter of the error, which keeps light
/// and dark areas clean. True is paper.
fn dither(light: &[f32], side: usize) -> Vec<bool> {
    let mut v = light.to_vec();
    let mut out = vec![false; v.len()];
    for y in 0..side {
        for x in 0..side {
            let i = y * side + x;
            let paper = v[i] >= 0.5;
            out[i] = paper;
            let e = (v[i] - if paper { 1.0 } else { 0.0 }) / 8.0;
            for (dx, dy) in [(1, 0), (2, 0), (-1, 1), (0, 1), (1, 1), (0, 2)] {
                let (nx, ny) = (x as isize + dx, y + dy as usize);
                if nx >= 0 && (nx as usize) < side && ny < side {
                    v[ny * side + nx as usize] += e;
                }
            }
        }
    }
    out
}

/// Prints `dots` as squares of `size` pixels.
fn print(dots: &[bool], size: u32, ink: [u8; 3], paper: [u8; 3]) -> RgbaImage {
    let side = dots.len().isqrt() as u32;
    RgbaImage::from_fn(side * size, side * size, |x, y| {
        let [r, g, b] = if dots[(y / size * side + x / size) as usize] { paper } else { ink };
        Rgba([r, g, b, 255])
    })
}

/// A record on a dark sleeve: grooves with the light of a lamp in them, a label
/// and the hole.
fn record(side: usize) -> Vec<f32> {
    let half = side as f32 / 2.0;
    let mut out = Vec::with_capacity(side * side);
    for y in 0..side {
        for x in 0..side {
            let (dx, dy) = ((x as f32 + 0.5 - half) / half, (y as f32 + 0.5 - half) / half);
            let r = dx.hypot(dy);
            out.push(match r {
                r if r < 0.035 => 0.0,
                r if r < 0.27 => 0.80 - 0.25 * (dy + 0.27),
                r if r < 0.31 => 0.05,
                r if r < 0.84 => {
                    // Two opposite wedges of light, as on a real one.
                    let along = (2.0 * (dy.atan2(dx) + 0.9)).cos().max(0.0);
                    let groove = 0.5 + 0.5 * (r * 95.0).sin();
                    0.07 + 0.62 * along.powi(5) + 0.12 * groove
                }
                r if r < 0.86 => 0.62,
                _ => 0.02,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tones(img: &RgbaImage) -> std::collections::HashSet<[u8; 3]> {
        img.pixels().map(|p| [p[0], p[1], p[2]]).collect()
    }

    #[test]
    fn ink_has_two_tones_and_keeps_light_and_dark_apart() {
        let cover = RgbaImage::from_fn(300, 300, |x, _| if x < 150 { Rgba([90, 20, 20, 255]) } else { Rgba([120, 90, 200, 255]) });
        let inked = ink(&cover);
        assert_eq!(tones(&inked.face), [INK, PAPER].into());
        assert_eq!(tones(&inked.dim), [dim_tone(INK), dim_tone(PAPER)].into());
        let paper = |from: u32| {
            let half = inked.face.width() / 2;
            inked.face.enumerate_pixels().filter(|(x, _, p)| (from..from + half).contains(x) && p[0] == PAPER[0]).count()
        };
        assert!(paper(0) * 4 < paper(inked.face.width() / 2));
    }

    #[test]
    fn a_grey_cover_is_half_paper_and_an_empty_one_is_ink() {
        let share = |img: &RgbaImage| {
            let n = img.pixels().filter(|p| p[0] == PAPER[0]).count();
            n as f32 / (img.width() * img.height()) as f32
        };
        let grey = share(&ink(&RgbaImage::from_pixel(64, 64, Rgba([128, 128, 128, 255]))).face);
        assert!((0.4..0.6).contains(&grey), "{grey}");
        assert_eq!(share(&ink(&RgbaImage::new(0, 0)).face), 0.0);
    }

    #[test]
    fn the_blank_record_has_the_same_dots_in_ink_and_in_colour() {
        let (ink, colour) = blank_record([0xC1, 0xF5, 0xEC]);
        assert_eq!(ink.dimensions(), colour.dimensions());
        assert!(ink.pixels().zip(colour.pixels()).all(|(a, b)| (a[0] == PAPER[0]) == (b[0] == 0xC1)));
    }
}
