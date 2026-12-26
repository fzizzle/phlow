use crate::{Rgba, Tokens};
use palette::{FromColor, Oklch, Srgb};

pub(crate) fn to_oklch(c: Rgba) -> Oklch {
    Oklch::from_color(Srgb::new(c.r, c.g, c.b))
}

pub(crate) fn from_oklch(o: Oklch, a: f32) -> Rgba {
    let s = Srgb::from_color(o).into_format::<f32>();
    Rgba::new(s.red.clamp(0.0, 1.0), s.green.clamp(0.0, 1.0), s.blue.clamp(0.0, 1.0), a)
}

/// Shift lightness by `dl` (positive lightens), keeping chroma and hue.
fn shift(c: Rgba, dl: f32) -> Rgba {
    let mut o = to_oklch(c);
    o.l = (o.l + dl).clamp(0.0, 1.0);
    from_oklch(o, c.a)
}

/// Mix `a` toward `b` by `t` in OKLCH lightness and chroma, keeping a's hue.
pub(crate) fn mix(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let (oa, ob) = (to_oklch(a), to_oklch(b));
    let o = Oklch::new(oa.l + (ob.l - oa.l) * t, oa.chroma + (ob.chroma - oa.chroma) * t, oa.hue);
    from_oklch(o, 1.0)
}

/// Derive a full token set from three seed colours using OKLCH. The result is not
/// yet contrast-checked: run [`crate::enforce_contrast`].
pub fn generate(background: Rgba, foreground: Rgba, accent: Rgba) -> Tokens {
    let bg = Rgba { a: 1.0, ..background };
    let fg = Rgba { a: 1.0, ..foreground };
    let ac = Rgba { a: 1.0, ..accent };
    let dark = to_oklch(bg).l < 0.6;
    let up = if dark { 1.0 } else { -1.0 };
    Tokens {
        surface_base: bg,
        surface_raised: shift(bg, 0.04 * up),
        surface_overlay: shift(bg, 0.07 * up),
        text_primary: fg,
        text_secondary: fg.with_alpha(0.72),
        text_faint: fg.with_alpha(0.58),
        accent: ac,
        focus_ring: mix(ac, fg, 0.5),
        hover: fg.with_alpha(0.075),
        pressed: fg.with_alpha(0.14),
        selected: fg.with_alpha(0.12),
        playing: ac,
        art_missing: mix(bg, fg, 0.2),
        art_missing_glyph: mix(bg, fg, 0.7),
        coverflow_floor: shift(bg, -0.03 * up),
        playback_track: fg.with_alpha(0.2),
        playback_fill: ac,
        glass_tint: shift(bg, -0.02 * up).with_alpha(0.36),
        glass_rim: fg.with_alpha(0.5),
        room_substrate: shift(bg, 0.02 * up),
        window_fallback: shift(bg, -0.01 * up),
    }
}
