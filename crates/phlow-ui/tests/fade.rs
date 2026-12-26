//! Theme colours crossfade over 150 ms unless motion is reduced.

use std::time::{Duration, Instant};

use phlow_theme::{Rgba, builtin_glass};
use phlow_ui::fade::{THEME_FADE, TokenFade};

#[test]
fn tokens_crossfade_over_150_ms() {
    let t = Instant::now();
    let mut a = builtin_glass().tokens;
    a.accent = Rgba::new(0.0, 0.0, 1.0, 1.0);
    let mut b = a;
    b.accent = Rgba::new(1.0, 0.0, 0.0, 0.5);
    assert_eq!(THEME_FADE, Duration::from_millis(150));
    let f = TokenFade::new(a, b, t, false);
    assert_eq!(f.at(t).accent, a.accent);
    let mid = f.at(t + Duration::from_millis(75)).accent;
    assert!((mid.r - 0.5).abs() < 1e-5 && (mid.b - 0.5).abs() < 1e-5 && (mid.a - 0.75).abs() < 1e-5);
    assert!(f.active(t + Duration::from_millis(149)));
    assert_eq!(f.at(t + Duration::from_millis(150)).accent, b.accent);
    assert!(!f.active(t + Duration::from_millis(150)));
    assert_eq!(f.at(t).surface_base, a.surface_base);
}

#[test]
fn reduced_motion_swaps_colours_at_once() {
    let t = Instant::now();
    let a = builtin_glass().tokens;
    let mut b = a;
    b.text_primary = Rgba::new(0.0, 0.0, 0.0, 1.0);
    let f = TokenFade::new(a, b, t, true);
    assert_eq!(f.at(t), b);
    assert!(!f.active(t));
}
