//! Loudness law and click-free gain changes.

/// Perceptual volume to linear gain: volume cubed, with volume clamped to 0..=1.
pub fn cube_gain(volume: f32) -> f32 {
    let v = if volume.is_nan() { 0.0 } else { volume.clamp(0.0, 1.0) };
    v * v * v
}

/// Volume and mute changes ramp over this long.
pub const VOLUME_RAMP_MS: u32 = 15;
/// Pause, resume, seek and skip fade over this long.
pub const FADE_MS: u32 = 5;

/// A per-frame linear ramp: every channel of a frame gets the same gain. It lands exactly on
/// its target after the ramp length, so unity stays bit-exact. Allocation-free.
#[derive(Clone, Debug)]
pub struct Ramp {
    current: f32,
    target: f32,
    step: f32,
    remaining: u32,
    frames: u32,
}

impl Ramp {
    /// A 15 ms ramp resting at unity gain.
    pub fn new(rate: u32) -> Ramp {
        Ramp::with_duration(rate, VOLUME_RAMP_MS, 1.0)
    }

    /// A ramp of `ms` milliseconds (rounded to whole frames) resting at `gain`.
    pub fn with_duration(rate: u32, ms: u32, gain: f32) -> Ramp {
        let frames = ((rate as f64 * ms as f64 / 1000.0).round() as u32).max(1);
        Ramp { current: gain, target: gain, step: 0.0, remaining: 0, frames }
    }

    pub fn set_target(&mut self, gain: f32) {
        if gain != self.target {
            self.target = gain;
            self.remaining = self.frames;
            self.step = (gain - self.current) / self.frames as f32;
        }
    }

    pub fn current(&self) -> f32 {
        self.current
    }

    pub fn target(&self) -> f32 {
        self.target
    }

    pub fn settled(&self) -> bool {
        self.remaining == 0
    }

    /// The gain for the next frame; then moves one frame toward the target.
    #[inline]
    pub fn next_gain(&mut self) -> f32 {
        let g = self.current;
        if self.remaining > 0 {
            self.remaining -= 1;
            self.current = if self.remaining == 0 { self.target } else { self.current + self.step };
        }
        g
    }

    /// Multiplies each frame of interleaved `buf` by the ramp's gain for that frame.
    pub fn apply(&mut self, buf: &mut [f32], channels: usize) {
        let ch = channels.max(1);
        if self.settled() && self.current == 1.0 {
            return;
        }
        for frame in buf.chunks_exact_mut(ch) {
            let g = self.next_gain();
            for s in frame {
                *s *= g;
            }
        }
    }
}
