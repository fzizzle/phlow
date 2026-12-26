//! The water: what the sleeve has sent out, the drops on it, the wind and how calm it is.

use std::f64::consts::TAU;

use super::calm;
use super::music::{Sound, force};
use crate::colour::{ease, mix};

/// Values of the rings that are on their way, `SIGNAL_RATE` a second: over ten seconds, in which
/// they travel as far out as they ever did.
pub(super) const SIGNAL: usize = 330;
pub(super) const SIGNAL_RATE: usize = 30;
/// Steps of 1/60 s for one value.
const PER_VALUE: u32 = 60 / SIGNAL_RATE as u32;
pub(super) const DROPS: usize = 40;
/// A heard second that stands still sends its drop once.
const SAME: f64 = 5.5 / 60.0;
/// After so much, every lookup in the tiles comes round to the same place.
const BLOW_ROUND: f64 = 10_000.0;
const DRIFT_ROUND: f64 = 500_000.0;

pub(super) struct Water {
    /// What the sleeve has sent out, newest first, one value a step.
    pub signal: [f32; SIGNAL],
    /// Of the next step, how much has passed.
    frac: f32,
    /// Steps since the newest value of the signal.
    steps: u32,
    /// 0 plays the song, 1 is a mirror.
    pub calm: f32,
    pub breath: f32,
    pub storm: f32,
    pub blow: f64,
    pub drift: f64,
    /// x, z, age, strength.
    pub drops: Vec<[f32; 4]>,
    phase: f64,
    push: f32,
    /// The second of the song in which drops fell last.
    fell: f64,
    /// Steps until drops may fall again.
    wait: u32,
    salt: u64,
}

impl Water {
    pub fn new(drift: f64) -> Self {
        Self {
            signal: [0.0; SIGNAL],
            frac: 0.0,
            steps: 0,
            calm: 1.0,
            breath: 0.3,
            storm: 0.4,
            blow: 0.0,
            drift,
            drops: Vec::with_capacity(DROPS),
            phase: 0.0,
            push: 0.0,
            fell: f64::NEG_INFINITY,
            wait: 0,
            salt: 1,
        }
    }

    /// Fills the rings as if the song had played up to `at`. The storm stays. On a calm lake the
    /// breath and the wind stay too, so nothing that shows jumps.
    pub fn prefill(&mut self, sound: &dyn Fn(f64) -> Sound, at: f64) {
        self.push = 0.0;
        self.phase = 0.0;
        self.steps = 0;
        // Also the seconds before the oldest value, in which the push comes up.
        let warm = (4.0 * calm::PUSH_DOWN * 60.0) as usize;
        for i in (0..SIGNAL * PER_VALUE as usize + warm).rev() {
            let second = at - i as f64 / 60.0;
            self.send(if second < 0.0 {
                0.0
            } else {
                sound(second).ring
            });
        }
        if self.calm < 1.0 {
            self.breath = sound(at).loud;
            self.blow = at % BLOW_ROUND;
        }
    }

    /// `sound` is `None` while paused, without rows and with reduced motion. `reach` is width over
    /// height.
    pub fn advance(&mut self, dt: f32, at: f64, reach: f32, sound: Option<&dyn Fn(f64) -> Sound>) {
        let settle = if sound.is_some() { -dt / 1.5 } else { dt / 3.4 };
        self.calm = (self.calm + settle).clamp(0.0, 1.0);
        self.frac += dt * 60.0;
        while self.frac >= 1.0 {
            self.frac -= 1.0;
            let second = at - f64::from(self.frac) / 60.0;
            // Its drops are as old at the end of this picture at any rate of the screen.
            let age = (self.frac + 1.0) / 60.0 - dt;
            self.step(second, sound.map(|sound| sound(second)), reach, age);
        }
        let alive = f64::from(self.alive() * dt);
        let storm = f64::from(self.storm);
        self.blow += alive * (calm::BLOW + calm::BLOW_STORM * storm);
        self.drift += alive * (calm::DRIFT + calm::DRIFT_STORM * storm);
        if self.blow >= BLOW_ROUND {
            self.blow -= BLOW_ROUND;
        }
        if self.drift >= DRIFT_ROUND {
            self.drift -= DRIFT_ROUND;
        }
        self.drops.retain_mut(|drop| {
            drop[2] += dt;
            drop[2] <= calm::RING_LIFE
        });
    }

    pub fn touch(&mut self, x: f32, z: f32) {
        self.add(x, z, 0.0, 0.2);
    }

    /// How far the next value of the signal has come, 0 to 1.
    pub fn signal_frac(&self) -> f32 {
        (self.steps as f32 + self.frac) / PER_VALUE as f32
    }

    /// How much of the song the water shows.
    pub fn alive(&self) -> f32 {
        1.0 - ease(self.calm)
    }

    pub fn rests(&self) -> bool {
        self.calm >= 1.0 && self.drops.is_empty()
    }

    /// 1/60 s of the song. `age` is that of its drops before this picture.
    fn step(&mut self, second: f64, sound: Option<Sound>, reach: f32, age: f32) {
        self.send(sound.map_or(0.0, |s| s.ring));
        self.wait = self.wait.saturating_sub(1);
        if let Some(s) = sound {
            self.storm += (s.weather - self.storm) * share(calm::WEATHER);
        }
        let loud = sound.map_or(0.3, |s| s.loud);
        let seconds = if loud > self.breath {
            calm::BREATH_IN
        } else {
            calm::BREATH_OUT
        };
        self.breath += (loud - self.breath) * share(seconds);

        let Some(s) = sound else { return };
        // One drop, only on a clear start, and long after the one before.
        let heard = (second - self.fell).abs() < SAME;
        if s.onset <= 0.34 || s.onset <= s.before + 0.05 || heard || self.wait > 0 {
            return;
        }
        self.fell = second;
        let z = 1.5 + 5.5 * self.random().powf(1.4);
        let half = 0.5 * f64::from(reach) * z;
        let x = (self.random() * 2.0 - 1.0) * half * 0.96;
        let strength = (0.045 + 0.15 * s.onset * (0.4 + s.top)) * (0.5 + 0.9 * force(s.loud));
        self.add(x as f32, z as f32, age, strength);
        let wait = calm::DROP_WAIT + calm::DROP_SPREAD * self.random() as f32;
        self.wait = (wait * 60.0).ceil() as u32;
    }

    /// One step of the ring that leaves the sleeve.
    fn send(&mut self, v: f32) {
        let seconds = if v > self.push {
            calm::PUSH_UP
        } else {
            calm::PUSH_DOWN
        };
        self.push += (v - self.push) * share(seconds);
        let waves = mix(calm::WAVES[0], calm::WAVES[1], self.storm);
        self.phase = (self.phase + f64::from(waves) / 60.0 * TAU) % TAU;
        self.steps += 1;
        if self.steps < PER_VALUE {
            return;
        }
        self.steps = 0;
        self.signal.copy_within(..SIGNAL - 1, 1);
        self.signal[0] = self.push * self.phase.sin() as f32 * calm::RING_STRENGTH;
    }

    fn add(&mut self, x: f32, z: f32, age: f32, strength: f32) {
        if self.drops.len() >= DROPS {
            self.drops.remove(0);
        }
        self.drops.push([x, z, age, strength]);
    }

    /// Over 0 and under 1.
    fn random(&mut self) -> f64 {
        self.salt = self.salt * 16_807 % 2_147_483_647;
        self.salt as f64 / 2_147_483_647.0
    }
}

/// How much of the way a follower with this time constant goes in one step.
fn share(seconds: f32) -> f32 {
    1.0 - (-1.0 / (seconds * 60.0)).exp()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn made_up(second: f64) -> Sound {
        let hit = (second * 60.0).round() as i64 % 30 == 0;
        Sound {
            ring: 0.5,
            loud: 0.63,
            onset: if hit { 0.8 } else { 0.0 },
            before: 0.0,
            top: 0.6,
            weather: 0.5,
        }
    }

    fn water() -> Water {
        let mut water = Water::new(0.0);
        water.storm = 0.5;
        water
    }

    fn near(got: f32, want: f32, within: f32) {
        assert!((got - want).abs() <= within, "{got} is not {want}");
    }

    /// Pictures of `dt` from the second 0 on.
    fn play(water: &mut Water, pictures: usize, dt: f32, sound: &dyn Fn(f64) -> Sound) {
        for i in 0..pictures {
            water.advance(dt, i as f64 * f64::from(dt), 1.6, Some(sound));
        }
    }

    #[test]
    fn rings_leave_the_sleeve() {
        let mut water = water();
        water.prefill(&made_up, 100.0);
        for (index, want) in [(0, -0.0016), (1, 0.0001), (100, 0.0037), (329, 0.0160)] {
            near(water.signal[index], want, 0.0005);
        }
    }

    #[test]
    fn rings_only_move_outwards() {
        let mut water = water();
        water.signal[0] = 9.0;
        let mut age = -1.0;
        for i in 0..100 {
            water.advance(1.0 / 80.0, f64::from(i) / 80.0, 1.6, None);
            let index = water
                .signal
                .iter()
                .position(|v| *v == 9.0)
                .expect("the mark");
            let now = index as f32 - 1.0 + water.signal_frac();
            if i > 0 {
                near(now - age, 0.375, 0.001);
            }
            age = now;
        }
    }

    /// The seconds at which drops fell while playing for so long.
    fn falls(water: &mut Water, seconds: u32, sound: &dyn Fn(f64) -> Sound) -> Vec<f64> {
        let mut falls = Vec::new();
        for i in 0..seconds * 60 {
            let at = f64::from(i) / 60.0;
            water.advance(1.0 / 60.0, at, 1.6, Some(sound));
            // Young drops are those of this picture.
            let new = water.drops.iter().filter(|drop| drop[2] < 1.0 / 30.0);
            falls.extend(new.map(|_| at).take(1));
        }
        falls.dedup_by(|a, b| *a - *b < 0.05);
        falls
    }

    #[test]
    fn drops_are_six_seconds_apart_whatever_the_song() {
        // A hit every sixth of a second, loud and busy.
        let song = |second: f64| Sound {
            onset: if (second * 60.0).round() as i64 % 10 == 0 {
                1.0
            } else {
                0.0
            },
            loud: 0.9,
            weather: 1.0,
            ..made_up(second)
        };
        let mut water = water();
        let falls = falls(&mut water, 120, &song);
        assert!((10..=20).contains(&falls.len()), "{falls:?}");
        for pair in falls.windows(2) {
            assert!(pair[1] - pair[0] >= 6.0 - 1e-6, "{falls:?}");
            assert!(pair[1] - pair[0] <= 10.3, "{falls:?}");
        }
    }

    #[test]
    fn drops_fall_on_clear_starts() {
        let mut water = water();
        play(&mut water, 180, 1.0 / 60.0, &made_up);
        assert_eq!(water.drops.len(), 1);

        let mut steady = self::water();
        play(&mut steady, 180, 1.0 / 60.0, &|s| Sound {
            onset: 0.8,
            before: 0.8,
            ..made_up(s)
        });
        assert!(steady.drops.is_empty());
    }

    #[test]
    fn a_second_that_waits_is_heard_once() {
        let mut water = water();
        for _ in 0..60 {
            water.advance(1.0 / 60.0, 7.0, 1.6, Some(&made_up));
        }
        assert_eq!(water.drops.len(), 1);
    }

    #[test]
    fn the_first_drop_is_the_approved_one() {
        let mut water = water();
        water.advance(
            1.0 / 60.0,
            0.0,
            1.6,
            Some(&|s| Sound {
                loud: 0.7,
                ..made_up(s)
            }),
        );
        assert_eq!(water.drops.len(), 1);
        for (drop, want) in water.drops.iter().zip([[-0.8489, 1.5]]) {
            near(drop[0], want[0], 0.0005);
            near(drop[1], want[1], 0.0005);
            near(drop[3], 0.1457, 0.0005);
        }
    }

    #[test]
    fn the_screen_s_rate_changes_nothing() {
        // 4.9 s in pictures at `rate`, the last one cut short so that all end together.
        let run = |rate: f64| {
            let mut water = water();
            let (mut at, end) = (0.0, 4.9);
            while end - at > 1e-6 {
                let dt = f64::min(1.0 / rate, end - at);
                at += dt;
                water.advance(dt as f32, at, 1.6, Some(&made_up));
            }
            water
        };
        // As the shader reads it.
        let read = |water: &Water, age: f32| {
            let index = SIGNAL_RATE as f32 * age + 1.0 - water.signal_frac();
            let i = index.floor() as usize;
            mix(water.signal[i], water.signal[i + 1], index - i as f32)
        };
        let first = run(60.0);
        assert!(!first.drops.is_empty());
        for rate in [53.0, 80.0, 125.0] {
            let other = run(rate);
            for k in 0..400 {
                let age = k as f32 * 0.01;
                near(read(&other, age), read(&first, age), 0.002);
            }
            near(other.storm, first.storm, 0.002);
            near(other.breath, first.breath, 0.002);
            assert_eq!(other.drops.len(), first.drops.len(), "at {rate} Hz");
            for (a, b) in other.drops.iter().zip(&first.drops) {
                assert_eq!((a[0], a[1]), (b[0], b[1]), "at {rate} Hz");
                near(a[2], b[2], 0.0005);
            }
        }
    }

    #[test]
    fn it_settles_and_wakes() {
        let mut water = water();
        play(&mut water, 60, 1.0 / 60.0, &made_up);
        near(water.alive(), 0.7407, 0.001);

        let mut water = self::water();
        water.calm = 0.0;
        let quiet = |water: &mut Water, pictures: usize| {
            for _ in 0..pictures {
                water.advance(1.0 / 60.0, 0.0, 1.6, None);
            }
        };
        quiet(&mut water, 198);
        assert!(!water.rests());
        quiet(&mut water, 12);
        assert!(water.rests());
    }

    #[test]
    fn touches_never_pile_up() {
        let mut water = water();
        for i in 0..100 {
            water.touch(i as f32, 2.0);
        }
        assert_eq!(water.drops.len(), DROPS);
        assert_eq!(water.drops[0][0], 60.0);
        for _ in 0..(calm::RING_LIFE * 60.0) as usize + 6 {
            water.advance(1.0 / 60.0, 0.0, 1.6, None);
        }
        assert!(water.drops.is_empty());
    }

    #[test]
    fn the_sums_come_round() {
        let mut water = water();
        water.calm = 0.0;
        water.blow = 9_999.999;
        water.drift = 499_999.999;
        water.advance(1.0 / 60.0, 1.0, 1.6, Some(&made_up));
        assert!((0.0..1.0).contains(&water.blow), "{}", water.blow);
        assert!((0.0..1.0).contains(&water.drift), "{}", water.drift);
    }
}
