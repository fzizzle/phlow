//! Both soft sleeve shadows share one geometry at every Cover Flow scale.
//! Cache only the blur. The art and the rim always use native resolution.
use std::sync::Arc;
use std::time::Instant;

use gpui::{Context, RenderImage, Task};
use image::{Rgba, RgbaImage};

use super::PhlowRoot;
use crate::art::to_render;
use crate::glass::pad_edges;
use crate::stack::Sprite;

#[derive(Default)]
pub(super) struct ShadowCache {
    key: Option<(f32, f32)>,
    image: Option<Arc<RenderImage>>,
    job: Option<Task<()>>,
}

#[cfg(test)]
impl ShadowCache {
    pub(super) fn bytes(&self) -> usize {
        self.image.as_ref().map_or(0, |i| i.bytes())
    }
}

impl PhlowRoot {
    pub(super) fn sleeve_shadow(&mut self, side: f32, now: Instant, cx: &mut Context<Self>) -> Option<Arc<RenderImage>> {
        let radius = self.theme.radii.cover;
        if self.is_flat() || self.resizing(now) || !(96.0..=920.0).contains(&side) {
            return None;
        }
        let key = (side, radius);
        let cache = &mut self.sleeve_shadow;
        if cache.key == Some(key) {
            return cache.image.clone();
        }
        self.graveyard.extend(cache.image.take());
        cache.key = Some(key);
        let task = cx.background_executor().spawn(async move { to_render(pad_edges(&bake(side, radius))) });
        cache.job = Some(cx.spawn(async move |this, cx| {
            let image = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.sleeve_shadow.key == Some(key) {
                    this.first_paints += image.bytes();
                    this.sleeve_shadow.image = Some(image);
                    cx.notify();
                }
            });
        }));
        None
    }
}

// Same square rounded-rectangle approximation as GPUI's Metal shader.
// At equal width and height the aspect correction vanishes.
fn erf(x: f32) -> f32 {
    let x = x.clamp(-10.0, 10.0) * std::f32::consts::FRAC_2_SQRT_PI;
    let xx = x * x;
    let v = x + (0.24295 + (0.03395 + 0.0104 * xx) * xx) * x * xx;
    v / (1.0 + v * v).sqrt()
}

fn shadow(side: f32, r: f32, sigma: f32, offset: f32) -> impl Fn(f32, f32) -> f32 {
    let s = sigma * std::f32::consts::SQRT_2;
    let half = side * 0.5;
    let r0 = (r * r + 1.15 * 1.15 * s * s).sqrt().min(half);
    let r1 = (r * r + 4.0 * s * s).sqrt().min(half);
    let exponent = 2.0 * r1 / r0;
    let scale = 0.5 * erf((side - 0.5 * r) / s);
    move |x, y| {
        let (x, y) = (x.abs(), (y - offset).abs());
        if x.max(y) > half + 3.0 * sigma {
            return 0.0;
        }
        let (u, v) = (x - half + r1, y - half + r1);
        let d = if u > 0.0 && v > 0.0 {
            (u.powf(exponent) + v.powf(exponent)).powf(exponent.recip()) - r1
        } else {
            x.max(y) - half
        };
        scale * (erf((side + d) / s) - erf(d / s))
    }
}

// Spread -9 plus three sigmas of 17. The smaller shadow fits inside.
pub(super) const MARGIN: f32 = 42.0;
pub(super) const DROP: f32 = 18.0;

fn bake(side: f32, radius: f32) -> RgbaImage {
    let broad = shadow(side - 18.0, radius, 17.0, DROP);
    let close = shadow(side, radius, 4.0, 3.0);
    // At least four samples per sigma even on the sharper of the two.
    let extent = side + 2.0 * MARGIN;
    let n = extent.ceil() as u32;
    let at = |i| ((i as f32 + 0.5) / n as f32 - 0.5) * extent;
    RgbaImage::from_fn(n, n, |x, y| {
        let (x, y) = (at(x), at(y) + DROP);
        let a = broad(x, y) * (96.0 / 255.0);
        let b = close(x, y) * (34.0 / 255.0);
        let alpha = b + a * (1.0 - b);
        let k = a * (1.0 - b) / alpha.max(1e-8);
        Rgba([(6.0 * k).round() as u8, (4.0 * k).round() as u8,
              (24.0 * k).round() as u8, (255.0 * alpha).round() as u8])
    })
}

#[test]
fn shadow_is_symmetric_and_fades_away_from_the_cover() {
    let image = bake(256.0, 12.0);
    assert_eq!(image.dimensions(), (340, 340));
    for (x, y, p) in image.enumerate_pixels() {
        assert!(p[3].abs_diff(image.get_pixel(339 - x, y)[3]) <= 1);
    }
    assert!(image.get_pixel(170, 315)[3] > image.get_pixel(170, 334)[3]);
    assert!(image.get_pixel(170, 339)[3] <= 1);
    assert_eq!(image.get_pixel(0, 0)[3], 0);
}
