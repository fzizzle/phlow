//! What a machine that cannot keep up gives away.

use std::time::Duration;

/// How to draw from now on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Step {
    /// The share of the pixels.
    pub quality: f32,
    /// So many times the usual refreshes for each picture.
    pub times: u32,
    /// Hardly anything moves any more.
    pub still: bool,
}

const STEPS: [Step; 6] = [
    Step {
        quality: 1.0,
        times: 1,
        still: false,
    },
    Step {
        quality: 0.6,
        times: 1,
        still: false,
    },
    Step {
        quality: 0.36,
        times: 1,
        still: false,
    },
    Step {
        quality: 0.36,
        times: 2,
        still: false,
    },
    Step {
        quality: 0.36,
        times: 3,
        still: false,
    },
    Step {
        quality: 0.36,
        times: 3,
        still: true,
    },
];

/// Counts the late pictures and goes down the steps, never up. The host makes a new one when the
/// window has another size or the view is left.
#[derive(Default)]
pub struct Pace {
    slow: f32,
    step: usize,
    /// The last picture took longer than a hitch.
    long: bool,
}

/// One gap longer than this is a pause or a hitch and says nothing of the machine. Two in a row
/// do.
const HITCH: Duration = Duration::from_millis(250);
/// Compositors give a window that nobody sees about one picture a second. That says nothing.
const UNSEEN: Duration = Duration::from_millis(900);

impl Pace {
    /// A picture that came so long after the last one, and how long that should have been.
    pub fn frame(&mut self, asked: Duration, came: Duration) {
        let long = came > HITCH;
        let late = came > asked.mul_f32(1.4) && (!long || self.long && came < UNSEEN);
        self.long = long;
        self.slow = if late {
            self.slow + 1.0
        } else {
            (self.slow - 0.5).max(0.0)
        };
        if self.slow >= 70.0 {
            self.slow = 0.0;
            self.step = (self.step + 1).min(STEPS.len() - 1);
        }
    }

    pub fn step(&self) -> Step {
        STEPS[self.step]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ASKED: Duration = Duration::from_micros(16_700);

    /// So many pictures that took so many times what was asked for.
    fn frames(pace: &mut Pace, count: usize, times: f32) {
        for _ in 0..count {
            let asked = ASKED * pace.step().times;
            pace.frame(asked, asked.mul_f32(times));
        }
    }

    #[test]
    fn a_slow_machine_steps_down_and_stays() {
        let mut pace = Pace::default();
        let step = |quality, times, still| Step {
            quality,
            times,
            still,
        };
        for _ in 0..69 {
            pace.frame(ASKED, Duration::from_millis(34));
        }
        assert_eq!(pace.step(), step(1.0, 1, false));
        pace.frame(ASKED, Duration::from_millis(34));
        assert_eq!(pace.step(), step(0.6, 1, false));
        frames(&mut pace, 1000, 1.0);
        assert_eq!(pace.step(), step(0.6, 1, false));
        for down in [
            step(0.36, 1, false),
            step(0.36, 2, false),
            step(0.36, 3, false),
            step(0.36, 3, true),
        ] {
            frames(&mut pace, 70, 2.0);
            assert_eq!(pace.step(), down);
        }
        frames(&mut pace, 200, 2.0);
        assert_eq!(pace.step(), step(0.36, 3, true));
    }

    #[test]
    fn a_hitch_is_not_a_slow_machine() {
        let mut pace = Pace::default();
        for _ in 0..1000 {
            pace.frame(ASKED, Duration::from_millis(300));
            frames(&mut pace, 1, 1.0);
            pace.frame(ASKED, Duration::from_millis(995));
        }
        for _ in 0..1000 {
            pace.frame(ASKED, Duration::from_millis(995));
        }
        for _ in 0..1000 {
            frames(&mut pace, 3, 1.0);
            frames(&mut pace, 1, 2.0);
        }
        assert_eq!(pace.step().quality, 1.0);
    }

    #[test]
    fn three_pictures_a_second_is_a_slow_machine() {
        let mut pace = Pace::default();
        for _ in 0..70 {
            pace.frame(ASKED, Duration::from_millis(330));
        }
        assert_eq!(pace.step().quality, 1.0);
        pace.frame(ASKED, Duration::from_millis(330));
        assert_eq!(pace.step().quality, 0.6);
    }
}
