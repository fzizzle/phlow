//! What a song's rows say to the lake: the rings, the weather and the far shore.

use phlow_audio::{ROWS_PER_SECOND, Row, SongRows};

/// Points of the far shore.
pub(super) const SHORE: usize = 480;
/// Rows in one value of the forecast: four values a second.
const BLOCK: usize = ROWS_PER_SECOND as usize / 4;
/// The weather turns before the music: the forecast looks this many values back and ahead.
const BACK: usize = 12;
const AHEAD: usize = 24;

/// The measured loudness is nearly logarithmic: .60 is hushed, .84 is a full band. This opens
/// it out.
pub(super) fn force(loudness: f32) -> f32 {
    ((loudness - 0.40) / 0.46).clamp(0.0, 1.0).powi(2)
}

/// What the sleeve sends over the water.
pub(super) fn ring(bass: f32, sub: f32, low_mid: f32, onset: f32, loudness: f32) -> f32 {
    (bass * 0.55 + sub * 0.15 + low_mid * 0.12 + onset * 0.6) * (0.20 + force(loudness))
}

/// The whole song as a coast: its shape, softened until it reads as land.
pub(super) fn coast(shape: &[f32]) -> Vec<f32> {
    let most = shape.iter().copied().fold(0.0, f32::max);
    if most <= 0.0 {
        return vec![0.0; SHORE];
    }
    (0..SHORE)
        .map(|i| {
            let middle = (i as f64 / SHORE as f64 * shape.len() as f64).round() as isize;
            let (mut sum, mut all) = (0.0, 0.0);
            for k in -7..=7isize {
                let weight = (-((k * k) as f32) / 9.0).exp();
                // Past an end the weight still counts, so the coast runs out into the water.
                if let Some(v) = usize::try_from(middle + k).ok().and_then(|j| shape.get(j)) {
                    sum += v / most * weight;
                }
                all += weight;
            }
            (sum / all).powf(1.5)
        })
        .collect()
}

/// The weather of a whole song, four values a second: how loud and how busy it is around each
/// moment.
pub(super) struct Forecast(Vec<f32>);

impl Forecast {
    pub fn new(loudness: &[u8], onset: &[u8]) -> Self {
        let mean = |part: &[u8]| {
            let sum: u32 = part.iter().map(|v| u32::from(*v)).sum();
            sum as f32 / part.len() as f32 / 255.0
        };
        // Of all before each place, so that a mean over many costs two reads: a long mix would
        // otherwise hold the window's thread.
        let sums = |values: &[f32]| {
            let mut all = 0.0;
            let mut sums = vec![0.0];
            sums.extend(values.iter().map(|v| {
                all += f64::from(*v);
                all
            }));
            sums
        };
        let loud: Vec<f32> = loudness.chunks(BLOCK).map(|c| force(mean(c))).collect();
        let busy: Vec<f32> = onset.chunks(BLOCK).map(mean).collect();
        let n = loud.len().min(busy.len());
        let (loud, busy) = (sums(&loud), sums(&busy));
        Self(
            (0..n)
                .map(|i| {
                    let (first, end) = (i.saturating_sub(BACK), (i + AHEAD + 1).min(n));
                    let around =
                        |sums: &[f64]| ((sums[end] - sums[first]) / (end - first) as f64) as f32;
                    let (l, o) = (around(&loud), around(&busy));
                    (l * (0.42 + (o * 8.0).clamp(0.0, 1.0) * 0.75)).clamp(0.0, 1.0)
                })
                .collect(),
        )
    }

    /// 0 hushed, 1 storm.
    pub fn at(&self, seconds: f64) -> f32 {
        let Some(last) = self.0.len().checked_sub(1) else {
            return 0.0;
        };
        let i = ((seconds * 4.0).floor().max(0.0) as usize).min(last);
        crate::colour::ease((self.0[i] - 0.08) / 0.77)
    }
}

/// One moment. `before` is the onset 1/60 s earlier, `top` is the mean of presence and air.
#[derive(Clone, Copy)]
pub(super) struct Sound {
    pub ring: f32,
    pub loud: f32,
    pub onset: f32,
    pub before: f32,
    pub top: f32,
    pub weather: f32,
}

pub(super) fn sound(rows: &SongRows, forecast: &Forecast, seconds: f64) -> Sound {
    let at = |row| rows.at(row, seconds);
    let within = seconds >= 0.0 && seconds <= f64::from(rows.seconds());
    let loud = if within { at(Row::Loudness) } else { 0.0 };
    let onset = at(Row::Onset);
    Sound {
        ring: if within {
            ring(at(Row::Bass), at(Row::Sub), at(Row::LowMid), onset, loud)
        } else {
            0.0
        },
        loud,
        onset,
        before: rows.at(Row::Onset, seconds - 1.0 / f64::from(ROWS_PER_SECOND)),
        top: (at(Row::Presence) + at(Row::Air)) * 0.5,
        weather: forecast.at(seconds),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(got: f32, want: f32) {
        assert!((got - want).abs() <= 0.001, "{got} is not {want}");
    }

    #[test]
    fn loudness_opens_out() {
        for (loudness, want) in [(0.4, 0.0), (0.5, 0.0473), (0.63, 0.25), (0.86, 1.0)] {
            near(force(loudness), want);
        }
        near(ring(1.0, 1.0, 1.0, 1.0, 0.86), 1.704);
        near(ring(0.5, 0.2, 0.4, 0.0, 0.63), 0.1589);
    }

    #[test]
    fn the_weather_turns_before_the_music() {
        let loudness: Vec<u8> = (0..3600)
            .map(|i| if i < 1800 { 120 } else { 220 })
            .collect();
        let onset: Vec<u8> = (0..3600)
            .map(|i| if i % 30 == 0 { 200 } else { 0 })
            .collect();
        let forecast = Forecast::new(&loudness, &onset);
        for (seconds, want) in [
            (20.0, 0.0),
            (26.0, 0.0244),
            (28.0, 0.159),
            (30.0, 0.369),
            (32.0, 0.606),
            (40.0, 0.719),
        ] {
            near(forecast.at(seconds), want);
        }
        assert_eq!(forecast.at(-5.0), forecast.at(0.0));
        assert_eq!(forecast.at(100.0), forecast.at(59.9));
    }

    #[test]
    fn the_shore_is_the_song() {
        let shape: Vec<f32> = (0..480).map(|i| if i < 240 { 0.5 } else { 1.0 }).collect();
        let shore = coast(&shape);
        assert_eq!(shore.len(), 480);
        for (point, want) in [
            (0, 0.1619),
            (100, 0.3536),
            (239, 0.5894),
            (240, 0.7116),
            (300, 1.0),
            (479, 0.4579),
        ] {
            near(shore[point], want);
        }
    }

    #[test]
    fn an_empty_song_has_a_flat_shore() {
        assert_eq!(coast(&[]), vec![0.0; 480]);
        assert_eq!(coast(&[0.0; 480]), vec![0.0; 480]);
        assert_eq!(Forecast::new(&[], &[]).at(3.0), 0.0);
    }

    #[test]
    fn outside_the_song_nothing_is_sent() {
        let mut builder = phlow_audio::RowsBuilder::new(phlow_audio::StreamSpec {
            rate: 48_000,
            channels: 1,
        });
        let tone: Vec<f32> = (0..96_000)
            .map(|i| (i as f32 * 0.0144).sin() * 0.5)
            .collect();
        builder.feed(&tone);
        let rows = builder.finish().expect("two seconds of a tone");
        let forecast = Forecast::new(rows.row(Row::Loudness), rows.row(Row::Onset));
        assert!(sound(&rows, &forecast, 1.0).ring > 0.0);
        for seconds in [-0.1, 2.5] {
            let outside = sound(&rows, &forecast, seconds);
            assert_eq!((outside.ring, outside.loud), (0.0, 0.0));
        }
    }
}
