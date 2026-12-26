//! The colours a cover gives its sky and its water: the approved `palette.js`, in linear light.

use std::array::from_fn;
use std::f64::consts::{PI, TAU};

use crate::colour::{self, Lab, encode, has_hue, mix};

const HUES: usize = 36;
/// The hue of a cover that has none, in radians.
const COOL: f64 = 4.2;

/// Linear light, at least 0; a colour may be over 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Day {
    /// 0 by day, 1 at night.
    pub night: f32,
    pub zenith: [f32; 3],
    pub horizon: [f32; 3],
    /// The horizon as the light sinks.
    pub late: [f32; 3],
    pub sun: [f32; 3],
    pub deep: [f32; 3],
    /// Under the bar. Encoded sRGB.
    pub shade: [f32; 3],
}

impl Day {
    /// From the small copy of a cover.
    pub fn read(grid: &[Lab]) -> Self {
        let count = grid.len().max(1) as f64;
        let mut vivid = [0.0; HUES];
        let mut area = [0.0; HUES];
        let mut bright = 0.0;
        // Chroma and hue of the points that have one.
        let mut hued = Vec::with_capacity(grid.len());
        for point in grid {
            let [light, a, b] = point.map(f64::from);
            bright += light / count;
            let (chroma, hue) = (a.hypot(b), b.atan2(a));
            if !has_hue(light, chroma) {
                continue;
            }
            let bin = ((hue / TAU + 1.0) % 1.0 * HUES as f64) as usize % HUES;
            vivid[bin] += (chroma - 0.035).max(0.0).powf(1.6) * if light > 0.2 { 1.0 } else { 0.2 };
            area[bin] += chroma / (light + 0.08);
            hued.push((chroma, hue));
        }

        let (vivid, area) = (soft(&vivid), soft(&area));
        let (lead, body) = (most(&vivid), most(&area));
        let colourful = unit(vivid[lead] / 6.0);
        let tinted = unit(area[body] / count / 0.13);
        let body = if area[body] > 0.0 { angle(body) } else { COOL };
        let sun_hue = if colourful > 0.1 { angle(lead) } else { body };

        // The upper sky takes the cover's other colour, when it has one: the further round the
        // wheel, the better.
        let others: [f64; HUES] = from_fn(|i| {
            let far = apart(angle(i), sun_hue);
            let cool = (angle(i) - 4.4).cos().max(0.0);
            if far > 0.9 {
                vivid[i] * (0.2 + far * 0.5) * (0.25 + 3.0 * cool)
            } else {
                0.0
            }
        });
        let other = most(&others);
        let second = unit(others[other] / (vivid[lead] + 0.01) * 4.0) * unit(vivid[lead] / 2.0);
        let sky_hue = if second > 0.3 {
            angle(other)
        } else if colourful > 0.1 && tinted < 0.3 {
            COOL
        } else if colourful > 0.1 && apart(body, sun_hue) < 0.5 {
            sun_hue - 0.6
        } else {
            body
        };

        let (mut chroma, mut weight) = (0.0, 0.0);
        for (c, hue) in hued {
            if apart(hue, sun_hue) < 0.4 {
                chroma += c * c * c;
                weight += c * c;
            }
        }
        let sun_chroma = if weight > 0.0 {
            f64::min(0.17, chroma / weight)
        } else {
            0.02
        };

        let day = unit((bright - 0.2) / 0.62);
        let night = 1.0 - unit(day * 3.2);
        let sky = lerp(
            0.034,
            lerp(0.05, 0.085, tinted),
            f64::max(second * 0.8, tinted),
        );
        let low = if colourful <= 0.1 {
            body
        } else if tinted < 0.5 {
            4.3
        } else {
            sun_hue
        };
        // A grey cover keeps grey air; only its light is coloured.
        let air = lerp(0.020, f64::max(0.05, sun_chroma * 0.72), tinted);
        let late_hue = if second > 0.3 && tinted >= 0.5 {
            low + 0.42 * (sky_hue - low).sin()
        } else {
            low - 0.35
        };
        let shade = linear(lerp(0.2, 0.3, day), sky * 0.7, sky_hue);

        Self {
            night: night as f32,
            zenith: colour_of(lerp(0.185, 0.43, day.powf(1.3)), sky, sky_hue),
            horizon: colour_of(lerp(0.35, 0.73, day), air, low),
            late: colour_of(
                lerp(0.3, 0.6, day),
                lerp(0.03, air * 1.15, tinted),
                late_hue,
            ),
            sun: colour_of(
                lerp(0.86, 0.82, day),
                if colourful > 0.1 {
                    sun_chroma.max(0.06)
                } else {
                    0.02
                },
                sun_hue,
            ),
            deep: colour_of(lerp(0.13, 0.2, day), sky * 0.8, sky_hue),
            shade: shade.map(|v| encode(v.clamp(0.0, 1.0)) * 0.696),
        }
    }

    pub fn mix(&self, to: &Self, t: f32) -> Self {
        let three = |a: [f32; 3], b: [f32; 3]| from_fn(|i| mix(a[i], b[i], t));
        Self {
            night: mix(self.night, to.night, t),
            zenith: three(self.zenith, to.zenith),
            horizon: three(self.horizon, to.horizon),
            late: three(self.late, to.late),
            sun: three(self.sun, to.sun),
            deep: three(self.deep, to.deep),
            shade: three(self.shade, to.shade),
        }
    }
}

/// OKLCH to linear sRGB, not clamped.
fn linear(light: f64, chroma: f64, hue: f64) -> [f32; 3] {
    colour::linear([
        light as f32,
        (chroma * hue.cos()) as f32,
        (chroma * hue.sin()) as f32,
    ])
}

fn colour_of(light: f64, chroma: f64, hue: f64) -> [f32; 3] {
    linear(light, chroma, hue).map(|v| v.max(0.0))
}

/// Each hue with a share of the two on either side.
fn soft(row: &[f64; HUES]) -> [f64; HUES] {
    let at = |i: usize| row[i % HUES];
    from_fn(|i| at(i) + 0.7 * (at(i + 1) + at(i + HUES - 1)) + 0.3 * (at(i + 2) + at(i + HUES - 2)))
}

/// The first of the largest.
fn most(row: &[f64; HUES]) -> usize {
    (1..HUES).fold(0, |best, i| if row[i] > row[best] { i } else { best })
}

fn angle(bin: usize) -> f64 {
    (bin as f64 + 0.5) / HUES as f64 * TAU
}

/// Between two hues, 0 to pi.
fn apart(a: f64, b: f64) -> f64 {
    let d = (a - b).rem_euclid(TAU);
    if d > PI { TAU - d } else { d }
}

fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

fn unit(v: f64) -> f64 {
    v.clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cover::GRID;

    fn grid(of: impl Fn(usize, usize) -> [u8; 3]) -> Vec<Lab> {
        (0..GRID * GRID)
            .map(|i| colour::lab(of(i % GRID, i / GRID)))
            .collect()
    }

    fn plain(rgb: [u8; 3]) -> Day {
        Day::read(&grid(|_, _| rgb))
    }

    fn near(got: [f32; 3], want: [f32; 3], within: f32) {
        let off = got.iter().zip(want).any(|(g, w)| (g - w).abs() > within);
        assert!(!off, "{got:?} is not {want:?}");
    }

    #[test]
    fn a_red_and_blue_cover() {
        let day = Day::read(&grid(
            |x, _| if x < 36 { [190, 40, 30] } else { [30, 60, 170] },
        ));
        assert!(day.night.abs() < 0.001, "{}", day.night);
        near(day.zenith, [0.00665, 0.01858, 0.0838], 0.001);
        near(day.horizon, [0.38817, 0.07111, 0.0626], 0.001);
        near(day.late, [0.27035, 0.01975, 0.0685], 0.001);
        near(day.sun, [1.41594, 0.32452, 0.28508], 0.001);
        near(day.deep, [0.00069, 0.00304, 0.02375], 0.001);
    }

    #[test]
    fn a_dark_cover_with_a_lamp() {
        let day = Day::read(&grid(|x, y| match (y < 30, x < 24) {
            (true, _) => [18, 24, 40],
            (false, true) => [230, 140, 40],
            (false, false) => [60, 50, 60],
        }));
        assert!((day.night - 0.33219).abs() < 0.001, "{}", day.night);
        near(day.zenith, [0.00422, 0.00942, 0.03225], 0.001);
        near(day.horizon, [0.14264, 0.06343, 0.01757], 0.001);
        near(day.sun, [1.17431, 0.47802, 0.09582], 0.001);
    }

    #[test]
    fn grey_covers_have_one_cool_hue() {
        let grey = plain([128; 3]);
        near(grey.zenith, [0.0173, 0.03706, 0.05712], 0.001);
        near(grey.horizon, [0.17642, 0.21806, 0.25328], 0.001);
        near(plain([255; 3]).horizon, [0.33722, 0.40018, 0.45257], 0.001);
        let black = plain([0; 3]);
        assert!((black.night - 1.0).abs() < 0.001, "{}", black.night);
        near(black.deep, [0.00018, 0.00251, 0.00558], 0.001);

        // Each channel off by one, point by point, as a scanned grey is.
        for middle in [1, 8, 30, 60, 128, 254] {
            let grey = plain([middle; 3]);
            let off = |n: usize| middle - 1 + (n % 3) as u8;
            let noisy = Day::read(&grid(|x, y| {
                let i = y * GRID + x;
                [off(i), off(i / 3), off(i / 9)]
            }));
            near(noisy.zenith, grey.zenith, 0.002);
            near(noisy.horizon, grey.horizon, 0.002);
            near(noisy.sun, grey.sun, 0.002);
        }
    }

    #[test]
    fn only_a_colour_has_a_hue() {
        let hued = |rgb: [u8; 3]| {
            let [light, a, b] = colour::lab(rgb).map(f64::from);
            has_hue(light, a.hypot(b))
        };
        for level in 0..=253 {
            for which in 0..8 {
                for step in [1, 2] {
                    let rgb = from_fn(|i| level + (which >> i & 1) * step);
                    assert!(!hued(rgb), "{rgb:?}");
                }
            }
        }
        for rgb in [
            [8, 8, 14],
            [10, 14, 30],
            [20, 10, 10],
            [30, 26, 24],
            [250, 248, 244],
        ] {
            assert!(hued(rgb), "{rgb:?}");
        }
    }
}
