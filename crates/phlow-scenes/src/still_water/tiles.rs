//! Clouds, wind and grain: the three patterns that everything in the picture is read from. They
//! are the approved ones, made with the same dice.

use std::f64::consts::PI;

use phlow_live::wgpu::TextureFormat;

use crate::kit::{Levels, Rows, Store};

/// Points on each side of the clouds and the wind.
const SIDE: usize = 256;
/// Points on each side of the grain.
const GRAIN: usize = 128;
/// Waves that make up the wind.
const WAVES: usize = 34;

struct Dice(u64);

impl Dice {
    /// Over 0 and under 1.
    fn next(&mut self) -> f64 {
        self.0 = self.0 * 16_807 % 2_147_483_647;
        self.0 as f64 / 2_147_483_647.0
    }
}

/// Clouds, wind, grain.
pub(super) fn tiles() -> [Levels; 3] {
    let mut dice = Dice(7);
    // One after the other: each goes on with the dice of the one before.
    let clouds = clouds(&mut dice);
    let mut slopes = Rows::new([SIDE as u32; 2], 4, Store::Half, true);
    wind(&mut dice, |row| slopes.push(row));
    let grain = (0..GRAIN * GRAIN * 4)
        .map(|_| (dice.next() * 256.0) as u8)
        .collect();
    let bytes = |side: usize, format, bytes| Levels {
        size: [side as u32; 2],
        format,
        levels: vec![bytes],
    };
    [
        bytes(SIDE, TextureFormat::R8Unorm, clouds),
        slopes.finish(),
        bytes(GRAIN, TextureFormat::Rgba8Unorm, grain),
    ]
}

/// Five layers of soft noise that repeat.
fn clouds(dice: &mut Dice) -> Vec<u8> {
    let mut sums = vec![0.0f64; SIDE * SIDE];
    let mut much = 1.0;
    for cells in [4, 8, 16, 32, 64] {
        let grid: Vec<f64> = (0..cells * cells).map(|_| dice.next()).collect();
        // The cell, the next one, and how far between them.
        let place = |i: usize| {
            let at = i as f64 / SIDE as f64 * cells as f64;
            let t = at.fract();
            let cell = at as usize;
            (cell, (cell + 1) % cells, t * t * (3.0 - 2.0 * t))
        };
        for (i, sum) in sums.iter_mut().enumerate() {
            let ((x, right, s), (y, below, t)) = (place(i % SIDE), place(i / SIDE));
            let row = |y: usize| grid[y * cells + x] * (1.0 - s) + grid[y * cells + right] * s;
            *sum += much * (row(y) * (1.0 - t) + row(below) * t);
        }
        much *= 0.55;
    }
    let low = sums.iter().copied().fold(f64::INFINITY, f64::min);
    let high = sums.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let byte = |sum: &f64| ((sum - low) / (high - low) * 255.0) as u8;
    sums.iter().map(byte).collect()
}

/// The slopes of the water across and along, and its height, around .5. `each` gets row by row.
// The approved waves turn by these rounded numbers.
#[allow(clippy::approx_constant)]
fn wind(dice: &mut Dice, mut each: impl FnMut(&[f32])) {
    struct Wave {
        across: f64,
        along: f64,
        phase: f64,
        size: f64,
    }
    // Halves go up, as in the approved version.
    let round = |v: f64| (v + 0.5).floor();
    let waves: [Wave; WAVES] = std::array::from_fn(|_| {
        let k = 2.0 + dice.next().powf(1.6) * 15.0;
        let angle = PI / 2.0 + (dice.next() - 0.5) * 2.3;
        let along = round(k * angle.sin());
        Wave {
            across: round(k * angle.cos()),
            along: if along == 0.0 { 1.0 } else { along },
            phase: dice.next() * 6.283,
            size: 1.0 / (1.0 + k * 0.16),
        }
    });
    let point = |x: usize, y: usize| {
        let (x, y) = (x as f64, y as f64);
        let mut sums = [0.0; 3];
        for wave in &waves {
            let turn = (wave.across * x + wave.along * y) / SIDE as f64 * 6.2832 + wave.phase;
            let (sin, cos) = turn.sin_cos();
            let slope = cos * wave.size / wave.across.hypot(wave.along);
            sums[0] += slope * wave.across;
            sums[1] += slope * wave.along;
            sums[2] += sin * wave.size;
        }
        let [across, along, height] = sums.map(|v| (0.5 + v * 0.102) as f32);
        [across, along, height, 1.0]
    };
    let mut row = vec![0.0; SIDE * 4];
    for y in 0..SIDE {
        for (x, to) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            *to = point(x, y);
        }
        each(&row);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kit::half;

    #[test]
    fn the_tiles_are_the_approved_ones() {
        let [clouds, wind, grain] = tiles();
        assert_eq!(clouds.levels.len(), 1);
        for ([x, y], want) in [
            ([0, 0], 67u8),
            ([17, 3], 52),
            ([100, 200], 117),
            ([255, 255], 67),
        ] {
            let got = clouds.levels[0][y * SIDE + x];
            assert!(got.abs_diff(want) <= 1, "clouds at {x}, {y}: {got}");
        }

        assert_eq!(wind.levels.len(), 9);
        let mut dice = Dice(7);
        super::clouds(&mut dice);
        let mut values = Vec::new();
        super::wind(&mut dice, |row| values.extend_from_slice(row));
        for ([x, y], want) in [
            ([0, 0], [0.3476, 0.6789, 0.4599]),
            ([17, 3], [0.3755, 1.0698, 0.4964]),
            ([100, 200], [0.3763, 0.7034, 0.4347]),
            ([255, 255], [0.3295, 0.6499, 0.4802]),
        ] {
            let at = (y * SIDE + x) * 4;
            let got = &values[at..at + 4];
            let near = got.iter().zip(want).all(|(g, w)| (g - w).abs() <= 0.001);
            assert!(near, "wind at {x}, {y}: {got:?}");
            assert_eq!(
                wind.levels[0][at * 2..at * 2 + 2],
                half(got[0]).to_le_bytes()
            );
        }

        assert_eq!(grain.levels[0][..8], [236, 39, 212, 246, 177, 9, 222, 103]);
    }
}
