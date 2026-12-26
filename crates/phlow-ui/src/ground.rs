//! The ground of the listening views: dark, and never black. It takes its colour
//! from the cover, and from the theme for a cover that has none.
//!
//! The room's light is baked with it, so it is there awake and at rest, and it
//! changes with the song as that light does. Pure functions, without GPUI.

use image::RgbaImage;
use phlow_library::CoverPalette;
use phlow_theme::{Rgba, Tokens, contrast, from_lch, to_lch};

use crate::art::room_shade;

/// Lightness (OKLCH) of the low light at its darkest, and what the brightest
/// place has more. So much of that comes from the pool of light around the record,
/// and the rest from the light of the cover.
const LOW: (f32, f32) = (0.176, 0.085);
const POOL: f32 = 0.75;
/// What the room itself has outside of that pool. Without it the ground looks black between
/// the record and the edges of the window. The corners keep this part of it: they are the
/// darkest places, and still have the colour of the cover.
const ROOM: f32 = 0.075;
const CORNER: f32 = 0.58;
/// The low light is baked this large, so that its dither is fine.
const FINE: (u32, u32) = (480, 300);
/// How far the colours of a loud cover run into one another, in parts of the window.
const RUN: (f32, f32) = (0.15, 0.15);
/// How light a room is that comes out of the bake with all the light it may have.
const FULL: f32 = 0.39;
/// The light of the other views fades to this one, and no further.
const FLOOR: f32 = 0.20;
/// The ground of a sheet, which is one colour, and of a room without a cover.
/// The shade lies over the second.
const EVEN: f32 = 0.215;
const BARE: f32 = 0.22;
/// The least chroma, and the most that a loud cover gets in the low light.
const TINGE: f32 = 0.034;
const LOUD: f32 = 0.06;
/// The chroma of the ground far from the light, and what a spot of colour gives at
/// the heart of its light.
const FAR: f32 = 0.022;
const HEART: f32 = 0.06;
/// The same in the lighter room of the other views.
const GLOW: f32 = 0.05;
/// This chroma gives most of the colour that there is.
const PALE: f32 = 0.045;
/// Colours under the first are grey to the eye. Under the second there is none at all.
const GREY: f32 = 0.035;
const NONE: f32 = 0.012;
/// The least chroma and lightness of a background that is too dark and pale to count as
/// a colour, and still gives a room its hue.
const FAINT: (f32, f32) = (0.018, 0.12);

/// What a cover's room is tinged with in a listening view.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Tinge {
    /// The cover's accent, if that has a colour. Otherwise the cover is looked at.
    accent: Option<[u8; 3]>,
    /// For a cover that has no colour at all. Its hue counts. A dark background of the
    /// cover that has a faint hue takes the place of the theme's.
    theme: [u8; 3],
    /// Darker than the other views, for fine lines to be drawn on, with its light
    /// around the record that stands here.
    pub low: Option<Place>,
}

/// Where a record stands in the window, in 32nds of its width and its height. The
/// steps are coarse, so that a window of nearly the same shape has the same light.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Place {
    middle: u8,
    half: (u8, u8),
}

impl Place {
    /// The height of its middle, and half its width and height, in parts of the window.
    pub fn new(middle: f32, half: (f32, f32)) -> Self {
        let step = |v: f32| (v.clamp(0.0, 1.0) * 32.0).round() as u8;
        Self { middle: step(middle), half: (step(half.0), step(half.1)) }
    }

    fn parts(self) -> (f32, (f32, f32)) {
        let part = |v: u8| f32::from(v) / 32.0;
        (part(self.middle), (part(self.half.0), part(self.half.1)))
    }

    /// How much of the pool there is: all of it at the record, and next to none in
    /// the corners and at the foot of the window.
    fn pool(self, (u, v): (f32, f32)) -> f32 {
        let (middle, half) = self.parts();
        let off = |d: f32, half: f32, fall: f32| ((d.abs() - 0.9 * half).max(0.0) / fall).powi(2);
        let side = (0.62 * (0.5 - half.0)).max(0.18);
        (-off(u - 0.5, half.0, side) - off(v - middle, half.1, 0.24)).exp()
    }

    /// How much of the light of the room there is: most in the middle of the window, still a
    /// good part at its sides, and least in the corners, which it nears without a border.
    fn room((u, v): (f32, f32)) -> f32 {
        let all = 1.0 - (2.0 * ((u - 0.5).powi(2) + (v - 0.5).powi(2))).min(1.0).powi(2);
        (all.powi(6) + CORNER.powi(6)).powf(1.0 / 6.0)
    }

    /// Where the light of a spot at `at` of the cover has its heart, on that side of
    /// the record, and how much of it there is.
    fn heart(self, at: (f32, f32), (u, v): (f32, f32)) -> f32 {
        let (middle, half) = self.parts();
        // Out from under the cover, but still in the window.
        let from = |at: f32, half: f32| (at - 0.5) * 2.0 * (half + 0.12);
        let (x, y) = ((0.5 + from(at.0, half.0)).clamp(0.08, 0.92), (middle + from(at.1, half.1)).clamp(0.08, 0.92));
        (-((u - x) / 0.40).powi(2) - ((v - y) / 0.40).powi(2)).exp()
    }
}

impl Tinge {
    pub fn new(palette: Option<&CoverPalette>, tokens: &Tokens, low: Option<Place>) -> Self {
        let t = tokens.room_substrate;
        let theme = palette.and_then(faint).unwrap_or_else(|| [t.r, t.g, t.b].map(byte));
        Self { accent: palette.and_then(accent), theme, low }
    }
}

fn byte(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn rgb([r, g, b]: [u8; 3]) -> Rgba {
    Rgba::rgb8(r, g, b, 1.0)
}

/// Whether light ink is read on `tokens`. A light theme keeps its own ground.
pub fn dark(tokens: &Tokens) -> bool {
    let on = |ink| contrast(ink, tokens.surface_base);
    on(Rgba::white(1.0)) > on(Rgba::rgb8(0, 0, 0, 1.0))
}

/// The most saturated colour of a cover can be a speck of noise in the black, so one
/// that is nearly black says nothing.
fn accent(palette: &CoverPalette) -> Option<[u8; 3]> {
    let [light, chroma, _] = to_lch(rgb(palette.accent));
    (light >= 0.18 && chroma >= GREY).then_some(palette.accent)
}

/// The background of a cover that has only just a hue. Greys, whites and real blacks have none.
fn faint(palette: &CoverPalette) -> Option<[u8; 3]> {
    let [light, chroma, _] = to_lch(rgb(palette.background));
    (chroma >= FAINT.0 && light >= FAINT.1).then_some(palette.background)
}

/// A colour in a cover.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub color: [u8; 3],
    /// Its middle, in parts of the cover, if the rest of the cover is grey.
    pub at: Option<(f32, f32)>,
}

/// The colour in a cover whose palette has none: that leaves out what is small, and
/// a spot in a corner is what makes a black and white cover. `at` gives the pixel at
/// two fractions of the picture.
pub fn spot(at: impl Fn(f32, f32) -> [u8; 3]) -> Option<Spot> {
    const SIDE: usize = 64;
    const HUES: usize = 24;
    // For each hue how much colour there is, and the sums of the pixels and of their
    // places by that.
    let mut bins = [[0.0f32; 6]; HUES];
    let mut coloured = 0;
    for i in 0..SIDE * SIDE {
        let part = |n: usize| (n as f32 + 0.5) / SIDE as f32;
        let (x, y) = (part(i % SIDE), part(i / SIDE));
        let p = at(x, y);
        if p[0] == p[1] && p[1] == p[2] {
            continue;
        }
        let [light, chroma, hue] = to_lch(rgb(p));
        if light >= 0.18 && chroma >= NONE {
            coloured += usize::from(chroma >= GREY);
            let bin = &mut bins[(hue.rem_euclid(360.0) / 360.0 * HUES as f32) as usize % HUES];
            bin[0] += chroma;
            (0..3).for_each(|k| bin[k + 1] += chroma * f32::from(p[k]));
            bin[4] += chroma * x;
            bin[5] += chroma * y;
        }
    }
    // A hue may lie on the border of two.
    let two = |i: usize| -> [f32; 6] { std::array::from_fn(|k| bins[i][k] + bins[(i + 1) % HUES][k]) };
    let most = (0..HUES).map(two).max_by(|a, b| a[0].total_cmp(&b[0]))?;
    // Some specks of a scan are no colour.
    (most[0] >= 0.0008 * (SIDE * SIDE) as f32).then(|| Spot {
        color: [1, 2, 3].map(|k| (most[k] / most[0]).round() as u8),
        at: (coloured > 0 && coloured <= SIDE * SIDE / 5).then(|| (most[4] / most[0], most[5] / most[0])),
    })
}

/// `least` chroma of the hue of `c`, as its two parts. A theme without a hue gets none.
fn tint(c: Rgba, least: f32) -> (f32, f32) {
    let [_, chroma, hue] = to_lch(c);
    if chroma < NONE / 2.0 { (0.0, 0.0) } else { parts(least, hue) }
}

fn parts(chroma: f32, hue: f32) -> (f32, f32) {
    (chroma * hue.to_radians().cos(), chroma * hue.to_radians().sin())
}

fn blend(a: (f32, f32), b: (f32, f32), t: f32) -> (f32, f32) {
    (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
}

fn smooth(from: f32, to: f32, v: f32) -> f32 {
    let t = ((v - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn of(light: f32, (a, b): (f32, f32)) -> Rgba {
    from_lch([light, a.hypot(b), b.atan2(a).to_degrees()])
}

/// How much colour the low light makes of `chroma`.
fn quiet(chroma: f32) -> f32 {
    LOUD * (1.0 - (-chroma / PALE).exp())
}

/// The ground that a sheet of Line by Line is drawn on. `spot` is what [`spot`] found.
pub fn even(palette: Option<&CoverPalette>, spot: Option<Spot>, tokens: &Tokens) -> Rgba {
    let edge = palette.map(|p| p.background).filter(|c| to_lch(rgb(*c))[1] >= GREY);
    // What melts into the ground may colour it. A spot elsewhere only tinges it.
    let much = edge.map_or(TINGE, |c| quiet(to_lch(rgb(c))[1]).max(TINGE));
    let c = edge.or_else(|| palette.and_then(accent)).or(spot.map(|s| s.color)).or_else(|| palette.and_then(faint));
    let c = c.map_or(tokens.room_substrate, rgb);
    of(EVEN, tint(c, much))
}

/// The room of a song without a cover, under the shade.
pub fn bare(tokens: &Tokens) -> Rgba {
    of(BARE, tint(tokens.room_substrate, 1.2 * TINGE))
}

/// No place of the low light is brighter to words that lie on it.
pub fn brightest() -> Rgba {
    from_lch([0.27, 0.0, 0.0])
}

/// Gives the room field that was baked from `cover` its tinge. What is seen of it is under the room's
/// shade, so the shade is reckoned with: the ground is right as it is seen.
pub fn tinge(field: RgbaImage, cover: Option<&RgbaImage>, tinge: Tinge) -> RgbaImage {
    let spot = cover.filter(|c| c.width() > 0 && c.height() > 0).and_then(|c| spot(from(c)));
    let hue = rgb(tinge.accent.or(spot.map(|s| s.color)).unwrap_or(tinge.theme));
    // The light comes from the spot only if that is what gave the hue.
    let same = |s: &Spot| {
        let off = (to_lch(rgb(s.color))[2] - to_lch(hue)[2]).rem_euclid(360.0);
        off.min(360.0 - off) <= 40.0
    };
    let source = spot.filter(same).and_then(|s| s.at);
    if let Some(place) = tinge.low {
        return low(&field, hue, source, place);
    }
    let mut field = field;
    let shade = room_shade(field.width(), field.height());
    let hint = tint(hue, 1.0);
    let (w, h) = (field.width() as f32, field.height() as f32);
    for ((x, y, p), s) in field.enumerate_pixels_mut().zip(shade.pixels()) {
        let over = straight(s.0);
        let field = rgb([p.0[0], p.0[1], p.0[2]]);
        let [light, chroma, hue] = to_lch(over.over(field));
        // A light that is well above the floor is as bright as it was, and what has a
        // colour of its own keeps that. The violet of the shade is none.
        let up = (light.powi(6) + FLOOR.powi(6)).powf(1.0 / 6.0);
        let mut own = parts(chroma, hue);
        let mut much = FAR;
        if let Some((u, v)) = source {
            // This room has the cover all over it, and so the light where the spot is.
            let off = ((x as f32 + 0.5) / w - u).powi(2) + ((y as f32 + 0.5) / h - v).powi(2);
            much += (GLOW - FAR) * (-off / 0.09).exp();
            // Its own light of that hue goes into it without a border.
            let along = (own.0 * hint.0 + own.1 * hint.1) / chroma.max(1e-4);
            let whole = (hint.0 * chroma.max(much), hint.1 * chroma.max(much));
            own = blend(own, whole, smooth(0.35, 0.85, along));
        }
        let own = blend((hint.0 * much, hint.1 * much), own, smooth(NONE, GREY, to_lch(field)[1]));
        p.0 = under(of(up, own), over, 0.0);
    }
    field
}

fn straight(s: [u8; 4]) -> Rgba {
    Rgba::rgb8(s[0], s[1], s[2], f32::from(s[3]) / 255.0)
}

/// What has to be under `over` for `seen` to be seen, moved by `noise` steps of a
/// byte as it is seen.
fn under(seen: Rgba, over: Rgba, noise: f32) -> [u8; 4] {
    let c = |seen: f32, over_: f32| byte((seen + noise / 255.0 - over_ * over.a) / (1.0 - over.a));
    [c(seen.r, over.r), c(seen.g, over.g), c(seen.b, over.b), 255]
}

fn from(cover: &RgbaImage) -> impl Fn(f32, f32) -> [u8; 3] + '_ {
    let (w, h) = (cover.width() as f32, cover.height() as f32);
    move |x, y| {
        let p = cover.get_pixel((x * w) as u32, (y * h) as u32).0;
        [p[0], p[1], p[2]]
    }
}

/// The low light of the room `field`: a pool of light around the record, with a tinge
/// of `hue`, or in the colours of the cover, which run softly into one another. A
/// `spot` of colour is the source of the light.
fn low(field: &RgbaImage, hue: Rgba, spot: Option<(f32, f32)>, place: Place) -> RgbaImage {
    let (w, h) = (field.width() as usize, field.height() as usize);
    // The light of the cover and its two parts of colour, how much colour that is
    // whatever its hue, and how far it is the cover's own.
    let mut own: [Vec<f32>; 5] = std::array::from_fn(|_| Vec::with_capacity(w * h));
    for p in field.pixels() {
        let [light, chroma, hue] = to_lch(rgb([p.0[0], p.0[1], p.0[2]]));
        let mine = ((chroma - NONE) / (GREY - NONE)).clamp(0.0, 1.0);
        let much = quiet(chroma).max(TINGE) * mine;
        let (a, b) = parts(much, hue);
        own.iter_mut().zip([(light / FULL).min(1.0), a, b, much, mine]).for_each(|(o, v)| o.push(v));
    }
    let run = (RUN.0 * w as f32, RUN.1 * h as f32);
    own[1..].iter_mut().for_each(|part| *part = soft(part, w, run));

    let shade = room_shade(FINE.0, FINE.1);
    let hint = tint(hue, 1.0);
    RgbaImage::from_fn(FINE.0, FINE.1, |x, y| {
        let at = ((x as f32 + 0.5) / FINE.0 as f32, (y as f32 + 0.5) / FINE.1 as f32);
        let [light, a, b, much, mine] = between(&own, (w, h), at);
        let pool = place.pool(at);
        let (light, tinge) = match spot {
            Some(spot) => {
                let heart = place.heart(spot, at);
                (heart, FAR + (HEART - FAR) * heart)
            }
            None => (light, FAR + (TINGE - FAR) * pool),
        };
        let rest = tinge * (1.0 - mine);
        let (a, b) = (a + hint.0 * rest, b + hint.1 * rest);
        // Where hues meet they cancel each other, and a wide band of grey would look black. So
        // each keeps up to twice what is left of it, and only the place between them is grey.
        let keep = 2.0 - (a.hypot(b) / (much + rest).max(1e-4)).min(1.0);
        let color = (a * keep, b * keep);
        let over = straight(shade.get_pixel(x, y).0);
        let lit = POOL * pool + (1.0 - POOL) * light;
        let seen = within(LOW.0 + LOW.1 * lit + ROOM * Place::room(at) * (1.0 - lit), color, over);
        // Without this the dark would show its steps.
        let n = (0.067_110_56 * x as f32 + 0.005_837_15 * y as f32).fract();
        image::Rgba(under(seen, over, (52.982_918 * n).fract() - 0.5))
    })
}

/// The colour, with less chroma where it could not be seen under `over`: that adds
/// some violet, which would turn a dark orange red. A tinge is left in any case.
fn within(light: f32, color: (f32, f32), over: Rgba) -> Rgba {
    let at = |t: f32| of(light, (color.0 * t, color.1 * t));
    let fits = |c: Rgba| [(c.r, over.r), (c.g, over.g), (c.b, over.b)].iter().all(|(c, o)| c >= &(o * over.a));
    let (whole, mut lo, mut hi) = (at(1.0), (FAR / color.0.hypot(color.1).max(FAR)).min(1.0), 1.0);
    if fits(whole) {
        return whole;
    }
    for _ in 0..6 {
        let half = (lo + hi) / 2.0;
        if fits(at(half)) { lo = half } else { hi = half }
    }
    at(lo)
}

/// The values at a place of the window, between the four that are nearest to it.
fn between(parts: &[Vec<f32>; 5], (w, h): (usize, usize), (u, v): (f32, f32)) -> [f32; 5] {
    let axis = |t: f32, n: usize| {
        let p = (t * n as f32 - 0.5).clamp(0.0, (n - 1) as f32);
        (p as usize, (p as usize + 1).min(n - 1), p.fract())
    };
    let ((x0, x1, fx), (y0, y1, fy)) = (axis(u, w), axis(v, h));
    std::array::from_fn(|k| {
        let at = |x: usize, y: usize| parts[k][y * w + x];
        let row = |y: usize| at(x0, y) + (at(x1, y) - at(x0, y)) * fx;
        row(y0) + (row(y1) - row(y0)) * fy
    })
}

/// `values`, rows of `w`, blurred by `run` across and down. What is past the edge is
/// as it is at the edge.
fn soft(values: &[f32], w: usize, run: (f32, f32)) -> Vec<f32> {
    let h = values.len() / w;
    let along = |from: &[f32], n: usize, lines: usize, at: &dyn Fn(usize, usize) -> usize, sigma: f32| {
        let reach = (2.5 * sigma).ceil() as isize;
        let mut bell: Vec<f32> = (-reach..=reach).map(|d| (-0.5 * (d as f32 / sigma).powi(2)).exp()).collect();
        let sum: f32 = bell.iter().sum();
        bell.iter_mut().for_each(|v| *v /= sum);
        let mut out = vec![0.0; from.len()];
        for line in 0..lines {
            for i in 0..n {
                let near = |k: usize| (i as isize + k as isize - reach).clamp(0, n as isize - 1) as usize;
                out[at(line, i)] = bell.iter().enumerate().map(|(k, b)| b * from[at(line, near(k))]).sum();
            }
        }
        out
    };
    let across = along(values, w, h, &|y, x| y * w + x, run.0);
    along(&across, h, w, &|x, y| y * w + x, run.1)
}

#[cfg(test)]
mod tests {
    use image::Rgba as Pixel;
    use phlow_library::pick_palette;
    use phlow_theme::builtin_glass;

    use super::*;
    use crate::art::bake_room;

    fn cover(of: impl Fn(u32, u32) -> [u8; 3]) -> RgbaImage {
        RgbaImage::from_fn(256, 256, |x, y| {
            let [r, g, b] = of(x, y);
            Pixel([r, g, b, 255])
        })
    }

    const ORANGE: [u8; 3] = [0xDE, 0x7D, 0x48];
    const RED: [u8; 3] = [0xD0, 0x18, 0x20];

    /// The covers, and the hue that each has to give.
    fn covers() -> Vec<(&'static str, RgbaImage, Option<[u8; 3]>)> {
        let spotted = |x: u32, y: u32| match (x, y) {
            // Too small for the palette to have it.
            (224.., ..32) => ORANGE,
            // Noise in the black, as a JPEG has it.
            (_, 128..) if (x / 8 + y / 8).is_multiple_of(2) => [6, 2, 5],
            (_, 128..) => [4, 4, 4],
            _ => [0xE6; 3],
        };
        vec![
            ("black and white with a spot", cover(spotted), Some(ORANGE)),
            ("mid grey", cover(|x, _| [if x < 90 { 0x70 } else { 0x88 }; 3]), None),
            ("near black", cover(|x, _| [if x < 90 { 1 } else { 9 }; 3]), None),
            ("near white", cover(|_, y| [if y < 90 { 0xF4 } else { 0xFC }; 3]), None),
            ("strong red", cover(|_, _| RED), Some(RED)),
        ]
    }

    /// The place of a record in a window of 1200 by 800.
    fn place() -> Place {
        Place::new(0.39, (0.143, 0.215))
    }

    /// A room as the window shows it, under its shade.
    fn seen(field: &RgbaImage) -> Vec<Rgba> {
        let shade = room_shade(field.width(), field.height());
        let over = |s: &Pixel<u8>| Rgba::rgb8(s.0[0], s.0[1], s.0[2], f32::from(s.0[3]) / 255.0);
        field.pixels().zip(shade.pixels()).map(|(f, s)| over(s).over(rgb([f.0[0], f.0[1], f.0[2]]))).collect()
    }

    fn check(what: &str, ground: &[Rgba], hue: Rgba) {
        let tokens = builtin_glass().tokens;
        let (mut tinged, mut hues) = (0, 0);
        for c in ground {
            let [light, chroma, own] = to_lch(*c);
            assert!((0.17..=0.27).contains(&light), "{what}: {} is {light} light", c.to_hex());
            assert!(chroma <= 0.075, "{what}: {} is loud: {chroma}", c.to_hex());
            assert!(contrast(tokens.text_primary, *c) >= 7.0 && contrast(tokens.text_secondary, *c) >= 4.5);
            let off = (own - to_lch(hue)[2]).rem_euclid(360.0);
            tinged += usize::from(chroma >= 0.02);
            hues += usize::from(off.min(360.0 - off) <= 25.0);
        }
        let most = ground.len() * 9 / 10;
        assert!(tinged >= most, "{what}: only {tinged} of {} have a tinge", ground.len());
        assert!(hues >= most, "{what}: only {hues} of {} have its hue", ground.len());
    }

    #[test]
    fn the_low_light_is_dark_and_never_black_and_has_the_colour_of_the_cover() {
        let tokens = builtin_glass().tokens;
        for (what, cover, hue) in covers() {
            let palette = pick_palette(&cover);
            let field = bake_room(Some(&cover), palette.background, palette.light);
            let field = tinge(field, Some(&cover), Tinge::new(Some(&palette), &tokens, Some(place())));
            let seen = seen(&field);
            check(what, &seen, hue.map_or(tokens.room_substrate, rgb));
            let light = |c: &Rgba| to_lch(*c)[0];
            let range = seen.iter().map(light).fold((1.0f32, 0.0f32), |(a, b), l| (a.min(l), b.max(l)));
            assert!(range.1 - range.0 > 0.035, "{what}: it is light, not a fill: {range:?}");
        }
        let without = bare(&tokens);
        let field = RgbaImage::from_pixel(160, 100, Pixel([byte(without.r), byte(without.g), byte(without.b), 255]));
        check("no cover", &seen(&field), tokens.room_substrate);
    }

    /// The mean lightness and chroma of what is seen around a place of the window.
    fn near(seen: &[Rgba], (u, v): (f32, f32)) -> (f32, f32) {
        let (x, y) = ((u * FINE.0 as f32) as usize, (v * FINE.1 as f32) as usize);
        let all = (0..64).map(|i| to_lch(seen[(y + i / 8) * FINE.0 as usize + x + i % 8]));
        let (light, chroma) = all.fold((0.0, 0.0), |s, c| (s.0 + c[0], s.1 + c[1]));
        (light / 64.0, chroma / 64.0)
    }

    #[test]
    fn the_light_comes_from_the_spot_of_a_grey_cover() {
        let (_, cover, _) = covers().swap_remove(0);
        let (tokens, palette) = (builtin_glass().tokens, pick_palette(&cover));
        let field = bake_room(Some(&cover), palette.background, palette.light);
        let seen = seen(&tinge(field, Some(&cover), Tinge::new(Some(&palette), &tokens, Some(place()))));
        // The spot is in the upper right of the cover, and the light on that side of it.
        let (spot, far) = (near(&seen, (0.75, 0.16)), near(&seen, (0.05, 0.9)));
        assert!(spot.1 > 0.045 && (0.018..0.028).contains(&far.1), "{spot:?} {far:?}");
        assert!(spot.0 > far.0 + 0.03, "{spot:?} {far:?}");
        let turned = seen.iter().map(|c| (to_lch(*c)[2] - to_lch(rgb(ORANGE))[2]).abs());
        let (far, all) = (turned.clone().filter(|t| *t > 25.0).count(), turned.fold(0.0, f32::max));
        assert!(far < seen.len() / 20 && all < 40.0, "the shade turns the hue: {far} places, by up to {all}");
    }

    #[test]
    fn the_light_is_around_the_record_wherever_that_stands() {
        for (middle, half) in [(0.39, (0.143, 0.215)), (0.39, (0.36, 0.17)), (0.28, (0.2, 0.18))] {
            let place = Place::new(middle, half);
            assert!(place.pool((0.5 + half.0, middle)) > 0.9 && place.pool((0.5, middle + half.1)) > 0.9);
            assert!([(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (0.5, 1.0)].iter().all(|at| place.pool(*at) < 0.3));
        }
    }

    #[test]
    fn two_loud_colours_meet_softly() {
        let cover = cover(|x, _| if x < 128 { [0x20, 0xA0, 0xA0] } else { RED });
        let (tokens, palette) = (builtin_glass().tokens, pick_palette(&cover));
        let field = bake_room(Some(&cover), palette.background, palette.light);
        let seen = seen(&tinge(field, Some(&cover), Tinge::new(Some(&palette), &tokens, Some(place()))));
        let row = |x: usize| near(&seen, (x as f32 / 64.0, 0.6)).1;
        let grey = (4..60).filter(|x| row(*x) < 0.03).count();
        assert!(grey >= 6, "the border is only {grey} of 64 wide");
        assert!((4..60).all(|x| (row(x) - row(x + 1)).abs() < 0.008), "it has an edge");
    }

    /// A teal cover with rings of orange, red and plum: opposite hues all around the record.
    #[test]
    fn where_opposite_hues_meet_it_is_neither_black_nor_another_colour() {
        let hues = [[32, 74, 92], [236, 150, 84], [222, 92, 84], [128, 58, 98], [44, 38, 76]];
        let cover = cover(|x, y| {
            let off = (x as f32 - 128.0).hypot(y as f32 - 128.0);
            hues[[89.6, 74.7, 59.7, 44.8].iter().filter(|r| off < **r).count()]
        });
        let (tokens, palette) = (builtin_glass().tokens, pick_palette(&cover));
        let field = bake_room(Some(&cover), palette.background, palette.light);
        let seen = seen(&tinge(field, Some(&cover), Tinge::new(Some(&palette), &tokens, Some(place()))));
        for (at, light) in [((0.5, 0.02), 0.235), ((0.5, 0.95), 0.225), ((0.0, 0.42), 0.215), ((0.98, 0.42), 0.215)] {
            assert!(near(&seen, at).0 >= light, "{at:?} is black: {:?}", near(&seen, at));
        }
        // The corners are the darkest places, and they have the teal of the cover.
        let edges = [(0.5, 0.02), (0.5, 0.95), (0.0, 0.5), (0.98, 0.5)].map(|at| near(&seen, at).0);
        for (u, v) in [(0.0, 0.0), (0.98, 0.0), (0.0, 0.97), (0.98, 0.97)] {
            let (light, chroma) = near(&seen, (u, v));
            assert!(light >= 0.225 && chroma >= 0.034, "{u} {v} is black: {light} {chroma}");
            assert!(edges.iter().all(|e| *e > light + 0.002), "{u} {v} is not the darkest: {light} {edges:?}");
            // On the way there from the middle of the edge it only gets darker, and never at once.
            let way: Vec<f32> = (0..=12).map(|i| near(&seen, (0.49 + (u - 0.49) * i as f32 / 12.0, v)).0).collect();
            assert!(way.windows(2).all(|w| (-0.001..0.006).contains(&(w[0] - w[1]))), "{u} {v} has an edge: {way:?}");
        }
        let grey = seen.iter().filter(|c| to_lch(**c)[1] < 0.012).count();
        assert!(grey < seen.len() / 5, "{grey} of {} are grey", seen.len());
        for c in &seen {
            let [_, chroma, hue] = to_lch(*c);
            let off = |of: &[u8; 3]| (hue - to_lch(rgb(*of))[2] + 180.0).rem_euclid(360.0) - 180.0;
            assert!(chroma < 0.025 || hues.iter().any(|of| off(of).abs() < 40.0), "{} is not of the cover", c.to_hex());
        }
    }

    #[test]
    fn a_sheet_has_the_colour_of_the_cover_too() {
        let tokens = builtin_glass().tokens;
        for (what, cover, hue) in covers() {
            check(what, &[even(Some(&pick_palette(&cover)), spot(from(&cover)), &tokens)], hue.map_or(tokens.room_substrate, rgb));
        }
        check("no cover", &[even(None, None, &tokens)], tokens.room_substrate);
    }

    #[test]
    fn the_other_light_has_a_tinge_too_and_is_brighter_only_where_it_would_be_black() {
        let tokens = builtin_glass().tokens;
        for (what, cover, _) in covers() {
            let palette = pick_palette(&cover);
            let before = bake_room(Some(&cover), palette.background, palette.light);
            let field = tinge(before.clone(), Some(&cover), Tinge::new(Some(&palette), &tokens, None));
            for (was, is) in seen(&before).iter().zip(seen(&field)) {
                let chroma = to_lch(is)[1];
                assert!(chroma > 0.012, "{what}: {} has no tinge: {chroma}", is.to_hex());
                let (was, is) = (to_lch(*was)[0], to_lch(is)[0]);
                assert!(is >= 0.17, "{what}: {is}");
                assert!(was < 0.26 || (was - is).abs() < 0.01, "{what}: {was} became {is}");
            }
        }
    }

    /// Unknown Pleasures: a black sleeve with a breath of teal, and white lines on it.
    #[test]
    fn a_background_with_only_just_a_hue_gives_it_to_the_room() {
        let tokens = builtin_glass().tokens;
        let palette = |background| CoverPalette {
            background,
            primary: [0xE0; 3],
            secondary: [0x80; 3],
            accent: [0xE0; 3],
            light: false,
            thumbhash: Vec::new(),
        };
        let sleeve = |side: u32, background: [u8; 3]| {
            RgbaImage::from_fn(side, side, |x, y| {
                let line = (side / 5..side * 4 / 5).contains(&x) && y % (side / 16) == 0;
                let [r, g, b] = if line { [0xE0; 3] } else { background };
                Pixel([r, g, b, 255])
            })
        };
        // The mean hue of what has a tinge.
        let hue = |colors: &[Rgba]| {
            let sum = colors.iter().map(|c| to_lch(*c)).fold((0.0, 0.0), |(a, b), [_, chroma, hue]| {
                let (x, y) = parts(chroma, hue);
                (a + x, b + y)
            });
            sum.1.atan2(sum.0).to_degrees().rem_euclid(360.0)
        };
        let low = |side, background: [u8; 3]| {
            let (cover, palette) = (sleeve(side, background), palette(background));
            let field = bake_room(Some(&cover), palette.background, palette.light);
            seen(&tinge(field, Some(&cover), Tinge::new(Some(&palette), &tokens, Some(place()))))
        };
        let teal = [0, 21, 22];
        for side in [128, 500] {
            let cover = sleeve(side, teal);
            let flat = hue(&[even(Some(&palette(teal)), spot(from(&cover)), &tokens)]);
            let lit = hue(&low(side, teal));
            assert!((180.0..215.0).contains(&flat) && (180.0..215.0).contains(&lit), "{side}: {flat} and {lit}");
        }
        for plain in [[1, 1, 1], [21, 23, 22], [253, 247, 243]] {
            let palette = palette(plain);
            assert_eq!(even(Some(&palette), None, &tokens), even(None, None, &tokens), "{plain:?}");
            assert_eq!(Tinge::new(Some(&palette), &tokens, None).theme, Tinge::new(None, &tokens, None).theme, "{plain:?}");
        }
    }

    #[test]
    fn a_grey_theme_and_a_grey_cover_make_a_grey_ground() {
        let mut tokens = builtin_glass().tokens;
        tokens.room_substrate = Rgba::rgb8(0x22, 0x22, 0x22, 1.0);
        for c in [even(None, None, &tokens), bare(&tokens)] {
            assert!(to_lch(c)[1] < 0.002, "a hue that nobody has: {}", c.to_hex());
        }
    }
}
