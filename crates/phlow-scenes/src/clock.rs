//! Where in the song the listener is.

use std::time::Instant;

/// So far apart, in seconds, two reports may be and still say the same.
const SAME: f64 = 0.02;

/// Seconds of the song as heard: `Player::heard` has taken the output delay off already.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clock {
    pub position: f64,
    pub at: Instant,
    pub playing: bool,
}

impl Clock {
    /// The clock to go on with after a new report. It stays the same one while the two agree, so
    /// that a report alone is no news to a scene.
    pub fn follow(self, new: Clock) -> Clock {
        let agrees =
            self.playing == new.playing && (new.position - self.heard(new.at)).abs() <= SAME;
        if agrees { self } else { new }
    }

    pub fn heard(&self, now: Instant) -> f64 {
        let since = if self.playing {
            now.saturating_duration_since(self.at).as_secs_f64()
        } else {
            0.0
        };
        self.position + since
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn small_corrections_keep_the_clock() {
        let start = Instant::now();
        let later = start + Duration::from_millis(250);
        let clock = Clock {
            position: 10.0,
            at: start,
            playing: true,
        };
        assert!((clock.heard(later) - 10.25).abs() < 1e-9);
        assert_eq!(
            clock.follow(Clock {
                position: 10.262,
                at: later,
                ..clock
            }),
            clock
        );
        let moved = Clock {
            position: 10.290,
            at: later,
            ..clock
        };
        assert_eq!(clock.follow(moved), moved);
        let paused = Clock {
            position: 10.25,
            at: later,
            playing: false,
        };
        assert_eq!(clock.follow(paused), paused);
        assert_eq!(paused.heard(later + Duration::from_secs(60)), 10.25);
        assert_eq!(
            paused.follow(Clock {
                at: later + Duration::from_secs(60),
                ..paused
            }),
            paused
        );
    }
}
