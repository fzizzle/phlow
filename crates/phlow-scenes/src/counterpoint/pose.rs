//! The sums of a song, and where everything is at a second. The same second gives the same place,
//! whatever was shown before.

use std::f64::consts::{PI, TAU};

use phlow_audio::{ROWS_PER_SECOND, Row, SongRows};

/// In the order of the approved page.
const BANDS: [Row; 8] = [
    Row::Sub,
    Row::Bass,
    Row::LowMid,
    Row::Mid,
    Row::Presence,
    Row::Air,
    Row::Width,
    Row::Loudness,
];
/// Rows in one key: two seconds.
const KEY: usize = 120;

/// What is added up once from a whole song.
pub(crate) struct Sums {
    /// How loud the song is as a whole.
    drive: f64,
    /// The energy of the bands up to each row, as three ways that the sheets have gone.
    turns: Vec<[f32; 3]>,
    /// The means of the bands over two seconds each.
    keys: Vec<[f64; 8]>,
}

impl Sums {
    /// `None` without a single row.
    pub fn new(rows: &SongRows) -> Option<Self> {
        let frames = rows.frames();
        if frames == 0 {
            return None;
        }
        let bands = BANDS.map(|row| rows.row(row));
        // The bands are relative to the loudest of their song. The level anchors them, so that a
        // soft recording has a range of its own without competing with loud ones.
        let levels = bands[7].iter().step_by(6);
        let count = levels.len() as f64;
        let sum: f64 = levels.map(|&v| f64::from(v)).sum();
        let drive = ((sum / (255.0 * count) - 0.55) * 4.7).clamp(0.06, 1.0);
        // The energy becomes a way, with a little look-ahead: a strong attack moves the print
        // farther, without flashing it on and off.
        let mut phase = [0.0; 3];
        let turns = (0..frames)
            .map(|i| {
                let [sub, bass, low_mid, mid, presence, air, _, loudness] =
                    bands.map(|row| f64::from(row[i]));
                let gain = (loudness / 212.0).powi(6).min(1.65);
                let pace = (0.00042 + 0.0047 * drive) * (0.105 + 1.53 * gain);
                phase[0] += (0.31 + 0.92 * sub / 255.0 + 0.62 * bass / 255.0) * pace;
                phase[1] += (0.36 + 0.56 * low_mid / 255.0 + 0.53 * mid / 255.0) * pace;
                phase[2] += (0.39 + 0.65 * presence / 255.0 + 0.87 * air / 255.0) * pace;
                phase.map(|v| v as f32)
            })
            .collect();
        let keys = (0..frames)
            .step_by(KEY)
            .map(|i| {
                bands.map(|row| {
                    let part = &row[i..frames.min(i + KEY)];
                    let sum: u32 = part.iter().map(|&v| u32::from(v)).sum();
                    f64::from(sum) / (255.0 * part.len() as f64)
                })
            })
            .collect();
        Some(Self { drive, turns, keys })
    }

    /// A band at a second, on a smooth curve through the keys.
    fn smooth(&self, band: usize, second: f64) -> f64 {
        let u = (second * 0.5 - 0.5).max(0.0);
        let (k, f) = (u.floor(), u.fract());
        let key = |by: f64| self.keys[((k + by).max(0.0) as usize).min(self.keys.len() - 1)][band];
        let [a, b, c, d] = [-1.0, 0.0, 1.0, 2.0].map(key);
        b + 0.5
            * f
            * ((c - a) + f * ((2.0 * a - 5.0 * b + 4.0 * c - d) + f * (3.0 * (b - c) + d - a)))
    }

    /// The three ways at a second, softened over nine rows.
    fn phase(&self, second: f64) -> [f64; 3] {
        let end = self.turns.len() - 1;
        let x = (second * f64::from(ROWS_PER_SECOND)).min(end as f64);
        let (i, part) = (x as i64, x.fract());
        [0, 1, 2].map(|n| {
            let at = |i: i64| f64::from(self.turns[(i.max(0) as usize).min(end)][n]);
            nine(|j| {
                let (a, b) = (at(i + j), at(i + j + 1));
                a + (b - a) * part
            })
        })
    }
}

/// The mean of nine values, the middle one counting most.
fn nine(value: impl Fn(i64) -> f64) -> f64 {
    let sum: f64 = (-4..=4).map(|j| value(j) * (5 - j.abs()) as f64).sum();
    sum / 25.0
}

pub(crate) struct Heard<'a> {
    pub rows: &'a SongRows,
    pub sums: &'a Sums,
}

/// Everything the drawing needs that follows from the song.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Pose {
    pub progress: f64,
    pub power: f64,
    pub beat: f64,
    pub air: f64,
    pub drive: f64,
    pub tone: [f64; 4],
    pub width: f64,
    pub low: f64,
    pub mid: f64,
    pub high: f64,
    pub tilt: f64,
    pub rock: f64,
    pub roll: f64,
    /// How far the pressing has turned.
    pub disc: f64,
    /// The two lights that go round on the wall: the one in the corner, and the wide one.
    pub lights: [f64; 2],
    /// The reflections on the left, the right and the middle sheet and on the pressing.
    pub sheens: [f64; 4],
}

impl Pose {
    pub fn at(heard: Option<Heard>, second: f64, length: f64, still: bool) -> Self {
        let second = if second.is_finite() {
            second.max(0.0)
        } else {
            0.0
        };
        let progress = if length > 0.0 {
            (second / length).min(1.0)
        } else {
            0.0
        };
        // A quiet, even song, for one without numbers.
        let (mut drive, mut tone, mut width) = (0.35, [0.4; 4], 0.4);
        let (mut power, mut beat, mut air) = (0.06, 0.0, 0.0);
        let mut sums = [0.0; 3];
        if let Some(Heard { rows, sums: kept }) = heard {
            drive = kept.drive;
            let smooth = |band| kept.smooth(band, second);
            tone = [
                smooth(0) + smooth(1),
                smooth(2),
                smooth(3),
                smooth(4) + smooth(5),
            ];
            width = smooth(6);
            sums = kept.phase(second);
            if !still {
                // Two-sided filters read the recording: they need no time to settle.
                let band = |row, spacing: f64| {
                    nine(|i| f64::from(rows.at(row, second + i as f64 * spacing)))
                };
                let slow = ((smooth(7) - 0.45) * 2.65).clamp(0.0, 1.0);
                let loud = ((band(Row::Loudness, 0.069) - 0.53) * 2.35).clamp(0.0, 1.0);
                let low = band(Row::Sub, 0.075) * 0.51 + band(Row::Bass, 0.072) * 0.6;
                let attack = band(Row::Onset, 0.062);
                let force = 0.15 + 0.85 * drive;
                beat = force * (0.64 * low + 0.59 * attack + 0.58 * loud);
                air = force * (0.76 * band(Row::Air, 0.071) + 0.41 * band(Row::Presence, 0.07));
                power = (0.22 + 0.78 * drive) * (0.22 * slow + 0.78 * loud);
            }
        }
        // Never wrapped: they are multiplied by numbers that are not whole.
        let [x, y, z] = [sums[0] + 1.0, 0.5 - sums[1], sums[2] - 0.9];
        let tilt = (1.31 * x).cos();
        let sheen = |page: f64| 1.91 * y + page * (x - 0.54 * z);
        Self {
            progress,
            power,
            beat,
            air,
            drive,
            tone,
            width,
            low: (1.34 * x).sin(),
            mid: (1.55 * y + 1.6).sin(),
            high: (1.43 * z + 2.7).sin(),
            tilt,
            rock: (1.41 * y + 1.6).cos(),
            roll: (1.57 * z + 2.7).cos(),
            disc: 0.49 * tilt + 1.04 * x,
            lights: [2.1 * z, 1.85 * x],
            sheens: [-1.0, 1.0, 0.0, 0.0].map(sheen),
        }
    }

    /// So much of the way to the other, `t` from 0 to 1. Angles go the shorter way round.
    pub fn toward(&self, other: &Self, t: f64) -> Self {
        if t >= 1.0 {
            return *other;
        }
        let mix = |a: f64, b: f64| a + (b - a) * t;
        let turn = |a: f64, b: f64| a + ((b - a + PI).rem_euclid(TAU) - PI) * t;
        fn both<const N: usize>(
            a: [f64; N],
            b: [f64; N],
            way: impl Fn(f64, f64) -> f64,
        ) -> [f64; N] {
            std::array::from_fn(|i| way(a[i], b[i]))
        }
        Self {
            progress: mix(self.progress, other.progress),
            power: mix(self.power, other.power),
            beat: mix(self.beat, other.beat),
            air: mix(self.air, other.air),
            drive: mix(self.drive, other.drive),
            tone: both(self.tone, other.tone, mix),
            width: mix(self.width, other.width),
            low: mix(self.low, other.low),
            mid: mix(self.mid, other.mid),
            high: mix(self.high, other.high),
            tilt: mix(self.tilt, other.tilt),
            rock: mix(self.rock, other.rock),
            roll: mix(self.roll, other.roll),
            disc: turn(self.disc, other.disc),
            lights: both(self.lights, other.lights, turn),
            sheens: both(self.sheens, other.sheens, turn),
        }
    }
}
