//! The two copies of a cover that the scenes read.

use crate::colour::{Lab, lab};
use crate::kit::{Levels, Rows, Store};

/// Points on each side of [`Cover::grid`].
pub const GRID: usize = 48;

/// The longer side of [`Cover::picture`] at most.
const LONGEST: u32 = 512;

pub struct Cover {
    /// Width over height.
    pub ratio: f32,
    /// `GRID * GRID` colours, by rows.
    pub grid: Vec<Lab>,
    pub picture: Option<Levels>,
    pub missing: bool,
}

impl Cover {
    /// Averages areas of the encoded colours, without their alpha. `None`: it is empty, or the
    /// bytes do not fit the size.
    pub fn read(rgba: &[u8], size: [u32; 2], picture: bool) -> Option<Self> {
        let [w, h] = size.map(|side| side as usize);
        if w == 0 || h == 0 || w.checked_mul(h)?.checked_mul(4)? != rgba.len() {
            return None;
        }
        let mut grid = Vec::with_capacity(GRID * GRID);
        reduce(rgba, [w, h], [GRID; 2], |row| {
            grid.extend(row.iter().map(|rgb| lab(rgb.map(|v| v.round() as u8))));
        });
        let picture = picture.then(|| {
            let shrink = (f64::from(LONGEST) / f64::from(size[0].max(size[1]))).min(1.0);
            let small = size.map(|side| ((f64::from(side) * shrink).round() as u32).max(1));
            // In whole it would be many megabytes of floats, on whichever thread reads it, and
            // the threads keep much of what they once had.
            let mut rows = Rows::new(small, 4, Store::Byte, true);
            let mut line = vec![1.0; small[0] as usize * 4];
            reduce(rgba, [w, h], small.map(|side| side as usize), |row| {
                for (to, rgb) in line.as_chunks_mut::<4>().0.iter_mut().zip(row) {
                    for (to, v) in to.iter_mut().zip(rgb) {
                        *to = v / 255.0;
                    }
                }
                rows.push(&line);
            });
            rows.finish()
        });
        Some(Self {
            ratio: size[0] as f32 / size[1] as f32,
            grid,
            picture,
            missing: false,
        })
    }

    /// For a record without a cover.
    pub fn plain(tone: [u8; 3]) -> Self {
        let [r, g, b] = tone.map(|v| f32::from(v) / 255.0);
        Self {
            ratio: 1.0,
            grid: vec![lab(tone); GRID * GRID],
            picture: Some(Levels::new([1, 1], 4, &[r, g, b, 1.0], Store::Byte, true)),
            missing: true,
        }
    }
}

/// The mean colour of the area that each new pixel covers, 0 to 255. `each` gets row by row.
fn reduce(
    rgba: &[u8],
    [w, h]: [usize; 2],
    [to_w, to_h]: [usize; 2],
    mut each: impl FnMut(&[[f32; 3]]),
) {
    let (columns, rows) = (shares(w, to_w), shares(h, to_h));
    let mut out = vec![[0.0; 3]; to_w];
    // A row can lie in two new ones, and is made narrow only once.
    let mut narrow = vec![[0.0f32; 3]; to_w];
    let mut made = None;
    for (first, weights) in &rows {
        out.fill([0.0; 3]);
        for (y, &weight) in (*first..).zip(weights) {
            if made != Some(y) {
                let row = &rgba[y * w * 4..][..w * 4];
                for ((first, weights), sum) in columns.iter().zip(&mut narrow) {
                    *sum = [0.0; 3];
                    for (pixel, weight) in row[first * 4..].as_chunks::<4>().0.iter().zip(weights) {
                        for (sum, &value) in sum.iter_mut().zip(pixel) {
                            *sum += f32::from(value) * weight;
                        }
                    }
                }
                made = Some(y);
            }
            for (out, narrow) in out.iter_mut().zip(&narrow) {
                for (out, value) in out.iter_mut().zip(narrow) {
                    *out += value * weight;
                }
            }
        }
        each(&out);
    }
}

/// For each of `to` equal parts of a line of `from` pixels: the first pixel in it, and what share
/// of the part this one and the next ones have.
pub(crate) fn shares(from: usize, to: usize) -> Vec<(usize, Vec<f32>)> {
    // In whole numbers: a pixel is `to` long and a part `from`.
    let part = |i: usize| {
        let (start, end) = (i * from, (i + 1) * from);
        let pixels = start / to..end.div_ceil(to);
        let share = |x: usize| (end.min((x + 1) * to) - start.max(x * to)) as f32 / from as f32;
        (pixels.start, pixels.map(share).collect())
    };
    (0..to).map(part).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board(w: u32, h: u32) -> Vec<u8> {
        (0..h)
            .flat_map(|y| {
                (0..w).flat_map(move |x| [[0, 0, 0, 255], [255; 4]][((x + y) % 2) as usize])
            })
            .collect()
    }

    #[test]
    fn a_cover_is_averaged() {
        let cover = Cover::read(&board(960, 480), [960, 480], true).unwrap();
        assert_eq!(cover.ratio, 2.0);
        assert_eq!(cover.grid.len(), GRID * GRID);
        assert!(!cover.missing);
        let grey = [lab([127; 3])[0], lab([128; 3])[0]];
        assert!(cover.grid.iter().all(|cell| grey.contains(&cell[0])));
        let picture = cover.picture.unwrap();
        assert_eq!(picture.size, [512, 256]);
        assert_eq!(picture.levels.len(), 10);
        assert_eq!(picture.levels[0].len(), 512 * 256 * 4);
        assert_eq!(picture.levels[9].len(), 4);
        assert!((127..=128).contains(&picture.levels[9][0]));
    }

    #[test]
    fn colours_stay_where_they_are() {
        // Red on the left, blue on the right, a green foot.
        let pixel = |x: u32, y: u32| {
            if y >= 150 {
                [0, 255, 0, 255]
            } else if x < 100 {
                [255, 0, 0, 255]
            } else {
                [0, 0, 255, 255]
            }
        };
        let rgba: Vec<u8> = (0..200)
            .flat_map(|y| (0..200).flat_map(move |x| pixel(x, y)))
            .collect();
        let cover = Cover::read(&rgba, [200, 200], true).unwrap();
        assert_eq!(cover.grid[0], lab([255, 0, 0]));
        assert_eq!(cover.grid[GRID - 1], lab([0, 0, 255]));
        assert_eq!(cover.grid[GRID * GRID - 1], lab([0, 255, 0]));
        assert_eq!(cover.picture.unwrap().levels[0], rgba);
    }

    #[test]
    fn odd_covers() {
        for (size, small) in [
            ([1, 1], [1, 1]),
            ([3000, 10], [512, 2]),
            ([64, 64], [64, 64]),
        ] {
            let rgba = board(size[0], size[1]);
            let cover = Cover::read(&rgba, size, true).unwrap();
            assert_eq!(cover.ratio, size[0] as f32 / size[1] as f32);
            assert_eq!(cover.grid.len(), GRID * GRID);
            assert!(cover.grid.iter().flatten().all(|v| v.is_finite()));
            assert_eq!(cover.picture.unwrap().size, small);
            let cover = Cover::read(&rgba, size, false).unwrap();
            assert_eq!(cover.grid.len(), GRID * GRID);
            assert!(cover.picture.is_none());
            assert!(Cover::read(&rgba[1..], size, true).is_none());
        }
        assert!(Cover::read(&[], [0, 0], true).is_none());
        let plain = Cover::plain([40, 90, 160]);
        assert!(plain.missing);
        assert_eq!(plain.grid, vec![lab([40, 90, 160]); GRID * GRID]);
        assert_eq!(plain.picture.unwrap().levels, [[40, 90, 160, 255]]);
    }
}
