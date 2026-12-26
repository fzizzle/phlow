//! Theme colour crossfade: a new theme's tokens blend in over 150 ms, or at
//! once when motion is reduced. Shapes, sizes and fonts switch immediately.

use std::time::{Duration, Instant};

use phlow_theme::{Rgba, Tokens};

/// Theme colour crossfade duration.
pub const THEME_FADE: Duration = Duration::from_millis(150);

fn lerp(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let m = |x: f32, y: f32| x + (y - x) * t;
    Rgba::new(m(a.r, b.r), m(a.g, b.g), m(a.b, b.b), m(a.a, b.a))
}

/// Every token blended `t` of the way from `a` to `b`.
pub fn lerp_tokens(a: &Tokens, b: &Tokens, t: f32) -> Tokens {
    let mut out = *b;
    for name in Tokens::NAMES {
        if let (Some(x), Some(y), Some(slot)) = (a.get(name), b.get(name), out.slot(name)) {
            *slot = lerp(x, y, t);
        }
    }
    out
}

/// A running (or finished) token crossfade.
#[derive(Clone, Debug)]
pub struct TokenFade {
    from: Tokens,
    to: Tokens,
    start: Instant,
    duration: Duration,
}

impl TokenFade {
    pub fn new(from: Tokens, to: Tokens, now: Instant, reduced_motion: bool) -> Self {
        let duration = if reduced_motion { Duration::ZERO } else { THEME_FADE };
        Self { from, to, start: now, duration }
    }

    /// A finished fade resting on `tokens`.
    pub fn steady(tokens: Tokens, now: Instant) -> Self {
        Self { from: tokens, to: tokens, start: now, duration: Duration::ZERO }
    }

    pub fn at(&self, now: Instant) -> Tokens {
        if self.duration.is_zero() {
            return self.to;
        }
        let t = now.saturating_duration_since(self.start).as_secs_f32() / self.duration.as_secs_f32();
        if t >= 1.0 { self.to } else { lerp_tokens(&self.from, &self.to, t.max(0.0)) }
    }

    pub fn active(&self, now: Instant) -> bool {
        now < self.start + self.duration
    }

    pub fn target(&self) -> &Tokens {
        &self.to
    }
}
