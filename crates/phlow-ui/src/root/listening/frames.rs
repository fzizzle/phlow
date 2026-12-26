//! When a listening view that moves is drawn again.

use std::time::{Duration, Instant};

use gpui::{App, Context, PowerMode, Task, ThermalState, Window};

use crate::root::PhlowRoot;

/// Without a refresh that is known.
const USUAL: Duration = Duration::from_nanos(1_000_000_000 / 60);

/// The next frame that a view has asked for.
#[derive(Default)]
pub(in crate::root) struct Frames {
    due: Option<Instant>,
    /// Something is under way that will wake the view for it.
    waits: bool,
    timer: Option<Task<()>>,
}

/// Where a view keeps its own.
type Of = fn(&mut PhlowRoot) -> &mut Frames;

impl Frames {
    /// Asks for the frame after this one, `every` after the last. Whatever else painted in between
    /// moves nothing, and frames that were missed are never made up for in a burst.
    pub(in crate::root) fn ask(root: &mut PhlowRoot, of: Of, every: Duration, now: Instant, window: &Window, cx: &mut Context<PhlowRoot>) {
        if !window.is_visible() {
            return of(root).stop();
        }
        let refresh = window.refresh_interval(cx).filter(|tick| !tick.is_zero());
        // Use the display link itself where there is one. Waking a parked link with a timer just
        // before a refresh can miss it and leave a 50 ms gap at 60 Hz. With a picture for each
        // refresh there is a new buffer each time, so that Wayland's goes on too.
        let link = cfg!(target_os = "macos") || refresh.is_some_and(|tick| every <= tick);
        let slack = if link { refresh.unwrap_or(USUAL).min(Duration::from_millis(16)) / 2 } else { Duration::ZERO };
        let frames = of(root);
        let due = deadline(frames.due, every, slack, now);
        if frames.due == Some(due) && frames.waits {
            return;
        }
        (frames.due, frames.waits, frames.timer) = (Some(due), true, None);
        if link {
            Self::display_tick(of, due, slack, window, cx);
        } else {
            // A Wayland surface without a new buffer has no continuous display
            // link. Sleep to the absolute deadline, discounting the current
            // frame's paint time even if this task starts after presentation.
            of(root).timer = Some(cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(due.saturating_duration_since(Instant::now())).await;
                let _ = this.update_in(cx, |this, window, cx| Self::wake(this, of, due, window, cx));
            }));
        }
    }

    fn display_tick(of: Of, due: Instant, slack: Duration, window: &Window, cx: &mut Context<PhlowRoot>) {
        let view = cx.weak_entity();
        window.on_next_frame(move |window, cx| {
            let _ = view.update(cx, |this, cx| {
                if of(this).due == Some(due) && window.is_visible() && Instant::now() + slack < due {
                    Self::display_tick(of, due, slack, window, cx);
                } else {
                    Self::wake(this, of, due, window, cx);
                }
            });
        });
    }

    /// The deadline has come. The only place that says what is drawn again for it.
    fn wake(this: &mut PhlowRoot, of: Of, due: Instant, window: &Window, cx: &mut Context<PhlowRoot>) {
        let frames = of(this);
        if frames.due != Some(due) {
            return;
        }
        frames.waits = false;
        // This may run inside it.
        if let Some(timer) = frames.timer.take() {
            timer.detach();
        }
        if window.is_visible() {
            if !this.scene_beat(window, cx) {
                cx.notify();
            }
        } else {
            of(this).stop();
        }
    }

    pub(in crate::root) fn stop(&mut self) {
        *self = Self::default();
    }

    /// Whether a frame is to come.
    pub(in crate::root) fn asked(&self) -> bool {
        self.due.is_some()
    }
}

/// When the next frame is due, for one at `now`. A timer always wakes a little late, so its
/// deadlines keep a grid. A display link is a grid by itself, and may be `slack` early.
fn deadline(due: Option<Instant>, every: Duration, slack: Duration, now: Instant) -> Instant {
    match due {
        // Input had this one painted. A deadline further off than one step is from a slower time.
        Some(due) if now + slack < due => due.min(now + every),
        Some(due) if slack.is_zero() && now < due + every => due + every,
        _ => now + every,
    }
}

/// A whole number of refreshes: 1 up to 100 Hz and `above_100` above, `times` times.
pub(in crate::root) fn every(refresh: Option<Duration>, above_100: u32, times: u32) -> Duration {
    let refreshes = |tick: Duration| if tick < Duration::from_micros(9_900) { tick * above_100 } else { tick };
    refresh.filter(|tick| !tick.is_zero()).map_or(USUAL, refreshes) * times
}

/// The same, but never sooner than GPUI draws while power is saved or the machine is hot. A pace
/// that did not know would take that for a slow machine.
pub(in crate::root) fn allowed(refresh: Option<Duration>, above_100: u32, times: u32, on_battery: bool, cx: &App) -> Duration {
    every(refresh, above_100, times).max(held_to(cx.power_mode(), cx.thermal_state(), on_battery))
}

/// GPUI's own limits, of `WindowOptions`. On a battery a scene moves as it does while power is
/// saved, and only a scene: GPUI knows nothing of it.
fn held_to(power: PowerMode, heat: ThermalState, on_battery: bool) -> Duration {
    if on_battery || power == PowerMode::LowPower {
        Duration::from_micros(33_333)
    } else if matches!(heat, ThermalState::Serious | ThermalState::Critical) {
        Duration::from_micros(16_667)
    } else {
        Duration::ZERO
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scenes_follow_whole_refreshes() {
        for (hz, above_100, times, ticks) in [
            (60, 2, 1, 1),
            (90, 2, 1, 1),
            (100, 2, 1, 1),
            (120, 2, 1, 2),
            (144, 2, 1, 2),
            (160, 2, 1, 2),
            (160, 2, 3, 6),
            (160, 3, 1, 3),
        ] {
            let tick = Duration::from_secs(1) / hz;
            assert_eq!(every(Some(tick), above_100, times), tick * ticks, "{hz} Hz");
        }
        assert_eq!(every(Some(Duration::from_secs(1) / 160), 3, 1), Duration::from_micros(18_750));
        assert_eq!(every(None, 2, 1), USUAL);
        assert_eq!(every(Some(Duration::ZERO), 2, 1), USUAL);
    }

    #[test]
    fn saving_power_is_no_slow_machine() {
        use {PowerMode::*, ThermalState::*};
        let limit = Duration::from_micros(33_333);
        for (power, heat, held) in [
            (Unknown, Nominal, Duration::ZERO),
            (Balanced, Fair, Duration::ZERO),
            (HighPower, Serious, Duration::from_micros(16_667)),
            (Balanced, Critical, Duration::from_micros(16_667)),
            (LowPower, Nominal, limit),
            (LowPower, Critical, limit),
        ] {
            assert_eq!(held_to(power, heat, false), held, "{power:?} {heat:?}");
            assert_eq!(held_to(power, heat, true), limit, "{power:?} {heat:?} on a battery");
        }
        let mut pace = phlow_scenes::Pace::default();
        let first = pace.step();
        for _ in 0..2_000 {
            pace.frame(limit, limit);
        }
        assert_eq!(pace.step(), first);
    }

    #[test]
    fn late_wake_ups_do_not_add_up() {
        let (every, late) = (Duration::from_micros(12_500), Duration::from_micros(150));
        let start = Instant::now();
        let next = |due, now| deadline(due, every, Duration::ZERO, now);
        let mut due = next(None, start);
        assert_eq!(due, start + every);
        for _ in 0..1_000 {
            due = next(Some(due), due + late);
        }
        assert_eq!(due, start + every * 1_001);

        assert_eq!(next(Some(due), due - every / 3), due, "a render in between moves nothing");
        let gap = due + Duration::from_millis(100);
        due = next(Some(due), gap);
        assert_eq!(due, gap + every, "and a gap is not made up for");
    }

    #[test]
    fn a_display_link_may_be_a_little_early() {
        let (tick, slack) = (Duration::from_micros(8_333), Duration::from_micros(4_166));
        let (start, every) = (Instant::now(), tick * 2);
        let due = start + every;
        let early = due - Duration::from_micros(100);
        assert_eq!(deadline(Some(due), every, slack, early), early + every, "it was the one");
        assert_eq!(deadline(Some(due), every, slack, start + tick / 4), due);
    }
}
