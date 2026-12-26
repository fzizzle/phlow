//! Cover colours: what the room light, the rows and the scenes take from a cover.

use std::collections::BTreeMap;

use fast_image_resize::images::{Image, ImageRef};
use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};
use image::RgbaImage;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoverPalette {
    pub background: [u8; 3],
    pub primary: [u8; 3],
    pub secondary: [u8; 3],
    pub accent: [u8; 3],
    pub light: bool,
    pub thumbhash: Vec<u8>,
}

/// Resize an RGBA image to `w` x `h` (no cropping, no aspect handling).
pub(crate) fn resize_rgba(
    img: &RgbaImage,
    w: u32,
    h: u32,
    alg: ResizeAlg,
) -> Result<RgbaImage, fast_image_resize::ResizeError> {
    if img.width() == w && img.height() == h {
        return Ok(img.clone());
    }
    let src = ImageRef::new(img.width(), img.height(), img.as_raw(), PixelType::U8x4)
        .map_err(|_| fast_image_resize::ResizeError::PixelTypesAreDifferent)?;
    let mut dst = Image::new(w, h, PixelType::U8x4);
    Resizer::new().resize(&src, &mut dst, &ResizeOptions::new().resize_alg(alg))?;
    Ok(RgbaImage::from_raw(w, h, dst.into_vec()).expect("buffer size matches"))
}

fn luminance(rgb: [f64; 3]) -> f64 {
    let ch = |c: f64| {
        let c = c / 255.0;
        if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * ch(rgb[0]) + 0.7152 * ch(rgb[1]) + 0.0722 * ch(rgb[2])
}

fn contrast(a: [f64; 3], b: [f64; 3]) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

fn saturation(c: [f64; 3]) -> f64 {
    let hi = c[0].max(c[1]).max(c[2]);
    let lo = c[0].min(c[1]).min(c[2]);
    if hi == 0.0 { 0.0 } else { (hi - lo) / hi }
}

fn dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// 16-level-per-channel bins, mean colour and count, largest first (ties by bin key).
fn clusters<'a>(pixels: impl Iterator<Item = &'a [u8; 3]>) -> Vec<([f64; 3], usize)> {
    let mut bins: BTreeMap<u32, ([f64; 3], usize)> = BTreeMap::new();
    for p in pixels {
        let key = ((p[0] >> 4) as u32) * 256 + ((p[1] >> 4) as u32) * 16 + (p[2] >> 4) as u32;
        let e = bins.entry(key).or_insert(([0.0; 3], 0));
        for i in 0..3 {
            e.0[i] += p[i] as f64;
        }
        e.1 += 1;
    }
    let mut v: Vec<_> = bins
        .into_values()
        .map(|(sum, n)| ([sum[0] / n as f64, sum[1] / n as f64, sum[2] / n as f64], n))
        .collect();
    v.sort_by_key(|&(_, n)| std::cmp::Reverse(n)); // stable
    v
}

fn to_u8(c: [f64; 3]) -> [u8; 3] {
    [c[0].round() as u8, c[1].round() as u8, c[2].round() as u8]
}

pub fn pick_palette(img: &RgbaImage) -> CoverPalette {
    const N: u32 = 64;
    let small = resize_rgba(img, N, N, ResizeAlg::Convolution(FilterType::Bilinear))
        .expect("resize of a valid RGBA image");
    let px = |x: u32, y: u32| {
        let p = small.get_pixel(x, y).0;
        [p[0], p[1], p[2]]
    };
    let all: Vec<[u8; 3]> = (0..N).flat_map(|y| (0..N).map(move |x| (x, y))).map(|(x, y)| px(x, y)).collect();
    let mut edge: Vec<[u8; 3]> = Vec::new();
    for y in 0..N {
        edge.push(px(0, y));
    }
    for y in 0..N {
        edge.push(px(N - 1, y));
    }
    for x in 0..N {
        edge.push(px(x, 0));
    }
    for x in 0..N {
        edge.push(px(x, N - 1));
    }
    let background = clusters(edge.iter())[0].0;
    let candidates = clusters(all.iter());
    let total = (N * N) as f64;

    let mut text: Vec<[f64; 3]> = Vec::new();
    for &(colour, count) in &candidates {
        if (count as f64) < total * 0.01 {
            break;
        }
        if contrast(colour, background) < 3.0 {
            continue;
        }
        if text.iter().any(|&o| dist(colour, o) < 60.0) {
            continue;
        }
        text.push(colour);
        if text.len() == 2 {
            break;
        }
    }

    let black = [18.0; 3];
    let white = [246.0; 3];
    let light = contrast(background, black) > contrast(background, white);
    let primary = text.first().copied().unwrap_or(if light { black } else { white });
    let secondary = text.get(1).copied().unwrap_or_else(|| {
        [0, 1, 2].map(|i| primary[i] * 0.72 + background[i] * 0.28)
    });
    let mut accent = primary;
    let mut best = f64::NEG_INFINITY;
    for &(c, n) in &candidates {
        if (n as f64) >= total * 0.02 && saturation(c) > best {
            best = saturation(c);
            accent = c;
        }
    }
    CoverPalette {
        background: to_u8(background),
        primary: to_u8(primary),
        secondary: to_u8(secondary),
        accent: to_u8(accent),
        light,
        thumbhash: thumbhash::rgba_to_thumb_hash(N as usize, N as usize, small.as_raw()),
    }
}
