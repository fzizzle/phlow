//! Pure album-caption layout and title-fitting logic.
//!
//! Computes the fixed visible origins for the artist and append icon buttons
//! plus the disjoint text box between them, and selects the largest title step
//! that fits within the available horizontal room before ellipsising.

use std::borrow::Cow;

use crate::header::Rect;
use crate::layout::{Frame, SizeClass};
use crate::stack::snap;

/// Visible face width and height of the caption icon buttons in logical pixels.
pub const CAPTION_BUTTON_FACE: f32 = 38.0;

/// Invisible hit-target width and height centred on each caption button face.
pub const CAPTION_BUTTON_HIT: f32 = 44.0;

/// Corner radius of each caption button face in logical pixels.
pub const CAPTION_BUTTON_RADIUS: f32 = 11.0;

/// Icon size inside each caption button in logical pixels.
pub const CAPTION_BUTTON_ICON: f32 = 19.0;

/// Horizontal gap between a button face and the caption text padding (compact).
pub const COMPACT_CAPTION_GAP: f32 = 8.0;

/// Horizontal gap between a button face and the caption text padding (wide).
pub const WIDE_CAPTION_GAP: f32 = 12.0;

/// Inner horizontal padding on each side of the caption text box.
pub const CAPTION_TEXT_INSET: f32 = 2.0;

/// Default Glass album-title step sizes (largest to smallest) for compact frames.
pub const COMPACT_TITLE_STEPS: [u16; 3] = [23, 20, 18];

/// Default Glass album-title step sizes (largest to smallest) for wide frames.
pub const WIDE_TITLE_STEPS: [u16; 3] = [32, 26, 22];

/// Pinned geometry for the album caption row in logical pixels.
///
/// `artist_button` and `append_button` are the visible 38 × 38 face origins
/// (their invisible 44 × 44 hit areas extend 3 px on each side). `text_left`
/// and `text_width` describe the disjoint box reserved for the title and artist
/// lines between them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CaptionLayout {
    pub text_left: f32,
    pub text_width: f32,
    pub artist_button: (f32, f32),
    pub append_button: (f32, f32),
}

/// Computes the pinned caption button origins and text bounds for `f`.
///
/// Keep the caption centred. Small covers borrow space from the reading
/// column so the controls never squeeze the text down to the cover width.
pub fn caption_layout(f: &Frame) -> CaptionLayout {
    let width = f.reading.min(f.cover.max(if f.class == SizeClass::Compact { 504.0 } else { 560.0 }));
    let left = (f.w - width) * 0.5;
    let right = left + width - CAPTION_BUTTON_FACE;
    let y = f.cap_top + (f.title_line - CAPTION_BUTTON_FACE) * 0.5;
    let gap = match f.class {
        SizeClass::Compact => COMPACT_CAPTION_GAP,
        SizeClass::Wide => WIDE_CAPTION_GAP,
    };
    let inset = CAPTION_BUTTON_FACE + gap + CAPTION_TEXT_INSET;
    CaptionLayout {
        text_left: left + inset,
        text_width: (width - 2.0 * inset).max(0.0),
        artist_button: (left, y),
        append_button: (right, y),
    }
}

/// A caption button on device pixels: its visible face and the target around it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ButtonBox {
    pub hit: Rect,
    pub face: Rect,
}

/// Snap both edges of the caption independently to device pixels.
pub fn button_boxes(f: &Frame, scale: f32) -> [ButtonBox; 2] {
    let caption = caption_layout(f);
    let size = snap(CAPTION_BUTTON_FACE, scale);
    let y = snap(caption.artist_button.1, scale);
    // Rounded up, so that the target never falls short of its 44 px.
    let margin = ((CAPTION_BUTTON_HIT - size) * 0.5 * scale - 0.01).ceil() / scale;
    [snap(caption.artist_button.0, scale), snap(caption.append_button.0 + CAPTION_BUTTON_FACE, scale) - size].map(|x| ButtonBox {
        hit: Rect { x: x - margin, y: y - margin, w: size + 2.0 * margin, h: size + 2.0 * margin },
        face: Rect { x, y, w: size, h: size },
    })
}

/// Picks the first (largest) size in `steps` whose measured width fits in `room`.
///
/// Returns `(chosen_size, needs_ellipsis)`. If every step exceeds `room`,
/// returns the smallest (last) step with `needs_ellipsis = true`.
pub fn fit_title_steps(steps: &[u16], room: f32, measure: impl Fn(u16) -> f32) -> (u16, bool) {
    fit_steps(steps, room, measure)
}

/// The one fitting loop behind [`fit_title_steps`] and [`fit_title_steps_f32`].
fn fit_steps<T: Copy>(steps: &[T], room: f32, measure: impl Fn(T) -> f32) -> (T, bool) {
    assert!(!steps.is_empty(), "fitting a title needs at least one size step");
    for &size in steps {
        if measure(size) <= room {
            return (size, false);
        }
    }
    (steps[steps.len() - 1], true)
}

/// Theme-aware variant of [`fit_title_steps`] accepting floating-point step
/// sizes (such as `phlow_theme::TypeSet::album_title_steps`).
pub fn fit_title_steps_f32(steps: &[f32], room: f32, measure: impl Fn(f32) -> f32) -> (f32, bool) {
    fit_steps(steps, room, measure)
}

/// Theme-aware album-title fitter using `theme.type_scale.set(compact).album_title_steps`.
pub fn fit_title_for_theme(
    theme: &phlow_theme::Theme,
    class: SizeClass,
    room: f32,
    measure: impl Fn(f32) -> f32,
) -> (f32, bool) {
    let steps = &theme
        .type_scale
        .set(class == SizeClass::Compact)
        .album_title_steps;
    fit_title_steps_f32(steps, room, measure)
}

/// Fits a Glass album title into `room` logical pixels, stepping down
/// `23 -> 20 -> 18` (compact) or `32 -> 26 -> 22` (wide) before ellipsising.
///
/// Returns `(chosen_size, needs_ellipsis)`.
pub fn fit_title(class: SizeClass, room: f32, measure: impl Fn(u16) -> f32) -> (u16, bool) {
    let steps = match class {
        SizeClass::Compact => &COMPACT_TITLE_STEPS,
        SizeClass::Wide => &WIDE_TITLE_STEPS,
    };
    fit_title_steps(steps, room, measure)
}

/// Replaces embedded `\r\n`, `\r`, and `\n` breaks with single spaces so
/// single-line caption shaping never splits across lines.
pub fn sanitize_caption_line(s: &str) -> Cow<'_, str> {
    if !s.bytes().any(|b| b == b'\n' || b == b'\r') {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push(' ');
        } else if c == '\n' {
            out.push(' ');
        } else {
            out.push(c);
        }
    }
    Cow::Owned(out)
}
