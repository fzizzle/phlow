//! Glass surfaces over the room light.
//!
//! GPUI 0.3 has no backdrop blur, CSS mask or multi-stop gradient, so a panel
//! is layered from parts it does have:
//!
//! 1. drop shadows (a 1 px dark ring and the recipe's shadow);
//! 2. a fake backdrop: each room field painted with `paint_image` into the
//!    panel's bounds at full-window image bounds, so the panel shows exactly
//!    the room behind it, rounded by the image corner radii. The old field is
//!    opaque, the new one sits in a div at the fade's opacity, and the static
//!    shade is cropped the same way;
//! 3. the recipe tint as a rounded quad, then any contrast scrim;
//! 4. native inset shadows for the inner highlights;
//! 5. one cached transparent overlay holding the multi-stop sheen, the
//!    player's corner lights and the 1 px rim. While a panel's size has no
//!    exact bake (live resize, search growth) the nearest bake is drawn
//!    nine-sliced: fixed corners, stretched centre, no per-frame baking.
//!
//! Text and controls are painted on top at full opacity. The backdrop shows
//! only the blurred room: a cover or text passing behind a panel is not blurred.

use std::sync::Arc;

use gpui::{
    AnyElement, Bounds, BoxShadow, Corners, Div, Hsla, IntoElement, ParentElement, Pixels,
    RenderImage, Styled, Window, canvas, div, fill, point, px, size,
};
use image::{Rgba as Px, RgbaImage};
use phlow_theme::{GlassRecipe, Rgba, Sheen, Theme, Tokens, contrast};

use crate::cost;
use crate::header::Rect;
use crate::layout::{Frame, SizeClass};
use crate::listening::LISTENING_QUEUE_SHADE_ALPHA;
use crate::search::field_parts;

/// The glass roles of the design draft.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GlassKind {
    Header,
    Caption,
    Player,
    Results,
    Sheet,
}

pub fn recipe(theme: &Theme, kind: GlassKind) -> &GlassRecipe {
    let g = &theme.glass;
    match kind {
        GlassKind::Header => &g.header,
        GlassKind::Caption => &g.caption,
        GlassKind::Player => &g.player,
        GlassKind::Results => &g.results,
        GlassKind::Sheet => &g.sheet,
    }
}

pub fn radius(theme: &Theme, kind: GlassKind, class: SizeClass) -> f32 {
    let r = recipe(theme, kind);
    match class {
        SizeClass::Compact => r.radius_compact,
        SizeClass::Wide => r.radius_wide,
    }
}

// ---------------------------------------------------------------- overlay artwork

/// What one overlay bake draws, in device pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct OverlaySpec {
    pub w: u32,
    pub h: u32,
    pub radius: f32,
    pub rim_width: f32,
    pub sheen: Sheen,
    pub rim: Sheen,
    /// The player's two white corner lights.
    pub lights: bool,
}

/// Device-pixel overlay spec for a `w` x `h` logical panel at `scale`.
/// The rim is one logical pixel: at 1.5 that is one full device pixel and one
/// at half coverage, as [`bake_overlay`]'s distance field draws it.
pub fn overlay_spec(theme: &Theme, kind: GlassKind, w: f32, h: f32, radius: f32, scale: f32) -> OverlaySpec {
    OverlaySpec {
        w: (w * scale).round().max(1.0) as u32,
        h: (h * scale).round().max(1.0) as u32,
        radius: radius * scale,
        rim_width: scale.max(1.0),
        sheen: recipe(theme, kind).sheen.clone(),
        rim: theme.glass.rim.clone(),
        lights: kind == GlassKind::Player,
    }
}

/// Signed distance from `(x, y)` to a `w` x `h` rounded rectangle at the origin.
fn rrect_sdf(x: f32, y: f32, w: f32, h: f32, r: f32) -> f32 {
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    let qx = (x - w / 2.0).abs() - (w / 2.0 - r);
    let qy = (y - h / 2.0).abs() - (h / 2.0 - r);
    let outside = qx.max(0.0).hypot(qy.max(0.0));
    outside + qx.max(qy).min(0.0) - r
}

/// White alpha of a CSS `linear-gradient(<angle>deg, …)` at `(x, y)` in a
/// `w` x `h` box: the gradient line passes through the centre and spans the
/// box's projection onto the angle, as CSS defines it.
fn linear_alpha(s: &Sheen, x: f32, y: f32, w: f32, h: f32) -> f32 {
    if s.stops.is_empty() {
        return 0.0;
    }
    let a = s.angle_deg.to_radians();
    let (dx, dy) = (a.sin(), -a.cos());
    let len = (w * dx).abs() + (h * dy).abs();
    if len <= 0.0 {
        return s.stops[0].1;
    }
    let t = ((x - w / 2.0) * dx + (y - h / 2.0) * dy) / len + 0.5;
    stops_at(&s.stops, t)
}

fn stops_at(stops: &[(f32, f32)], t: f32) -> f32 {
    let first = stops[0];
    if t <= first.0 {
        return first.1;
    }
    for pair in stops.windows(2) {
        let ((t0, a0), (t1, a1)) = (pair[0], pair[1]);
        if t <= t1 {
            let f = if t1 > t0 { (t - t0) / (t1 - t0) } else { 1.0 };
            return a0 + (a1 - a0) * f;
        }
    }
    stops[stops.len() - 1].1
}

/// A CSS `radial-gradient(ellipse rx ry at cx cy, white a, transparent end)`.
fn radial_alpha(x: f32, y: f32, centre: (f32, f32), radii: (f32, f32), a: f32, end: f32) -> f32 {
    let d = ((x - centre.0) / radii.0).hypot((y - centre.1) / radii.1);
    (a * (1.0 - d / end)).max(0.0)
}

fn over(top: f32, bottom: f32) -> f32 {
    top + bottom * (1.0 - top)
}

/// White alpha inside the rim of a `w` x `h` panel at `(x, y)`: the sheen, and
/// the player's corner lights.
fn body_alpha(sheen: &Sheen, lights: bool, x: f32, y: f32, w: f32, h: f32) -> f32 {
    let body = linear_alpha(sheen, x, y, w, h);
    if !lights {
        return body;
    }
    let low = radial_alpha(x, y, (0.98 * w, 1.30 * h), (0.35 * w, 1.40 * h), 0x16 as f32 / 255.0, 0.90);
    let high = radial_alpha(x, y, (0.02 * w, -0.28 * h), (0.32 * w, 1.75 * h), 0x24 as f32 / 255.0, 0.85);
    over(high, over(low, body))
}

/// Bakes the white overlay of one glass panel: the sheen (and the player's
/// corner lights) inside the rounded rectangle, then the rim in a ring of
/// `rim_width` device pixels. Straight alpha; colour is white everywhere so
/// filtering never darkens an edge.
pub fn bake_overlay(spec: &OverlaySpec) -> RgbaImage {
    let (w, h) = (spec.w as f32, spec.h as f32);
    let light = |x: f32, y: f32| body_alpha(&spec.sheen, spec.lights, x, y, w, h);
    let inner_r = (spec.radius - spec.rim_width).max(0.0);
    let rw = spec.rim_width;
    RgbaImage::from_fn(spec.w, spec.h, |px_, py_| {
        let (x, y) = (px_ as f32 + 0.5, py_ as f32 + 0.5);
        let outer = (0.5 - rrect_sdf(x, y, w, h, spec.radius)).clamp(0.0, 1.0);
        if outer <= 0.0 {
            return Px([255, 255, 255, 0]);
        }
        let inner = (0.5 - rrect_sdf(x - rw, y - rw, w - 2.0 * rw, h - 2.0 * rw, inner_r)).clamp(0.0, 1.0);
        let ring = (outer - inner).max(0.0);
        let rim = linear_alpha(&spec.rim, x, y, w, h) * ring;
        let a = over(rim, light(x, y) * outer);
        Px([255, 255, 255, (a * 255.0).round().clamp(0.0, 255.0) as u8])
    })
}

/// Nine slices that draw an image of logical size `src_w` x `src_h` into `dst`
/// with `corner`-sized corners kept at their baked size and the edges and
/// centre stretched. Each item is (slice bounds, image bounds) for
/// `Window::paint_image`; empty slices are left out.
pub fn nine_slice(src_w: f32, src_h: f32, corner: f32, dst: Rect) -> Vec<(Rect, Rect)> {
    let c = corner.min(src_w / 2.0).min(src_h / 2.0).min(dst.w / 2.0).min(dst.h / 2.0).max(0.0);
    let axis = |pos: f32, len: f32, src: f32| -> [(f32, f32, f32, f32); 3] {
        // (slice start, slice length, image start, image length)
        let mid = (len - 2.0 * c).max(0.0);
        let s = if src - 2.0 * c > 0.0 { mid / (src - 2.0 * c) } else { 1.0 };
        [
            (pos, c, pos, src),
            (pos + c, mid, pos + c - c * s, src * s),
            (pos + len - c, c, pos + len - src, src),
        ]
    };
    let xs = axis(dst.x, dst.w, src_w);
    let ys = axis(dst.y, dst.h, src_h);
    let mut out = Vec::with_capacity(9);
    for (y0, yl, iy, ih) in ys {
        for (x0, xl, ix, iw) in xs {
            if xl <= 0.0 || yl <= 0.0 {
                continue;
            }
            out.push((Rect { x: x0, y: y0, w: xl, h: yl }, Rect { x: ix, y: iy, w: iw, h: ih }));
        }
    }
    out
}

// ---------------------------------------------------------------- contrast scrims

/// The local scrim colour laid under failing icons or text.
pub const SCRIM: Rgba = Rgba::new(0x0B as f32 / 255.0, 0x0E as f32 / 255.0, 0x14 as f32 / 255.0, 1.0);

/// Header glyph size in logical pixels.
pub const ICON_SIZE: f32 = 21.0;
/// White fill of a hovered header button.
pub const HOVER_FILL: f32 = 0x17 as f32 / 255.0;
/// White fill of a pressed header button, top and bottom.
pub const PRESSED_FILL: (f32, f32) = (0x3A as f32 / 255.0, 0x1A as f32 / 255.0);

/// Contrast the scrim is solved for: the 3:1 a control needs and the 4.5:1 of
/// small text, plus room for 8-bit rounding.
const ICON_CONTRAST: f32 = 3.1;
const TEXT_CONTRAST: f32 = 4.6;

/// Something on the glass that must stand out from it.
struct Case {
    /// White alpha of the overlay and of the button fill under it.
    sheen: f32,
    fill: f32,
    ink: Rgba,
    least: f32,
}

impl Case {
    fn icon(sheen: f32, fill: f32, white: f32) -> Self {
        Self { sheen, fill, ink: Rgba::white(white), least: ICON_CONTRAST }
    }
}

/// White alpha of a panel's sheen where it is brightest.
fn brightest(theme: &Theme, kind: GlassKind) -> f32 {
    recipe(theme, kind).sheen.stops.iter().map(|(_, a)| *a).fold(0.0, f32::max)
}

/// [`grounds`] of a tall panel: somewhere down its height the shade over the
/// room is at its lightest.
fn grounds_within(theme: &Theme, kind: GlassKind, fields: &[[u8; 3]], band: (f32, f32)) -> Vec<Rgba> {
    let tint = recipe(theme, kind).tint;
    down(band).flat_map(|v| fields.iter().map(move |f| panel_backdrop(*f, v, tint))).collect()
}

/// Heights down `band`.
fn down(band: (f32, f32)) -> impl Iterator<Item = f32> {
    (0..=12).map(move |i| band.0 + (band.1 - band.0) * i as f32 / 12.0)
}

/// The room behind a panel at its brightest, at the panel's top and bottom.
fn grounds(theme: &Theme, kind: GlassKind, fields: &[[u8; 3]], band: (f32, f32)) -> Vec<Rgba> {
    let tint = recipe(theme, kind).tint;
    fields.iter().flat_map(|f| [band.0, band.1].map(|v| panel_backdrop(*f, v, tint))).collect()
}

/// White alpha of a header icon, applied once, straight over the finished glass.
pub fn icon_white(enabled: bool, pressed: bool, hovered: bool) -> f32 {
    match (enabled, pressed || hovered) {
        (false, _) => 0.55,
        (true, true) => 1.0,
        (true, false) => 0.80,
    }
}

/// The smallest [`SCRIM`] alpha for a header `panel` that gives every icon on
/// it at least 3:1 on the finished glass, at rest and hovered. 0 when none is
/// needed.
///
/// `buttons` are the panel's buttons with their pressed state, `fields` the
/// brightest room colour behind the panel in each field now painted, and
/// `band` the window height fractions the panel spans. Each candidate alpha is
/// judged on what ends up on screen: the room, shade, tint and scrim, then the
/// sheen and the button fill over them, then the translucent icon over that.
/// Buttons that are not wired yet count as enabled, so the header keeps one tone.
pub fn header_scrim(
    theme: &Theme,
    panel: Rect,
    buttons: &[(Rect, bool)],
    fields: &[[u8; 3]],
    band: (f32, f32),
) -> f32 {
    let recipe = recipe(theme, GlassKind::Header);
    let mut cases: Vec<Case> = Vec::with_capacity(2 * buttons.len());
    for (b, pressed) in buttons {
        let (x, y) = (b.x - panel.x + (b.w - ICON_SIZE) / 2.0, b.y - panel.y + (b.h - ICON_SIZE) / 2.0);
        let sheen = [(x, y), (x + ICON_SIZE, y), (x, y + ICON_SIZE), (x + ICON_SIZE, y + ICON_SIZE)]
            .into_iter()
            .map(|(x, y)| linear_alpha(&recipe.sheen, x, y, panel.w, panel.h))
            .fold(0.0, f32::max);
        if *pressed {
            let top = (b.h - ICON_SIZE) / 2.0 / b.h;
            let fill = PRESSED_FILL.0 + (PRESSED_FILL.1 - PRESSED_FILL.0) * top;
            cases.push(Case::icon(sheen, fill, icon_white(true, true, false)));
        } else {
            cases.push(Case::icon(sheen, 0.0, icon_white(true, false, false)));
            cases.push(Case::icon(sheen, HOVER_FILL, icon_white(true, false, true)));
        }
    }
    least_scrim(&grounds(theme, GlassKind::Header, fields, band), &cases)
}

/// The smallest [`SCRIM`] alpha that keeps the deck's `words` at 4.5:1 and the
/// icons of its `buttons` at 3:1, at rest and under the pointer. `fields` and
/// `band` as for [`header_scrim`].
pub fn player_scrim(
    theme: &Theme,
    panel: Rect,
    words: &[Rect],
    buttons: &[Rect],
    fields: &[[u8; 3]],
    band: (f32, f32),
) -> f32 {
    let sheen = &recipe(theme, GlassKind::Player).sheen;
    // The lights fade from the corners, so the brightest point of a small
    // rectangle is one of a few along its edges.
    let brightest = |r: &Rect| {
        (0..=8)
            .flat_map(|i| [0.0, 0.5, 1.0].map(|v| (r.x - panel.x + r.w * i as f32 / 8.0, r.y - panel.y + r.h * v)))
            .map(|(x, y)| body_alpha(sheen, true, x, y, panel.w, panel.h))
            .fold(0.0, f32::max)
    };
    let t = &theme.tokens;
    let mut cases: Vec<Case> = Vec::with_capacity(words.len() + 2 * buttons.len());
    let quiet = |r| Case { sheen: brightest(r), fill: 0.0, ink: t.text_secondary, least: TEXT_CONTRAST };
    cases.extend(words.iter().map(quiet));
    for r in buttons {
        let sheen = brightest(r);
        cases.extend([0.0, HOVER_FILL].map(|fill| Case { sheen, fill, ink: t.text_primary, least: ICON_CONTRAST }));
    }
    least_scrim(&grounds(theme, GlassKind::Player, fields, band), &cases)
}

/// Rest alpha of a caption button's icon.
pub const CAPTION_ICON: f32 = 0xE0 as f32 / 255.0;
/// White fill of a caption button under the pointer, and while pressed.
pub const CAPTION_HOVER_FILL: f32 = 0x21 as f32 / 255.0;
pub const CAPTION_PRESSED_FILL: f32 = 0x2E as f32 / 255.0;

/// The smallest [`SCRIM`] alpha that gives a caption button's icon at least 3:1
/// on its finished glass, at rest, hovered and pressed. `fields` and `band` as
/// for [`header_scrim`].
pub fn caption_scrim(theme: &Theme, fields: &[[u8; 3]], band: (f32, f32)) -> f32 {
    let sheen = brightest(theme, GlassKind::Caption);
    let cases = [0.0, CAPTION_HOVER_FILL, CAPTION_PRESSED_FILL].map(|fill| Case::icon(sheen, fill, CAPTION_ICON));
    least_scrim(&grounds(theme, GlassKind::Caption, fields, band), &cases)
}

/// Alpha of the raised surface under a table, where the room behind it is dark.
pub const RAISED: f32 = 0.42;
/// White over that surface behind the headers of the table.
pub const HEAD_WASH: f32 = 0.06;

/// The alpha, [`RAISED`] or more, that the theme's raised surface needs so that
/// the quiet text of a row keeps 4.5:1 on it, also pointed at and selected.
/// `fields` and `band` as for [`header_scrim`].
pub fn raised_alpha(tokens: &Tokens, fields: &[[u8; 3]], band: (f32, f32)) -> f32 {
    let grounds = bare_grounds(fields, band);
    let (hover, selected) = (tokens.hover.a, tokens.selected.a);
    let both = selected + hover * (1.0 - selected);
    let quiet = |fill| Case { sheen: 0.0, fill, ink: tokens.text_secondary, least: TEXT_CONTRAST };
    least_over(tokens.surface_raised, &grounds, &[0.0, hover, selected, both].map(quiet)).max(RAISED)
}

/// White of a song in the queue, and what its row gains under the pointer and
/// while it plays.
pub const QUEUE_REST: f32 = 0xD6 as f32 / 255.0;
pub const QUEUE_HOVER_FILL: f32 = 0x12 as f32 / 255.0;
pub const QUEUE_CURRENT_FILL: f32 = 0x1F as f32 / 255.0;

/// What a row of the queue needs of the surface under it, which `sheen` makes
/// whiter.
fn queue_cases(tokens: &Tokens, sheen: f32) -> [Case; 4] {
    let case = |ink, fill, least| Case { sheen, fill, ink, least };
    [
        case(Rgba::white(QUEUE_REST), 0.0, TEXT_CONTRAST),
        case(Rgba::white(QUEUE_REST), QUEUE_HOVER_FILL, TEXT_CONTRAST),
        case(Rgba::white(1.0), QUEUE_CURRENT_FILL, TEXT_CONTRAST),
        case(tokens.text_secondary, QUEUE_HOVER_FILL, ICON_CONTRAST),
    ]
}

/// The bare room down the height of `band`, at its brightest.
fn bare_grounds(fields: &[[u8; 3]], band: (f32, f32)) -> Vec<Rgba> {
    down(band).flat_map(|v| fields.iter().map(move |f| panel_backdrop(*f, v, Rgba::white(0.0)))).collect()
}

/// The alpha of the base colour under the queue of the listening view: the
/// design's, or more where the rows could not be read. `fields` and `band` as
/// for [`header_scrim`].
pub fn queue_shade(tokens: &Tokens, fields: &[[u8; 3]], band: (f32, f32)) -> f32 {
    least_over(tokens.surface_base, &bare_grounds(fields, band), &queue_cases(tokens, 0.0)).max(LISTENING_QUEUE_SHADE_ALPHA)
}

/// The smallest [`SCRIM`] alpha that keeps the queue readable on a sheet.
pub fn sheet_scrim(theme: &Theme, fields: &[[u8; 3]], band: (f32, f32)) -> f32 {
    let cases = queue_cases(&theme.tokens, brightest(theme, GlassKind::Sheet));
    least_scrim(&grounds_within(theme, GlassKind::Sheet, fields, band), &cases)
}

/// White alpha of the magnifier in the open search field, and of the person
/// beside an artist that it found.
pub const SEARCH_SIGN: f32 = 0xA6 as f32 / 255.0;

/// The smallest [`SCRIM`] alpha that keeps what is in the open search field
/// `panel` readable. `fields` and `band` as for [`header_scrim`].
pub fn field_scrim(theme: &Theme, f: &Frame, panel: Rect, fields: &[[u8; 3]], band: (f32, f32)) -> f32 {
    let recipe = recipe(theme, GlassKind::Header);
    // The sheen only falls along the panel, so its corners have the extremes of
    // a part, or its middle has.
    let sheen = |r: Rect, (w, h): (f32, f32)| {
        let (x, y) = (r.x - panel.x + (r.w - w) / 2.0, r.y - panel.y + (r.h - h) / 2.0);
        let at = (0..=8).flat_map(|i| [0.0, h].map(|dy| (x + w * i as f32 / 8.0, y + dy)));
        at.map(|(x, y)| linear_alpha(&recipe.sheen, x, y, panel.w, panel.h)).fold(0.0, f32::max)
    };
    let p = field_parts(f, panel);
    let icon = (ICON_SIZE, ICON_SIZE);
    let cases = [
        Case { sheen: sheen(p.text, (p.text.w, 22.0)), fill: 0.0, ink: theme.tokens.text_primary, least: TEXT_CONTRAST },
        Case::icon(sheen(p.glyph, icon), 0.0, SEARCH_SIGN),
        Case::icon(sheen(p.close, icon), 0.0, icon_white(true, false, false)),
        Case::icon(sheen(p.close, icon), HOVER_FILL, icon_white(true, false, true)),
    ];
    least_scrim(&grounds(theme, GlassKind::Header, fields, band), &cases)
}

/// The smallest [`SCRIM`] alpha that keeps what a search found readable, also
/// in the row that is selected.
pub fn results_scrim(theme: &Theme, fields: &[[u8; 3]], band: (f32, f32)) -> f32 {
    let sheen = brightest(theme, GlassKind::Results);
    let t = &theme.tokens;
    let fill = t.selected.a;
    let cases = [
        Case { sheen, fill, ink: t.text_primary, least: TEXT_CONTRAST },
        Case { sheen, fill, ink: t.text_secondary, least: TEXT_CONTRAST },
        Case::icon(sheen, fill, SEARCH_SIGN),
    ];
    least_scrim(&grounds_within(theme, GlassKind::Results, fields, band), &cases)
}

/// The smallest [`SCRIM`] alpha over the bare room that gives words of colour
/// `ink` a contrast of `least` in `band`.
pub fn words_shade(fields: &[[u8; 3]], band: (f32, f32), ink: Rgba, least: f32) -> f32 {
    // Room for 8-bit rounding.
    let case = Case { sheen: 0.0, fill: 0.0, ink, least: least + 0.1 };
    least_scrim(&bare_grounds(fields, band), &[case])
}

/// The smallest [`SCRIM`] alpha over every ground that satisfies every case.
fn least_scrim(grounds: &[Rgba], cases: &[Case]) -> f32 {
    least_over(SCRIM, grounds, cases)
}

/// The smallest alpha of `cover` over every ground that satisfies every case.
fn least_over(cover: Rgba, grounds: &[Rgba], cases: &[Case]) -> f32 {
    let ok = |a: f32| {
        grounds.iter().all(|g| {
            let glass = cover.with_alpha(a).over(*g);
            cases.iter().all(|c| {
                let ground = Rgba::white(c.fill).over(Rgba::white(c.sheen).over(glass));
                contrast(c.ink, ground) >= c.least
            })
        })
    };
    if ok(0.0) {
        return 0.0;
    }
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..16 {
        let mid = (lo + hi) / 2.0;
        if ok(mid) { hi = mid } else { lo = mid }
    }
    hi
}

fn lum(c: [u8; 3]) -> f32 {
    let lin = |v: u8| {
        let c = v as f32 / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2])
}

/// The brightest pixel of each row of a room field (computed on the bake
/// worker), so the UI thread can find the worst case under a panel without
/// touching pixels.
pub fn row_profile(field: &RgbaImage) -> Vec<[u8; 3]> {
    field
        .rows()
        .map(|row| {
            row.map(|p| [p.0[0], p.0[1], p.0[2]])
                .max_by(|a, b| lum(*a).total_cmp(&lum(*b)))
                .unwrap_or([0, 0, 0])
        })
        .collect()
}

/// Alphas of the old field and of the new one over it, so that a fade that is at
/// `mix` shows both together at `strength` over the substrate.
pub fn layer_alphas(strength: f32, mix: f32) -> (f32, f32) {
    let over = strength * mix;
    let under = if over < 1.0 { strength * (1.0 - mix) / (1.0 - over) } else { 1.0 };
    (under, over)
}

/// A colour of a room field as it shows at `strength` over `substrate`.
pub fn dimmed(field: [u8; 3], strength: f32, substrate: Rgba) -> [u8; 3] {
    let under = [substrate.r, substrate.g, substrate.b];
    std::array::from_fn(|i| {
        let under = under[i] * 255.0;
        (under + (field[i] as f32 - under) * strength).round().clamp(0.0, 255.0) as u8
    })
}

/// The brightest row colour between fractions `v0` and `v1` of the height.
pub fn band_max(profile: &[[u8; 3]], v0: f32, v1: f32) -> [u8; 3] {
    let n = profile.len();
    if n == 0 {
        return [0, 0, 0];
    }
    let a = ((v0.clamp(0.0, 1.0) * n as f32).floor() as usize).min(n - 1);
    let b = ((v1.clamp(0.0, 1.0) * n as f32).ceil() as usize).clamp(a + 1, n);
    profile[a..b].iter().copied().max_by(|x, y| lum(*x).total_cmp(&lum(*y))).unwrap_or([0, 0, 0])
}

/// The `#dim` shade's vertical layer at height fraction `v`.
pub fn shade_at(v: f32) -> Rgba {
    const STOPS: [(f32, [u8; 4]); 4] = [
        (0.00, [0x0D, 0x06, 0x19, 0x42]),
        (0.38, [0x12, 0x0A, 0x1A, 0x0D]),
        (0.63, [0x09, 0x07, 0x1B, 0x63]),
        (1.00, [0x06, 0x09, 0x18, 0x4A]),
    ];
    let v = v.clamp(0.0, 1.0);
    let i = STOPS.windows(2).position(|p| v <= p[1].0).unwrap_or(2);
    let ((t0, a), (t1, b)) = (STOPS[i], STOPS[i + 1]);
    let f = (v - t0) / (t1 - t0);
    // Interpolate premultiplied, as CSS gradients do.
    let pa = |c: [u8; 4], k: usize| c[k] as f32 / 255.0 * (c[3] as f32 / 255.0);
    let alpha = (a[3] as f32 + (b[3] as f32 - a[3] as f32) * f) / 255.0;
    let ch = |k| (pa(a, k) + (pa(b, k) - pa(a, k)) * f) / alpha.max(1e-6);
    Rgba::new(ch(0), ch(1), ch(2), alpha)
}

/// The glass under a panel's scrim, at its brightest: `tint` over the shade at
/// height `v` over the room colour `field`. The shade's white glow counts at its
/// strongest for that height and its purple vignette, which only darkens, not at all.
pub fn panel_backdrop(field: [u8; 3], v: f32, tint: Rgba) -> Rgba {
    let room = Rgba::rgb8(field[0], field[1], field[2], 1.0);
    let glow = 0x0C as f32 / 255.0 * (1.0 - (v - 0.30).abs() / 0.48 / 0.70).max(0.0);
    tint.over(shade_at(v).over(Rgba::white(glow).over(room)))
}

// ---------------------------------------------------------------- stretched bakes

/// Adds one replicated texel on every side. GPUI samples a sprite right up to
/// its atlas tile edge, so a bake stretched over the window would blend its
/// outer texels with the atlas neighbours (a dark band at the window edges).
/// Painted with [`padded_bounds`], the window sees only the inner texels and
/// the edge samples land in the copies.
pub fn pad_edges(src: &RgbaImage) -> RgbaImage {
    let (w, h) = src.dimensions();
    RgbaImage::from_fn(w + 2, h + 2, |x, y| {
        *src.get_pixel(x.saturating_sub(1).min(w - 1), y.saturating_sub(1).min(h - 1))
    })
}

/// Image bounds `(x, y, w, h)` that put the inner texels of a [`pad_edges`]
/// image of `tex` texels exactly on a window of `window` logical pixels.
pub fn padded_bounds(window: (f32, f32), tex: (u32, u32)) -> (f32, f32, f32, f32) {
    let inner = (tex.0.saturating_sub(2).max(1) as f32, tex.1.saturating_sub(2).max(1) as f32);
    let texel = (window.0 / inner.0, window.1 / inner.1);
    (-texel.0, -texel.1, window.0 + 2.0 * texel.0, window.1 + 2.0 * texel.1)
}

// ---------------------------------------------------------------- GPUI painting

pub fn hsla(c: Rgba) -> Hsla {
    gpui::Rgba { r: c.r, g: c.g, b: c.b, a: c.a }.into()
}

fn white(a: f32) -> Hsla {
    gpui::hsla(0.0, 0.0, 1.0, a)
}

fn hex_alpha(rgb: u32, a: u8) -> Hsla {
    let r = ((rgb >> 16) & 0xFF) as f32 / 255.0;
    let g = ((rgb >> 8) & 0xFF) as f32 / 255.0;
    let b = (rgb & 0xFF) as f32 / 255.0;
    gpui::Rgba { r, g, b, a: a as f32 / 255.0 }.into()
}

/// One room field: a flat colour (no art, or art that failed) or a baked
/// 160 x 100 blur stretched to the window, padded by [`pad_edges`].
#[derive(Clone)]
pub enum Field {
    Flat(Hsla),
    Baked(Arc<RenderImage>),
}

/// The room as every surface paints it in one frame.
#[derive(Clone)]
pub struct RoomSample {
    /// The field being faded out (or the steady field); `None` is the neutral room.
    pub from: Option<Field>,
    /// The field fading in; equal to `from` when steady.
    pub to: Option<Field>,
    /// How far `to` has faded in.
    pub mix: f32,
    pub fading: bool,
    /// Field opacity (1 for albums; views may dim the light).
    pub strength: f32,
    /// The static shade, padded by [`pad_edges`].
    pub shade: Option<Arc<RenderImage>>,
    /// What shows where no field is painted.
    pub substrate: Hsla,
    /// Window size in logical pixels, the image bounds of every field.
    pub window: (f32, f32),
    /// The one colour of the surfaces that are made on it, instead of glass.
    pub solid: Option<Hsla>,
}

/// Paints `image` over `image_bounds`, as far as `bounds` shows it. Every image
/// of the window goes through here, so that their time can be counted.
pub(crate) fn paint_bitmap(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    image_bounds: Bounds<Pixels>,
    corners: Corners<Pixels>,
    image: &Arc<RenderImage>,
) {
    let _ = cost::image(|| window.paint_image(bounds, image_bounds, corners, image.clone(), 0, false));
}

/// Where a padded bake goes so its inner texels cover the window exactly.
fn stretched(img: &RenderImage, window: (f32, f32)) -> Bounds<Pixels> {
    let s = img.size(0);
    let (x, y, w, h) = padded_bounds(window, (s.width.0.max(0) as u32, s.height.0.max(0) as u32));
    Bounds { origin: point(px(x), px(y)), size: size(px(w), px(h)) }
}

fn paint_field(window: &mut Window, bounds: Bounds<Pixels>, field: &Field, full: (f32, f32), r: f32) {
    match field {
        Field::Flat(c) => window.paint_quad(fill(bounds, *c).corner_radii(px(r))),
        Field::Baked(img) => {
            let image_bounds = stretched(img, full);
            paint_bitmap(window, bounds, image_bounds, Corners::all(px(r)), img);
        }
    }
}

/// A canvas filling its parent.
pub(crate) fn layer(paint: impl FnOnce(&mut Window, Bounds<Pixels>) + 'static) -> impl IntoElement {
    canvas(|_, _, _| {}, move |bounds, _, window, _| paint(window, bounds)).absolute().size_full()
}

/// The room clipped to an element's bounds with corner radius `r`: substrate,
/// old field, fading new field and shade. Used for the full window (r = 0) and
/// for every glass backdrop.
pub fn room_layers(room: &RoomSample, r: f32) -> Vec<AnyElement> {
    let full = room.window;
    let mut out = Vec::with_capacity(4);
    let substrate = room.substrate;
    out.push(layer(move |w, b| w.paint_quad(fill(b, substrate).corner_radii(px(r)))).into_any_element());
    let base = if room.fading { room.from.clone() } else { room.to.clone() };
    let (under, over) = layer_alphas(room.strength, if room.fading { room.mix } else { 0.0 });
    if let Some(f) = base {
        out.push(
            div()
                .absolute()
                .size_full()
                .opacity(under)
                .child(layer(move |w, b| paint_field(w, b, &f, full, r)))
                .into_any_element(),
        );
    }
    if room.fading
        && let Some(f) = room.to.clone()
    {
        out.push(
            div()
                .absolute()
                .size_full()
                .opacity(over)
                .child(layer(move |w, b| paint_field(w, b, &f, full, r)))
                .into_any_element(),
        );
    }
    if let Some(shade) = room.shade.clone() {
        out.push(
            layer(move |w, b| {
                let image_bounds = stretched(&shade, full);
                paint_bitmap(w, b, image_bounds, Corners::all(px(r)), &shade);
            })
            .into_any_element(),
        );
    }
    out
}

/// A baked overlay and the logical size it was baked for.
#[derive(Clone)]
pub struct Overlay {
    pub image: Arc<RenderImage>,
    pub w: f32,
    pub h: f32,
    /// Logical size of the fixed corners when nine-sliced.
    pub corner: f32,
}

/// Everything one panel needs beyond the shared room sample.
#[derive(Clone)]
pub struct Panel {
    pub kind: GlassKind,
    pub radius: f32,
    pub overlay: Option<Overlay>,
    /// Alpha of the local [`SCRIM`] under the panel's content.
    pub scrim: f32,
}

/// A CSS `box-shadow`. GPUI's `blur_radius` is the Gaussian's sigma, which is
/// half of the CSS `blur` radius.
fn shadow(color: Hsla, x: f32, y: f32, blur: f32, spread: f32, inset: bool) -> BoxShadow {
    BoxShadow { color, offset: point(px(x), px(y)), blur_radius: px(blur * 0.5), spread_radius: px(spread), inset }
}

/// Outer ring and drop shadow (from the theme recipe) of each role.
pub(crate) fn drop_shadows(kind: GlassKind, recipe: &GlassRecipe) -> Vec<BoxShadow> {
    let ring = match kind {
        GlassKind::Header => hex_alpha(0x080718, 0x3D),
        GlassKind::Caption => hex_alpha(0x080718, 0x40),
        GlassKind::Player => hex_alpha(0x060516, 0x59),
        GlassKind::Results | GlassKind::Sheet => hex_alpha(0x030509, 0x66),
    };
    let s = recipe.shadow;
    vec![shadow(ring, 0.0, 0.0, 0.0, 1.0, false), shadow(hsla(s.color), 0.0, s.y, s.blur, s.spread, false)]
}

/// The inner highlights of each role, from the draft's `box-shadow` insets.
pub(crate) fn inset_shadows(kind: GlassKind) -> Vec<BoxShadow> {
    match kind {
        GlassKind::Header => vec![
            shadow(white(0x26 as f32 / 255.0), 0.0, 1.0, 5.0, 0.0, true),
            shadow(white(0x0D as f32 / 255.0), 0.0, -2.0, 6.0, 0.0, true),
            shadow(white(0xD0 as f32 / 255.0), 2.0, 1.0, 2.0, -2.0, true),
            shadow(white(0xA8 as f32 / 255.0), -2.0, -2.0, 2.0, -2.0, true),
        ],
        GlassKind::Caption => vec![
            shadow(white(0x22 as f32 / 255.0), 0.0, 1.0, 5.0, 0.0, true),
            shadow(white(0x0A as f32 / 255.0), 0.0, -2.0, 6.0, 0.0, true),
            shadow(white(0xBD as f32 / 255.0), 2.0, 1.0, 2.0, -2.0, true),
            shadow(white(0x99 as f32 / 255.0), -2.0, -2.0, 2.0, -2.0, true),
        ],
        GlassKind::Player => vec![
            shadow(white(0x26 as f32 / 255.0), 0.0, 1.0, 6.0, 0.0, true),
            shadow(white(0x1F as f32 / 255.0), 0.0, -1.0, 3.0, 0.0, true),
            shadow(white(0x99 as f32 / 255.0), 2.0, 2.0, 3.0, -2.0, true),
            shadow(white(0x55 as f32 / 255.0), -2.0, -2.0, 3.0, -2.0, true),
        ],
        GlassKind::Results | GlassKind::Sheet => {
            vec![shadow(white(0x1C as f32 / 255.0), 0.0, 1.0, 4.0, 0.0, true)]
        }
    }
}

fn paint_overlay(window: &mut Window, bounds: Bounds<Pixels>, o: &Overlay) {
    let (bx, by): (f32, f32) = (bounds.origin.x.into(), bounds.origin.y.into());
    let (bw, bh): (f32, f32) = (bounds.size.width.into(), bounds.size.height.into());
    let to_bounds = |r: Rect| Bounds { origin: point(px(r.x), px(r.y)), size: size(px(r.w), px(r.h)) };
    if (bw - o.w).abs() < 0.01 && (bh - o.h).abs() < 0.01 {
        paint_bitmap(window, bounds, bounds, Corners::default(), &o.image);
        return;
    }
    for (slice, image) in nine_slice(o.w, o.h, o.corner, Rect { x: bx, y: by, w: bw, h: bh }) {
        paint_bitmap(window, to_bounds(slice), to_bounds(image), Corners::default(), &o.image);
    }
}

/// What a panel is in flat: nothing where the glass only holds buttons together,
/// and the colour of its surface where it lies over something else. A gap in the
/// colour of the page keeps it apart from that.
fn solid_panel(panel: &Panel, room: &RoomSample) -> Div {
    let Some(solid) = room.solid.filter(|_| !matches!(panel.kind, GlassKind::Header | GlassKind::Caption)) else {
        return div();
    };
    div().rounded(px(panel.radius)).bg(solid).shadow(vec![shadow(room.substrate, 0.0, 0.0, 0.0, 3.0, false)])
}

/// A glass panel. The caller positions and sizes the returned div and adds
/// the panel's content as further children, which paint above the glass.
pub fn glass_panel(panel: &Panel, room: &RoomSample, theme: &Theme) -> Div {
    if theme.flat {
        return solid_panel(panel, room);
    }
    let recipe = recipe(theme, panel.kind);
    let r = panel.radius;
    let mut d = div().rounded(px(r)).shadow(drop_shadows(panel.kind, recipe)).children(room_layers(room, r));
    d = d.child(div().absolute().size_full().rounded(px(r)).bg(hsla(recipe.tint)));
    if panel.scrim > 0.0 {
        d = d.child(div().absolute().size_full().rounded(px(r)).bg(hsla(SCRIM.with_alpha(panel.scrim))));
    }
    d = d.child(div().absolute().size_full().rounded(px(r)).shadow(inset_shadows(panel.kind)));
    if let Some(o) = panel.overlay.clone() {
        d = d.child(layer(move |w, b| paint_overlay(w, b, &o)));
    }
    d
}
