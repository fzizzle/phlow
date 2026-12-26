//! Pure GPUI-free room-light transition clock.
//!
//! Semantics:
//! - The initial field passed to [`RoomClock::new`] shows immediately.
//! - Later selections wait for both readiness (`ready`) and stability (`delay`,
//!   typically 100 ms).
//! - Transitions crossfade linearly over 340 ms (`FADE_DURATION`).
//! - Only the latest eligible selection queues during an active fade and begins
//!   once the current blend completes.
//! - Returning to the current field (or the active fade's destination) cancels
//!   any obsolete pending selection.
//! - With `reduced_motion` enabled, ready selections swap immediately without
//!   waiting or animating, and `needs_frame` stays `false`.

use std::time::{Duration, Instant};

/// Linear crossfade duration between room fields.
pub const FADE_DURATION: Duration = Duration::from_millis(340);

/// Default selection stability wait before starting a room transition.
pub const SETTLE_DELAY: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug)]
enum Phase<K> {
    Steady(K),
    Fading { from: K, to: K, started_at: Instant },
}

#[derive(Clone, Copy, Debug)]
struct Pending<K> {
    key: K,
    eligible_at: Instant,
    ready_at: Option<Instant>,
}

/// Pure transition clock for room-light fields identified by `K`.
#[derive(Clone, Debug)]
pub struct RoomClock<K: Copy + Eq> {
    phase: Phase<K>,
    pending: Option<Pending<K>>,
    reduced_motion: bool,
}

impl<K: Copy + Eq> RoomClock<K> {
    /// Start showing `first` immediately with motion enabled.
    pub fn new(first: K) -> Self {
        Self::with_reduced_motion(first, false)
    }

    /// Start showing `first` immediately with the given `reduced_motion` setting.
    pub fn with_reduced_motion(first: K, reduced_motion: bool) -> Self {
        Self { phase: Phase::Steady(first), pending: None, reduced_motion }
    }

    /// Whether reduced motion is active.
    pub fn reduced_motion(&self) -> bool {
        self.reduced_motion
    }

    /// Update the reduced-motion preference. Enabling it immediately completes
    /// any active fade and swaps to a ready pending field.
    pub fn set_reduced_motion(&mut self, reduced: bool) {
        self.reduced_motion = reduced;
        if reduced {
            if let Phase::Fading { to, .. } = self.phase {
                self.phase = Phase::Steady(to);
            }
            if let Some(p) = self.pending
                && p.ready_at.is_some()
            {
                self.phase = Phase::Steady(p.key);
                self.pending = None;
            }
        }
    }

    /// Request a transition to `key`, requiring stability for `delay` after `now`
    /// as well as a matching [`Self::ready`] call.
    pub fn select(&mut self, key: K, now: Instant, delay: Duration) {
        self.advance(now);
        let current_target = match self.phase {
            Phase::Steady(cur) => cur,
            Phase::Fading { to, .. } => to,
        };
        if key == current_target {
            self.pending = None;
            return;
        }
        let eligible_at = if self.reduced_motion { now } else { now + delay };
        if let Some(p) = &mut self.pending
            && p.key == key
        {
            p.eligible_at = p.eligible_at.min(eligible_at);
        } else {
            self.pending = Some(Pending { key, eligible_at, ready_at: None });
        }
        self.advance(now);
    }

    /// Mark `key` as ready at `now`. Ignored if `key` is no longer the pending
    /// selection so stale/late art cannot replace a newer selection.
    pub fn ready(&mut self, key: K, now: Instant) {
        self.advance(now);
        if let Some(p) = &mut self.pending
            && p.key == key
            && p.ready_at.is_none()
        {
            p.ready_at = Some(now);
        }
        self.advance(now);
    }

    /// Sample `(from, to, mix)` at `now`, where `mix` is in `0.0..=1.0`.
    /// When steady at `k`, returns `(k, k, 1.0)`.
    pub fn sample(&mut self, now: Instant) -> (K, K, f32) {
        self.advance(now);
        match self.phase {
            Phase::Steady(k) => (k, k, 1.0),
            Phase::Fading { from, to, started_at } => {
                let elapsed = now.saturating_duration_since(started_at);
                let mix =
                    (elapsed.as_secs_f64() / FADE_DURATION.as_secs_f64()).clamp(0.0, 1.0) as f32;
                (from, to, mix)
            }
        }
    }

    /// Returns `true` only while a visible crossfade is actively running at `now`.
    pub fn needs_frame(&mut self, now: Instant) -> bool {
        self.advance(now);
        matches!(self.phase, Phase::Fading { .. })
    }

    /// Next scheduled wake instant for a ready-but-waiting pending selection,
    /// allowing the UI shell to arm a single cancellable timer without polling.
    pub fn next_wake(&self) -> Option<Instant> {
        match self.phase {
            Phase::Fading { .. } => None,
            Phase::Steady(_) => {
                let p = self.pending?;
                let ready_at = p.ready_at?;
                if self.reduced_motion {
                    Some(ready_at)
                } else {
                    Some(p.eligible_at.max(ready_at))
                }
            }
        }
    }

    fn advance(&mut self, now: Instant) {
        loop {
            match self.phase {
                Phase::Fading { to, started_at, .. } => {
                    if self.reduced_motion {
                        self.phase = Phase::Steady(to);
                        continue;
                    }
                    let end = started_at + FADE_DURATION;
                    if now >= end {
                        self.phase = Phase::Steady(to);
                        if !self.try_start_pending(now, Some(end)) {
                            break;
                        }
                    } else {
                        break;
                    }
                }
                Phase::Steady(_) => {
                    if !self.try_start_pending(now, None) {
                        break;
                    }
                }
            }
        }
    }

    fn try_start_pending(&mut self, now: Instant, min_start: Option<Instant>) -> bool {
        let Phase::Steady(current) = self.phase else {
            return false;
        };
        let Some(p) = self.pending else {
            return false;
        };
        if p.key == current {
            self.pending = None;
            return false;
        }
        let Some(ready_at) = p.ready_at else {
            return false;
        };
        if self.reduced_motion {
            if now >= ready_at {
                self.phase = Phase::Steady(p.key);
                self.pending = None;
                return true;
            }
            return false;
        }
        let mut start = p.eligible_at.max(ready_at);
        if let Some(floor) = min_start {
            start = start.max(floor);
        }
        if now >= start {
            self.phase = Phase::Fading { from: current, to: p.key, started_at: start };
            self.pending = None;
            true
        } else {
            false
        }
    }
}

/// One frame's view of the room: the two fields to paint and how far the
/// newer one has faded in. When steady, `from == to` and `mix == 1.0`.
#[derive(Clone, Debug, PartialEq)]
pub struct RoomFrame<K, F> {
    pub from_key: K,
    pub to_key: K,
    pub from: F,
    pub to: F,
    pub mix: f32,
}

/// The room light: a [`RoomClock`] plus the fields it may still paint.
///
/// Fields are pinned only while they are the faded-out field, the faded-in
/// field or the newest wanted one, so at most three are ever held. Until the
/// first wanted field arrives nothing is painted (the shell shows the neutral
/// room); that first field then appears at once, with no fade.
#[derive(Clone, Debug)]
pub struct Room<K: Copy + Eq, F: Clone> {
    clock: Option<RoomClock<K>>,
    wanted: Option<K>,
    fields: Vec<(K, F)>,
    reduced_motion: bool,
}

impl<K: Copy + Eq, F: Clone> Room<K, F> {
    pub fn new(reduced_motion: bool) -> Self {
        Self { clock: None, wanted: None, fields: Vec::new(), reduced_motion }
    }

    pub fn set_reduced_motion(&mut self, reduced: bool) {
        self.reduced_motion = reduced;
        if let Some(c) = &mut self.clock {
            c.set_reduced_motion(reduced);
        }
    }

    /// The newest selection.
    pub fn wanted(&self) -> Option<K> {
        self.wanted
    }

    pub fn is_pinned(&self, key: K) -> bool {
        self.fields.iter().any(|(k, _)| *k == key)
    }

    /// Number of fields currently held.
    pub fn pinned(&self) -> usize {
        self.fields.len()
    }

    /// Whether a field for `key` is still worth baking or loading.
    pub fn needs_field(&self, key: K) -> bool {
        self.wanted == Some(key) && !self.is_pinned(key)
    }

    /// Select `key` as the room's next field.
    pub fn select(&mut self, key: K, now: Instant) {
        self.select_after(key, now, SETTLE_DELAY);
    }

    /// The same, for a selection that must have stood for `delay`.
    pub fn select_after(&mut self, key: K, now: Instant, delay: Duration) {
        self.wanted = Some(key);
        match &mut self.clock {
            Some(clock) => {
                clock.select(key, now, delay);
                if self.fields.iter().any(|(k, _)| *k == key) {
                    clock.ready(key, now);
                }
            }
            None => {
                if self.fields.iter().any(|(k, _)| *k == key) {
                    self.clock = Some(RoomClock::with_reduced_motion(key, self.reduced_motion));
                }
            }
        }
        self.prune(now);
    }

    /// A field for `key` is ready. Returns `false` (and drops the field) when
    /// `key` is no longer the wanted selection, so late art never lands.
    pub fn ready(&mut self, key: K, field: F, now: Instant) -> bool {
        if self.wanted != Some(key) {
            return false;
        }
        match self.fields.iter_mut().find(|(k, _)| *k == key) {
            Some(slot) => slot.1 = field,
            None => self.fields.push((key, field)),
        }
        match &mut self.clock {
            Some(clock) => clock.ready(key, now),
            None => self.clock = Some(RoomClock::with_reduced_motion(key, self.reduced_motion)),
        }
        self.prune(now);
        true
    }

    /// The fields to paint at `now`, or `None` before the first field.
    pub fn sample(&mut self, now: Instant) -> Option<RoomFrame<K, F>> {
        let (from_key, to_key, mix) = self.clock.as_mut()?.sample(now);
        self.prune_to(from_key, to_key);
        let get = |k: K| self.fields.iter().find(|(f, _)| *f == k).map(|(_, v)| v.clone());
        Some(RoomFrame { from_key, to_key, from: get(from_key)?, to: get(to_key)?, mix })
    }

    /// True only while a crossfade is visibly running.
    pub fn needs_frame(&mut self, now: Instant) -> bool {
        self.clock.as_mut().is_some_and(|c| c.needs_frame(now))
    }

    /// When a waiting, ready selection becomes eligible (for a one-shot timer).
    pub fn next_wake(&self) -> Option<Instant> {
        let wanted = self.wanted?;
        if !self.is_pinned(wanted) {
            return None;
        }
        self.clock.as_ref()?.next_wake()
    }

    fn prune(&mut self, now: Instant) {
        if let Some(clock) = &mut self.clock {
            let (from, to, _) = clock.sample(now);
            self.prune_to(from, to);
        }
    }

    fn prune_to(&mut self, from: K, to: K) {
        let wanted = self.wanted;
        self.fields.retain(|(k, _)| *k == from || *k == to || Some(*k) == wanted);
    }
}
