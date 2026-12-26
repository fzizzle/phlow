//! GPUI-free pointer drag, click/tap release, discrete wheel, and continuous pixel scroll state.

use std::time::{Duration, Instant};

/// Pinned Linux GPUI `SCROLL_LINES`: one physical wheel notch equals 3 lines.
pub const SCROLL_LINES: f64 = 3.0;
/// Idle timeout (ms) after which accumulated wheel residue resets.
pub const WHEEL_RESET_MS: u64 = 155;
/// Maximum discrete steps emitted by a single wheel event.
pub const WHEEL_MAX_STEPS: i32 = 4;
/// Pixels per cover slot for continuous pixel/touchpad scrolling.
pub const PIXEL_STEP_PX: f64 = 80.0;
/// Idle timeout (ms) after which a continuous touchpad scroll without `Ended` snaps to nearest.
pub const TOUCH_IDLE_MS: u64 = 100;
/// Horizontal travel threshold (logical px) before a press becomes a drag.
pub const DRAG_THRESHOLD_PX: f64 = 5.0;
/// Stationary hold duration (ms) above which flick velocity zeroes out.
pub const DRAG_HOLD_MS: u64 = 90;
/// Maximum tracked drag/touch flick velocity in covers per second.
pub const MAX_FLING_VELOCITY: f64 = 18.0;
/// Projection horizon (seconds) for flick target calculation: `round(pos + 0.16 * v)`.
pub const FLING_PROJECTION_SECS: f64 = 0.16;
/// Maximum `|pos - slot|` distance for a tap on the nearest cover to trigger play.
pub const TAP_PLAY_TOLERANCE: f64 = 0.2;

/// Logical pixels per cover slot when dragging, clamped to `96..=260`.
pub fn drag_unit(cover: f32) -> f64 {
    (cover as f64 * 0.47).clamp(96.0, 260.0)
}

/// Choose the dominant scroll axis (`x` if `|x| > |y|`, otherwise `y`).
pub fn dominant_axis(dx: f64, dy: f64) -> f64 {
    if dx.abs() > dy.abs() { dx } else { dy }
}

/// Spring release parameters produced by a drag flick, touch end, or cancellation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Release {
    pub target: f64,
    pub velocity: f64,
}

/// High-level outcome of completing a pointer gesture on the cover rail.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PointerOutcome {
    /// No active capture was present.
    None,
    /// Drag release carrying projected target and flick velocity.
    Fling(Release),
    /// Valid tap on a non-playing/off-centre sleeve: centre that record.
    Focus(usize),
    /// Valid tap on the centred front sleeve (`|pos - slot| < 0.2`): play it.
    Play(usize),
    /// Blank press, outside release, revision change, or cancellation: settle quietly.
    Settle(Release),
}

/// Pointer press / drag / flick tracker for the cover stack rail.
#[derive(Clone, Debug, Default)]
pub struct Drag {
    active: bool,
    dragging: bool,
    start_x: f64,
    last_x: f64,
    origin: f64,
    pos: f64,
    vel: f64,
    last_t: Option<Instant>,
    down_slot: Option<usize>,
    down_rev: u64,
}

impl Drag {
    /// Begin pointer capture at `x` with current continuous stack position `pos`.
    pub fn down(&mut self, x: f64, pos: f64, now: Instant) {
        self.down_on(x, pos, now, None, 0);
    }

    /// Begin pointer capture while recording the hit sleeve slot and snapshot revision.
    pub fn down_on(
        &mut self,
        x: f64,
        pos: f64,
        now: Instant,
        slot: Option<usize>,
        revision: u64,
    ) {
        self.active = true;
        self.dragging = false;
        self.start_x = x;
        self.last_x = x;
        self.origin = pos;
        self.pos = pos;
        self.vel = 0.0;
        self.last_t = Some(now);
        self.down_slot = slot;
        self.down_rev = revision;
    }

    /// True while a pointer press is captured.
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// True once horizontal travel has exceeded [`DRAG_THRESHOLD_PX`].
    pub fn is_dragging(&self) -> bool {
        self.active && self.dragging
    }

    /// Sleeve hit recorded on pointer down, if any.
    pub fn down_slot(&self) -> Option<usize> {
        self.down_slot
    }

    /// Snapshot revision recorded on pointer down.
    pub fn down_revision(&self) -> u64 {
        self.down_rev
    }

    /// Process pointer movement.
    ///
    /// Returns `Some(new_pos)` once horizontal travel exceeds 5 px, or `None`
    /// while still within the tap dead-zone or when no capture is active.
    pub fn moved(&mut self, x: f64, now: Instant, unit: f64) -> Option<f64> {
        if !self.active || !x.is_finite() || !unit.is_finite() || unit <= 0.0 {
            return None;
        }
        if !self.dragging {
            if (self.start_x - x).abs() > DRAG_THRESHOLD_PX {
                self.dragging = true;
                self.vel = 0.0;
            } else {
                return None;
            }
        }
        let dt = self
            .last_t
            .map(|t| now.saturating_duration_since(t).as_secs_f64())
            .unwrap_or(0.0)
            .max(0.005);
        let inst_v = (self.last_x - x) / unit / dt;
        self.vel = (0.55 * self.vel + 0.45 * inst_v).clamp(-MAX_FLING_VELOCITY, MAX_FLING_VELOCITY);
        self.pos = self.origin + (self.start_x - x) / unit;
        self.last_x = x;
        self.last_t = Some(now);
        Some(self.pos)
    }

    /// Same as [`Drag::moved`], clamping the returned position to hard ends `0..=last`.
    pub fn moved_clamped(&mut self, x: f64, now: Instant, unit: f64, last: f64) -> Option<f64> {
        let p = self.moved(x, now, unit)?;
        let clamped = p.clamp(0.0, last.max(0.0));
        self.pos = clamped;
        Some(clamped)
    }

    /// Complete a pointer gesture and return a [`Release`] if it was a drag.
    ///
    /// Returns `None` if no capture was active or the press never exceeded the
    /// drag threshold (i.e. it was a tap).
    pub fn up(&mut self, now: Instant) -> Option<Release> {
        if !self.active {
            return None;
        }
        self.active = false;
        let was_dragging = self.dragging;
        self.dragging = false;
        self.down_slot = None;
        if !was_dragging {
            self.vel = 0.0;
            return None;
        }
        let held = self
            .last_t
            .is_some_and(|t| now.saturating_duration_since(t) > Duration::from_millis(DRAG_HOLD_MS));
        let velocity = if held { 0.0 } else { self.vel };
        self.vel = 0.0;
        let target = (self.pos + FLING_PROJECTION_SECS * velocity).round();
        Some(Release { target, velocity })
    }

    /// Cancel an active capture (e.g. lost window activation, view change, or
    /// revision change). Never triggers play; returns a zero-velocity settle.
    pub fn cancel(&mut self) -> Option<Release> {
        if !self.active {
            return None;
        }
        self.active = false;
        self.dragging = false;
        self.down_slot = None;
        self.vel = 0.0;
        Some(Release {
            target: self.pos.round(),
            velocity: 0.0,
        })
    }

    /// Complete a pointer release with hit-test and revision validation.
    ///
    /// - Drag releases project with flick velocity (unless revision changed).
    /// - Taps require the same hit slot on press and release in the same revision.
    /// - Play requires that slot to be nearest with `|pos - slot| < 0.2`.
    /// - Other valid taps centre that record; blank/outside/cancelled presses never play.
    pub fn finish(
        &mut self,
        now: Instant,
        release_slot: Option<usize>,
        release_rev: u64,
        current_pos: f64,
    ) -> PointerOutcome {
        if !self.active {
            return PointerOutcome::None;
        }
        if self.dragging {
            if release_rev != self.down_rev {
                let settle = self.cancel().unwrap_or(Release {
                    target: current_pos.round(),
                    velocity: 0.0,
                });
                return PointerOutcome::Settle(Release {
                    target: current_pos.round(),
                    velocity: settle.velocity,
                });
            }
            return match self.up(now) {
                Some(r) => PointerOutcome::Fling(r),
                None => PointerOutcome::None,
            };
        }

        let down_slot = self.down_slot;
        let down_rev = self.down_rev;
        self.active = false;
        self.dragging = false;
        self.down_slot = None;
        self.vel = 0.0;

        if release_rev != down_rev {
            return PointerOutcome::Settle(Release {
                target: current_pos.round(),
                velocity: 0.0,
            });
        }

        match (down_slot, release_slot) {
            (Some(a), Some(b)) if a == b => {
                let slot_f = a as f64;
                let nearest = current_pos.round() as isize == a as isize;
                if nearest && (current_pos - slot_f).abs() < TAP_PLAY_TOLERANCE {
                    PointerOutcome::Play(a)
                } else {
                    PointerOutcome::Focus(a)
                }
            }
            _ => PointerOutcome::Settle(Release {
                target: current_pos.round(),
                velocity: 0.0,
            }),
        }
    }
}

/// Signed line-wheel accumulator for discrete notched scroll events.
#[derive(Clone, Debug, Default)]
pub struct Wheel {
    acc: f64,
    last_t: Option<Instant>,
}

impl Wheel {
    /// Accumulate a signed GPUI line delta (negated once internally) and return
    /// complete cover notches clamped to `-4..=4`.
    ///
    /// Resets residue on direction reversal or after 155 ms idle, and discards
    /// excess whole notches beyond the per-event cap while keeping fractional residue.
    pub fn lines(&mut self, delta: f64, now: Instant) -> i32 {
        if !delta.is_finite() || delta == 0.0 {
            return 0;
        }
        let d = -delta;
        let expired = self
            .last_t
            .is_some_and(|t| now.saturating_duration_since(t) > Duration::from_millis(WHEEL_RESET_MS));
        let reversed = self.acc != 0.0 && d.signum() != self.acc.signum();
        if expired || reversed {
            self.acc = 0.0;
        }
        self.last_t = Some(now);
        self.acc += d;
        let whole = (self.acc / SCROLL_LINES).trunc();
        if whole != 0.0 {
            self.acc -= whole * SCROLL_LINES;
            let cap = WHEEL_MAX_STEPS as f64;
            whole.clamp(-cap, cap) as i32
        } else {
            0
        }
    }

    /// Select the dominant axis from `(dx, dy)` and feed it to [`Wheel::lines`].
    pub fn lines_xy(&mut self, dx: f64, dy: f64, now: Instant) -> i32 {
        self.lines(dominant_axis(dx, dy), now)
    }

    /// Clear any pending fractional wheel residue.
    pub fn reset(&mut self) {
        self.acc = 0.0;
        self.last_t = None;
    }
}

/// Touchpad / continuous pixel scroll phase (GPUI-free equivalent of `TouchPhase`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollPhase {
    Started,
    Moved,
    Ended,
    Cancelled,
}

/// Outcome of a continuous pixel scroll event.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TouchOutcome {
    None,
    Move(f64),
    Release(Release),
}

/// Continuous pixel-scroll handler for touchpads.
///
/// Moves fractionally by `-delta / 80`, tracks velocity for explicit `Ended`
/// projection once (preventing double momentum), and settles to the nearest
/// slot on cancel or 100 ms of idle (covering Wayland streams that only emit `Moved`).
#[derive(Clone, Debug, Default)]
pub struct TouchScroll {
    active: bool,
    projected: bool,
    had_platform_momentum: bool,
    vel: f64,
    last_t: Option<Instant>,
}

impl TouchScroll {
    /// True while a continuous scroll stream is active and awaiting end/idle settle.
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// When the stream counts as finished unless another event arrives.
    pub fn idle_at(&self) -> Option<Instant> {
        self.active.then_some(self.last_t?).map(|t| t + Duration::from_millis(TOUCH_IDLE_MS))
    }

    /// Explicitly start a touch scroll gesture.
    pub fn start(&mut self, now: Instant) {
        self.active = true;
        self.projected = false;
        self.had_platform_momentum = false;
        self.vel = 0.0;
        self.last_t = Some(now);
    }

    /// Apply a continuous pixel delta `(dx, dy)` to `pos`, returning the new continuous position.
    pub fn move_pixels(
        &mut self,
        dx: f64,
        dy: f64,
        is_momentum: bool,
        pos: f64,
        now: Instant,
    ) -> Option<f64> {
        let delta = dominant_axis(dx, dy);
        if !delta.is_finite() || !pos.is_finite() {
            return None;
        }
        if !self.active {
            self.active = true;
            self.projected = false;
            self.had_platform_momentum = false;
            self.vel = 0.0;
            self.last_t = None;
        }
        let step = -delta / PIXEL_STEP_PX;
        let next_pos = pos + step;

        if is_momentum {
            // Respect OS/platform momentum directly without layering a second flick projection.
            self.had_platform_momentum = true;
            self.vel = 0.0;
        } else if step != 0.0 {
            let expired = self.last_t.is_some_and(|t| {
                now.saturating_duration_since(t) > Duration::from_millis(TOUCH_IDLE_MS)
            });
            let reversed = self.vel != 0.0 && step.signum() != self.vel.signum();
            if expired || reversed {
                self.vel = 0.0;
            }
            if let Some(prev_t) = self.last_t {
                let dt = now.saturating_duration_since(prev_t).as_secs_f64().max(0.005);
                let inst_v = step / dt;
                self.vel = (0.55 * self.vel + 0.45 * inst_v)
                    .clamp(-MAX_FLING_VELOCITY, MAX_FLING_VELOCITY);
            }
        }
        if step != 0.0 || self.last_t.is_none() {
            self.last_t = Some(now);
        }
        Some(next_pos)
    }

    /// Handle an explicit gesture end, projecting at most once.
    pub fn end(&mut self, pos: f64, now: Instant) -> Option<Release> {
        if !self.active || self.projected {
            return None;
        }
        self.active = false;
        self.projected = true;
        let held = self
            .last_t
            .is_some_and(|t| now.saturating_duration_since(t) > Duration::from_millis(DRAG_HOLD_MS));
        let velocity = if self.had_platform_momentum || held {
            0.0
        } else {
            self.vel
        };
        self.vel = 0.0;
        self.had_platform_momentum = false;
        let target = (pos + FLING_PROJECTION_SECS * velocity).round();
        // Rounding a slow swipe can select the cover behind the finger.
        // Carrying velocity away from that cover creates a visible backstep.
        let velocity = if (target - pos) * velocity > 0.0 { velocity } else { 0.0 };
        Some(Release { target, velocity })
    }

    /// Cancel an active touch scroll and settle to the nearest cover with zero velocity.
    pub fn cancel(&mut self, pos: f64) -> Option<Release> {
        if !self.active {
            return None;
        }
        self.active = false;
        self.projected = false;
        self.had_platform_momentum = false;
        self.vel = 0.0;
        self.last_t = None;
        Some(Release {
            target: pos.round(),
            velocity: 0.0,
        })
    }

    /// Settle to the nearest slot once 100 ms have elapsed without scroll events.
    pub fn poll_idle(&mut self, pos: f64, now: Instant) -> Option<Release> {
        if !self.active {
            return None;
        }
        let idle = self
            .last_t
            .is_some_and(|t| now.saturating_duration_since(t) >= Duration::from_millis(TOUCH_IDLE_MS));
        if idle {
            self.cancel(pos)
        } else {
            None
        }
    }

    /// Dispatch a phased continuous pixel scroll event.
    pub fn event(
        &mut self,
        dx: f64,
        dy: f64,
        phase: ScrollPhase,
        is_momentum: bool,
        pos: f64,
        now: Instant,
    ) -> TouchOutcome {
        match phase {
            ScrollPhase::Started => {
                if dx != 0.0 || dy != 0.0 {
                    // Let move_pixels initialize the gesture and record `now` as
                    // the baseline timestamp without taking a velocity sample.
                    self.active = false;
                    match self.move_pixels(dx, dy, is_momentum, pos, now) {
                        Some(p) => TouchOutcome::Move(p),
                        None => TouchOutcome::None,
                    }
                } else {
                    self.start(now);
                    TouchOutcome::None
                }
            }
            // AppKit sends a separate inertial stream after finger-up.
            // The release already handed that flick to the spring. Only a
            // fresh gesture should take it back, even after a gap in events.
            ScrollPhase::Moved if is_momentum && self.projected => TouchOutcome::None,
            ScrollPhase::Moved => match self.move_pixels(dx, dy, is_momentum, pos, now) {
                Some(p) => TouchOutcome::Move(p),
                None => TouchOutcome::None,
            },
            ScrollPhase::Ended => match self.end(pos, now) {
                Some(r) => TouchOutcome::Release(r),
                None => TouchOutcome::None,
            },
            ScrollPhase::Cancelled => match self.cancel(pos) {
                Some(r) => TouchOutcome::Release(r),
                None => TouchOutcome::None,
            },
        }
    }
}

#[cfg(test)]
mod trackpad_tests {
    use super::*;
    use super::super::motion::{CoverMotion, DEFAULT_OMEGA};

    #[test]
    fn native_inertia_after_finger_up_cannot_restart_a_flick() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        for sign in [-1.0, 1.0] {
            let mut input = TouchScroll::default();
            let mut motion = CoverMotion::new(10, 21);
            input.start(start);
            for (ms, dx) in [(8, 8.), (16, 14.), (24, 18.)] {
                let pos = input.move_pixels(sign * dx, 0., false, motion.pos, at(ms)).unwrap();
                motion.jump_to(pos);
            }
            let release = input.end(motion.pos, at(25)).unwrap();
            assert!(release.velocity * sign < 0.);
            motion.retarget_with_velocity(release.target, release.velocity);
            // AppKit follows finger-up with a decaying scroll, ending in
            // sparse one-pixel steps and a zero-delta terminal event.
            for (ms, dx) in [(32, 16.), (48, 12.), (64, 9.), (144, 2.), (288, 1.), (480, 0.)] {
                motion.step(0.016, DEFAULT_OMEGA);
                let event = input.event(sign * dx, 0., ScrollPhase::Moved, true, motion.pos, at(ms));
                assert_eq!(event, TouchOutcome::None, "momentum at {ms} ms interrupted the snap");
                assert!(input.idle_at().is_none());
            }
            // A new physical swipe can take over immediately.
            let p = input.event(-sign * 8., 0., ScrollPhase::Started, false, motion.pos, at(481));
            assert_eq!(p, TouchOutcome::Move(motion.pos + sign * 0.1));
        }
    }

    #[test]
    fn a_slow_release_moves_towards_the_selected_cover_from_the_first_frame() {
        let t = Instant::now();
        for sign in [-1., 1.] {
            let mut input = TouchScroll::default();
            let mut motion = CoverMotion::new(10, 21);
            input.start(t);
            let end = t + Duration::from_millis(25);
            let pos = input.move_pixels(sign * 8., 0., false, motion.pos, end).unwrap();
            motion.jump_to(pos);
            let release = input.end(pos, end).unwrap();
            assert_eq!(release.target, 10.);
            motion.retarget_with_velocity(release.target, release.velocity);
            for _ in 0..120 {
                let before = (motion.pos - release.target).abs();
                motion.step(1. / 120., DEFAULT_OMEGA);
                assert!((motion.pos - release.target).abs() <= before, "moved away from the destination");
            }
            assert_eq!(motion.pos, release.target);
        }
    }
}
