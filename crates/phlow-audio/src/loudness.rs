//! How loud a song is along its length, for a picture of it. It is measured in
//! short steps, so that whoever measures can rest between them and stop at any
//! time. The file is only read.

use std::path::Path;
use std::time::{Duration, Instant};

use crate::{AudioError, Decoder, StreamSpec, decode};

/// Loudness is first taken over this long.
const BLOCK_MS: u64 = 50;
/// A file of floating point numbers can hold anything. What is no number or more than
/// this is taken for silence, as nothing that is counted together with it is a number.
const MOST: f32 = 1e9;
/// Audio past this is no song, and measuring it is given up.
const LONGEST: Duration = Duration::from_secs(4 * 3600);

/// A song that is being measured.
pub struct Loudness {
    decoder: Box<dyn Decoder>,
    samples: Vec<f32>,
    /// Samples of all channels in a block, those in the one that is filling up, and
    /// their energy.
    block: usize,
    filled: usize,
    energy: f64,
    /// The mean square of each block.
    blocks: Vec<f32>,
}

impl Loudness {
    pub fn open(path: &Path) -> Result<Self, AudioError> {
        let decoder = decode::open(path)?;
        let spec = decoder.spec();
        let block = (spec.rate as u64 * BLOCK_MS / 1000) as usize * spec.channels as usize;
        Ok(Self { decoder, samples: Vec::new(), block: block.max(1), filled: 0, energy: 0.0, blocks: Vec::new() })
    }

    /// Measures on for about as long as `budget`. Returns whether the song is over.
    pub fn step(&mut self, budget: Duration) -> Result<bool, AudioError> {
        self.step_with(budget, |_| Ok(()))
    }

    pub fn spec(&self) -> StreamSpec {
        self.decoder.spec()
    }

    /// Also feed the decoded interleaved samples to an analysis such as beat
    /// detection. Both analyses share one decoder and the same work budget.
    pub fn step_with(
        &mut self,
        budget: Duration,
        mut analyze: impl FnMut(&[f32]) -> Result<(), AudioError>,
    ) -> Result<bool, AudioError> {
        let since = Instant::now();
        loop {
            self.samples.clear();
            if self.decoder.read(&mut self.samples)? == 0 {
                if self.filled > 0 {
                    self.end_block();
                }
                return Ok(true);
            }
            self.samples.iter_mut().filter(|s| s.is_nan() || s.abs() > MOST).for_each(|s| *s = 0.0);
            analyze(&self.samples)?;
            let mut rest = self.samples.as_slice();
            while !rest.is_empty() {
                let (now, later) = rest.split_at(rest.len().min(self.block - self.filled));
                self.energy += now.iter().map(|s| (s * s) as f64).sum::<f64>();
                self.filled += now.len();
                rest = later;
                if self.filled == self.block {
                    self.blocks.push((self.energy / self.filled as f64) as f32);
                    (self.filled, self.energy) = (0, 0.0);
                }
            }
            if self.blocks.len() as u64 * BLOCK_MS > LONGEST.as_millis() as u64 {
                return Err(AudioError::Unsupported("too long to measure".to_owned()));
            }
            if since.elapsed() >= budget {
                return Ok(false);
            }
        }
    }

    fn end_block(&mut self) {
        self.blocks.push((self.energy / self.filled as f64) as f32);
        (self.filled, self.energy) = (0, 0.0);
    }

    /// The root mean square of `points` equal parts of what was measured.
    pub fn levels(&self, points: usize) -> Vec<f32> {
        let n = self.blocks.len();
        if n == 0 {
            return Vec::new();
        }
        (0..points)
            .map(|i| {
                let from = i * n / points;
                let to = ((i + 1) * n / points).clamp(from + 1, n);
                (self.blocks[from..to].iter().sum::<f32>() / (to - from) as f32).sqrt()
            })
            .collect()
    }

    /// Full time resolution for Listening. Reuse the measurement buffer once
    /// the shorter playbar summary has been taken. One RMS value per 50 ms.
    pub fn into_envelope(mut self) -> Vec<f32> {
        for value in &mut self.blocks {
            *value = value.sqrt().clamp(0.0, 1.0);
        }
        self.blocks
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Mono 16-bit audio at 8 kHz.
    fn wav(samples: &[i16]) -> Vec<u8> {
        let bytes = samples.len() as u32 * 2;
        let mut out = Vec::new();
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + bytes).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&[1, 0, 1, 0]);
        out.extend_from_slice(&8000u32.to_le_bytes());
        out.extend_from_slice(&16000u32.to_le_bytes());
        out.extend_from_slice(&[2, 0, 16, 0]);
        out.extend_from_slice(b"data");
        out.extend_from_slice(&bytes.to_le_bytes());
        samples.iter().for_each(|s| out.extend_from_slice(&s.to_le_bytes()));
        out
    }

    #[test]
    fn the_loud_half_of_a_song_shows() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("song.wav");
        // Two seconds at a quarter, then two at a half.
        let samples: Vec<i16> = (0..32_000)
            .map(|i| if i < 16_000 { 8192 } else { 16384 } * if i % 2 == 0 { 1 } else { -1 })
            .collect();
        std::fs::write(&path, wav(&samples)).unwrap();
        let mut song = Loudness::open(&path).unwrap();
        let mut steps = 1;
        while !song.step(Duration::ZERO).unwrap() {
            steps += 1;
        }
        assert!(steps > 2, "it lets go between the steps");
        let levels = song.levels(8);
        assert_eq!(levels.len(), 8);
        for (i, level) in levels.iter().enumerate() {
            let wanted = if i < 4 { 0.25 } else { 0.5 };
            assert!((level - wanted).abs() < 0.01, "{i}: {level}");
        }
        // More points than there are blocks.
        assert_eq!(song.levels(360).len(), 360);
        let envelope = song.into_envelope();
        assert_eq!(envelope.len(), 80);
        assert_eq!(&envelope[..40], &[0.25; 40]);
        assert_eq!(&envelope[40..], &[0.5; 40]);
    }

    #[test]
    fn a_second_analysis_gets_each_sample_once_and_the_same_envelope() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("song.wav");
        let samples: Vec<i16> = (-8123..9482).collect();
        std::fs::write(&path, wav(&samples)).unwrap();
        let mut alone = Loudness::open(&path).unwrap();
        while !alone.step(Duration::ZERO).unwrap() {}
        let mut both = Loudness::open(&path).unwrap();
        assert_eq!(both.spec().channels, 1);
        let mut seen = Vec::new();
        let mut visit = |frame: &[f32]| {
            seen.extend_from_slice(frame);
            Ok(())
        };
        while !both.step_with(Duration::ZERO, &mut visit).unwrap() {}
        assert_eq!(seen.len(), samples.len());
        assert!(seen.iter().zip(samples).all(|(&x, s)| x == f32::from(s) / 32768.0));
        assert_eq!(both.levels(360), alone.levels(360));
        assert_eq!(both.into_envelope(), alone.into_envelope());
    }

    #[test]
    fn what_is_no_number_is_silence() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("song.wav");
        let mut file = wav(&[0; 16_000]);
        // 32-bit floating point, 8000 of them.
        (file[20], file[34]) = (3, 32);
        file[28..32].copy_from_slice(&32000u32.to_le_bytes());
        file[32] = 4;
        for (i, s) in file[44..].as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let bad = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1e30];
            *s = if i < 4000 { bad[i % 4] } else { 0.5 }.to_le_bytes();
        }
        std::fs::write(&path, file).unwrap();
        let mut song = Loudness::open(&path).unwrap();
        let mut seen = Vec::new();
        let mut visit = |frame: &[f32]| {
            seen.extend_from_slice(frame);
            Ok(())
        };
        while !song.step_with(Duration::ZERO, &mut visit).unwrap() {}
        assert_eq!(seen, [[0.0; 4000], [0.5; 4000]].concat());
        assert_eq!(song.levels(2), [0.0, 0.5]);
    }

    #[test]
    fn what_is_no_song_is_not_measured() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("song.wav");
        std::fs::write(&path, b"nothing to hear").unwrap();
        assert!(Loudness::open(&path).is_err());
        assert!(Loudness::open(&dir.path().join("gone.flac")).is_err());
    }
}
