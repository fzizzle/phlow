//! The room light's demand for covers: which field the front album wants,
//! which cover is on its way, and when a failed one may be tried again.
//!
//! At most one cover request is in flight, and [`RoomLight::waiting`] names it.
//! The library drops queued requests without an answer when a newer batch
//! arrives, so every batch must repeat it until it is answered. A cover that
//! failed counts as no art until [`RoomLight::allow_retries`] (a new snapshot),
//! so one snapshot never loops. A failure that answers a request from before
//! the snapshot says nothing about it.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use phlow_library::CoverKey;

use crate::ground::Tinge;
use crate::room::{FADE_DURATION, Room, RoomFrame, SETTLE_DELAY};

/// The front album's art: its cover and the palette the room is baked with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Art {
    pub key: CoverKey,
    pub bg: [u8; 3],
    pub light: bool,
    /// For a listening view, which is never black.
    pub tinge: Option<Tinge>,
}

/// Identifies one room field: the flat base, or a cover baked with the
/// palette it was picked with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RoomKey {
    Flat,
    Cover(Art),
}

impl From<Art> for RoomKey {
    fn from(art: Art) -> Self {
        RoomKey::Cover(art)
    }
}

/// A [`Room`] of fields `F` plus the state of the covers it waits for.
#[derive(Clone, Debug)]
pub struct RoomLight<F: Clone> {
    room: Room<RoomKey, F>,
    in_flight: Option<CoverKey>,
    baking: HashSet<RoomKey>,
    /// Covers asked for, and those that failed, since the last snapshot.
    asked: HashSet<CoverKey>,
    failed: HashSet<CoverKey>,
}

impl<F: Clone> RoomLight<F> {
    pub fn new(reduced_motion: bool) -> Self {
        Self {
            room: Room::new(reduced_motion),
            in_flight: None,
            baking: HashSet::new(),
            asked: HashSet::new(),
            failed: HashSet::new(),
        }
    }

    pub fn set_reduced_motion(&mut self, reduced: bool) {
        self.room.set_reduced_motion(reduced);
    }

    /// Selects the front album's art (`None` without any), with `flat` as the
    /// field for no art. Returns the cover to request, if one is needed.
    #[must_use]
    pub fn select(&mut self, art: Option<Art>, flat: F, now: Instant) -> Option<CoverKey> {
        self.select_after(art, flat, now, SETTLE_DELAY)
    }

    /// The same, for a selection that must have stood for `delay`.
    #[must_use]
    pub fn select_after(&mut self, art: Option<Art>, flat: F, now: Instant, delay: Duration) -> Option<CoverKey> {
        let art = art.filter(|a| !self.failed.contains(&a.key));
        let key = art.map_or(RoomKey::Flat, RoomKey::Cover);
        // Also for what is wanted already: a shorter delay than before counts.
        self.room.select_after(key, now, delay);
        if !self.room.needs_field(key) {
            return None;
        }
        let Some(art) = art else {
            self.room.ready(key, flat, now);
            return None;
        };
        if self.in_flight == Some(art.key) || self.baking.contains(&key) {
            return None;
        }
        self.in_flight = Some(art.key);
        self.asked.insert(art.key);
        Some(art.key)
    }

    /// The cover the wanted field waits for. Every batch of cover requests must
    /// include it: one that does not would drop it unanswered.
    pub fn waiting(&self) -> Option<CoverKey> {
        let wanted = self.room.wanted()?;
        self.in_flight.filter(|k| matches!(wanted, RoomKey::Cover(a) if a.key == *k))
    }

    /// Cover `key` arrived. Returns the field to bake from it, if still wanted.
    #[must_use]
    pub fn cover(&mut self, key: CoverKey) -> Option<RoomKey> {
        self.answered(key);
        let wanted = self.room.wanted()?;
        let RoomKey::Cover(art) = wanted else { return None };
        (art.key == key && self.room.needs_field(wanted) && self.baking.insert(wanted)).then_some(wanted)
    }

    /// Cover `key` could not be loaded. [`Self::select`] then treats it as no
    /// art. Returns whether it was the wanted one.
    pub fn cover_failed(&mut self, key: CoverKey) -> bool {
        self.answered(key);
        if self.asked.contains(&key) {
            self.failed.insert(key);
        }
        matches!(self.room.wanted(), Some(RoomKey::Cover(a)) if a.key == key)
    }

    /// The bake of `key` finished. Returns `false` when it is no longer wanted.
    pub fn baked(&mut self, key: RoomKey, field: F, now: Instant) -> bool {
        self.baking.remove(&key);
        self.room.ready(key, field, now)
    }

    /// Failed covers may be requested again: the library has changed.
    pub fn allow_retries(&mut self) {
        self.asked.clear();
        self.failed.clear();
    }

    pub fn is_pinned(&self, key: RoomKey) -> bool {
        self.room.is_pinned(key)
    }

    pub fn sample(&mut self, now: Instant) -> Option<RoomFrame<RoomKey, F>> {
        self.room.sample(now)
    }

    pub fn needs_frame(&mut self, now: Instant) -> bool {
        self.room.needs_frame(now)
    }

    pub fn next_wake(&self) -> Option<Instant> {
        self.room.next_wake()
    }

    /// Whether the newest selection is fully shown.
    pub fn steady(&mut self, now: Instant) -> bool {
        let wanted = self.room.wanted();
        self.room.sample(now).is_some_and(|s| s.from_key == s.to_key && Some(s.to_key) == wanted)
    }

    fn answered(&mut self, key: CoverKey) {
        if self.in_flight == Some(key) {
            self.in_flight = None;
        }
    }
}

/// How strongly the room shows. A view of words dims it, and the light glides
/// there for as long as a change of cover takes.
#[derive(Clone, Copy, Debug)]
pub struct Dimmer {
    from: f32,
    to: f32,
    since: Option<Instant>,
}

impl Default for Dimmer {
    fn default() -> Self {
        Self { from: 1.0, to: 1.0, since: None }
    }
}

impl Dimmer {
    /// Makes for strength `to`, or is there at once without `glide`.
    pub fn aim(&mut self, to: f32, glide: bool, now: Instant) {
        if to != self.to {
            *self = Self { from: self.at(now), to, since: Some(now) };
        }
        if !glide {
            self.since = None;
        }
    }

    pub fn at(&self, now: Instant) -> f32 {
        let Some(since) = self.since else { return self.to };
        let done = now.saturating_duration_since(since).as_secs_f32() / FADE_DURATION.as_secs_f32();
        if done >= 1.0 { self.to } else { self.from + (self.to - self.from) * done }
    }

    pub fn moving(&self, now: Instant) -> bool {
        self.since.is_some_and(|at| now < at + FADE_DURATION)
    }
}
