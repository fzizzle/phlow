//! Critically damped, retargetable cover stack motion in double precision.

/// Default angular frequency `ω = sqrt(stiffness)` for Glass (`stiffness = 400`).
pub const DEFAULT_OMEGA: f64 = 20.0;
/// Maximum step delta time in seconds (45 ms).
pub const MAX_DT: f64 = 0.045;
/// Position tolerance below which the spring sleeps (together with [`SLEEP_VELOCITY`]).
pub const SLEEP_ERROR: f64 = 0.0008;
/// Velocity tolerance below which the spring sleeps (together with [`SLEEP_ERROR`]).
pub const SLEEP_VELOCITY: f64 = 0.04;
/// Distance above which [`CoverMotion::retarget`] jumps directly instead of animating.
pub const JUMP_THRESHOLD: f64 = 6.0;

/// Compute angular frequency `ω = sqrt(stiffness)` from a theme spring's stiffness.
pub fn omega_from_stiffness(stiffness: f32) -> f64 {
    if stiffness.is_finite() && stiffness > 0.0 {
        (stiffness as f64).sqrt()
    } else {
        DEFAULT_OMEGA
    }
}

/// Analytic critically damped spring over record slot indices (`0..=last`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CoverMotion {
    pub pos: f64,
    pub vel: f64,
    pub target: f64,
    last: f64,
}

impl CoverMotion {
    /// Start settled at `slot` (clamped into `0..n`).
    pub fn new(slot: usize, n: usize) -> Self {
        let last = n.saturating_sub(1);
        let p = slot.min(last) as f64;
        Self {
            pos: p,
            vel: 0.0,
            target: p,
            last: last as f64,
        }
    }

    /// Valid highest slot index (`n.saturating_sub(1)`).
    pub fn last_slot(&self) -> usize {
        self.last as usize
    }

    /// Update the record count and clamp position/target to the new bounds.
    pub fn set_count(&mut self, n: usize) {
        self.last = n.saturating_sub(1) as f64;
        if self.pos >= self.last {
            self.pos = self.last;
            if self.vel > 0.0 {
                self.vel = 0.0;
            }
        }
        if self.pos <= 0.0 {
            self.pos = 0.0;
            if self.vel < 0.0 {
                self.vel = 0.0;
            }
        }
        self.target = self.target.clamp(0.0, self.last);
    }

    /// True while the spring has not yet settled on its target.
    pub fn is_moving(&self) -> bool {
        self.pos != self.target || self.vel != 0.0
    }

    /// Stop motion in place (e.g. on pointer down) without rounding `pos`.
    pub fn interrupt(&mut self) {
        self.target = self.pos;
        self.vel = 0.0;
    }

    /// Retarget the spring to a rounded, clamped slot.
    ///
    /// Short retargets (`<= 6` slots) preserve velocity; longer jumps snap
    /// immediately and clear velocity.
    pub fn retarget(&mut self, to: f64) {
        if !to.is_finite() {
            return;
        }
        let dest = to.round().clamp(0.0, self.last);
        if (dest - self.pos).abs() > JUMP_THRESHOLD {
            self.pos = dest;
            self.target = dest;
            self.vel = 0.0;
        } else {
            self.target = dest;
        }
    }

    /// Hand a release target and initial velocity (e.g. from a flick) to the spring.
    pub fn retarget_with_velocity(&mut self, to: f64, velocity: f64) {
        self.vel = if velocity.is_finite() { velocity } else { 0.0 };
        self.retarget(to);
    }

    /// Jump directly to a clamped continuous position and clear velocity.
    ///
    /// Used for direct manipulation (drag, continuous scroll, scrubber) as well
    /// as reduced-motion / motion-disabled slot jumps.
    pub fn jump_to(&mut self, to: f64) {
        if !to.is_finite() {
            return;
        }
        let clamped = to.clamp(0.0, self.last);
        self.pos = clamped;
        self.target = clamped;
        self.vel = 0.0;
    }

    /// Advance the critically damped spring by `dt` seconds at angular frequency `omega`.
    ///
    /// Returns `true` while still moving (another frame should be scheduled),
    /// or `false` once settled on `target`.
    pub fn step(&mut self, dt: f64, omega: f64) -> bool {
        if self.pos == self.target && self.vel == 0.0 {
            return false;
        }
        if !omega.is_finite() || omega <= 0.0 {
            self.pos = self.target;
            self.vel = 0.0;
            return false;
        }

        let x = self.pos - self.target;
        if x == 0.0 {
            self.vel = 0.0;
            return false;
        }

        let dt = if dt.is_finite() {
            dt.clamp(0.0, MAX_DT)
        } else {
            0.0
        };

        let c = self.vel + omega * x;
        let e = (-omega * dt).exp();
        let mut next_pos = self.target + (x + c * dt) * e;
        let mut next_vel = (self.vel - omega * c * dt) * e;

        // Hard ends: clamp to the boundary and cancel only outward velocity,
        // allowing motion toward a still-pending inward target to continue.
        if next_pos <= 0.0 {
            next_pos = 0.0;
            if next_vel < 0.0 {
                next_vel = 0.0;
            }
        }
        if next_pos >= self.last {
            next_pos = self.last;
            if next_vel > 0.0 {
                next_vel = 0.0;
            }
        }

        // Guard against overshooting/crossing the goal, or sleep within tolerance.
        let crossed =
            (x < 0.0 && next_pos >= self.target) || (x > 0.0 && next_pos <= self.target);
        let settled =
            (next_pos - self.target).abs() < SLEEP_ERROR && next_vel.abs() < SLEEP_VELOCITY;

        if crossed || settled {
            self.pos = self.target;
            self.vel = 0.0;
            return false;
        }

        self.pos = next_pos;
        self.vel = next_vel;
        true
    }
}
