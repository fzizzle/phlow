//! A 24-unit icon set, an alert sign, a speaker with one, an equaliser for
//! the song that plays and two sort signs, drawn with `PathBuilder`: round
//! 1.8 strokes, filled transport glyphs and a mirrored Previous. The path
//! strings are parsed once into segments.

use std::sync::OnceLock;

use gpui::{
    Bounds, Hsla, IntoElement, LineCap, LineJoin, PathBuilder, PathStyle, Pixels, Point, Styled,
    StrokeOptions, Window, canvas, point, px,
};

/// One absolute path segment in the 24-unit box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seg {
    Move(f32, f32),
    Line(f32, f32),
    Quad { c: (f32, f32), to: (f32, f32) },
    Cubic { c1: (f32, f32), c2: (f32, f32), to: (f32, f32) },
    Arc { r: (f32, f32), rot: f32, large: bool, sweep: bool, to: (f32, f32) },
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Paint {
    Stroke,
    Fill,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub segs: Vec<Seg>,
    pub paint: Paint,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Glyph {
    Albums,
    Artists,
    Songs,
    Search,
    Keyboard,
    /// A flask, for the experiments.
    Flask,
    Gear,
    /// A palette.
    Theme,
    /// A pane with light on it.
    Glass,
    /// Something round that leaves lines behind it.
    Motion,
    /// Somebody in a frame.
    Portrait,
    MusicFolder,
    Add,
    Remove,
    /// To look once more.
    Sync,
    Back,
    Person,
    Stack,
    Append,
    Check,
    Play,
    Pause,
    Previous,
    Next,
    Speaker,
    Muted,
    Queue,
    /// One goes in before the others.
    PlayNext,
    /// Back to what was.
    Undo,
    /// Nothing comes after it.
    End,
    Expand,
    Collapse,
    Close,
    ChevronLeft,
    ChevronRight,
    ChevronUp,
    ChevronDown,
    Alert,
    NoSound,
    Playing,
    Ascending,
    Descending,
}

impl Glyph {
    pub const ALL: &'static [Glyph] = &[
        Glyph::Albums,
        Glyph::Artists,
        Glyph::Songs,
        Glyph::Search,
        Glyph::Keyboard,
        Glyph::Flask,
        Glyph::Gear,
        Glyph::Theme,
        Glyph::Glass,
        Glyph::Motion,
        Glyph::Portrait,
        Glyph::MusicFolder,
        Glyph::Add,
        Glyph::Remove,
        Glyph::Sync,
        Glyph::Back,
        Glyph::Person,
        Glyph::Stack,
        Glyph::Append,
        Glyph::Check,
        Glyph::Play,
        Glyph::Pause,
        Glyph::Previous,
        Glyph::Next,
        Glyph::Speaker,
        Glyph::Muted,
        Glyph::Queue,
        Glyph::PlayNext,
        Glyph::Undo,
        Glyph::End,
        Glyph::Expand,
        Glyph::Collapse,
        Glyph::Close,
        Glyph::ChevronLeft,
        Glyph::ChevronRight,
        Glyph::ChevronUp,
        Glyph::ChevronDown,
        Glyph::Alert,
        Glyph::NoSound,
        Glyph::Playing,
        Glyph::Ascending,
        Glyph::Descending,
    ];

    fn index(self) -> usize {
        Glyph::ALL.iter().position(|g| *g == self).expect("listed glyph")
    }
}

/// Width of every stroke.
const STROKE: f32 = 1.8;

enum Shape {
    Path(&'static str, Paint),
    /// A filled polygon under the inherited stroke.
    Rimmed(&'static str),
    Rect(f32, f32, f32, f32, f32, Paint),
    Circle(f32, f32, f32, Paint),
}

use Paint::{Fill, Stroke};

const ALBUMS: &[Shape] =
    &[Shape::Rect(7.0, 4.0, 10.0, 16.0, 1.6, Stroke), Shape::Path("M3.5 6.5v11m17-11v11", Stroke)];
const NEXT: &[Shape] = &[
    Shape::Path("M4 5.2q0-2 1.7-1l10.6 6.5q1.6 1.3 0 2.6L5.7 19.8q-1.7 1-1.7-1Z", Fill),
    Shape::Rect(17.6, 4.0, 2.8, 16.0, 1.2, Fill),
];
const SPEAKER_BODY: &str = "M3 9h3l5-4v14l-5-4H3Z";

fn shapes(g: Glyph) -> &'static [Shape] {
    match g {
        Glyph::Albums | Glyph::Stack => ALBUMS,
        Glyph::Artists => &[
            Shape::Circle(9.0, 8.0, 3.6, Stroke),
            Shape::Path(
                "M2 19c0-6.4 14-6.4 14 0 0 .7-.5 1-1 1H3q-1 0-1-1ZM15 5a3.3 3.3 0 0 1 0 6.5m2 3q5 .7 5 5h-3",
                Stroke,
            ),
        ],
        Glyph::Songs => &[
            Shape::Circle(8.0, 17.5, 2.6, Stroke),
            Shape::Path("M10.6 17.5V5.5l8.4-2v11.4", Stroke),
            Shape::Circle(16.4, 15.0, 2.6, Stroke),
        ],
        Glyph::Search => {
            &[Shape::Circle(10.6, 10.6, 6.6, Stroke), Shape::Path("m15.6 15.6 4.9 4.9", Stroke)]
        }
        Glyph::Keyboard => &[
            Shape::Rect(2.0, 6.0, 20.0, 12.0, 2.0, Stroke),
            Shape::Path("M6 10h.01M10 10h.01M14 10h.01M18 10h.01M7 14h10", Stroke),
        ],
        Glyph::Flask => &[Shape::Path(
            "M8.5 3h7M10 3v6.3L4.4 18.2q-1.6 2.8 1.6 2.8h12q3.2 0 1.6-2.8L14 9.3V3M7.4 15h9.2",
            Stroke,
        )],
        Glyph::Gear => &[
            Shape::Path(
                "M9.8 5.5L10.0 2.5L14.0 2.5L14.2 5.5L16.5 6.8L19.2 5.5L21.2 9.0L18.8 10.7L18.8 13.3L21.2 15.0L19.2 18.5L16.5 17.2L14.2 18.5L14.0 21.5L10.0 21.5L9.8 18.5L7.5 17.2L4.8 18.5L2.8 15.0L5.2 13.3L5.2 10.7L2.8 9.0L4.8 5.5L7.5 6.8Z",
                Stroke,
            ),
            Shape::Circle(12.0, 12.0, 2.7, Stroke),
        ],
        Glyph::Theme => &[Shape::Path(
            "M12 3a9 9 0 0 0 0 18c1.7 0 2.4-1.2 1.8-2.5-.8-1.7.2-3 2-3H17.5q3.5 0 3.5-4C21 6.7 17 3 12 3ZM7.3 12.500h.01M9 7.800h.01M14.5 7.300h.01",
            Stroke,
        )],
        Glyph::Glass => &[
            Shape::Rect(3.5, 4.0, 17.0, 16.0, 2.0, Stroke),
            Shape::Path("m7.5 12 4.5-4.500M10.5 16.500l6-6", Stroke),
        ],
        Glyph::Motion => &[Shape::Circle(15.0, 12.0, 5.6, Stroke), Shape::Path("M3.5 7.500H8M2.5 12h3.500M3.5 16.500H8", Stroke)],
        Glyph::Portrait => &[
            Shape::Rect(3.5, 3.5, 17.0, 17.0, 2.0, Stroke),
            Shape::Circle(12.0, 10.0, 2.7, Stroke),
            Shape::Path("M7 20.500c0-6 10-6 10 0", Stroke),
        ],
        Glyph::MusicFolder => &[
            Shape::Path("M3 7q0-2 2-2h4.500L12 7.500h7q2 0 2 2V17q0 2-2 2H5q-2 0-2-2ZM12 15v-4l2.8-.7", Stroke),
            Shape::Circle(10.6, 15.0, 1.4, Fill),
        ],
        Glyph::Add => &[Shape::Path("M12 5v14M5 12h14", Stroke)],
        Glyph::Remove => &[Shape::Circle(12.0, 12.0, 8.6, Stroke), Shape::Path("M8.5 12h7", Stroke)],
        Glyph::Sync => &[Shape::Path(
            "M20 10.500A8.2 8.2 0 0 0 5.2 7.500M4.5 3.500v4.500H9M4 13.500a8.2 8.2 0 0 0 14.8 3M19.5 20.500V16H15",
            Stroke,
        )],
        Glyph::Back => &[Shape::Path("M20 12H4m6-6-6 6 6 6", Stroke)],
        Glyph::Person => &[
            Shape::Circle(12.0, 8.0, 4.0, Stroke),
            Shape::Path("M4 20c0-7.2 16-7.2 16 0 0 .6-.4 1-1 1H5q-1 0-1-1Z", Stroke),
        ],
        Glyph::Append => &[Shape::Path("M3 6h13M3 12h13M3 18h8m8-5v8m-4-4h8", Stroke)],
        Glyph::Check => &[Shape::Path("m4 12 5 5L20 6", Stroke)],
        Glyph::Play => &[Shape::Path(
            "M5 4Q5 1 7.7 2.6l13.2 7.8q2.3 1.6 0 3.2L7.7 21.4Q5 23 5 20Z",
            Fill,
        )],
        Glyph::Pause => &[
            Shape::Rect(5.0, 3.0, 5.3, 18.0, 1.5, Fill),
            Shape::Rect(14.0, 3.0, 5.3, 18.0, 1.5, Fill),
        ],
        Glyph::Next | Glyph::Previous => NEXT,
        Glyph::Speaker => {
            &[Shape::Rimmed(SPEAKER_BODY), Shape::Path("M15 8q3 4 0 8m3-11q6 7 0 14", Stroke)]
        }
        Glyph::NoSound => &[Shape::Rimmed(SPEAKER_BODY), Shape::Path("M18 6.5v7m0 3.8h.01", Stroke)],
        Glyph::Muted => &[Shape::Rimmed(SPEAKER_BODY), Shape::Path("m16 9 6 6m0-6-6 6", Stroke)],
        Glyph::Queue => {
            &[Shape::Path("M11 5h10M11 12h10M3 19h18", Stroke), Shape::Rimmed("M3 4.5v8l5-4Z")]
        }
        Glyph::PlayNext => &[Shape::Path("M3 6h9m-4-4 4 4-4 4M16 6h5M3 14h18M3 20h18", Stroke)],
        Glyph::Undo => &[Shape::Path("M8 4 3.5 8.5 8 13M3.5 8.5H14a5.5 5.5 0 0 1 0 11H8", Stroke)],
        Glyph::End => &[Shape::Path("M4 12h12M18 6v12", Stroke)],
        Glyph::Expand => &[Shape::Path("M4 9V4h5m6 0h5v5m0 6v5h-5m-6 0H4v-5", Stroke)],
        Glyph::Collapse => &[Shape::Path("M9 4v5H4m16 0h-5V4m0 16v-5h5M4 15h5v5", Stroke)],
        Glyph::Close => &[Shape::Path("m6 6 12 12M6 18 18 6", Stroke)],
        Glyph::ChevronLeft => &[Shape::Path("m15 4-8 8 8 8", Stroke)],
        Glyph::ChevronRight => &[Shape::Path("m9 4 8 8-8 8", Stroke)],
        Glyph::Playing => &[
            Shape::Rect(3.0, 10.0, 3.6, 11.0, 1.2, Fill),
            Shape::Rect(10.2, 3.0, 3.6, 18.0, 1.2, Fill),
            Shape::Rect(17.4, 7.5, 3.6, 13.5, 1.2, Fill),
        ],
        Glyph::ChevronUp | Glyph::Ascending => &[Shape::Path("m5 15.5 7-7 7 7", Stroke)],
        Glyph::ChevronDown | Glyph::Descending => &[Shape::Path("m5 8.5 7 7 7-7", Stroke)],
        Glyph::Alert => &[Shape::Path("M12 3.5 2.8 19.5q-.4 1 .7 1h17q1.1 0 .7-1ZM12 9.5v5m0 2.8h.01", Stroke)],
    }
}

fn rect_segs(x: f32, y: f32, w: f32, h: f32, r: f32) -> Vec<Seg> {
    let arc = |to| Seg::Arc { r: (r, r), rot: 0.0, large: false, sweep: true, to };
    vec![
        Seg::Move(x + r, y),
        Seg::Line(x + w - r, y),
        arc((x + w, y + r)),
        Seg::Line(x + w, y + h - r),
        arc((x + w - r, y + h)),
        Seg::Line(x + r, y + h),
        arc((x, y + h - r)),
        Seg::Line(x, y + r),
        arc((x + r, y)),
        Seg::Close,
    ]
}

fn circle_segs(cx: f32, cy: f32, r: f32) -> Vec<Seg> {
    let arc = |to| Seg::Arc { r: (r, r), rot: 0.0, large: false, sweep: true, to };
    vec![Seg::Move(cx - r, cy), arc((cx + r, cy)), arc((cx - r, cy)), Seg::Close]
}

/// The outline of a polygon and of the round stroke on it. A fill and a stroke
/// painted one after the other would show where they overlap in a colour that
/// is not opaque.
fn rimmed(polygon: &[Seg]) -> Vec<Seg> {
    const R: f32 = STROKE / 2.0;
    let corner = |s: &Seg| if let Seg::Move(x, y) | Seg::Line(x, y) = *s { Some((x, y)) } else { None };
    let corners: Vec<(f32, f32)> = polygon.iter().filter_map(corner).collect();
    let n = corners.len();
    let cross = |a: (f32, f32), b: (f32, f32)| a.0 * b.1 - a.1 * b.0;
    let clockwise = (0..n).map(|i| cross(corners[i], corners[(i + 1) % n])).sum::<f32>() > 0.0;
    let turn = if clockwise { 1.0 } else { -1.0 };
    // Points away from the edge that starts at corner `i`.
    let out = |i: usize| {
        let ((x, y), (to_x, to_y)) = (corners[i % n], corners[(i + 1) % n]);
        let (dx, dy) = (to_x - x, to_y - y);
        let length = dx.hypot(dy) * turn;
        (dy / length, -dx / length)
    };
    let mut segs = Vec::with_capacity(2 * n + 1);
    for (i, &(x, y)) in corners.iter().enumerate() {
        let (a, b) = (out(i + n - 1), out(i));
        let off = |v: (f32, f32), by: f32| (x + v.0 * by, y + v.1 * by);
        if cross(a, b) * turn > 0.0 {
            let (from, to) = (off(a, R), off(b, R));
            segs.push(Seg::Line(from.0, from.1));
            segs.push(Seg::Arc { r: (R, R), rot: 0.0, large: false, sweep: clockwise, to });
        } else {
            // A hollow corner: the two rims meet in a point.
            let (x, y) = off((a.0 + b.0, a.1 + b.1), R / (1.0 + a.0 * b.0 + a.1 * b.1));
            segs.push(Seg::Line(x, y));
        }
    }
    if let Some(Seg::Line(x, y)) = segs.first().copied() {
        segs[0] = Seg::Move(x, y);
    }
    segs.push(Seg::Close);
    segs
}

fn mirror(s: Seg) -> Seg {
    let m = |(x, y): (f32, f32)| (24.0 - x, y);
    match s {
        Seg::Move(x, y) => Seg::Move(24.0 - x, y),
        Seg::Line(x, y) => Seg::Line(24.0 - x, y),
        Seg::Quad { c, to } => Seg::Quad { c: m(c), to: m(to) },
        Seg::Cubic { c1, c2, to } => Seg::Cubic { c1: m(c1), c2: m(c2), to: m(to) },
        Seg::Arc { r, rot, large, sweep, to } => Seg::Arc { r, rot: -rot, large, sweep: !sweep, to: m(to) },
        Seg::Close => Seg::Close,
    }
}

fn build(g: Glyph) -> Vec<Part> {
    let parts = shapes(g).iter().map(|s| match *s {
        Shape::Path(d, paint) => Part { segs: parse_path(d), paint },
        Shape::Rimmed(d) => Part { segs: rimmed(&parse_path(d)), paint: Fill },
        Shape::Rect(x, y, w, h, r, paint) => Part { segs: rect_segs(x, y, w, h, r), paint },
        Shape::Circle(cx, cy, r, paint) => Part { segs: circle_segs(cx, cy, r), paint },
    });
    if g == Glyph::Previous {
        parts.map(|p| Part { segs: p.segs.into_iter().map(mirror).collect(), paint: p.paint }).collect()
    } else {
        parts.collect()
    }
}

/// The parsed parts of `g`, built once per process.
pub fn parts(g: Glyph) -> &'static [Part] {
    static CACHE: OnceLock<Vec<Vec<Part>>> = OnceLock::new();
    &CACHE.get_or_init(|| Glyph::ALL.iter().map(|g| build(*g)).collect())[g.index()]
}

struct Reader<'a> {
    b: &'a [u8],
    i: usize,
}

impl Reader<'_> {
    fn skip(&mut self) {
        while self.i < self.b.len() && (self.b[self.i].is_ascii_whitespace() || self.b[self.i] == b',') {
            self.i += 1;
        }
    }

    fn at_number(&mut self) -> bool {
        self.skip();
        self.i < self.b.len() && matches!(self.b[self.i], b'0'..=b'9' | b'.' | b'-' | b'+')
    }

    fn num(&mut self) -> Option<f32> {
        if !self.at_number() {
            return None;
        }
        let start = self.i;
        if matches!(self.b[self.i], b'-' | b'+') {
            self.i += 1;
        }
        let mut dot = false;
        while self.i < self.b.len() {
            match self.b[self.i] {
                b'0'..=b'9' => {}
                b'.' if !dot => dot = true,
                b'e' | b'E' => {
                    self.i += 1;
                    if self.i < self.b.len() && matches!(self.b[self.i], b'-' | b'+') {
                        self.i += 1;
                    }
                    continue;
                }
                _ => break,
            }
            self.i += 1;
        }
        std::str::from_utf8(&self.b[start..self.i]).ok()?.parse().ok()
    }

    fn flag(&mut self) -> Option<bool> {
        self.skip();
        let c = *self.b.get(self.i)?;
        self.i += 1;
        match c {
            b'0' => Some(false),
            b'1' => Some(true),
            _ => None,
        }
    }
}

/// Parses SVG path data (M L H V Q C A Z, absolute and relative, with implicit
/// repeats) into absolute segments. Malformed input ends the path early.
pub fn parse_path(d: &str) -> Vec<Seg> {
    let mut r = Reader { b: d.as_bytes(), i: 0 };
    let mut out = Vec::new();
    let (mut x, mut y) = (0.0f32, 0.0f32);
    let (mut sx, mut sy) = (0.0f32, 0.0f32);
    let mut cmd = 0u8;
    loop {
        r.skip();
        if r.i >= r.b.len() {
            break;
        }
        let c = r.b[r.i];
        if c.is_ascii_alphabetic() {
            r.i += 1;
            cmd = c;
            if matches!(cmd, b'Z' | b'z') {
                out.push(Seg::Close);
                (x, y) = (sx, sy);
                continue;
            }
        } else if cmd == 0 || matches!(cmd, b'Z' | b'z') {
            break;
        }
        let rel = cmd.is_ascii_lowercase();
        let (ox, oy) = if rel { (x, y) } else { (0.0, 0.0) };
        let seg = match cmd.to_ascii_uppercase() {
            b'M' => {
                let (Some(a), Some(b)) = (r.num(), r.num()) else { break };
                (x, y) = (ox + a, oy + b);
                (sx, sy) = (x, y);
                cmd = if rel { b'l' } else { b'L' };
                Seg::Move(x, y)
            }
            b'L' => {
                let (Some(a), Some(b)) = (r.num(), r.num()) else { break };
                (x, y) = (ox + a, oy + b);
                Seg::Line(x, y)
            }
            b'H' => {
                let Some(a) = r.num() else { break };
                x = ox + a;
                Seg::Line(x, y)
            }
            b'V' => {
                let Some(b) = r.num() else { break };
                y = oy + b;
                Seg::Line(x, y)
            }
            b'Q' => {
                let (Some(a), Some(b), Some(c), Some(e)) = (r.num(), r.num(), r.num(), r.num()) else {
                    break;
                };
                let s = Seg::Quad { c: (ox + a, oy + b), to: (ox + c, oy + e) };
                (x, y) = (ox + c, oy + e);
                s
            }
            b'C' => {
                let n: Option<Vec<f32>> = (0..6).map(|_| r.num()).collect();
                let Some(n) = n else { break };
                let s = Seg::Cubic {
                    c1: (ox + n[0], oy + n[1]),
                    c2: (ox + n[2], oy + n[3]),
                    to: (ox + n[4], oy + n[5]),
                };
                (x, y) = (ox + n[4], oy + n[5]);
                s
            }
            b'A' => {
                let (Some(rx), Some(ry), Some(rot)) = (r.num(), r.num(), r.num()) else { break };
                let (Some(large), Some(sweep)) = (r.flag(), r.flag()) else { break };
                let (Some(a), Some(b)) = (r.num(), r.num()) else { break };
                (x, y) = (ox + a, oy + b);
                Seg::Arc { r: (rx, ry), rot, large, sweep, to: (x, y) }
            }
            _ => break,
        };
        out.push(seg);
    }
    out
}

/// Paints `g` into a `size`-pixel square at `origin` in `color`.
pub fn paint_glyph(window: &mut Window, g: Glyph, origin: Point<Pixels>, size: f32, color: Hsla) {
    let s = size / 24.0;
    let p = |(x, y): (f32, f32)| point(origin.x + px(x * s), origin.y + px(y * s));
    for part in parts(g) {
        let style = match part.paint {
            Paint::Fill => PathStyle::Fill(Default::default()),
            Paint::Stroke => PathStyle::Stroke(StrokeOptions {
                line_width: STROKE * s,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                miter_limit: 4.0,
            }),
        };
        let mut b = PathBuilder::fill().with_style(style);
        for seg in &part.segs {
            match *seg {
                Seg::Move(x, y) => b.move_to(p((x, y))),
                Seg::Line(x, y) => b.line_to(p((x, y))),
                Seg::Quad { c, to } => b.curve_to(p(to), p(c)),
                Seg::Cubic { c1, c2, to } => b.cubic_bezier_to(p(to), p(c1), p(c2)),
                Seg::Arc { r, rot, large, sweep, to } => {
                    b.arc_to(point(px(r.0 * s), px(r.1 * s)), px(rot), large, sweep, p(to))
                }
                Seg::Close => b.close(),
            }
        }
        if let Ok(path) = b.build() {
            window.paint_path(path, color);
        }
    }
}

/// An icon element `size` logical pixels square.
pub fn icon(g: Glyph, size: f32, color: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds: Bounds<Pixels>, _, window: &mut Window, _| {
            paint_glyph(window, g, bounds.origin, size, color)
        },
    )
    .size(px(size))
    .flex_none()
}
