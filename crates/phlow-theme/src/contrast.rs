use crate::{Rgba, Tokens};

fn lin(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn luminance(c: Rgba) -> f32 {
    0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
}

/// WCAG contrast ratio of `a` over `b`. A translucent `a` is composited over `b`
/// (taken as opaque) first.
pub fn contrast(a: Rgba, b: Rgba) -> f32 {
    let b = Rgba { a: 1.0, ..b };
    let la = luminance(a.over(b));
    let lb = luminance(b);
    let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// A backdrop a token is measured on.
#[derive(Clone, Copy)]
enum Bg {
    Base,
    Selected,
    Hover,
    Pressed,
    Room,
}

const TEXT: &[Bg] = &[Bg::Base, Bg::Selected, Bg::Hover, Bg::Pressed, Bg::Room];
const MARKS: &[Bg] = &[Bg::Base, Bg::Selected];

/// (token, backdrops, minimum ratio). Translucent backdrops are composited over
/// the base first.
const CHECKS: &[(&str, &[Bg], f32)] = &[
    ("text_primary", TEXT, 4.5),
    ("text_secondary", TEXT, 4.5),
    ("text_faint", &[Bg::Base], 3.0),
    ("focus_ring", MARKS, 3.0),
    ("accent", MARKS, 3.0),
    ("playback_fill", &[Bg::Base], 3.0),
];

fn backdrops(t: &Tokens, set: &[Bg]) -> Vec<Rgba> {
    let base = Rgba { a: 1.0, ..t.surface_base };
    set.iter()
        .map(|b| match b {
            Bg::Base => base,
            Bg::Selected => t.selected.over(base),
            Bg::Hover => t.hover.over(base),
            Bg::Pressed => t.pressed.over(base),
            Bg::Room => Rgba { a: 1.0, ..t.room_substrate },
        })
        .collect()
}

fn ok(c: Rgba, bgs: &[Rgba], min: f32) -> bool {
    bgs.iter().all(|&b| contrast(c, b) >= min)
}

/// Nudge failing foreground tokens toward whichever extreme contrasts best with
/// the backdrops, then raise their alpha. Returns the names changed; a token
/// that still fails after nudging is reported as `"<name>: still below <min>:1"` instead.
pub fn enforce_contrast(t: &mut Tokens) -> Vec<String> {
    let mut out = Vec::new();
    let mut run = |t: &mut Tokens, name: &str, bgs: Vec<Rgba>, min: f32| {
        let orig = t.get(name).unwrap();
        if ok(orig, &bgs, min) {
            return;
        }
        let new = nudge(orig, &bgs, min);
        *t.slot(name).unwrap() = new;
        if ok(new, &bgs, min) {
            out.push(name.to_string());
        } else {
            out.push(format!("{name}: still below {min}:1"));
        }
    };
    for &(name, set, min) in CHECKS {
        let bgs = backdrops(t, set);
        run(t, name, bgs, min);
    }
    let glyph_bg = Rgba { a: 1.0, ..t.art_missing };
    run(t, "art_missing_glyph", vec![glyph_bg], 3.0);
    out
}

fn nudge(orig: Rgba, bgs: &[Rgba], min: f32) -> Rgba {
    let ok = |c: Rgba| ok(c, bgs, min);
    // Pick the extreme that reaches the higher worst-case ratio when opaque.
    let worst = |c: Rgba| bgs.iter().map(|&b| contrast(c, b)).fold(f32::MAX, f32::min);
    let white = Rgba::new(1.0, 1.0, 1.0, 1.0);
    let black = Rgba::new(0.0, 0.0, 0.0, 1.0);
    let target = if worst(white) >= worst(black) { white } else { black };
    let lerp = |t: f32, a: Rgba, b: Rgba| {
        Rgba::new(
            a.r + (b.r - a.r) * t,
            a.g + (b.g - a.g) * t,
            a.b + (b.b - a.b) * t,
            a.a + (b.a - a.a) * t,
        )
    };
    let mut best = orig;
    for i in 1..=40 {
        let t = i as f32 / 40.0;
        // First move colour at the original alpha, then raise alpha.
        let c = if t <= 0.5 {
            let mut c = lerp(t * 2.0, orig, target);
            c.a = orig.a;
            c
        } else {
            let mut c = target;
            c.a = orig.a + (1.0 - orig.a) * ((t - 0.5) * 2.0);
            c
        };
        best = c;
        if ok(c) {
            return c;
        }
    }
    best
}
