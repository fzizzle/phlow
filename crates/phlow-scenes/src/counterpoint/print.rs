//! What is the same for all pixels of a picture, worked out for `print.wgsl`.

use super::choose::Look;
use super::pose::Pose;
use crate::Layout;

type Colour = [f64; 3];

/// One sheet, in the order they are drawn: left, right, middle, and the pressing on top. Lengths
/// are in heights of the window, times `scale`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Sheet {
    pub at: [f64; 2],
    pub angle: f64,
    pub radius: f64,
    pub sheen: f64,
    pub ink: Colour,
    /// How strongly the cover is printed on it.
    pub strength: f64,
    pub pulse: f64,
    /// Of the corners at the top left and bottom right, and of the others, in its own size.
    pub corners: [f64; 2],
    /// A pixel of the picture in its own size.
    pub px: f64,
    /// Its edge is so soft to each side, in its own size.
    pub edge: f64,
    /// The level of the cover that has a point for each pixel.
    pub level: f64,
}

pub(crate) struct Print {
    /// From pixels to the place around the sleeve, and to heights of the window.
    pub frame: [f64; 4],
    /// Its sides in heights of the window.
    sleeve: [f64; 4],
    ground: Colour,
    wall: Colour,
    lamp: (Colour, f64),
    cool: Colour,
    /// The wide light, across and down.
    wide: [Colour; 2],
    corner: (Colour, [f64; 2]),
    gold: Colour,
    paper: Colour,
    /// Where the words begin.
    words: f64,
    /// A logical pixel in heights of the window.
    point: f64,
    reflect: f64,
    tones: [f64; 2],
    /// The middle of the detail in the cover, and its size there.
    detail: [f64; 4],
    /// The square of the cover that is printed.
    hold: [f64; 4],
    pub sheets: [Sheet; 4],
}

/// Numbers in a block.
pub(crate) const NUMBERS: usize = 116;

fn mix(a: Colour, b: Colour, t: f64) -> Colour {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

/// So much of each colour.
fn sum<const N: usize>(parts: [(f64, Colour); N]) -> Colour {
    std::array::from_fn(|i| parts.iter().map(|(share, colour)| share * colour[i]).sum())
}

fn smoothstep(from: f64, to: f64, v: f64) -> f64 {
    let t = ((v - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl Print {
    /// `size` is that of the picture, `cover` that of the first level of the cover.
    pub fn new(pose: &Pose, look: &Look, layout: &Layout, size: [u32; 2], cover: [u32; 2]) -> Self {
        let [across, down] = size.map(|side| f64::from(side.max(1)));
        let [width, height] = layout.size.map(|side| f64::from(side).max(1.0));
        let aspect = across / down;
        let sleeve = layout.sleeve;
        let [x, y, w, h] = [sleeve.x, sleeve.y, sleeve.w, sleeve.h].map(f64::from);
        // The sheets keep their size beside a wide cover, or it would hide them all.
        let scale = 0.52 * height / h.max(1.0).max(w.max(1.0) / 1.2);
        let centre = (y + h / 2.0) / height;

        let [ground, sky, fire, gold, ice] = look.inks.map(|ink| ink.map(|v| f64::from(v) / 255.0));
        let &Pose {
            power,
            beat,
            air,
            drive,
            tone,
            low,
            mid,
            high,
            rock,
            roll,
            ..
        } = pose;
        let opened = smoothstep(0.02, 0.98, pose.progress);
        let pocket = smoothstep(0.86, 1.58, aspect * scale);
        let travel = ((aspect * scale * 0.47 - 0.24) / 0.438).clamp(0.14, 1.0);
        let middle = 4.0 * opened * (1.0 - opened);
        let pass = 2.0 * opened - 1.0;
        let first = mix(ice, sky, 0.43 * opened);
        let second = mix(fire, gold, 0.42 * opened);
        let third = mix(sky, ice, 0.61 * opened);
        let swing = 0.02 + 0.035 * drive;
        // The pressing goes from left to right with the song. The print crosses it, while two
        // separated inks fan open on the accents.
        let cylinder = 0.37 * pass + 0.057 * low + 0.004 * beat;
        let print = -0.369 * pass + 0.05 * mid;
        let left = 0.211 + 0.142 * middle + 0.035 * opened + 0.021 * pose.width;
        let right = 0.207 + 0.146 * middle + 0.039 * opened + 0.02 * pose.width;

        let [cw, ch] = cover.map(f64::from);
        let side = cw.min(ch);
        let deck = 0.078 * (1.0 - pocket);
        let sheet = |x: f64, y: f64, angle: f64, radius: f64, ink: Colour, page: f64| {
            let px = scale / (down * radius);
            let points = look.crop[2] * (0.42 - 0.19 * page.abs()) * px * side;
            Sheet {
                at: [travel * x, y - deck],
                angle,
                radius,
                sheen: 0.0,
                ink,
                strength: 0.0,
                pulse: 0.0,
                corners: [0.025; 2],
                px,
                edge: (0.58 * px).max(0.0038),
                level: points.log2().max(0.0),
            }
        };
        // The outer corners take their radius from the sound of two seconds.
        let corner = |base: f64, gain: f64, v: f64| (base + gain * v).clamp(0.21, 0.97);
        let sheets = [
            Sheet {
                sheen: pose.sheens[0],
                strength: 0.36,
                pulse: beat,
                corners: [corner(0.26, 0.58, tone[0]), 0.045],
                ..sheet(
                    -(left + swing * low + 0.007 * beat),
                    -0.012 + 0.025 * mid,
                    -0.11 - 0.205 * roll,
                    0.198 + 0.013 * tone[0],
                    first,
                    -1.0,
                )
            },
            Sheet {
                sheen: pose.sheens[1],
                strength: 0.37,
                pulse: air,
                corners: [0.045, corner(0.27, 0.57, tone[3])],
                ..sheet(
                    right + 0.048 * high + 0.005 * air,
                    -0.012 + 0.009 * mid,
                    0.113 + 0.193 * rock,
                    0.204 + 0.012 * tone[2],
                    mix(third, fire, 0.55 * middle),
                    1.0,
                )
            },
            Sheet {
                sheen: pose.sheens[2],
                strength: 0.46,
                pulse: power,
                ..sheet(
                    print,
                    -0.003 + 0.018 * low,
                    -0.13 * pass + 0.151 * rock,
                    0.199 + 0.012 * tone[1],
                    second,
                    0.0,
                )
            },
            Sheet {
                sheen: pose.sheens[3],
                pulse: beat,
                ..sheet(
                    cylinder,
                    -0.004 - 0.022 * high,
                    pose.disc,
                    0.224 + 0.005 * beat,
                    mix(fire, gold, 0.14 + 0.39 * opened),
                    0.0,
                )
            },
        ];

        // The wide light is a colour across it and one along it, both turned with it.
        let (sin, cos) = pose.lights[1].sin_cos();
        let (one, two) = (mix(ice, gold, 0.52), fire);
        let (one, two) = ((0.39 * drive, one), (0.26 * drive, two));
        let wide = [
            sum([(cos * one.0, one.1), (sin * two.0, two.1)]),
            sum([(-sin * one.0, one.1), (cos * two.0, two.1)]),
        ];
        let (sin, cos) = pose.lights[0].sin_cos();
        let corner_at = [0.48 * cos + 0.04 * sin, 0.04 * cos - 0.48 * sin];
        let corner = sum([(0.073 + 0.057 * drive, mix(ice, gold, opened))]);

        // The square of the short side around the detail, as far as the cover goes.
        let hold = |at: f64, long: f64| {
            let start = (at * long - side / 2.0).min(long - side).max(0.0);
            [(start + 0.5) / long, (start + side - 0.5) / long]
        };
        let (holds_x, holds_y) = (hold(look.crop[0], cw), hold(look.crop[1], ch));
        Self {
            frame: [
                scale / down,
                -0.5 * aspect * scale,
                -centre * scale,
                1.0 / down,
            ],
            sleeve: [
                x / width * aspect,
                y / height,
                (x + w) / width * aspect,
                (y + h) / height,
            ],
            ground,
            wall: sum([(1.0, ground), (0.052, sky), (0.039, ice)]),
            lamp: (
                sum([(0.25, sky), (0.12 + 0.046 * power, fire)]),
                0.96 * opened - 0.48,
            ),
            cool: sum([(0.11, ice)]),
            wide,
            corner: (corner, corner_at),
            gold,
            paper: sum([(0.13, ice), (0.21, sky)]),
            words: (y + h) / height + 0.0415,
            point: 1.0 / height,
            reflect: look.crop[3],
            tones: look.tones,
            detail: [
                look.crop[0],
                look.crop[1],
                look.crop[2] * side / cw,
                look.crop[2] * side / ch,
            ],
            hold: [holds_x[0], holds_y[0], holds_x[1], holds_y[1]],
            sheets,
        }
    }

    /// In the order of `Now` in `print.wgsl`.
    pub fn numbers(&self) -> [f32; NUMBERS] {
        let with = |[r, g, b]: Colour, a: f64| [r, g, b, a];
        let main = [
            self.frame,
            self.sleeve,
            with(self.ground, self.words),
            with(self.wall, self.point),
            with(self.lamp.0, self.lamp.1),
            with(self.cool, self.reflect),
            with(self.wide[0], self.tones[0]),
            with(self.wide[1], self.tones[1]),
            with(self.corner.0, self.corner.1[0]),
            with(self.gold, self.corner.1[1]),
            with(self.paper, 0.0),
            self.detail,
            self.hold,
        ];
        let sheets = self.sheets.iter().flat_map(|sheet| {
            let (sin, cos) = sheet.angle.sin_cos();
            let ray = sheet.sheen.sin_cos();
            [
                [
                    sheet.at[0],
                    sheet.at[1],
                    cos / sheet.radius,
                    sin / sheet.radius,
                ],
                [ray.1, ray.0, sheet.pulse, sheet.px],
                with(sheet.ink, sheet.strength),
                [sheet.corners[0], sheet.corners[1], sheet.edge, sheet.level],
            ]
        });
        let mut numbers = main.into_iter().chain(sheets).flatten();
        std::array::from_fn(|_| numbers.next().expect("as many as there are") as f32)
    }
}
