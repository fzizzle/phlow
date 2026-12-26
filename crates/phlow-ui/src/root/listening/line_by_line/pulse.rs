//! What Line by Line knows of a song: how hard it hits along its length, in three
//! bands, and where its beats are. A line of the picture is a stretch of it that
//! starts on a beat, so that the drums of all lines stand under each other.
//!
//! The file is only read, beside the engine and a little at a time.

use std::path::Path;
use std::time::Duration;

use phlow_audio::{AudioError, Loudness};

/// Points along a line.
pub(super) const POINTS: usize = 512;
use super::{FEWEST, LINE};

/// The most lines a picture has.
const MOST: usize = 112;
/// Envelope steps in a second, about.
const RATE: f32 = 172.0;
/// Audio past this is not listened to.
const LONGEST: f32 = 2.0 * 3600.0;
/// Every so many envelope steps make one step of the search for the beat.
const COARSE: usize = 4;

// ----------------------------------------------------------------- filters

#[derive(Clone, Copy)]
struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    z: [f32; 2],
}

impl Biquad {
    /// A Butterworth filter of the second order at `hz`.
    fn new(high: bool, hz: f32, rate: f32) -> Self {
        let w = std::f32::consts::TAU * (hz / rate).min(0.45);
        let (sin, cos) = w.sin_cos();
        let alpha = sin * std::f32::consts::FRAC_1_SQRT_2;
        let a0 = 1.0 + alpha;
        let side = if high { 1.0 + cos } else { 1.0 - cos } / 2.0;
        let middle = if high { -2.0 * side } else { 2.0 * side };
        Self { b: [side / a0, middle / a0, side / a0], a: [-2.0 * cos / a0, (1.0 - alpha) / a0], z: [0.0; 2] }
    }

    fn go(&mut self, x: f32) -> f32 {
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

/// A song that is being listened to.
pub(super) struct Ear {
    meter: Loudness,
    channels: usize,
    rate: f32,
    hop: usize,
    filled: usize,
    filters: [Vec<Biquad>; 3],
    energy: [f32; 3],
    bands: [Vec<f32>; 3],
}

impl Ear {
    pub(super) fn open(path: &Path) -> Result<Self, AudioError> {
        let meter = Loudness::open(path)?;
        let spec = meter.spec();
        let rate = spec.rate as f32;
        let f = |high, hz| Biquad::new(high, hz, rate);
        Ok(Self {
            meter,
            channels: usize::from(spec.channels.max(1)),
            rate,
            hop: ((rate / RATE).round() as usize).max(1),
            filled: 0,
            // Kick and bass, voices and snare, cymbals.
            filters: [
                vec![f(true, 35.0), f(false, 170.0), f(false, 170.0)],
                vec![f(true, 200.0), f(false, 2200.0)],
                vec![f(true, 2500.0), f(false, 9500.0)],
            ],
            energy: [0.0; 3],
            bands: Default::default(),
        })
    }

    /// Listens on for about as long as `budget`. Returns whether the song is over.
    pub(super) fn step(&mut self, budget: Duration) -> Result<bool, AudioError> {
        self.meter.step_with(budget, |samples| {
            for frame in samples.chunks_exact(self.channels) {
                // The offset keeps the filters out of denormal numbers in silence.
                let x = frame.iter().sum::<f32>() / self.channels as f32 + 1e-15;
                for (filters, energy) in self.filters.iter_mut().zip(&mut self.energy) {
                    let y = filters.iter_mut().fold(x, |x, f| f.go(x));
                    *energy += y * y;
                }
                self.filled += 1;
                if self.filled == self.hop {
                    for (band, energy) in self.bands.iter_mut().zip(&mut self.energy) {
                        band.push((std::mem::take(energy) / self.hop as f32).sqrt());
                    }
                    self.filled = 0;
                }
            }
            if self.bands[0].len() as f32 * self.hop as f32 / self.rate > LONGEST {
                return Err(AudioError::Unsupported("too long to draw".to_owned()));
            }
            Ok(())
        })
    }

    pub(super) fn finish(self) -> (Option<Song>, Loudness) {
        (Song::new(self.bands, self.rate / self.hop as f32), self.meter)
    }
}

// ----------------------------------------------------------------- a song

/// A song, as far as its picture goes.
pub(super) struct Song {
    /// How hard it hits, step by step, in no unit.
    hits: Vec<f32>,
    rate: f32,
    seconds: f32,
    /// Its beats, and more of them before and after it.
    beats: Vec<f32>,
    /// How strongly each of them starts.
    accents: Vec<f32>,
}

/// A song on lines.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Ruled {
    /// Where the lines meet, in seconds: one more than there are lines.
    pub(super) edges: Vec<f32>,
    /// `POINTS` heights for each line, from 0 to 1, or none if nobody knows them.
    pub(super) heights: Vec<f32>,
    pub(super) seconds: f32,
}

fn part(values: &[f32], part: f32) -> f32 {
    if values.is_empty() {
        return 0.0;
    }
    let mut all = values.to_vec();
    let at = ((all.len() - 1) as f32 * part) as usize;
    *all.select_nth_unstable_by(at, f32::total_cmp).1
}

fn smooth(values: &[f32], sigma: f32) -> Vec<f32> {
    let reach = (sigma * 3.0).ceil() as isize;
    let weights: Vec<f32> = (-reach..=reach).map(|i| (-0.5 * (i as f32 / sigma).powi(2)).exp()).collect();
    let sum: f32 = weights.iter().sum();
    let last = values.len() as isize - 1;
    (0..=last)
        .map(|i| weights.iter().zip(-reach..).map(|(w, d)| w * values[(i + d).clamp(0, last) as usize]).sum::<f32>() / sum)
        .collect()
}

/// `values` without what sounds on under them for `window` steps around.
fn punch(values: &[f32], window: usize, share: f32) -> Vec<f32> {
    let half = (window / 2).max(1);
    let mut lowest = std::collections::VecDeque::<usize>::new();
    let mut next = 0;
    (0..values.len())
        .map(|i| {
            while next < values.len().min(i + half + 1) {
                while lowest.back().is_some_and(|j| values[*j] >= values[next]) {
                    lowest.pop_back();
                }
                lowest.push_back(next);
                next += 1;
            }
            while lowest.front().is_some_and(|j| j + half < i) {
                lowest.pop_front();
            }
            (values[i] - share * lowest.front().map_or(0.0, |j| values[*j])).max(0.0)
        })
        .collect()
}

fn at(values: &[f32], x: f32) -> f32 {
    if values.is_empty() || x < 0.0 || x > (values.len() - 1) as f32 {
        return 0.0;
    }
    let i = x as usize;
    let next = values[(i + 1).min(values.len() - 1)];
    values[i] + (next - values[i]) * (x - i as f32)
}

impl Song {
    fn new(mut bands: [Vec<f32>; 3], rate: f32) -> Option<Self> {
        let n = bands[0].len();
        if n < 8 {
            return None;
        }
        for (band, sigma) in bands.iter_mut().zip([1.5, 0.8, 0.7]) {
            let most = part(band, 0.99).max(1e-6);
            *band = smooth(band, sigma).into_iter().map(|v| v / most).collect();
        }
        let [low, mid, high] = &bands;
        let window = |s: f32| (s * rate) as usize;
        let (l, m, h) = (punch(low, window(0.4), 0.85), punch(mid, window(0.35), 0.8), punch(high, window(0.25), 0.75));
        let hits: Vec<f32> = (0..n)
            .map(|i| {
                0.95 * l[i].powf(1.7) + 0.62 * m[i].powf(1.35) + 0.5 * h[i].powf(1.3) + 0.10 * mid[i] + 0.05 * high[i]
            })
            .collect();
        let seconds = n as f32 / rate;
        let beats = beats(&bands, rate, seconds);
        let env: Vec<f32> = (0..n).map(|i| 0.62 * low[i] + 0.5 * mid[i] + 0.3 * high[i]).collect();
        let env = smooth(&env, 2.0);
        let starts: Vec<f32> = (0..n).map(|i| if i == 0 { 0.0 } else { (env[i] - env[i - 1]).max(0.0) }).collect();
        let starts = smooth(&starts, 3.0);
        let accents = beats.iter().map(|b| at(&starts, b * rate)).collect();
        Some(Self { hits: smooth(&hits, 0.55), rate, seconds, beats, accents })
    }

    /// From how loud it is, `rate` times in a second, where the file does not say more.
    pub(super) fn from_levels(levels: &[f32], rate: f32) -> Option<Self> {
        let n = (levels.len() as f32 * RATE / rate) as usize;
        let band: Vec<f32> = (0..n).map(|i| at(levels, (i as f32 * rate / RATE).min(levels.len() as f32 - 1.0))).collect();
        Self::new([band.clone(), band.clone(), band], RATE)
    }

    /// The song on `most` lines at most.
    pub(super) fn ruled(&self, most: usize) -> Ruled {
        let most = most.clamp(1, MOST);
        let period = (self.beats[self.beats.len() - 1] - self.beats[0]) / (self.beats.len() - 1) as f32;
        let count = self.seconds / period.max(1e-3);
        // An even number of beats, so that kick and snare stand under each other:
        // enough for `LINE` seconds, but no fewer lines than hold the cover together.
        let wanted = (self.seconds / LINE).max(FEWEST.min(most / 2) as f32).min(most as f32);
        let fit = 2 * (count / wanted / 2.0 + 1e-3) as usize;
        // Never so many that they do not fit, with a part of a line at either end.
        let room = (most as f32 - 2.0).max(1.0);
        let k = fit.max(2 * (count / room / 2.0 - 1e-3).ceil().max(0.0) as usize).max(2);
        // The strongest beat of a line stands in its middle, where the ridges are highest.
        let strength = |q: usize| {
            let all = self.accents.iter().skip(q).step_by(k);
            all.clone().sum::<f32>() / all.count().max(1) as f32
        };
        let strongest = (0..k).max_by(|a, b| strength(*a).total_cmp(&strength(*b))).unwrap_or(0);
        let first = (strongest + k / 2) % k;
        let mut all: Vec<f32> = self.beats.iter().copied().skip(first).step_by(k).collect();
        // The lines of a very long song can be longer than what its beats go on for.
        let line = k as f32 * period.max(1e-3);
        while all[0] > 0.02 {
            all.insert(0, all[0] - line);
        }
        while all[all.len() - 1] < self.seconds - 0.02 {
            all.push(all[all.len() - 1] + line);
        }
        let from = all.iter().rposition(|t| *t <= 0.02).unwrap_or(0);
        let to = all.iter().position(|t| *t >= self.seconds - 0.02).unwrap_or(all.len() - 1);
        if to <= from {
            return even(self.seconds, most);
        }
        let edges = all[from..=to].to_vec();
        let mut heights = Vec::with_capacity((edges.len() - 1) * POINTS);
        for pair in edges.windows(2) {
            let step = (pair[1] - pair[0]) / POINTS as f32;
            heights.extend((0..POINTS).map(|c| at(&self.hits, (pair[0] + (c as f32 + 0.5) * step) * self.rate)));
        }
        // What hardly hits stays low.
        let top = part(&heights, 0.996).max(0.25);
        for h in &mut heights {
            *h /= top;
            if *h > 0.8 {
                *h = 0.8 + 0.2 * ((*h - 0.8) / 0.2).tanh();
            }
        }
        Ruled { edges, heights, seconds: self.seconds }
    }
}

/// Lines for a song of which only the length is known.
pub(super) fn even(seconds: f32, most: usize) -> Ruled {
    let seconds = seconds.max(1.0);
    let n = ((seconds / LINE) as usize).clamp(FEWEST, 80).min(most.max(1));
    Ruled { edges: (0..=n).map(|i| seconds * i as f32 / n as f32).collect(), heights: Vec::new(), seconds }
}

impl Ruled {
    pub(super) fn lines(&self) -> usize {
        self.edges.len() - 1
    }

    /// The line that `seconds` is on, and as its fraction how far along.
    pub(super) fn line_at(&self, seconds: f32) -> f32 {
        let i = self.edges.partition_point(|e| *e <= seconds).clamp(1, self.lines()) - 1;
        let (a, b) = (self.edges[i], self.edges[i + 1]);
        i as f32 + ((seconds - a) / (b - a).max(1e-3)).clamp(0.0, 0.9999)
    }

    /// The other way round, within the song.
    pub(super) fn time_at(&self, line: f32) -> f32 {
        let i = (line.max(0.0) as usize).min(self.lines() - 1);
        let (a, b) = (self.edges[i], self.edges[i + 1]);
        (a + (b - a) * (line - i as f32)).clamp(0.0, self.seconds)
    }

    /// Seconds in a line.
    pub(super) fn pace(&self) -> f32 {
        (self.edges[self.lines()] - self.edges[0]) / self.lines() as f32
    }

    /// The height at `x`, from 0 to 1 along line `i`. Smooth between the points, so
    /// that a ridge has no corners.
    pub(super) fn height(&self, i: usize, x: f32) -> f32 {
        let Some(row) = self.heights.get(i * POINTS..(i + 1) * POINTS) else { return 0.0 };
        let t = x * POINTS as f32 - 0.5;
        let (i, f) = (t.floor() as isize, t - t.floor());
        let p = |d: isize| row[(i + d).clamp(0, POINTS as isize - 1) as usize];
        let g = 1.0 - f;
        (g * g * g * p(-1)
            + (4.0 - 6.0 * f * f + 3.0 * f * f * f) * p(0)
            + (4.0 - 6.0 * g * g + 3.0 * g * g * g) * p(1)
            + f * f * f * p(2))
            / 6.0
    }

    /// How hard it hits at `line`.
    pub(super) fn hit(&self, line: f32) -> f32 {
        let i = line.max(0.0) as usize;
        self.height(i, line.fract())
    }
}

// ----------------------------------------------------------------- the beat

/// Where the beats are, and as many again on both sides as the longest line has.
/// Dynamic programming over the onsets (Ellis, 2007), then evened out: a person
/// drifts, but does not jump.
fn beats(bands: &[Vec<f32>; 3], rate: f32, seconds: f32) -> Vec<f32> {
    let fs = rate / COARSE as f32;
    let found = find_beats(bands, fs).filter(|b| b.len() >= 24 && (b[b.len() - 1] - b[0]) >= 0.4 * seconds);
    // Without a beat the lines are of one length all the same.
    let found = found.unwrap_or_else(|| {
        let step = (seconds / 640.0).max(0.05);
        (0..=(seconds / step) as usize).map(|i| i as f32 * step).collect()
    });
    // Of a sound with a single one, that is no time at all.
    let period = ((found[found.len() - 1] - found[0]) / (found.len() - 1).max(1) as f32).max(0.05);
    let (first, last) = (found[0], found[found.len() - 1]);
    let before = (first / period).ceil() as usize + 130;
    let after = ((seconds - last).max(0.0) / period).ceil() as usize + 130;
    let mut all: Vec<f32> = (1..=before).rev().map(|i| first - i as f32 * period).collect();
    all.extend(&found);
    all.extend((1..=after).map(|i| last + i as f32 * period));
    all
}

fn find_beats(bands: &[Vec<f32>; 3], fs: f32) -> Option<Vec<f32>> {
    let n = bands[0].len() / COARSE;
    if (n as f32) < fs * 8.0 {
        return None;
    }
    let mut onset = vec![0.0; n];
    for (band, weight) in bands.iter().zip([1.0, 1.0, 0.7]) {
        let mut before = None;
        for (o, step) in onset.iter_mut().zip(band.as_chunks::<COARSE>().0) {
            let loud = (20.0 * step.iter().sum::<f32>() / COARSE as f32).ln_1p();
            *o += weight * (loud - before.replace(loud).unwrap_or(loud)).max(0.0);
        }
    }
    let mean = onset.iter().sum::<f32>() / n as f32;
    let spread = (onset.iter().map(|o| (o - mean).powi(2)).sum::<f32>() / n as f32).sqrt();
    if spread < 1e-4 {
        return None;
    }
    onset.iter_mut().for_each(|o| *o /= spread);
    let mean = mean / spread;

    // How well it fits itself, moved by each lag. People tap near 120.
    let self_fit = |lag: usize| -> f32 {
        (lag..n).map(|i| (onset[i] - mean) * (onset[i - lag] - mean)).sum::<f32>() / (n - lag) as f32
    };
    let lags = ((fs * 0.3) as usize).max(2)..(fs * 1.25) as usize;
    let fit = |lag: usize| self_fit(lag) * (-0.5 * (60.0 * fs / lag as f32 / 120.0).log2().powi(2)).exp();
    let (lag, best) = lags.map(|l| (l, fit(l))).max_by(|a, b| a.1.total_cmp(&b.1))?;
    if best < 0.03 {
        return None;
    }
    let (a, c) = (fit(lag - 1), fit(lag + 1));
    let bend = a - 2.0 * best + c;
    let period = lag as f32 + if bend < -1e-6 { (0.5 * (a - c) / bend).clamp(-0.5, 0.5) } else { 0.0 };

    let score = smooth(&onset, period / 32.0);
    let floor = score.iter().copied().fold(0.0, f32::max) * 0.01;
    let window = (period / 2.0).round() as usize..=(period * 2.0).round() as usize;
    let costs: Vec<(usize, f32)> =
        window.map(|d| (d.max(1), -300.0 * (d.max(1) as f32 / period).ln().powi(2))).collect();
    let (mut total, mut from, mut started) = (vec![0.0f32; n], vec![usize::MAX; n], false);
    for i in 0..n {
        let best = costs.iter().filter(|(d, _)| *d <= i).map(|(d, c)| (i - d, total[i - d] + c));
        let best = best.max_by(|a, b| a.1.total_cmp(&b.1));
        started |= score[i] >= floor;
        total[i] = score[i];
        if let Some((j, sum)) = best.filter(|_| started) {
            total[i] += sum;
            from[i] = j;
        }
    }
    let tail = n - ((period * 1.5) as usize).min(n);
    let mut i = (tail..n).max_by(|a, b| total[*a].total_cmp(&total[*b]))?;
    let mut found = vec![i as f32];
    while from[i] != usize::MAX {
        i = from[i];
        found.push(i as f32);
    }
    found.reverse();
    let count = found.len();
    if count < 2 {
        return None;
    }
    let step = (found[count - 1] - found[0]) / (count - 1) as f32;
    let drift: Vec<f32> = found.iter().enumerate().map(|(i, b)| b - found[0] - step * i as f32).collect();
    let start = found[0];
    Some(smooth(&drift, 6.0).iter().enumerate().map(|(i, d)| (start + step * i as f32 + d + 0.5) / fs).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A drum every `period` seconds, the first of four the loudest, as an envelope.
    fn drums(seconds: f32, period: f32, late: f32) -> [Vec<f32>; 3] {
        let n = (seconds * RATE) as usize;
        let band = |loud: fn(usize) -> f32| -> Vec<f32> {
            (0..n)
                .map(|i| {
                    let t = i as f32 / RATE - late;
                    let beat = (t / period).floor();
                    if beat < 0.0 { 0.0 } else { loud(beat as usize) * (-(t - beat * period) * 14.0).exp() + 0.02 }
                })
                .collect()
        };
        [band(|b| if b % 4 == 0 { 1.0 } else { 0.35 }), band(|b| if b % 2 == 1 { 0.5 } else { 0.2 }), band(|_| 0.4)]
    }

    #[test]
    fn the_drums_of_every_line_stand_under_each_other() {
        // 106 to the minute, and not from the start.
        for (period, late) in [(60.0 / 106.0, 0.37), (60.0 / 171.0, 1.2)] {
            let song = Song::new(drums(200.0, period, late), RATE).unwrap();
            let ruled = song.ruled(100);
            assert!((FEWEST..=100).contains(&ruled.lines()), "{}", ruled.lines());
            let beats = ruled.pace() / period;
            assert!((beats - beats.round()).abs() < 0.02, "a line is {beats} beats long");
            let peak = |i: usize| {
                let row = &ruled.heights[i * POINTS..(i + 1) * POINTS];
                // Around the middle, where the strongest beat is.
                let near = POINTS * 7 / 16..POINTS * 9 / 16;
                near.max_by(|a, b| row[*a].total_cmp(&row[*b])).unwrap() as f32
            };
            let all: Vec<f32> = (4..ruled.lines() - 4).map(peak).collect();
            let mean = all.iter().sum::<f32>() / all.len() as f32;
            assert!(all.iter().all(|p| (p - mean).abs() < 8.0), "{mean}: {all:?}");
        }
    }

    #[test]
    fn a_line_is_as_long_as_planned() {
        // 120 to the minute: seconds of the song, and of each of its lines.
        for (seconds, line) in [(90.0, 2.0), (210.0, 5.0), (300.0, 7.0), (420.0, 7.0), (3600.0, 33.0)] {
            let ruled = Song::new(drums(seconds, 0.5, 0.2), RATE).unwrap().ruled(MOST);
            assert!((ruled.pace() - line).abs() < 0.05, "{seconds} s: lines of {} s", ruled.pace());
            assert!((FEWEST..=MOST).contains(&ruled.lines()), "{seconds} s: {} lines", ruled.lines());
        }
        assert_eq!(even(200.0, MOST).lines(), FEWEST);
    }

    #[test]
    fn time_and_line_are_the_same_place() {
        let song = Song::new(drums(180.0, 0.5, 0.2), RATE).unwrap();
        for ruled in [song.ruled(112), song.ruled(20), even(180.0, 100), even(0.0, 1)] {
            assert!(ruled.edges.windows(2).all(|e| e[0] < e[1]));
            for part in [0.0, 0.1, 0.5, 0.93] {
                let t = ruled.seconds * part;
                assert!((ruled.time_at(ruled.line_at(t)) - t).abs() < 0.02, "{t}");
            }
        }
        assert!(song.ruled(20).lines() <= 20);
    }

    #[test]
    fn all_of_a_song_is_on_a_line_however_long_or_short_it_is() {
        for minutes in [3.0, 100.0, 180.0] {
            let song = Song::new(drums(minutes * 60.0, 0.5, 0.2), RATE).unwrap();
            for most in [10, 30, 60, 112] {
                let ruled = song.ruled(most);
                let (from, to) = (ruled.edges[0], ruled.edges[ruled.lines()]);
                assert!(from <= 0.02 && to >= ruled.seconds - 0.02, "{minutes} min on {most}: {from} to {to}");
                assert!(ruled.lines() <= most + 2 && ruled.edges.windows(2).all(|e| e[0] < e[1]));
            }
        }
        for steps in 8..40 {
            let ruled = Song::new(std::array::from_fn(|_| vec![0.5; steps]), RATE).unwrap().ruled(100);
            assert!(ruled.edges.windows(2).all(|e| e[0] < e[1]), "{steps} steps: {:?}", ruled.edges);
        }
    }

    #[test]
    fn silence_and_noise_are_drawn_all_the_same() {
        assert!(Song::new([vec![], vec![], vec![]], RATE).is_none());
        let silent = Song::new(std::array::from_fn(|_| vec![0.0; 20_000]), RATE).unwrap();
        assert!(silent.ruled(100).heights.iter().all(|h| *h == 0.0));
        let mut seed = 1u32;
        let noise: Vec<f32> = (0..20_000)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 8) as f32 / 16_777_216.0
            })
            .collect();
        let ruled = Song::new([noise.clone(), noise.clone(), noise], RATE).unwrap().ruled(100);
        assert!(ruled.heights.iter().all(|h| (0.0..=1.0).contains(h)));
        assert!(Song::from_levels(&[], 20.0).is_none());
        assert!(Song::from_levels(&[0.4; 2_000], 20.0).unwrap().ruled(90).lines() > 20);
    }
}
