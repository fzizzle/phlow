//! The cover stack's controller: one motion, one gesture at a time, and the
//! pose the window last painted. The root forwards events here, steps it once
//! a frame and paints [`CoverStack::pose`]; every reader uses that same pose.

use std::time::{Duration, Instant};

use super::geometry::{StackPose, hit};
use super::input::{
    Drag, PointerOutcome, Release, ScrollPhase, TouchOutcome, TouchScroll, Wheel, drag_unit,
};
use super::motion::CoverMotion;

/// How long the new pose fades in over the old one with reduced motion.
pub const GHOST_FADE: Duration = Duration::from_millis(100);

/// How the stack gets from one record to another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MotionStyle {
    /// The covers travel.
    Full,
    /// No travel: the new pose fades in over the old one.
    Reduced,
    /// No travel and no fade (motion off in the theme).
    Off,
}

#[derive(Clone, Copy, Debug)]
struct Ghost {
    pos: f64,
    since: Instant,
}

/// The stack of covers as the pointer, wheel, touchpad and keys drive it.
#[derive(Clone, Debug)]
pub struct CoverStack {
    motion: CoverMotion,
    count: usize,
    rev: u64,
    drag: Drag,
    wheel: Wheel,
    touch: TouchScroll,
    /// When the motion last advanced, so a rest is never part of a step.
    last_step: Option<Instant>,
    ghost: Option<Ghost>,
    arriving: bool,
    travel: i32,
    /// The pose last painted. Presses are tested against it.
    pub pose: StackPose,
}

impl Default for CoverStack {
    fn default() -> Self {
        Self {
            motion: CoverMotion::new(0, 0),
            count: 0,
            rev: 0,
            drag: Drag::default(),
            wheel: Wheel::default(),
            touch: TouchScroll::default(),
            last_step: None,
            ghost: None,
            arriving: false,
            travel: 1,
            pose: StackPose::default(),
        }
    }
}

impl CoverStack {
    pub fn len(&self) -> usize {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// Revision of the order the stack's slots belong to.
    pub fn rev(&self) -> u64 {
        self.rev
    }

    /// Continuous position in records.
    pub fn pos(&self) -> f64 {
        self.motion.pos
    }

    /// The record nearest the front.
    pub fn nearest(&self) -> Option<usize> {
        (self.count > 0).then(|| self.motion.pos.round().clamp(0.0, (self.count - 1) as f64) as usize)
    }

    /// The record that counts as in front: the nearest one, or the destination
    /// once it was called for with [`Self::arrive`].
    pub fn front(&self) -> Option<usize> {
        if self.arriving { Some(self.target()) } else { self.nearest() }
    }

    /// The destination counts as in front from here on, while the covers still
    /// travel there. Any other movement ends this.
    pub fn arrive(&mut self) {
        self.arriving = self.motion.is_moving();
    }

    /// The record the stack is on its way to.
    pub fn target(&self) -> usize {
        self.motion.target.round().max(0.0) as usize
    }

    /// `1` or `-1`: the direction of the last movement.
    pub fn travel(&self) -> i32 {
        self.travel
    }

    /// Whether the pointer holds the stack.
    pub fn pressed(&self) -> bool {
        self.drag.is_active()
    }

    pub fn dragging(&self) -> bool {
        self.drag.is_dragging()
    }

    /// Whether nothing is moving, held or fading.
    pub fn at_rest(&self) -> bool {
        !self.motion.is_moving() && !self.pressed() && !self.touch.is_active() && self.ghost.is_none()
    }

    /// Whether records are still passing: the covers move, or a finger or the
    /// pointer has them.
    pub fn travelling(&self) -> bool {
        self.motion.is_moving() || self.dragging() || self.touch.is_active()
    }

    /// Follows the browse state: `n` records of order revision `rev`, with the
    /// visible record at slot `front` and the destination at `target`. A new
    /// order ends any gesture and keeps the same record in front, mid-flight too.
    /// The covers on screen still show the old one, so a press hits none of them
    /// until the next pose is painted. Part of a wheel notch still counts.
    pub fn sync(&mut self, rev: u64, n: usize, front: usize, target: usize, now: Instant) {
        if rev == self.rev && n == self.count {
            return;
        }
        self.drag.cancel();
        self.touch.cancel(0.0);
        self.ghost = None;
        self.pose.sleeves.clear();
        let off = self.front().map_or(0.0, |front| self.motion.pos - front as f64);
        self.arriving &= target == front;
        let vel = self.motion.vel;
        self.rev = rev;
        self.count = n;
        self.motion = CoverMotion::new(front, n);
        if off != 0.0 || vel != 0.0 || target != front {
            self.motion.jump_to(front as f64 + off);
            self.wake(now);
            self.motion.retarget_with_velocity(target as f64, vel);
        }
    }

    /// Moves to record `slot`.
    pub fn go_to(&mut self, slot: usize, style: MotionStyle, now: Instant) {
        self.settle(Release { target: slot as f64, velocity: self.motion.vel }, style, now);
    }

    /// Puts record `slot` in front at once, ending whatever moved or held the
    /// covers. Returns whether anything changed.
    pub fn scrub_to(&mut self, slot: usize) -> bool {
        let from = (self.motion.pos, self.at_rest());
        self.drag.cancel();
        self.touch.cancel(self.motion.pos);
        self.wheel.reset();
        self.ghost = None;
        self.arriving = false;
        self.motion.jump_to(slot as f64);
        self.head(self.motion.pos - from.0);
        from != (self.motion.pos, true)
    }

    fn settle(&mut self, to: Release, style: MotionStyle, now: Instant) {
        let from = self.motion.pos;
        self.arriving = false;
        self.head(to.target - from);
        match style {
            MotionStyle::Full => {
                self.wake(now);
                self.motion.retarget_with_velocity(to.target, to.velocity);
            }
            MotionStyle::Reduced | MotionStyle::Off => {
                self.motion.jump_to(to.target.round());
                if style == MotionStyle::Reduced && self.motion.pos != from {
                    self.ghost = Some(Ghost { pos: from, since: now });
                }
            }
        }
    }

    fn head(&mut self, by: f64) {
        if by != 0.0 {
            self.travel = if by < 0.0 { -1 } else { 1 };
        }
    }

    /// Starts the frame clock when the stack leaves a rest.
    fn wake(&mut self, now: Instant) {
        if !self.motion.is_moving() || self.last_step.is_none() {
            self.last_step = Some(now);
        }
    }

    /// A notched wheel turned by `(dx, dy)` GPUI lines. Returns whether the
    /// stack moved on.
    pub fn lines(&mut self, dx: f64, dy: f64, style: MotionStyle, now: Instant) -> bool {
        if self.pressed() || self.is_empty() {
            return false;
        }
        let steps = self.wheel.lines_xy(dx, dy, now);
        if steps == 0 {
            return false;
        }
        self.touch.cancel(self.motion.pos);
        let last = (self.count - 1) as f64;
        let to = (self.motion.target.round() + steps as f64).clamp(0.0, last);
        self.go_to(to as usize, style, now);
        true
    }

    /// A continuous scroll by `(dx, dy)` logical pixels. `momentum` marks a
    /// stream that brings its own, so no flick is added. Returns whether the
    /// stack needs a frame.
    pub fn pixels(
        &mut self,
        dx: f64,
        dy: f64,
        phase: ScrollPhase,
        momentum: bool,
        style: MotionStyle,
        now: Instant,
    ) -> bool {
        if self.pressed() || self.is_empty() {
            return false;
        }
        // The last event of a pan may still carry movement.
        if phase == ScrollPhase::Ended && (dx != 0.0 || dy != 0.0) {
            self.pixels(dx, dy, ScrollPhase::Moved, momentum, style, now);
        }
        match self.touch.event(dx, dy, phase, momentum, self.motion.pos, now) {
            TouchOutcome::None => false,
            TouchOutcome::Move(to) => {
                let from = self.motion.pos;
                self.ghost = None;
                self.arriving = false;
                self.motion.jump_to(to);
                self.head(self.motion.pos - from);
                self.motion.pos != from
            }
            TouchOutcome::Release(r) => {
                self.settle(r, style, now);
                true
            }
        }
    }

    /// The pointer went down at `(x, y)`: the covers stop where they are.
    pub fn press(&mut self, x: f32, y: f32, now: Instant) {
        self.touch.cancel(self.motion.pos);
        self.wheel.reset();
        self.ghost = None;
        self.arriving = false;
        self.motion.interrupt();
        self.drag.down_on(x as f64, self.motion.pos, now, hit(&self.pose, x, y), self.rev);
    }

    /// The held pointer moved to `x`. Returns whether the stack moved.
    pub fn drag_to(&mut self, x: f32, now: Instant) -> bool {
        let last = self.count.saturating_sub(1) as f64;
        let Some(to) = self.drag.moved_clamped(x as f64, now, drag_unit(self.pose.cover), last) else {
            return false;
        };
        self.head(to - self.motion.pos);
        self.motion.jump_to(to);
        true
    }

    /// The pointer went up at `(x, y)`. Returns the record to play, if this was
    /// a tap on the one in front.
    pub fn release(&mut self, x: f32, y: f32, style: MotionStyle, now: Instant) -> Option<usize> {
        match self.drag.finish(now, hit(&self.pose, x, y), self.rev, self.motion.pos) {
            PointerOutcome::None => None,
            PointerOutcome::Play(slot) => {
                self.go_to(slot, style, now);
                Some(slot)
            }
            PointerOutcome::Focus(slot) => {
                self.go_to(slot, style, now);
                None
            }
            PointerOutcome::Fling(r) | PointerOutcome::Settle(r) => {
                self.settle(r, style, now);
                None
            }
        }
    }

    /// Ends any gesture without its outcome (lost window, another view) and
    /// settles on the nearest record.
    pub fn cancel(&mut self, style: MotionStyle, now: Instant) {
        self.wheel.reset();
        let held = self.drag.cancel().is_some();
        let touched = self.touch.cancel(self.motion.pos).is_some();
        if held || touched {
            self.settle(Release { target: self.motion.pos.round(), velocity: 0.0 }, style, now);
        }
    }

    /// Advances to `now`. Returns whether another frame is needed.
    pub fn step(&mut self, style: MotionStyle, omega: f64, now: Instant) -> bool {
        if let Some(r) = self.touch.poll_idle(self.motion.pos, now) {
            self.settle(r, style, now);
        }
        if self.ghost.is_some_and(|g| now.saturating_duration_since(g.since) >= GHOST_FADE) {
            self.ghost = None;
        }
        let dt = self.last_step.map_or(0.0, |t| now.saturating_duration_since(t).as_secs_f64());
        self.last_step = Some(now);
        if style != MotionStyle::Full && self.motion.is_moving() && !self.pressed() {
            // The preference changed mid-flight.
            self.settle(Release { target: self.motion.target, velocity: 0.0 }, style, now);
        }
        let moving = self.motion.step(dt, omega) || self.motion.is_moving();
        self.arriving &= moving;
        moving || self.ghost.is_some()
    }

    /// With reduced motion: the old position and how far the new pose has
    /// faded in over it.
    pub fn ghost(&self, now: Instant) -> Option<(f64, f32)> {
        let g = self.ghost?;
        let t = now.saturating_duration_since(g.since).as_secs_f32() / GHOST_FADE.as_secs_f32();
        (t < 1.0).then_some((g.pos, t))
    }

    /// When a scroll without an end counts as finished.
    pub fn next_wake(&self) -> Option<Instant> {
        self.touch.idle_at()
    }
}
