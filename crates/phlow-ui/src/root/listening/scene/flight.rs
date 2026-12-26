//! The way of the sleeve between its place in the window and the one that the scene gives it.
//! The scene comes and goes with it.
//!
//! Everything on it hangs on a spring towards where it belongs in this frame. So it may turn
//! round, or belong elsewhere of a sudden, and neither its place nor its speed jumps.

use std::time::{Duration, Instant};

use super::{CORNER, area};
use crate::header::Rect as Area;
use crate::layout::Frame;
use crate::root::PhlowRoot;
use crate::state::View;

/// How stiff the springs are, a second: nine tenths of the way in .43 s, 99 of 100 in .74 s.
const STIFF: f32 = 9.0;
/// With little motion it only fades, in about .18 s.
const FADES: f32 = 36.0;
/// It has landed when it is so near and so slow, in pixels and pixels a second.
const NEAR: f32 = 0.5;
const SLOW: f32 = 20.0;
/// And after so long at the latest.
const LONGEST: Duration = Duration::from_millis(1200);
/// The small cover that the sleeve came from is back in the playbar after so long.
const BACK: Duration = Duration::from_millis(200);

/// What the sleeve comes from and goes back to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Home {
    /// The record in this slot, in front of the stack.
    Front(usize),
    /// The cover in the playbar.
    Bar,
}

/// A number on a critically damped spring.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Spring {
    at: f32,
    /// A second.
    speed: f32,
}

impl Spring {
    /// `passed` seconds later. However long that is, it does not go past `to`.
    fn step(&mut self, to: f32, stiff: f32, passed: f32) {
        let left = self.at - to;
        let push = self.speed + stiff * left;
        let fall = (-stiff * passed).exp();
        self.at = to + (left + push * passed) * fall;
        self.speed = (self.speed - stiff * push * passed) * fall;
    }
}

/// Left, top, width, height and corner of the sleeve, and how much of the scene is there.
type Six = [f32; 6];

fn six(at: Area, corner: f32, way: f32) -> Six {
    [at.x, at.y, at.w, at.h, corner, way]
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Flight {
    home: Home,
    opens: bool,
    /// Without motion everything fades where it is.
    pub moves: bool,
    on: [Spring; 6],
    /// The last step. None before the first.
    last: Option<Instant>,
    /// Since when it goes where it goes now.
    since: Instant,
    landed: Option<Instant>,
}

impl Flight {
    fn new(opens: bool, home: Home, moves: bool, now: Instant) -> Self {
        let mut on = [Spring::default(); 6];
        on[5].at = if opens { 0.0 } else { 1.0 };
        Self { home, opens, moves, on, last: None, since: now, landed: None }
    }

    /// How much of the scene is there.
    pub fn way(&self) -> f32 {
        self.on[5].at.clamp(0.0, 1.0)
    }

    /// Whether the sleeve is under way.
    pub fn flies(&self) -> bool {
        self.moves && self.landed.is_none()
    }

    /// Where the sleeve is, and its corners.
    pub fn sleeve(&self) -> (Area, f32) {
        let [x, y, w, h, corner, _] = self.on.map(|one| one.at);
        (Area { x, y, w: w.max(1.0), h: h.max(1.0) }, corner.max(0.0))
    }

    fn turn(&mut self, opens: bool, now: Instant) {
        if self.opens != opens {
            (self.opens, self.since) = (opens, now);
        }
    }

    /// One frame on. `start` is where it is before the first one.
    fn step(&mut self, start: Six, to: Six, now: Instant) {
        if self.landed.is_some() {
            return;
        }
        let Some(last) = self.last.replace(now) else {
            self.on = start.map(|at| Spring { at, speed: 0.0 });
            return;
        };
        let passed = now.saturating_duration_since(last).as_secs_f32();
        let stiff = if self.moves { STIFF } else { FADES };
        for (one, to) in self.on.iter_mut().zip(to) {
            one.step(to, stiff, passed);
        }
        if !self.moves {
            // Only its strength changes.
            for (one, to) in self.on[..5].iter_mut().zip(to) {
                *one = Spring { at: to, speed: 0.0 };
            }
        }
        let near = self.on[..5].iter().zip(to).all(|(one, to)| (one.at - to).abs() <= NEAR && one.speed.abs() <= SLOW);
        if near && (self.on[5].at - to[5]).abs() < 0.01 || now.saturating_duration_since(self.since) >= LONGEST {
            self.on = to.map(|at| Spring { at, speed: 0.0 });
            self.landed = Some(now);
        }
    }

    /// Whether the small cover in the playbar is away for it, or comes back.
    fn takes_bar(&self) -> bool {
        self.moves && self.home == Home::Bar
    }

    fn over(&self, now: Instant) -> bool {
        let back = if self.takes_bar() && self.opens { BACK } else { Duration::ZERO };
        self.landed.is_some_and(|at| now >= at + back)
    }

    /// How much of the small cover in the playbar shows.
    fn bar(&self, now: Instant) -> f32 {
        if !self.takes_bar() {
            return 1.0;
        }
        self.landed.map_or(0.0, |at| (now.saturating_duration_since(at).as_secs_f32() / BACK.as_secs_f32()).min(1.0))
    }
}

impl PhlowRoot {
    /// The scene was opened. `came`: from the library, not from another listening view.
    pub(in crate::root) fn scene_opens(&mut self, came: bool, now: Instant) {
        if self.scene.style != Some(self.listening_style()) {
            // What is left of another one that was going.
            self.clear_scene();
        }
        match &mut self.scene.flight {
            Some(flight) => flight.turn(true, now),
            None if came => self.scene.flight = Some(Flight::new(true, self.home(), !self.still(), now)),
            None => {}
        }
    }

    /// The scene was left for the library. It stays for as long as it takes to go.
    pub(in crate::root) fn scene_closes(&mut self, now: Instant) {
        if self.scene.sleeves.is_empty() {
            return self.clear_scene();
        }
        match &mut self.scene.flight {
            Some(flight) if flight.landed.is_none() => flight.turn(false, now),
            _ => self.scene.flight = Some(Flight::new(false, self.home(), !self.still(), now)),
        }
    }

    /// Whether a scene that was left is still going.
    pub(in crate::root) fn scene_leaves(&self) -> bool {
        self.scene.flight.is_some() && !self.scene_on()
    }

    /// Brings it up to `now`, and ends it when it is over. Returns whether there is more to come.
    pub(in crate::root) fn advance_flight(&mut self, f: &Frame, scale: f32, now: Instant) -> bool {
        let Some(mut flight) = self.scene.flight else { return false };
        let Some(scene) = self.scene_shown().filter(|_| !self.scene_leaves() || !self.listening()) else {
            self.clear_scene();
            return false;
        };
        if let Home::Front(slot) = flight.home
            && flight.landed.is_none()
            && self.front_plays() != Some(slot)
        {
            // That record is not in front any more, or not the one that plays.
            (flight.home, flight.since) = (Home::Bar, now);
        }
        let ratio = self.scene.sleeves.last().map_or(1.0, |sleeve| sleeve.shape(now));
        let place = area(self.scene_place(scene, f, scale, ratio).sleeve);
        let there = |way| six(place, CORNER, way);
        let home = if flight.moves {
            let (at, corner) = self.home_place(flight.home, f);
            six(at, corner, 0.0)
        } else {
            there(0.0)
        };
        let (start, to) = if flight.opens { (home, there(1.0)) } else { (there(1.0), home) };
        flight.step(start, to, now);
        self.scene.flight = Some(flight);
        if flight.over(now) {
            self.end_flight();
        }
        self.scene.flight.is_some()
    }

    /// What is under way is at its end.
    pub(in crate::root) fn end_flight(&mut self) {
        if self.scene_leaves() {
            self.clear_scene();
        }
        self.scene.flight = None;
    }

    /// The slot of the record that plays, if it is the open one in Albums.
    fn front_plays(&self) -> Option<usize> {
        if !matches!(self.browse.browsing(), View::Albums { .. }) || self.settings.open {
            return None;
        }
        let playing = self.snap.album_by_id(self.player.song()?.album_id?)?;
        let slot = self.stack.pose.nearest?;
        let there = self.stack.pose.sleeves.iter().any(|s| s.slot == slot);
        (there && self.browse.order(&self.snap).album(slot) == Some(playing)).then_some(slot)
    }

    fn home(&self) -> Home {
        self.front_plays().map_or(Home::Bar, Home::Front)
    }

    /// Where that is, and the corners that a cover has there.
    fn home_place(&self, home: Home, f: &Frame) -> (Area, f32) {
        let front = self.stack.pose.sleeves.iter().find(|s| home == Home::Front(s.slot));
        match front {
            Some(s) => (Area { x: s.x, y: s.y, w: s.size, h: s.height }, s.radius),
            None => (self.deck_parts(f).thumb, self.thumb_radius(f)),
        }
    }

    /// The slot in the stack whose cover is on its way.
    pub(in crate::root) fn front_away(&self) -> Option<usize> {
        match self.scene.flight.filter(Flight::flies)?.home {
            Home::Front(slot) => Some(slot),
            Home::Bar => None,
        }
    }

    /// How much of the small cover in the playbar shows. It is not there while it is on its way.
    pub(in crate::root) fn bar_cover(&self, now: Instant) -> f32 {
        self.scene.flight.map_or(1.0, |flight| flight.bar(now))
    }

    /// Where the sleeve is on its way, its speed, and when that was.
    #[cfg(test)]
    pub(in crate::root) fn flight_now(&self) -> Option<([f32; 5], [f32; 5], Instant)> {
        let flight = self.scene.flight.filter(Flight::flies)?;
        let of = |i: usize| flight.on[i];
        // Its strength counts in thousandths, to be as large as the pixels.
        let much = |i: usize| if i == 5 { 1000.0 } else { 1.0 };
        let six = [0, 1, 2, 3, 5];
        Some((six.map(|i| of(i).at * much(i)), six.map(|i| of(i).speed * much(i)), flight.last?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HERE: Six = [100.0, 700.0, 64.0, 64.0, 6.0, 0.0];
    const THERE: Six = [500.0, 100.0, 600.0, 400.0, 2.0, 1.0];

    /// However long a frame takes, it goes neither past its end nor anywhere else.
    #[test]
    fn the_frames_do_not_change_the_way() {
        let begin = Instant::now();
        let after = |steps: &[u64]| {
            let mut flight = Flight::new(true, Home::Bar, true, begin);
            flight.step(HERE, THERE, begin);
            let mut ms = 0;
            for step in steps {
                ms += step;
                flight.step(HERE, THERE, begin + Duration::from_millis(ms));
                for (i, one) in flight.on.iter().enumerate() {
                    let (low, high) = (HERE[i].min(THERE[i]), HERE[i].max(THERE[i]));
                    assert!((low - 1e-3..=high + 1e-3).contains(&one.at), "{i} at {one:?} after {ms} ms");
                }
            }
            flight
        };
        let (many, one) = (after(&[6; 70]), after(&[420]));
        for (a, b) in many.on.iter().zip(one.on) {
            assert!((a.at - b.at).abs() < 0.05, "{a:?} and {b:?}");
        }
        assert!((0.85..0.95).contains(&one.way()), "{}", one.way());
        let landed = after(&[5_000]);
        assert!(landed.landed.is_some() && landed.on.map(|one| one.at) == THERE);
    }
}
