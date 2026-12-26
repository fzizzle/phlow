use std::sync::Arc;

use super::super::prepare::prepare;
use super::*;
use crate::cover::GRID;
use crate::{Cover, Rect, Song};

/// Reads `planner.bin`: little-endian `f32`, and rows as bytes. Every list stands after its length.
struct Reader(&'static [u8]);

impl Reader {
    fn number(&mut self) -> f32 {
        let (head, rest) = self.0.split_first_chunk().unwrap();
        self.0 = rest;
        f32::from_le_bytes(*head)
    }

    fn floats(&mut self) -> Vec<f32> {
        (0..self.number() as usize).map(|_| self.number()).collect()
    }

    fn bytes(&mut self) -> &'static [u8] {
        let length = self.number() as usize;
        let (head, rest) = self.0.split_at(length);
        self.0 = rest;
        head
    }

    fn text(&mut self) -> &'static str {
        str::from_utf8(self.bytes()).unwrap()
    }
}

struct Case {
    seed: &'static str,
    record: &'static str,
    nth: usize,
    length: f64,
    wall: Wall,
    grid: Vec<[f32; 3]>,
    rows: [&'static [u8]; 10],
    parts: Vec<f32>,
    colours: Vec<f32>,
    accent: f32,
    mean: [f32; 3],
    calm: f32,
    ground: Vec<f32>,
    song: Vec<f32>,
}

impl Case {
    fn plan(&self, heard: &Heard) -> Plan {
        let palette = Palette::read(&self.grid);
        song(
            self.seed,
            self.record,
            self.nth,
            self.length,
            heard,
            &palette,
            &self.wall,
        )
    }

    fn heard(&self) -> Heard<'_> {
        Heard {
            rows: self.rows,
            parts: &self.parts,
        }
    }
}

fn cases() -> Vec<Case> {
    read(include_bytes!("../reference/planner.bin"))
}

fn read(bytes: &'static [u8]) -> Vec<Case> {
    let mut r = Reader(bytes);
    let count = r.number() as usize;
    let cases = (0..count)
        .map(|_| Case {
            seed: r.text(),
            record: r.text(),
            nth: r.number() as usize,
            length: f64::from(r.number()),
            wall: Wall {
                w: r.number(),
                h: r.number(),
                cy: r.number(),
                sw: r.number(),
                sh: r.number(),
            },
            grid: r.floats().as_chunks::<3>().0.to_vec(),
            rows: std::array::from_fn(|_| r.bytes()),
            parts: r.floats(),
            colours: r.floats(),
            accent: r.number(),
            mean: std::array::from_fn(|_| r.number()),
            calm: r.number(),
            ground: r.floats(),
            song: r.floats(),
        })
        .collect();
    assert!(r.0.is_empty());
    cases
}

/// The wall, the ground and the strokes of the first song, for the tests of the paint.
///
/// They are as they were when the painter was approved, so that the tests of the paint compare
/// with its pictures whatever the pace is now.
pub(crate) fn first_song() -> (Wall, [Vec<Stroke>; 2]) {
    let case = &read(include_bytes!("../reference/paint-strokes.bin"))[0];
    let strokes = |floats: &[f32]| {
        let one = |f: &[f32; 20]| Stroke {
            from: [f[0], f[1]],
            to: [f[2], f[3]],
            bend: f[4],
            width: f[5],
            dry: f[6],
            body: f[7],
            a: [f[8], f[9], f[10]],
            band: f[11],
            b: [f[12], f[13], f[14]],
            seed: f[15],
            start: f[16],
            lasts: f[17],
            knife: f[18],
            veil: f[19],
        };
        floats.as_chunks().0.iter().map(one).collect()
    };
    (case.wall, [strokes(&case.ground), strokes(&case.song)])
}

fn same(what: &str, got: &[f32], want: &[f32], within: impl Fn(usize) -> f32) {
    assert_eq!(got.len(), want.len(), "{what}");
    for (i, (g, w)) in got.iter().zip(want).enumerate() {
        assert!(
            (g - w).abs() <= within(i),
            "{what}, number {i}: {g}, not {w}"
        );
    }
}

#[test]
fn a_stroke_comes_seldom_enough_to_be_noticed() {
    for case in &cases() {
        let plan = case.plan(&case.heard());
        let a_second = plan.strokes.len() as f64 / case.length;
        assert!(
            a_second <= 0.5,
            "{}: {a_second} strokes a second",
            case.seed
        );
        let starts: Vec<f32> = plan.strokes.iter().map(|s| s.start).collect();
        // No burst: never two within a second, and in ten seconds no more than in loud music.
        for pair in starts.windows(2) {
            assert!(pair[1] - pair[0] > 1.0, "{}: {pair:?}", case.seed);
        }
        for ten in starts.windows(8) {
            assert!(ten[7] - ten[0] > 10.0, "{}: {ten:?}", case.seed);
        }
        // Each is laid over seconds, and none longer than the course reckons with.
        assert!(plan.strokes.iter().all(|s| (2.5..=6.0).contains(&s.lasts)));
    }
}

fn floats(strokes: &[Stroke]) -> Vec<f32> {
    strokes.iter().flat_map(Stroke::floats).collect()
}

#[test]
fn the_strokes_are_those_of_the_reference() {
    // Numbers 16 and 17 of a stroke are its start and how long it lasts.
    let near = |i: usize| {
        if matches!(i % 20, 16 | 17) {
            1e-4
        } else {
            1e-3
        }
    };
    let cases = cases();
    assert_eq!(cases.len(), 6);
    for case in &cases {
        let palette = Palette::read(&case.grid);
        let colours: Vec<f32> = palette
            .colours
            .iter()
            .flat_map(|c| [c.lab[0], c.lab[1], c.lab[2], c.share, c.chroma].map(|v| v as f32))
            .collect();
        same(case.seed, &colours, &case.colours, |_| 1e-3);
        same(
            case.seed,
            &palette.mean.map(|v| v as f32),
            &case.mean,
            |_| 1e-3,
        );
        assert_eq!(palette.accent as f32, case.accent, "{}", case.seed);
        same(
            case.seed,
            &floats(&ground(case.record, &palette, &case.wall)),
            &case.ground,
            near,
        );
        let plan = case.plan(&case.heard());
        assert!((plan.calm - case.calm).abs() < 1e-3);
        same(case.seed, &floats(&plan.strokes), &case.song, near);
        assert!(plan.strokes.is_sorted_by_key(|s| s.start));
    }
}

fn middle(s: &Stroke) -> [f32; 2] {
    [(s.from[0] + s.to[0]) / 2.0, (s.from[1] + s.to[1]) / 2.0]
}

/// How many of `new` start with one of `old`, and how many of those lie where it lies.
fn kept(old: &[Stroke], new: &[Stroke]) -> (usize, usize) {
    let mut out = (0, 0);
    for s in new {
        if let Some(o) = old.iter().find(|o| o.start == s.start) {
            let ([ax, ay], [bx, by]) = (middle(o), middle(s));
            out.0 += 1;
            out.1 += usize::from((ax - bx).hypot(ay - by) < 0.05);
        }
    }
    out
}

#[test]
fn one_hit_less_moves_few_strokes() {
    let case = &cases()[0];
    let old = case.plan(&case.heard()).strokes;
    let onset = Row::Onset as usize;

    let gone = old[old.len() / 3].start;
    let hit = (gone * ROWS_PER_SECOND as f32).round() as usize;
    let mut row = case.rows[onset].to_vec();
    row[hit - 2..hit + 4].fill(0);
    let mut heard = case.heard();
    heard.rows[onset] = &row;
    let new = case.plan(&heard).strokes;
    assert!(new.iter().all(|s| s.start != gone));
    let (stay, place) = kept(&old, &new);
    assert!(stay * 10 >= old.len() * 9, "{stay} of {}", old.len());
    assert!(place * 10 >= stay * 7, "{place} of {stay}");

    // Every byte that is not a hit one higher. That moves the shortest gap between strokes a
    // little; the hits of this song lie clear of it.
    let mut rows = case
        .rows
        .map(|row| row.iter().map(|v| v.saturating_add(1)).collect::<Vec<u8>>());
    for (new, &old) in rows[onset].iter_mut().zip(case.rows[onset]) {
        if old >= 60 {
            *new = old;
        }
    }
    let heard = Heard {
        rows: std::array::from_fn(|j| &rows[j][..]),
        parts: &case.parts,
    };
    let new = case.plan(&heard).strokes;
    // The strokes are far apart now, and a gap near a beat can turn one over to the next.
    let (stay, place) = kept(&old, &new);
    assert!(stay * 10 >= old.len() * 8, "{stay} of {}", old.len());
    assert!(place * 10 >= stay * 7, "{place} of {stay}");
}

#[test]
fn songs_without_numbers() {
    let cover = Cover {
        ratio: 1.0,
        grid: vec![[0.5, 0.1, 0.05]; GRID * GRID],
        picture: None,
        missing: false,
    };
    let silent = Arc::new(Song {
        key: 1,
        record: "record".into(),
        seed: "record song".into(),
        cover: Arc::new(cover),
        rows: None,
        length: 200.0,
        place: (0, 1),
    });
    let layout = Layout {
        size: [1600.0, 1000.0],
        scale: 1.0,
        sleeve: Rect::default(),
        words: Rect::default(),
        bar: 896.0,
        awake: true,
        still: false,
        flat: false,
        covered: false,
        there: 1.0,
    };
    let bare = prepare(&silent, &Wall::new(&layout, silent.cover.ratio), &[]);
    assert!(bare.plan.strokes.is_empty() && bare.ground.len() > 60);
    assert!((bare.wall.w - 1600.0 / 591.0).abs() < 1e-3 && bare.wall.sw == 1.0);

    let palette = Palette::read(&silent.cover.grid);
    let case = &cases()[0];
    let short: Vec<&[u8]> = case.rows.iter().map(|row| &row[..600]).collect();
    let zeros = [0; 6000];
    let full = [255; 6000];
    for rows in [
        std::array::from_fn(|j| short[j]),
        [&zeros[..]; 10],
        [&full[..]; 10],
        [&zeros[..2]; 10],
        [&[][..]; 10],
    ] {
        for length in [0.0, 5.0, 200.0, 1e12, f64::NAN, f64::INFINITY] {
            for parts in [&[][..], &[0.0, 3.0, 90.0][..]] {
                let plan = song(
                    "a",
                    "b",
                    3,
                    length,
                    &Heard { rows, parts },
                    &palette,
                    &bare.wall,
                );
                assert!(
                    plan.calm.is_finite() && floats(&plan.strokes).iter().all(|v| v.is_finite())
                );
                assert!(plan.strokes.iter().all(|s| s.lasts > 0.0 && s.width > 0.0));
            }
        }
    }
    assert!(
        floats(&bare.ground)
            .iter()
            .chain(&bare.base)
            .chain(&bare.floor)
            .all(|v| v.is_finite())
    );
}
