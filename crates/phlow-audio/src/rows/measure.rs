//! Measures the rows while a song is decoded. A row's scale depends on the whole song, so raw
//! values are kept until the end.

use std::sync::Arc;

use realfft::num_complex::Complex32;
use realfft::{RealFftPlanner, RealToComplex};

use super::parts::{Second, parts};
use super::{ROWS_PER_SECOND, Row, SHAPE, SongRows};
use crate::StreamSpec;

/// The window at 48 kHz, in samples. At other rates it is as long in time.
const WINDOW: u64 = 4096;
/// Sound above this is left out, whatever the file holds.
const HIGHEST: u64 = 24_000;
/// From and up to, in Hz, in the order of `Row`.
const BANDS: [(u64, u64); 6] =
    [(20, 60), (60, 160), (160, 500), (500, 2000), (2000, 6000), (6000, 16_000)];
/// The notes that tell the parts of a song apart, in Hz.
const NOTES: (u64, u64) = (110, 4000);
/// A song has a part for every so many seconds, within these limits.
const PART_SECONDS: f64 = 28.0;
const PARTS: (f64, f64) = (3.0, 14.0);
/// Audio past this gets no rows, which limits the memory.
const LONGEST_SECONDS: u64 = 2 * 3600;
/// Rates that are measured. Others are no music, or broken files.
const RATES: std::ops::RangeInclusive<u32> = ROWS_PER_SECOND..=768_000;
/// Frames taken in at once, however many there are in a packet.
const CHUNK: usize = 1024;
/// A sample further out than this is a broken one, and so is one that is no number.
const LOUDEST: f32 = 100.0;
/// The onset is what stands out from its surroundings, by a Gaussian this wide.
const REACH: usize = 96;
const SPREAD: f64 = 1152.0;

/// Takes the samples of a song and gives its rows at the end.
pub struct RowsBuilder(Option<Box<Measure>>);

impl RowsBuilder {
    pub fn new(spec: StreamSpec) -> Self {
        let possible = RATES.contains(&spec.rate) && spec.channels > 0;
        Self(possible.then(|| Box::new(Measure::new(spec))))
    }

    /// Interleaved samples, whole frames, any number of them.
    pub fn feed(&mut self, samples: &[f32]) {
        let Some(measure) = &mut self.0 else { return };
        for chunk in samples.chunks(CHUNK * measure.channels) {
            measure.levels(chunk);
            if measure.taken > LONGEST_SECONDS * measure.rate {
                self.0 = None;
                return;
            }
            measure.spectra(u64::MAX);
        }
    }

    /// None for a song under one row long or over two hours.
    pub fn finish(self) -> Option<SongRows> {
        self.0?.finish()
    }
}

struct Measure {
    rate: u64,
    channels: usize,
    /// Frames of the song so far.
    taken: u64,

    /// The row whose levels are being added up, where the next one starts, and its energies.
    level: u64,
    level_end: u64,
    level_frames: u64,
    middle: f64,
    side: f64,
    loudness: Vec<u8>,
    width: Vec<u8>,

    /// Mono samples that windows still need, after half a window of silence, and how many were
    /// dropped before them.
    mono: Vec<f32>,
    dropped: u64,
    window: Vec<f32>,
    fft: Arc<dyn RealToComplex<f32>>,
    input: Vec<f32>,
    output: Vec<Complex32>,
    scratch: Vec<Complex32>,
    /// Makes a bin as long as it would be at 48 kHz.
    scale: f32,
    /// Hz from one bin to the next.
    step: f64,
    /// The first bin of each band and the one after its last.
    bands: [(usize, usize); 6],
    /// Length of each bin, up to `HIGHEST`.
    bins: Vec<f32>,
    /// 1 + 60 times that length, in this row and the one before.
    now: Vec<f32>,
    before: Vec<f32>,

    /// Raw values, a row each.
    raw: [Vec<f32>; 6],
    onset: Vec<f32>,
    brightness: Vec<u8>,

    /// The first bin that is a note, and the pitch class of it and those after it.
    first_note: usize,
    classes: Vec<u8>,
    /// How strong each pitch class was in this second, and in those before.
    pitches: [f32; 12],
    seconds: Vec<[f32; 12]>,
}

impl Measure {
    fn new(spec: StreamSpec) -> Self {
        let rate = u64::from(spec.rate);
        let window = ((WINDOW * rate + 24_000) / 48_000) as usize;
        let size = window.next_power_of_two().max(2);
        let fft = RealFftPlanner::new().plan_fft_forward(size);
        let bins = (HIGHEST * size as u64 / rate + 1).min(size as u64 / 2 + 1) as usize;
        let bin_from = |hz: u64| ((hz * size as u64).div_ceil(rate) as usize).min(bins);
        let step = rate as f64 / size as f64;
        let notes = bin_from(NOTES.0)..bin_from(NOTES.1);
        let class = |bin: usize| (12.0 * (bin as f64 * step / 440.0).log2()).round().rem_euclid(12.0) as u8;
        let mut mono = Vec::with_capacity(18 * window + 2 * CHUNK);
        mono.resize(window / 2, 0.0);
        Self {
            rate,
            channels: spec.channels.into(),
            taken: 0,
            level: 0,
            level_end: centre(1, rate),
            level_frames: 0,
            middle: 0.0,
            side: 0.0,
            loudness: Vec::new(),
            width: Vec::new(),
            mono,
            dropped: 0,
            window: (0..window)
                .map(|i| (0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / window as f64).cos()) as f32)
                .collect(),
            input: fft.make_input_vec(),
            output: fft.make_output_vec(),
            scratch: fft.make_scratch_vec(),
            fft,
            scale: WINDOW as f32 / window as f32,
            step,
            bands: BANDS.map(|(from, to)| (bin_from(from), bin_from(to))),
            bins: vec![0.0; bins],
            now: vec![1.0; bins],
            before: vec![1.0; bins],
            raw: Default::default(),
            onset: Vec::new(),
            brightness: Vec::new(),
            first_note: notes.start,
            classes: notes.map(class).collect(),
            pitches: [0.0; 12],
            seconds: Vec::new(),
        }
    }

    /// Takes samples in, and measures the loudness and the width of the rows they fill.
    fn levels(&mut self, samples: &[f32]) {
        for frame in samples.chunks_exact(self.channels) {
            let (mono, side) = match *frame {
                [mono] => (mono, 0.0),
                [left, right] => ((left + right) / 2.0, (left - right) / 2.0),
                ref all => (all.iter().sum::<f32>() / all.len() as f32, (all[0] - all[1]) / 2.0),
            };
            // Not true of what is no number.
            let sound = mono.abs() <= LOUDEST && side.abs() <= LOUDEST;
            let (mono, side) = if sound { (mono, side) } else { (0.0, 0.0) };
            self.mono.push(mono);
            self.middle += f64::from(mono) * f64::from(mono);
            self.side += f64::from(side) * f64::from(side);
            self.level_frames += 1;
            self.taken += 1;
            if self.taken == self.level_end {
                self.end_level();
            }
        }
    }

    fn end_level(&mut self) {
        let n = self.level_frames as f64;
        let rms = (self.middle / n + 1e-12).sqrt();
        self.loudness.push(byte((20.0 * rms.log10() + 60.0) / 60.0));
        self.width.push(byte((self.side / n + 1e-12).sqrt() / (rms + 1e-6)));
        self.level += 1;
        self.level_end = centre(self.level + 1, self.rate);
        (self.level_frames, self.middle, self.side) = (0, 0.0, 0.0);
    }

    /// Measures the spectrum of every row whose window is full, up to `rows` of them.
    fn spectra(&mut self, rows: u64) {
        loop {
            let row = self.onset.len() as u64;
            // The samples begin half a window before the song.
            let from = (centre(row, self.rate) - self.dropped) as usize;
            if row >= rows || from + self.window.len() > self.mono.len() {
                break;
            }
            self.spectrum(from);
            self.keep();
        }
        let used = (centre(self.onset.len() as u64, self.rate) - self.dropped) as usize;
        if used > 16 * self.window.len() {
            let used = used.min(self.mono.len());
            self.mono.drain(..used);
            self.dropped += used as u64;
        }
    }

    fn spectrum(&mut self, from: usize) {
        let samples = &self.mono[from..];
        for ((to, sample), window) in self.input.iter_mut().zip(samples).zip(&self.window) {
            *to = sample * window;
        }
        self.input[self.window.len()..].fill(0.0);
        self.fft
            .process_with_scratch(&mut self.input, &mut self.output, &mut self.scratch)
            .expect("the buffers are those the plan made");
        for (bin, c) in self.bins.iter_mut().zip(&self.output) {
            *bin = (c.re * c.re + c.im * c.im).sqrt() * self.scale;
        }
    }

    /// Takes what a row needs from its spectrum.
    fn keep(&mut self) {
        for (raw, &(from, to)) in self.raw.iter_mut().zip(&self.bands) {
            raw.push(sum(&self.bins[from..to], |_, s| s * s).sqrt());
        }
        let centre = sum(&self.bins, |i, s| s * i as f32) as f64 * self.step
            / (sum(&self.bins, |_, s| s) as f64 + 1e-9);
        self.brightness.push(byte((centre.max(60.0) / 60.0).log2() / 200f64.log2()));

        std::mem::swap(&mut self.now, &mut self.before);
        for (now, bin) in self.now.iter_mut().zip(&self.bins) {
            *now = 1.0 + 60.0 * bin;
        }
        let first = self.onset.is_empty();
        self.onset.push(if first { 0.0 } else { rise(&self.now, &self.before) });

        for (class, bin) in self.classes.iter().zip(&self.bins[self.first_note..]) {
            self.pitches[usize::from(*class)] += bin;
        }
        if self.onset.len().is_multiple_of(ROWS_PER_SECOND as usize) {
            self.seconds.push(std::mem::take(&mut self.pitches));
        }
    }

    fn finish(mut self) -> Option<SongRows> {
        let rows = self.taken * u64::from(ROWS_PER_SECOND) / self.rate;
        if rows == 0 {
            return None;
        }
        let frames = rows as usize;
        let window = self.window.len();
        self.mono.resize(self.mono.len() + window - window / 2, 0.0);
        self.spectra(rows);

        let mut data = Vec::with_capacity(Row::ALL.len() * frames);
        // A last row can be full that the length of the song does not count.
        data.extend_from_slice(&self.loudness[..frames]);
        self.raw.iter().for_each(|raw| scaled(raw, &mut data));
        scaled(&standing_out(&self.onset), &mut data);
        data.extend_from_slice(&self.brightness[..frames]);
        data.extend_from_slice(&self.width[..frames]);
        let wanted = (self.taken as f64 / self.rate as f64 / PART_SECONDS).round_ties_even();
        let wanted = wanted.clamp(PARTS.0, PARTS.1) as usize;
        Some(SongRows {
            shape: shape(&data[..frames]),
            parts: parts(self.alike(&data, frames), wanted).into(),
            data: data.into(),
            frames,
        })
    }

    /// What each whole second sounds like: its pitch classes, bands and brightness.
    fn alike(&self, data: &[u8], frames: usize) -> Vec<Second> {
        let rows = [Row::Sub, Row::Bass, Row::LowMid, Row::Mid, Row::Presence, Row::Air, Row::Brightness];
        let second = |(i, pitches): (usize, &[f32; 12])| {
            let most = pitches.iter().copied().fold(0.0, f32::max) + 1e-9;
            let mut all = [0.0; 19];
            let (classes, means) = all.split_at_mut(12);
            classes.iter_mut().zip(pitches).for_each(|(to, p)| *to = p / most);
            for (to, row) in means.iter_mut().zip(rows) {
                let from = row as usize * frames + i * ROWS_PER_SECOND as usize;
                let sum: u32 = data[from..][..ROWS_PER_SECOND as usize].iter().map(|v| u32::from(*v)).sum();
                *to = sum as f32 / 255.0 / ROWS_PER_SECOND as f32;
            }
            all
        };
        self.seconds.iter().enumerate().map(second).collect()
    }
}

/// The sample that row `i` is centred on, and where its levels begin.
fn centre(i: u64, rate: u64) -> u64 {
    (i * rate + 30) / 60
}

fn byte(v: f64) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round_ties_even() as u8
}

/// A sum in eight lanes, which the compiler turns into vector code.
#[inline(always)]
fn sum(values: &[f32], f: impl Fn(usize, f32) -> f32) -> f32 {
    let mut lanes = [0f32; 8];
    let (eights, rest) = values.as_chunks::<8>();
    for (i, eight) in eights.iter().enumerate() {
        for (j, lane) in lanes.iter_mut().enumerate() {
            *lane += f(i * 8 + j, eight[j]);
        }
    }
    let done = eights.len() * 8;
    lanes.iter().sum::<f32>() + rest.iter().enumerate().map(|(i, v)| f(done + i, *v)).sum::<f32>()
}

/// By how much the bins grew, as a sum of logarithms. Bins that fell do not count. 32 ratios
/// share one logarithm: `LOUDEST` keeps their product far inside an `f64`.
fn rise(now: &[f32], before: &[f32]) -> f32 {
    let mut total = 0.0;
    for (now, before) in now.chunks(32).zip(before.chunks(32)) {
        let mut ratios = [1f32; 32];
        for ((ratio, now), before) in ratios.iter_mut().zip(now).zip(before) {
            *ratio = (now / before).max(1.0);
        }
        total += ratios.iter().map(|r| f64::from(*r)).product::<f64>().ln();
    }
    total as f32
}

/// How far each value is over the mean of its surroundings. Past the ends the values are
/// mirrored, as often as a short song needs.
fn standing_out(values: &[f32]) -> Vec<f32> {
    let n = values.len();
    let mirrored: Vec<f64> = (0..n + 2 * REACH)
        .map(|i| {
            let i = (i as i64 - REACH as i64).rem_euclid(2 * n as i64) as usize;
            f64::from(values[i.min(2 * n - 1 - i)])
        })
        .collect();
    let weight = |k: usize| (-(k as f64 - REACH as f64).powi(2) / SPREAD).exp();
    let all: f64 = (0..=2 * REACH).map(weight).sum();
    let mut mean = vec![0f64; n];
    for k in 0..=2 * REACH {
        let weight = weight(k) / all;
        for (mean, value) in mean.iter_mut().zip(&mirrored[k..]) {
            *mean += value * weight;
        }
    }
    values.iter().zip(mean).map(|(v, mean)| (f64::from(*v) - mean).max(0.0) as f32).collect()
}

/// Writes values as bytes, 255 for the 99.5th percentile and all above it.
fn scaled(values: &[f32], to: &mut Vec<u8>) {
    let place = 0.995 * (values.len() - 1) as f64;
    let mut sorted = values.to_vec();
    let (_, &mut low, above) = sorted.select_nth_unstable_by(place as usize, f32::total_cmp);
    let high = above.iter().copied().min_by(f32::total_cmp).unwrap_or(low);
    let (low, high) = (f64::from(low), f64::from(high));
    let most = low + (high - low) * place.fract() + 1e-9;
    to.extend(values.iter().map(|v| byte(f64::from(*v) / most)));
}

/// The loudness of a whole song in few points, from its bytes.
fn shape(loudness: &[u8]) -> Box<[f32]> {
    let energy: [f64; 256] = std::array::from_fn(|l| {
        if l == 0 { 0.0 } else { 10f64.powf((l as f64 / 255.0 * 60.0 - 60.0) / 10.0) }
    });
    let n = loudness.len();
    let mut shape: Box<[f32]> = (0..SHAPE)
        .map(|i| {
            let from = i * n / SHAPE;
            let to = ((i + 1) * n / SHAPE).max(from + 1);
            let sum: f64 = loudness[from..to].iter().map(|l| energy[usize::from(*l)]).sum();
            (sum / (to - from) as f64).sqrt() as f32
        })
        .collect();
    let most = shape.iter().copied().fold(0.0, f32::max) + 1e-9;
    shape.iter_mut().for_each(|v| *v /= most);
    shape
}
