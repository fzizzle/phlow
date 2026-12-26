//! What counts as colour, and which one leads.

use std::f64::consts::{PI, TAU};

use super::{clamp, ease, mix, round};

const RAD: f64 = PI / 180.0;

/// 10 degrees each: tells orange from red, joins the shades of one paint.
const BINS: usize = 36;
/// Pixels this close in hue are the same paint.
const NEAR: f64 = 28.0 * RAD;
/// OKLCH chroma under this is JPEG noise or paper, never a colour.
const GREY: f64 = 0.022;
/// Average tint under which a grey cover is truly neutral.
const TINT: f64 = 0.0045;
/// A colour must hold this much of the cover to colour the room.
const BODY_SHARE: f64 = 0.07;
/// And this much to become an ink: a small square, not a stray pixel.
const SPOT_SHARE: f64 = 0.0035;
/// Two inks closer than this read as one.
const APART: f64 = 48.0 * RAD;
/// The printer's cool black: the room of a cover without colour.
const SLATE: f64 = 268.0 * RAD;
/// Tungsten: reflected light is warm unless the cover is all cool.
const LAMP: f64 = 72.0 * RAD;
/// The warm ink of a cover without colour.
const BRASS: f64 = 58.0 * RAD;
/// The cool ink when the cover offers no second colour.
const STEEL: f64 = 252.0 * RAD;

// How light and how strong each part may be, from the seven tables made by hand.
/// Never black, and never so light that the title loses its 7:1.
const GROUND_L: [f64; 2] = [0.255, 0.325];
/// From a quiet slate to a wall that is plainly painted.
const GROUND_C: [f64; 2] = [0.017, 0.056];
/// Share of that chroma for a brown cover, or it would get a purple room.
const QUIET: f64 = 0.4;
/// The lit wall: dark sleeves low, white sleeves high.
const MID_L: [f64; 2] = [0.445, 0.62];
/// Over .088 the room competes with the cover.
const MID_C: [f64; 2] = [0.014, 0.088];
/// Under .585 the pressing disappears into the room.
const WARM_L: [f64; 2] = [0.585, 0.75];
/// A colour the cover really has is printed at least this strong.
const SPOKEN: f64 = 0.105;
/// Over .19 it outshines the cover.
const WARM_C: f64 = 0.19;
/// Lamplight on paper: the middle of the seven tables.
const LIGHT_L: f64 = 0.895;
/// On an all cool cover, on a neutral one, beside a strong warm ink.
const LIGHT_C: [f64; 3] = [0.022, 0.06, 0.105];
/// A step under the warm ink, so that the two sheets separate.
const COOL_L: [f64; 2] = [0.55, 0.69];
/// Under .04 it reads as grey paper.
const COOL_C: [f64; 2] = [0.04, 0.15];
/// The averaged paint is duller than the eye remembers it.
const COOL_GAIN: f64 = 1.3;
/// The same for the warm ink, which is averaged from purer pixels.
const WARM_GAIN: f64 = 1.15;
/// Lightness and chroma of brass.
const PLAIN_WARM: [f64; 2] = [0.72, 0.066];
/// And of steel.
const PLAIN_COOL: [f64; 2] = [0.63, 0.048];

// Hues that turn ugly when they are darkened or dulled. Each is led to a neighbour: the middle of
// the trouble, its half width, where it is led.
/// A dim orange or ochre wall: to terracotta.
const MUD: [f64; 3] = [70.0 * RAD, 36.0 * RAD, 30.0 * RAD];
/// A dim yellow-green wall: to moss.
const OLIVE: [f64; 3] = [122.0 * RAD, 16.0 * RAD, 145.0 * RAD];
/// Brown is dark orange; as a pressing it must be copper.
const BROWN: [f64; 3] = [62.0 * RAD, 32.0 * RAD, 36.0 * RAD];
/// A dull yellow ink: to amber, with more light.
const MUSTARD: [f64; 3] = [100.0 * RAD, 26.0 * RAD, 71.0 * RAD];
/// Shadows are cooler than the light on them: warm walls darken this way.
const PLUM: f64 = 300.0 * RAD;

// How much one hue is worth beside another.
/// The pressing is the warm part of the picture: a third more for warm paint.
const WARM_WINS: f64 = 0.35;
/// An ink that is not the colour of the room is what makes two layers.
const STANDS_OUT: f64 = 1.7;

/// Lightness, chroma, hue.
type Lch = [f64; 3];

fn turn(mut a: f64) -> f64 {
    while a > PI {
        a -= TAU;
    }
    while a < -PI {
        a += TAU;
    }
    a
}

fn away(a: f64, b: f64) -> f64 {
    turn(a - b).abs()
}

/// From hue a towards hue b, the short way.
fn lean(a: f64, b: f64, t: f64) -> f64 {
    a + turn(b - a) * t
}

fn encode(v: f64) -> f64 {
    if v <= 0.0031308 {
        12.92 * v
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

/// From linear sRGB. The one of `crate::colour` works in `f32`, which changes close decisions.
pub(super) fn to_lab([r, g, b]: [f64; 3]) -> [f64; 3] {
    let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
    let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
    let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
    [
        0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s,
        1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s,
        0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s,
    ]
}

/// Gives up chroma, never lightness or hue, until the colour fits the screen.
pub(super) fn to_bytes([light, chroma, h]: Lch) -> [u8; 3] {
    let mut k = 20;
    loop {
        let part = chroma * f64::from(k) / 20.0;
        let (a, b) = (part * h.cos(), part * h.sin());
        let l = (light + 0.3963377774 * a + 0.2158037573 * b).powi(3);
        let m = (light - 0.1055613458 * a - 0.0638541728 * b).powi(3);
        let s = (light - 0.0894841775 * a - 1.291485548 * b).powi(3);
        let c = [
            4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
            -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
            -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s,
        ];
        if k == 0 || c.iter().all(|v| (-0.0005..=1.0005).contains(v)) {
            return c.map(|v| round(255.0 * encode(clamp(v))) as u8);
        }
        k -= 1;
    }
}

/// A dim wall in orange, ochre or yellow turns to mud: it is taken towards terracotta, and olive
/// towards moss. The purer the paint of the cover, the less of this (hold, 0 to 1): it must be
/// recognised.
fn wall(h: f64, hold: f64) -> f64 {
    let mud = turn(h - MUD[0]) / MUD[1];
    let olive = turn(h - OLIVE[0]) / OLIVE[1];
    if mud.abs() < 1.0 {
        lean(h, MUD[2], (0.66 - 0.36 * hold) * (1.0 - mud.powi(4)))
    } else if olive.abs() < 1.0 {
        lean(h, OLIVE[2], 0.6 * (1.0 - olive * olive))
    } else {
        h
    }
}

/// Shadows are cooler than the light that falls on them: warm walls go to wine and plum. Greens
/// and blues are cool already.
fn dusk(h: f64, hold: f64) -> f64 {
    let far = ease((h / RAD - 60.0) / 20.0).max(ease((-15.0 - h / RAD) / 15.0));
    let most = mix(0.16 - 0.05 * hold, 0.48 - 0.13 * hold, far);
    lean(h, PLUM, most * ease(((h - 20.0 * RAD).cos() - 0.05) / 0.5))
}

/// The average paint around a hue.
struct Paint {
    l: f64,
    c: f64,
    h: f64,
    share: f64,
}

/// Brown is dark orange. At the lightness of the pressing it has to be copper, or it looks like
/// cardboard. 0 to 1.
fn brown(p: &Paint) -> f64 {
    let d = turn(p.h - BROWN[0]) / BROWN[1];
    if d.abs() >= 1.0 {
        0.0
    } else {
        (1.0 - d * d) * clamp((0.13 - p.c) / 0.04)
    }
}

fn copper(p: &Paint) -> f64 {
    lean(p.h, BROWN[2], 0.85 * brown(p))
}

/// A dull yellow ink looks olive. It becomes ochre and gets more light.
fn ink([l, c, h]: Lch) -> Lch {
    let d = turn(h - MUSTARD[0]) / MUSTARD[1];
    let k = if d.abs() >= 1.0 { 0.0 } else { 1.0 - d * d };
    [l.max(mix(l, 0.77, k)), c, lean(h, MUSTARD[2], 0.8 * k)]
}

/// Vivid pixels speak louder.
fn paint(lab: &[[f64; 3]], h: f64, power: i32) -> Paint {
    let (mut l, mut a, mut b, mut w, mut count) = (0.0, 0.0, 0.0, 0.0, 0);
    for &[pl, pa, pb] in lab {
        let c = (pa * pa + pb * pb).sqrt();
        if c < GREY * 0.6 || away(pb.atan2(pa), h) > NEAR {
            continue;
        }
        let q = c.powi(power);
        l += pl * q;
        a += pa * q;
        b += pb * q;
        w += q;
        if c > GREY {
            count += 1;
        }
    }
    if w == 0.0 {
        return Paint {
            l: 0.5,
            c: 0.0,
            h,
            share: 0.0,
        };
    }
    Paint {
        l: l / w,
        c: (a * a + b * b).sqrt() / w,
        h: b.atan2(a),
        share: f64::from(count) / lab.len() as f64,
    }
}

type Row = [f64; BINS];

fn soft(row: &Row) -> Row {
    let near = |i: usize, by: usize| row[(i + by) % BINS] + row[(i + BINS - by) % BINS];
    std::array::from_fn(|i| row[i] + 0.75 * near(i, 1) + 0.35 * near(i, 2))
}

/// The first of the highest.
fn peak(row: &Row) -> usize {
    (1..BINS).fold(0, |k, i| if row[i] > row[k] { i } else { k })
}

fn angle(k: usize) -> f64 {
    (k as f64 + 0.5) / BINS as f64 * TAU
}

pub(super) struct Colours {
    pub list: [Lch; 5],
    /// The mean lightness of the cover.
    pub light: f64,
    pub vivid: f64,
}

pub(super) fn colours(lab: &[[f64; 3]]) -> Colours {
    let n = lab.len() as f64;
    let (mut room, mut vivid, mut pure) = ([0.0; BINS], [0.0; BINS], [0.0; BINS]);
    let (mut light, mut ta, mut tb, mut paper) = (0.0, 0.0, 0.0, 0.0);
    for &[l, a, b] in lab {
        let c = (a * a + b * b).sqrt();
        light += l / n;
        if c < 0.04 {
            ta += a;
            tb += b;
            paper += 1.0;
        }
        if c < GREY * 0.6 || l < 0.18 {
            continue;
        }
        let k = ((b.atan2(a) / TAU + 1.0) % 1.0 * BINS as f64) as usize % BINS;
        // Dark colours have little chroma but tint a whole sleeve: count saturation, not chroma.
        let strength = clamp(c / (0.35 * l + 0.04) - 0.12);
        room[k] += strength / n;
        if c > 0.05 {
            vivid[k] += (c - 0.05).powi(2) * clamp((l - 0.2) / 0.2) / n;
            pure[k] += (c - 0.05).powf(2.5) * clamp((l - 0.2) / 0.2) / n;
        }
    }
    let (roomy, bright) = (soft(&room), soft(&vivid));
    let body = paint(lab, angle(peak(&roomy)), 1);
    let has_body = body.share > BODY_SHARE && body.c > GREY;
    // How far the room may follow the cover: a faint tint whispers, a painted sleeve speaks.
    let full = if has_body {
        clamp((body.share - BODY_SHARE) / 0.22)
            * clamp((body.c - 0.01) / 0.055)
                .max(clamp((body.c / (0.35 * body.l + 0.04) - 0.1) / 0.5))
    } else {
        0.0
    };
    ta /= f64::max(1.0, paper);
    tb /= f64::max(1.0, paper);
    let tint = (ta * ta + tb * tb).sqrt();

    // The warm ink: the most vivid paint. Warm ones win ties, and one that differs from the room
    // is worth more.
    let pure = soft(&pure);
    let lead = std::array::from_fn(|k| {
        let h = angle(k);
        let out = if has_body && away(h, body.h) > APART {
            STANDS_OUT
        } else {
            1.0
        };
        pure[k] * (1.0 + WARM_WINS * (h - 35.0 * RAD).cos()) * out
    });
    let accent = paint(lab, angle(peak(&lead)), 2);
    let has_accent = accent.share > SPOT_SHARE && accent.c > 0.055;
    // The cool ink: the next paint, away from the first.
    let cold = |h: f64| (h - 255.0 * RAD).cos();
    let next = std::array::from_fn(|k| {
        let h = angle(k);
        if away(h, accent.h) > APART {
            bright[k] * (0.15 + ease(0.5 + 0.75 * cold(h)))
        } else {
            0.0
        }
    });
    let other = paint(lab, angle(peak(&next)), 2);
    let least = if has_body && cold(other.h) < 0.0 {
        0.03
    } else {
        SPOT_SHARE * 2.0
    };
    let has_other = has_accent
        && other.share > least
        && other.c > 0.05
        && away(other.h, accent.h) > APART * 0.8;

    // When the room and the first ink are one colour and the cover has a strong second one, the
    // wall stands between the two: orange and blue make plum, and the pressing stays clear of it.
    let between = if has_body && has_other && away(body.h, accent.h) < NEAR {
        clamp((other.c - 0.06) / 0.04)
            * clamp((other.share - 0.02) / 0.06)
            * clamp((0.52 - light) / 0.07)
    } else {
        0.0
    };
    let hold = if has_body {
        clamp((body.c - 0.1) / 0.05)
    } else {
        0.0
    };
    let near = if has_body && has_accent && away(accent.h, body.h) < APART {
        0.4 * brown(&body)
    } else {
        0.0
    };
    // The wall, so far towards the second colour.
    let painted = |by: f64| {
        let h = lean(body.h, accent.h, near);
        wall(lean(h, other.h, by * between), hold)
    };
    let room_h = if has_body {
        painted(0.32)
    } else if tint > TINT {
        lean(SLATE, tb.atan2(ta), 0.5 * clamp((tint - TINT) / 0.01))
    } else {
        SLATE
    };
    let strong = 1.0
        - (1.0 - QUIET)
            * clamp((0.12 - body.c) / 0.06)
            * clamp(0.5 + (body.h - 50.0 * RAD).cos())
            * mix(1.0, 1.4, clamp((paper / n - 0.3) / 0.2));
    let shown = if has_body {
        mix(light, body.l, 0.75)
    } else {
        light
    };
    let day = clamp((shown - 0.3) / 0.55);
    let cool = if has_body {
        clamp(((body.h - 225.0 * RAD).cos() + 0.15) / 0.6)
    } else {
        0.0
    };
    let ground = [
        mix(GROUND_L[0], GROUND_L[1], day * day),
        mix(GROUND_C[0], GROUND_C[1], full * strong),
        dusk(if has_body { painted(0.5) } else { room_h }, hold),
    ];
    let middle = [
        mix(MID_L[0] + 0.05 * (1.0 - full), MID_L[1], day),
        mix(MID_C[0], MID_C[1], full),
        room_h,
    ];

    let spark = if has_accent && away(accent.h, body.h) < 100.0 * RAD {
        full * clamp(1.0 - accent.share / 0.1)
    } else {
        0.0
    };
    let warm = if has_accent {
        let least = SPOKEN + 0.03 * brown(&accent).max(clamp((accent.c - 0.07) / 0.02));
        [
            mix(WARM_L[0], WARM_L[1], clamp((accent.l - 0.5) / 0.35)),
            WARM_C.min(least.max(accent.c * WARM_GAIN * (1.0 - 0.4 * spark))),
            lean(copper(&accent), body.h, 0.2 * spark),
        ]
    } else if has_body {
        [
            mix(0.68, 0.77, 1.0 - full),
            body.c.clamp(0.036, 0.08),
            body.h,
        ]
    } else {
        [PLAIN_WARM[0], PLAIN_WARM[1], BRASS]
    };
    let apart = has_accent && away(accent.h, body.h) > APART;
    let alone = cool * if apart { 0.0 } else { 1.0 } * (1.0 - 0.6 * clamp((body.c - 0.05) / 0.05));
    let warmly = clamp(((warm[2] - LAMP).cos() + 0.1) / 0.8);
    let beside = mix(
        LIGHT_C[1],
        LIGHT_C[2],
        warmly * clamp((warm[1] - 0.06) / 0.12),
    );
    let reflected = [
        LIGHT_L,
        mix(beside, LIGHT_C[0], alone),
        lean(LAMP, warm[2], 0.3 * warmly),
    ];
    let ice = if has_other {
        [
            mix(COOL_L[0], COOL_L[1], clamp((other.l - 0.4) / 0.4)),
            (other.c * COOL_GAIN).clamp(COOL_C[0], COOL_C[1]),
            if has_body && away(other.h, body.h) < NEAR / 2.0 {
                lean(other.h, STEEL, 0.4)
            } else {
                other.h
            },
        ]
    } else if has_body && cool > 0.3 {
        [
            PLAIN_COOL[0],
            body.c.clamp(COOL_C[0], 0.08),
            lean(body.h, STEEL, 0.6),
        ]
    } else {
        let h = if has_body {
            let by = if away(body.h, STEEL) < 120.0 * RAD {
                0.45
            } else {
                0.1
            };
            lean(STEEL, body.h, by)
        } else {
            STEEL
        };
        [PLAIN_COOL[0], PLAIN_COOL[1], h]
    };
    Colours {
        list: [ground, middle, ink(warm), reflected, ink(ice)],
        light,
        vivid: if has_accent {
            clamp(accent.c / 0.16) * clamp(accent.share / 0.1)
        } else {
            0.0
        },
    }
}
