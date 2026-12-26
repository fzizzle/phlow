//! The colours of a cover, and the paint they become. In `f64`, so that close decisions fall
//! as in the reference.

use std::f64::consts::FRAC_PI_2;

use crate::colour::{Lab, has_hue};
use crate::cover::GRID;

pub(crate) type Lab64 = [f64; 3];

#[derive(Clone, Copy, Debug)]
pub(crate) struct Colour {
    pub lab: Lab64,
    pub share: f64,
    pub chroma: f64,
}

pub(crate) struct Palette {
    pub grid: Vec<Lab64>,
    /// The largest share first.
    pub colours: Vec<Colour>,
    /// The most colourful of them.
    pub accent: usize,
    pub mean: Lab64,
}

pub(crate) fn clamp(v: f64) -> f64 {
    v.clamp(0.0, 1.0)
}

pub(crate) fn mix(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

pub(crate) fn blend(a: Lab64, b: Lab64, t: f64) -> Lab64 {
    [0, 1, 2].map(|i| mix(a[i], b[i], t))
}

fn apart(p: Lab64, q: Lab64) -> f64 {
    (p[0] - q[0]).powi(2) + 2.2 * ((p[1] - q[1]).powi(2) + (p[2] - q[2]).powi(2))
}

impl Palette {
    /// `grid` has `GRID * GRID` colours.
    pub fn read(grid: &[Lab]) -> Self {
        debug_assert_eq!(grid.len(), GRID * GRID);
        // Noise in black has no hue, and must not give the wall one.
        let point = |p: &Lab| {
            let [light, a, b] = p.map(f64::from);
            let hue = f64::from(has_hue(light, a.hypot(b)));
            [light, a * hue, b * hue]
        };
        let grid: Vec<Lab64> = grid.iter().map(point).collect();
        let count = grid.len() as f64;
        let mean = grid
            .iter()
            .fold([0.0; 3], |s, p| [0, 1, 2].map(|i| s[i] + p[i] / count));

        let mut mids = vec![mean];
        while mids.len() < 8 {
            let (mut far, mut best) = (mean, -1.0);
            for &p in &grid {
                let q = mids
                    .iter()
                    .map(|&m| apart(m, p))
                    .fold(f64::INFINITY, f64::min);
                if q > best {
                    (far, best) = (p, q);
                }
            }
            mids.push(far);
        }
        let mut shares = [0.0; 8];
        for _ in 0..12 {
            let mut sums = [[0.0; 4]; 8];
            for &p in &grid {
                let (mut near, mut best) = (0, f64::INFINITY);
                for (i, &m) in mids.iter().enumerate() {
                    let q = apart(m, p);
                    if q < best {
                        (near, best) = (i, q);
                    }
                }
                let sum = &mut sums[near];
                *sum = [sum[0] + p[0], sum[1] + p[1], sum[2] + p[2], sum[3] + 1.0];
            }
            for (i, sum) in sums.iter().enumerate() {
                if sum[3] > 0.0 {
                    mids[i] = [sum[0] / sum[3], sum[1] / sum[3], sum[2] / sum[3]];
                }
                shares[i] = sum[3] / count;
            }
        }

        let mut colours: Vec<Colour> = mids
            .iter()
            .zip(shares)
            .filter(|(_, share)| *share > 0.004)
            .map(|(&lab, share)| Colour {
                lab,
                share,
                chroma: lab[1].hypot(lab[2]),
            })
            .collect();
        colours.sort_by(|a, b| b.share.total_cmp(&a.share));
        let (mut accent, mut best) = (0, -1.0);
        for (i, c) in colours.iter().enumerate() {
            let strength = c.chroma * if c.share > 0.008 { 1.0 } else { 0.5 };
            if strength > best {
                (accent, best) = (i, strength);
            }
        }
        Self {
            grid,
            colours,
            accent,
            mean,
        }
    }

    /// A colour as paint. The light in the room is low, so that the sleeve stays the brightest
    /// thing. Yellow turns to ochre, never to olive. Grey takes a breath of the accent.
    pub fn pigment(&self, of: Lab64) -> Lab64 {
        let [light, mut a, mut b] = of;
        let accent = &self.colours[self.accent];
        // Without any hue the grey is a warm one, but not in black.
        let own = if accent.lab[0] > 0.33 && !has_hue(accent.lab[0], accent.chroma) {
            FRAC_PI_2
        } else {
            accent.lab[2].atan2(accent.lab[1])
        };
        let room = own + 0.5 * (-((own - 0.75) / 0.5).powi(2)).exp();
        let lean = if accent.chroma > 0.03 { 0.013 } else { 0.006 };
        let grey = 1.0 - clamp(a.hypot(b) / 0.05);
        a += room.cos() * lean * grey;
        b += room.sin() * lean * grey;
        let (mut c, mut h) = (a.hypot(b), b.atan2(a));
        let mut l = 0.17 + 0.47 * light.max(0.0).powf(1.15);
        let yellow = (-((h - 1.8) / 0.42).powi(2)).exp() * clamp(c / 0.1);
        l += 0.06 * yellow;
        h -= 0.16 * yellow;
        c = (c * 1.02).min(0.16) * mix(0.94, 1.0, l);
        [l, h.cos() * c, h.sin() * c]
    }

    /// The cover's colour at a place from 0 to 1.
    pub fn at(&self, x: f64, y: f64) -> Lab64 {
        let cell = |v: f64| ((v * GRID as f64).floor().max(0.0) as usize).min(GRID - 1);
        self.grid[cell(y) * GRID + cell(x)]
    }
}

/// Encoded sRGB, brought into its range by giving up chroma.
pub(crate) fn rgb([light, a, b]: Lab64) -> [f32; 3] {
    let mut k = 1.0;
    loop {
        let l = (light + 0.3963377774 * a * k + 0.2158037573 * b * k).powi(3);
        let m = (light - 0.1055613458 * a * k - 0.0638541728 * b * k).powi(3);
        let s = (light - 0.0894841775 * a * k - 1.291485548 * b * k).powi(3);
        let c = [
            4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
            -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
            -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s,
        ];
        if k <= 0.05 || c.iter().all(|v| (-0.002..1.002).contains(v)) {
            return c.map(|v| {
                let v = clamp(v);
                (if v <= 0.0031308 {
                    12.92 * v
                } else {
                    1.055 * v.powf(1.0 / 2.4) - 0.055
                }) as f32
            });
        }
        k -= 0.08;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::colour::lab;

    fn cover(parts: &[([u8; 3], usize)]) -> Palette {
        let mut grid = Vec::new();
        for &(tone, cells) in parts {
            grid.extend(std::iter::repeat_n(lab(tone), cells));
        }
        grid.resize(GRID * GRID, *grid.last().unwrap());
        Palette::read(&grid)
    }

    #[test]
    fn a_cover_gives_its_colours() {
        let all = GRID * GRID;
        let (red, blue) = (all * 6 / 10, all * 3 / 10);
        let palette = cover(&[
            ([200, 40, 30], red),
            ([40, 60, 160], blue),
            ([240, 220, 40], all - red - blue),
        ]);
        let shares: Vec<f64> = palette.colours.iter().map(|c| c.share).collect();
        assert_eq!(shares.len(), 3, "{shares:?}");
        for (got, want) in shares.iter().zip([0.6, 0.3, 0.1]) {
            assert!((got - want).abs() < 0.001, "{shares:?}");
        }
        let most = palette.colours.iter().map(|c| c.chroma).fold(0.0, f64::max);
        assert_eq!(palette.colours[palette.accent].chroma, most);

        assert_eq!(cover(&[([128; 3], all)]).colours.len(), 1);
    }

    #[test]
    fn black_with_noise_is_black() {
        let all = GRID * GRID;
        let noise: Vec<_> = (0..all)
            .map(|i| lab([i * 7 % 3, i * 5 % 11 % 3, i * 13 % 17 % 3].map(|v| v as u8)))
            .collect();
        let chroma = |palette: &Palette| {
            let paint = palette.pigment(palette.mean);
            paint[1].hypot(paint[2])
        };
        let (noise, black) = (Palette::read(&noise), cover(&[([0; 3], all)]));
        assert_eq!(noise.colours[noise.accent].chroma, 0.0);
        assert!((chroma(&noise) - chroma(&black)).abs() < 1e-4);
        for tone in [[10, 14, 30], [20, 10, 10]] {
            let palette = cover(&[(tone, all)]);
            let ([_, a, b], [_, x, y]) = (lab(tone).map(f64::from), palette.mean);
            assert!((a - x).hypot(b - y) < 1e-6 && a.hypot(b) > 0.01, "{tone:?}");
        }
    }

    #[test]
    fn grey_is_warm() {
        for tone in [128, 255] {
            let palette = cover(&[([tone; 3], GRID * GRID)]);
            let [_, a, b] = palette.pigment(palette.mean);
            assert!(b > 0.005 && a.abs() < 0.1 * b, "{tone}: {a} {b}");
        }
        // Black paint is that of the approved version.
        let black = cover(&[([0; 3], GRID * GRID)]);
        let paint = black.pigment(black.mean);
        for (got, want) in paint.into_iter().zip([0.17, 0.0058072, 0.0003063]) {
            assert!((got - want).abs() < 1e-6, "{paint:?}");
        }
    }

    #[test]
    fn pigments_keep_their_name() {
        let all = GRID * GRID;
        let palette = cover(&[([200, 40, 30], all / 2), ([128; 3], all / 2)]);
        let paint = |tone| palette.pigment(lab(tone).map(f64::from));
        for tone in [[255; 3], [0; 3], [128; 3], [255, 255, 0], [0, 0, 255]] {
            let [l, a, b] = paint(tone);
            assert!((0.17..=0.70).contains(&l), "{tone:?}: {l}");
            assert!(a.hypot(b) <= 0.16, "{tone:?}");
        }
        let hue = |p: Lab64| p[2].atan2(p[1]);
        let yellow = lab([255, 255, 0]).map(f64::from);
        assert!(hue(paint([255, 255, 0])) < hue(yellow) - 0.05);
        let grey = paint([128; 3]);
        assert!(grey[1].hypot(grey[2]) >= 0.012);
    }
}
