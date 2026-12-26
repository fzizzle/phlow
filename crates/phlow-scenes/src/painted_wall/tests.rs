//! The answers of the approved painter are in `reference`; `paint.cjs` there makes them.

use std::path::PathBuf;
use std::sync::atomic::AtomicUsize;
use std::sync::{Mutex, OnceLock};

use phlow_audio::{Row, RowsBuilder, SongRows, StreamSpec};
use phlow_live::FORMAT;

use super::course::{Set, View};
use super::strokes::tests::first_song;
use super::strokes::{Plan, Stroke};
use super::*;
use crate::colour::{encode, lab};
use crate::common::{Bench, Card, luminance, stereo};
use crate::kit::{Image, Kit};
use crate::{Clock, Cover, Touch, common};

/// Above the lower edge of the window.
const BAR: f32 = 104.0;

// ---- The easel alone

/// A song with these strokes, on a brown wall.
fn painted(wall: Wall, ground: Vec<Stroke>, strokes: Vec<Stroke>) -> Arc<Prepared> {
    Arc::new(Prepared {
        key: 1,
        record: "record".into(),
        cover: Arc::new(Cover::plain([0; 3])),
        wall,
        base: [0.42, 0.31, 0.27],
        floor: [0.0; 3],
        ground,
        plan: Plan { strokes, calm: 0.4 },
    })
}

struct Studio {
    card: Card,
    easel: Easel,
    target: Image,
    size: [u32; 2],
}

impl Studio {
    fn new(size: [u32; 2]) -> Self {
        let card = Card::open();
        let easel = Easel::new(&card.device).unwrap();
        let target = Kit::new(&card.device).target(size, FORMAT);
        Self {
            card,
            easel,
            target,
            size,
        }
    }

    /// One submit: these acts, and the wall in this light.
    fn draw(&mut self, acts: &[Act], light: Option<(&View, &Glow)>) {
        let Card { device, queue } = &self.card;
        let mut encoder = device.create_command_encoder(&Default::default());
        self.easel
            .act(device, queue, &mut encoder, self.size, acts)
            .unwrap();
        if let Some((view, glow)) = light {
            let mut frame = Frame {
                device,
                queue,
                encoder: &mut encoder,
                target: &self.target.view,
                size: self.size,
                fresh: false,
            };
            self.easel.light(&mut frame, view, glow).unwrap();
        }
        queue.submit([encoder.finish()]);
        device.poll(wgpu::PollType::Poll).unwrap();
    }

    fn lit(&mut self, view: &View, glow: &Glow) -> Vec<[u8; 4]> {
        self.draw(&[], Some((view, glow)));
        self.card.read(&self.target.texture).as_chunks().0.to_vec()
    }
}

/// The wall of the first song in 320x200 pixels, in the light that `paint.cjs` has as `LIGHT`.
fn glow(wall: &Wall) -> Glow {
    let unit = 320.0 / wall.w;
    let (w, h) = (wall.sw * unit, wall.sh * unit);
    Glow {
        sleeve: Rect {
            x: 160.0 - w / 2.0,
            y: wall.cy * 200.0 - h / 2.0,
            w,
            h,
        },
        words: Rect {
            x: 100.0,
            y: 150.0,
            w: 120.0,
            h: 14.0,
        },
        quiet: 1.0,
        lamp: [70.0, -8.0],
        unit,
        scale: 0.2,
        calm: 0.4,
        swell: 0.5,
        glow: 1.0,
        foot: 0.8,
        bands: [0.2, 0.7, 0.4, 0.5, 0.3, 0.8],
        skip: true,
        there: 1.0,
        floor: [0.0; 3],
        cap: 1000.0,
    }
}

fn view(live: usize, next: Option<(usize, f32, bool)>, clock: f32) -> View {
    View {
        live,
        next,
        clocks: [clock; 2],
        calm: 0.4,
    }
}

fn ground(sheet: usize, of: &Arc<Prepared>) -> Act {
    Act::Lay {
        sheet,
        of: of.clone(),
        set: Set::Ground,
        strokes: 0..of.ground.len(),
        from: -200.0,
        to: 0.0,
    }
}

/// The song from its start, in thirtieths of a second.
fn lay(studio: &mut Studio, sheet: usize, of: &Arc<Prepared>, seconds: u32) {
    let strokes = &of.plan.strokes;
    for i in 0..seconds * 30 {
        let [from, to] = [i, i + 1].map(|i| (f64::from(i) / 30.0) as f32);
        let first = strokes.partition_point(|s| s.start <= from - 6.0);
        let end = strokes.partition_point(|s| s.start < to);
        if first < end {
            let act = Act::Lay {
                sheet,
                of: of.clone(),
                set: Set::Song,
                strokes: first..end,
                from,
                to,
            };
            studio.draw(&[act], None);
        }
    }
}

/// Writes a picture where `PHLOW_PICTURES` says, as raw RGBA.
fn keep(name: &str, pixels: &[[u8; 4]]) {
    if let Some(folder) = std::env::var_os("PHLOW_PICTURES") {
        let path = PathBuf::from(folder).join(format!("{name}.rgba"));
        std::fs::write(path, pixels.as_flattened()).unwrap();
    }
}

#[test]
fn the_paint_is_that_of_the_approved_version() {
    let (wall, [grounds, strokes]) = first_song();
    let of = painted(wall, grounds, strokes);
    let light = glow(&wall);
    let mut studio = Studio::new([320, 200]);
    let clear = Act::Clear {
        sheet: 0,
        of: of.clone(),
    };
    studio.draw(&[Act::Make(0), Act::Make(1), Act::Make(2)], None);
    studio.draw(&[clear, ground(0, &of)], None);
    let mut seen = vec![("ground", studio.lit(&view(0, None, 0.0), &light))];
    let copy = Act::Carry {
        from: 0,
        to: 1,
        scrape: None,
    };
    studio.draw(&[copy], None);
    lay(&mut studio, 1, &of, 20);
    seen.push(("song", studio.lit(&view(1, None, 20.0), &light)));
    let scrape = Act::Carry {
        from: 1,
        to: 2,
        scrape: Some(of.clone()),
    };
    studio.draw(&[scrape], None);
    seen.push(("scraped", studio.lit(&view(2, None, 20.0), &light)));
    for (name, blade) in [("knife", true), ("melt", false)] {
        let view = view(1, Some((2, 0.5, blade)), 20.0);
        seen.push((name, studio.lit(&view, &light)));
    }

    for (name, seen) in &seen {
        keep(name, seen);
    }
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/src/painted_wall/reference/");
    let known = std::fs::read(format!("{folder}paint.bin")).unwrap();
    assert_eq!(known.len(), 5 * 320 * 200 * 3);
    let mut wrong = Vec::new();
    for ((name, seen), known) in seen.iter().zip(known.as_chunks::<{ 320 * 200 * 3 }>().0) {
        let mut apart: Vec<u8> = seen
            .iter()
            .zip(known.as_chunks::<3>().0)
            .flat_map(|(a, b)| [0, 1, 2].map(|c| a[c].abs_diff(b[c])))
            .collect();
        let mean = apart.iter().map(|&v| f64::from(v)).sum::<f64>() / apart.len() as f64;
        apart.sort_unstable();
        let most = apart[apart.len() * 99 / 100];
        println!("{name}: {mean:.3} apart in the mean, {most} at 99%");
        if mean > 2.0 || most > 12 {
            wrong.push(*name);
        }
    }
    assert!(wrong.is_empty(), "{wrong:?} are not those of the page");
}

fn stroke(from: [f32; 2], long: f32, width: f32) -> Stroke {
    Stroke {
        from,
        to: [from[0] + long, from[1] + 0.1 * long],
        bend: 0.08,
        width,
        dry: 0.4,
        body: 0.8,
        a: [0.8, 0.3, 0.2],
        band: 1.0,
        b: [0.6, 0.5, 0.2],
        seed: 0.37,
        start: 0.2,
        lasts: 1.7,
        knife: 0.3,
        veil: 0.9,
    }
}

#[test]
fn a_narrow_strip_loses_no_paint() {
    let (wall, _) = first_song();
    let strokes = vec![
        stroke([-1.2, -0.5], 0.15, 0.03),
        stroke([0.7, -0.4], 0.3, 0.06),
        stroke([-0.5, 0.5], 1.0, 0.4),
    ];
    let of = painted(wall, Vec::new(), strokes);
    let mut studio = Studio::new([640, 400]);
    studio.draw(&[Act::Make(0), Act::Make(1)], None);
    for (sheet, narrow) in [(0, true), (1, false)] {
        studio.easel.narrow = narrow;
        let clear = Act::Clear {
            sheet,
            of: of.clone(),
        };
        studio.draw(&[clear], None);
        lay(&mut studio, sheet, &of, 2);
    }
    let sheets = [0, 1].map(|n| studio.easel.textures(n).map(|t| studio.card.read(t)));
    assert!(sheets[0] == sheets[1], "the strips differ");
    let bare = &sheets[0][0][..4];
    let paint = sheets[0][0].chunks(4).filter(|p| *p != bare).count();
    assert!(paint > 5000, "only {paint} points have paint");
}

/// The means of blocks of 4x4 pixels.
fn blocks(pixels: &[[u8; 4]], width: u32) -> Vec<[f32; 3]> {
    let height = pixels.len() as u32 / width;
    grid(pixels, [width, height], [width / 4, height / 4])
}

/// The means of so many cells across and down.
fn grid(pixels: &[[u8; 4]], [w, h]: [u32; 2], [across, down]: [u32; 2]) -> Vec<[f32; 3]> {
    let mut cells = vec![[0.0; 4]; (across * down) as usize];
    for (i, pixel) in (0..).zip(pixels) {
        let (x, y) = (i % w * across / w, i / w * down / h);
        let cell = &mut cells[(y * across + x) as usize];
        for c in 0..3 {
            cell[c] += f32::from(pixel[c]);
        }
        cell[3] += 1.0;
    }
    cells
        .iter()
        .map(|&[r, g, b, n]| [r / n, g / n, b / n])
        .collect()
}

fn apart(a: &[[f32; 3]], b: &[[f32; 3]]) -> f32 {
    assert_eq!(a.len(), b.len());
    let sum: f32 = a
        .as_flattened()
        .iter()
        .zip(b.as_flattened())
        .map(|(a, b)| (a - b).abs())
        .sum();
    sum / (3 * a.len()) as f32
}

fn step(studio: &mut Studio, course: &mut Course, song: &Arc<Prepared>, at: f64) {
    let mut acts = Vec::new();
    let moment = Moment {
        song,
        at,
        dt: 1.0 / 60.0,
        playing: true,
        still: false,
    };
    course.step(&moment, &mut acts);
    studio.draw(&acts, None);
}

#[test]
fn paint_after_a_seek_is_the_paint_of_playing() {
    let (wall, [grounds, strokes]) = first_song();
    let of = painted(wall, grounds, strokes);
    let light = glow(&wall);
    let mut studio = Studio::new([320, 200]);
    let mut run = |way: usize| {
        let mut course = Course::new(false, 1.0);
        while course.moves() {
            step(&mut studio, &mut course, &of, 0.0);
        }
        if way == 1 {
            for i in 1..=3600 {
                step(&mut studio, &mut course, &of, f64::from(i) / 60.0);
            }
        }
        if way > 1 {
            step(&mut studio, &mut course, &of, 60.0);
            while course.moves() {
                step(&mut studio, &mut course, &of, 60.0);
            }
        }
        // Where the course ended is asked of it once more, with nothing to do.
        let mut acts = Vec::new();
        let moment = Moment {
            song: &of,
            at: if way == 0 { 0.0 } else { 60.0 },
            dt: 0.0,
            playing: true,
            still: false,
        };
        let live = course.step(&moment, &mut acts).live;
        assert!(acts.is_empty());
        studio.lit(&view(live, None, 60.0), &light)
    };
    let [ground, played, jump, again] = [0, 1, 2, 3].map(&mut run);
    assert!(jump == again, "the same run gives another picture");
    let [ground, played, jump] = [ground, played, jump].map(|p| blocks(&p, 320));
    let (paint, seek) = (apart(&ground, &played), apart(&played, &jump));
    println!("paint changes the wall by {paint:.2}, a seek by {seek:.2}");
    assert!(paint > 4.0 && seek <= paint / 4.0);
}

#[test]
fn the_shaders_become_metal() {
    use naga::{back::msl, valid};
    let kit = include_str!("../kit.wgsl");
    for (name, wgsl) in easel::shaders() {
        let module = naga::front::wgsl::parse_str(&format!("{kit}{wgsl}"))
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        let mut validator =
            valid::Validator::new(valid::ValidationFlags::all(), valid::Capabilities::empty());
        let info = validator
            .validate(&module)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        let options = msl::Options {
            lang_version: (2, 4),
            ..Default::default()
        };
        let (text, translated) = msl::write_string(&module, &info, &options, &Default::default())
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        for entry in translated.entry_point_names {
            assert!(text.contains(&entry.unwrap_or_else(|error| panic!("{name}: {error}"))));
        }
    }
}

#[test]
fn glints_answer_to_their_band() {
    let (wall, _) = first_song();
    let mut strokes = vec![
        stroke([-1.2, -0.45], 0.6, 0.3),
        stroke([0.65, -0.45], 0.6, 0.3),
    ];
    strokes[1].band = 0.0;
    let of = painted(wall, Vec::new(), strokes);
    let mut studio = Studio::new([320, 200]);
    let clear = Act::Clear {
        sheet: 0,
        of: of.clone(),
    };
    studio.draw(&[Act::Make(0), clear], None);
    lay(&mut studio, 0, &of, 2);
    let mut lit = |air: f32| {
        let bands = [0.0, 0.0, 0.0, 0.0, 0.0, air];
        let light = Glow {
            bands,
            ..glow(&wall)
        };
        studio.lit(&view(0, None, 2.0), &light)
    };
    let (quiet, loud) = (lit(0.0), lit(1.0));
    // Well inside each stroke.
    let place = |x: f32, y: f32| {
        let unit = 320.0 / wall.w;
        ((wall.cy * 200.0 + y * unit) as usize * 320) + (160.0 + x * unit) as usize
    };
    let (air, sub) = (place(-0.9, -0.4), place(0.95, -0.4));
    let change = |at: usize| i32::from(loud[at][0]) - i32::from(quiet[at][0]);
    for by in -6..=6 {
        let [air, sub] = [air, sub].map(|at| change(at.checked_add_signed(by).unwrap()));
        assert!(air > 8, "the stroke of the air changes by {air}");
        assert!(sub.abs() <= 1, "the stroke of the sub changes by {sub}");
    }
}

// ---- The scene

/// Each song is measured once.
fn loud() -> Arc<SongRows> {
    static ROWS: OnceLock<Arc<SongRows>> = OnceLock::new();
    ROWS.get_or_init(|| {
        stereo(100.0, |t| {
            let tone = |hz: f64| (t * hz * std::f64::consts::TAU).sin();
            let swell = 0.7 + 0.3 * (t / 7.0).sin();
            let kick = 0.9 * (-9.0 * (t % 0.75)).exp() * tone(52.0);
            let lead = 0.25 * tone([440.0, 660.0, 880.0, 330.0][(t * 2.0) as usize % 4]);
            let hat = 0.3 * (-30.0 * (t % 0.375)).exp() * tone(8000.0) + 0.06 * tone(3000.0);
            [0.3 * swell * (0.3 * tone(110.0) + kick + lead + hat); 2].map(|v| v as f32)
        })
    })
    .clone()
}

/// 60 s that are the same throughout.
fn steady() -> Arc<SongRows> {
    static ROWS: OnceLock<Arc<SongRows>> = OnceLock::new();
    ROWS.get_or_init(|| {
        stereo(60.0, |t| {
            let tone = |hz: f64| (t * hz * std::f64::consts::TAU).sin();
            [0.1 * (tone(110.0) + tone(330.0) + tone(1200.0) + 0.5 * tone(4000.0)); 2]
                .map(|v| v as f32)
        })
    })
    .clone()
}

const SIX: [[u8; 3]; 6] = [
    [196, 52, 38],
    [38, 58, 148],
    [236, 206, 60],
    [18, 20, 26],
    [214, 206, 190],
    [60, 140, 110],
];

/// A made-up cover of flat shapes, `side` by `side`.
fn shapes(side: usize) -> Vec<u8> {
    let mut rgba = Vec::with_capacity(side * side * 4);
    for i in 0..side * side {
        let [x, y] = [i % side, i / side].map(|v| (v as f32 + 0.5) / side as f32);
        let tone = if (x - 0.62).hypot(y - 0.4) < 0.2 {
            2
        } else if x + 0.3 * y < 0.35 {
            1
        } else if y > 0.78 {
            if x > 0.7 { 5 } else { 3 }
        } else if (x - y).abs() < 0.06 {
            4
        } else {
            0
        };
        rgba.extend(SIX[tone]);
        rgba.push(255);
    }
    rgba
}

/// Black, with a line of white letters.
fn letters() -> Cover {
    let white = |i: usize| (44..50).contains(&(i / 96)) && i % 96 > 20 && i % 96 < 72 && i % 4 < 2;
    let rgba: Vec<u8> = (0..96 * 96)
        .flat_map(|i| if white(i) { [255; 4] } else { [0, 0, 0, 255] })
        .collect();
    Cover::read(&rgba, [96; 2], false).unwrap()
}

fn colourful() -> Cover {
    Cover::read(&shapes(96), [96; 2], false).unwrap()
}

/// In the middle of a very long record, where the lamp stands nearly still.
fn song(key: u64, cover: Cover, rows: Option<Arc<SongRows>>, length: f64) -> Arc<Song> {
    let song = common::song(key, cover, rows, length);
    Arc::new(Song {
        place: (400, 1000),
        ..Arc::into_inner(song).unwrap()
    })
}

/// The window laid out as the app does it. The words fill this share of their box.
fn lay_out(layout: &mut Layout, size: [f32; 2], ratio: f32, words: f32) {
    let bar = size[1] - BAR;
    let Place { sleeve, words: w } = place(&Space { size, bar, ratio });
    (layout.size, layout.bar, layout.sleeve) = (size, bar, sleeve);
    let wide = w.at.w * words;
    let x = if w.centred {
        w.at.x + (w.at.w - wide) / 2.0
    } else {
        w.at.x
    };
    layout.words = Rect { x, w: wide, ..w.at };
    if words == 0.0 {
        layout.words = Rect::default();
    }
}

fn stage(song: Arc<Song>, size: [u32; 2], at: f64) -> Inputs {
    let ratio = song.cover.ratio;
    let size = size.map(|side| side as f32);
    let mut inputs = common::inputs(song, size);
    lay_out(&mut inputs.layout, size, ratio, 0.6);
    inputs.clock.position = at;
    inputs
}

/// A bench whose time stands, at this second of the song. It is built while the song is paused,
/// since the time of the build is not the test's.
fn open(inputs: Inputs, playing: bool) -> Bench {
    let size = inputs.layout.size.map(|side| side as u32);
    let paused = Inputs {
        clock: Clock {
            playing: false,
            ..inputs.clock
        },
        ..inputs.clone()
    };
    let bench = Bench::new(&SCENE, paused, size);
    bench.feed.hold(inputs.clock.at);
    if playing {
        bench.feed.set(inputs);
    }
    bench
}

fn change(bench: &Bench, what: impl FnOnce(&mut Inputs)) {
    let mut inputs = (*bench.feed.get()).clone();
    what(&mut inputs);
    bench.feed.set(inputs);
}

/// To this second of the song, or to this one of another.
fn go(bench: &Bench, at: f64, playing: bool, song: Option<Arc<Song>>) {
    let now = bench.feed.now();
    change(bench, |inputs| {
        inputs.clock = Clock {
            position: at,
            at: now,
            playing,
        };
        if let Some(song) = song {
            inputs.song = song;
        }
    });
}

/// Pauses at this second and draws until nothing moves any more. Gives the seconds it took.
fn rest(bench: &mut Bench, at: f64) -> f64 {
    go(bench, at, false, None);
    for i in 1..=60 * 15 {
        bench.run(1.0 / 60.0);
        if !bench.feed.busy() {
            assert!(!bench.draw());
            return f64::from(i) / 60.0;
        }
    }
    panic!("it does not rest");
}

fn seen(bench: &Bench) -> Vec<[f32; 3]> {
    blocks(&bench.pixels(), bench.size()[0])
}

/// How much blocks of 4x4 pixels differ from their neighbours outside the sleeve: the strokes, and
/// not the light, which is even over so short a way.
fn strokes(pixels: &[[u8; 4]], size: [u32; 2], layout: &Layout) -> f32 {
    let [w, h] = size.map(|side| side / 4);
    let cells = grid(pixels, size, [w, h]);
    let mut free = vec![false; cells.len()];
    for i in outside(layout, [w, h]) {
        free[i] = true;
    }
    let steps: Vec<f32> = (1..cells.len())
        .filter(|&i| !(i as u32).is_multiple_of(w) && free[i] && free[i - 1])
        .map(|i| apart(&cells[i..=i], &cells[i - 1..i]))
        .collect();
    steps.iter().sum::<f32>() / steps.len() as f32
}

/// A wall has paint if its strokes stand out so far. A bare one is tried, in the same room.
fn enough() -> f32 {
    static ENOUGH: OnceLock<f32> = OnceLock::new();
    *ENOUGH.get_or_init(|| {
        let song = song(1, colourful(), Some(loud()), 100.0);
        let mut inputs = stage(song, SIZE, 0.0);
        inputs.clock.playing = false;
        let mut alone = Alone::new(inputs);
        alone.rest();
        let of = alone.scene.shown.clone();
        let clear = Act::Clear {
            sheet: alone.scene.course.shown().unwrap(),
            of,
        };
        let Card { device, queue } = &alone.card;
        let mut encoder = device.create_command_encoder(&Default::default());
        let easel = &mut alone.scene.easel;
        easel
            .act(device, queue, &mut encoder, SIZE, &[clear])
            .unwrap();
        queue.submit([encoder.finish()]);
        alone.feed.stir();
        alone.rest();
        let bare = alone.strokes();
        println!("a bare wall has {bare:.2}");
        assert!(bare < 0.5);
        4.0 * bare
    })
}

fn is_painted(bench: &Bench) {
    let layout = bench.feed.get().layout;
    let by = strokes(&bench.pixels(), bench.size(), &layout);
    assert!(by > enough(), "a bare wall: {by}, not {}", enough());
}

/// Of so many cells across and down, those that lie outside the sleeve and its edge.
fn outside(layout: &Layout, [w, h]: [u32; 2]) -> Vec<usize> {
    let (x, y) = (layout.size[0] / w as f32, layout.size[1] / h as f32);
    let s = layout.sleeve;
    (0..(w * h) as usize)
        .filter(|&i| {
            let i = i as u32;
            let (left, top) = ((i % w) as f32 * x, (i / w) as f32 * y);
            left + x < s.x - 1.0
                || left > s.x + s.w + 1.0
                || top + y < s.y - 1.0
                || top > s.y + s.h + 1.0
        })
        .collect()
}

const SIZE: [u32; 2] = [480, 300];

struct Played {
    picture: Vec<[f32; 3]>,
    /// The mean difference that a wall painted in another way may have: a quarter of what the
    /// paint makes of the ground.
    limit: f32,
}

/// The loud song played from its start for 60 s, then paused, in the light of a rested room.
fn played() -> &'static Played {
    static PLAYED: OnceLock<Played> = OnceLock::new();
    PLAYED.get_or_init(|| {
        let song = song(1, colourful(), Some(loud()), 100.0);
        let mut bench = open(stage(song, SIZE, 0.0), false);
        assert!(bench.draw());
        let ground = seen(&bench);
        go(&bench, 0.0, true, None);
        bench.run(60.0);
        rest(&mut bench, 60.0);
        let picture = seen(&bench);
        let limit = apart(&ground, &picture) / 4.0;
        assert!(limit > 1.0, "60 s of paint change the wall by {limit} * 4");
        Played { picture, limit }
    })
}

fn as_played(bench: &Bench) {
    let by = apart(&seen(bench), &played().picture);
    println!("{by:.2} apart, {:.2} allowed", played().limit);
    assert!(by <= played().limit);
}

#[test]
fn it_paints_and_rests() {
    let song = song(1, colourful(), Some(loud()), 100.0);
    let mut bench = open(stage(song, SIZE, 1.5), true);
    bench.run(0.5);
    let early = seen(&bench);
    bench.run(10.0);
    assert!(apart(&early, &seen(&bench)) > 1.0);
    let took = rest(&mut bench, 12.0);
    assert!(took <= 5.0, "it rests after {took} s");
    let calm = bench.pixels();
    let when = bench.feed.now();
    change(&bench, |inputs| {
        inputs.hand = Some(Touch {
            at: [40.0, 200.0],
            when,
        });
    });
    bench.run(1.0);
    assert!(bench.pixels() != calm, "the lamp stands still");
    rest(&mut bench, 12.0);
    let home = blocks(&calm, bench.size()[0]);
    assert!(apart(&home, &seen(&bench)) < 0.5, "the lamp stays away");
}

/// While the sleeve comes or goes one sees the wall behind it, and its shadow goes along.
#[test]
fn a_sleeve_on_its_way_leaves_no_hole() {
    let song = song(1, colourful(), Some(loud()), 100.0);
    let mut bench = open(stage(song, SIZE, 1.5), true);
    rest(&mut bench, 12.0);
    let sleeve = bench.feed.get().layout.sleeve;
    let behind = |bench: &Bench| {
        let pixels = bench.pixels();
        let mut light: Vec<u32> = Vec::new();
        for y in (sleeve.y + 8.0) as u32..(sleeve.y + sleeve.h - 8.0) as u32 {
            for x in (sleeve.x + 8.0) as u32..(sleeve.x + sleeve.w - 8.0) as u32 {
                let [r, g, b, _] = pixels[(y * bench.size()[0] + x) as usize];
                light.push(u32::from(r) + u32::from(g) + u32::from(b));
            }
        }
        light.sort_unstable();
        (light[light.len() / 20], light[light.len() / 2])
    };
    assert_eq!(behind(&bench), (0, 0), "what nobody sees is painted");
    change(&bench, |inputs| inputs.layout.there = 0.9);
    bench.run(1.0 / 60.0);
    let (least, early) = behind(&bench);
    assert!(least > 15, "a hole: {least}");
    change(&bench, |inputs| inputs.layout.there = 0.2);
    bench.run(1.0 / 60.0);
    let (_, late) = behind(&bench);
    assert!(
        late > early * 5 / 4,
        "the shadow stays: {early}, then {late}"
    );
    change(&bench, |inputs| inputs.layout.there = 1.0);
    bench.run(1.0 / 60.0);
    assert_eq!(behind(&bench), (0, 0));
    rest(&mut bench, 12.0);
}

/// Opens at this second of a paused song and draws until the paint is in.
fn opened(inputs: Inputs, at: f64) -> Bench {
    let mut bench = open(inputs, false);
    bench.draw();
    rest(&mut bench, at);
    bench
}

#[test]
fn it_opens_on_its_ground_and_the_paint_comes_in_over_seconds() {
    let song = song(1, colourful(), Some(loud()), 100.0);
    let mut bench = open(stage(song.clone(), SIZE, 0.0), false);
    assert!(bench.draw());
    is_painted(&bench);

    let mut bench = open(stage(song, SIZE, 60.0), false);
    assert!(bench.draw());
    is_painted(&bench);
    let first = seen(&bench);
    let (mut last, mut most) = (first.clone(), 0.0f32);
    for i in 1..=420 {
        bench.run(1.0 / 60.0);
        if i % 15 == 0 {
            let now = seen(&bench);
            most = most.max(apart(&last, &now));
            last = now;
        }
    }
    let all = apart(&first, &last);
    println!("{all:.2} of paint came, at most {most:.2} in a quarter of a second");
    assert!(all > played().limit * 2.0, "nothing was missing");
    assert!(
        most <= all / 5.0,
        "{most} of {all} in a quarter of a second"
    );
    rest(&mut bench, 60.0);
    as_played(&bench);
}

#[test]
fn a_new_device_paints_it_again() {
    let song = song(1, colourful(), Some(loud()), 100.0);
    let mut bench = open(stage(song, SIZE, 58.0), true);
    bench.run(2.0);
    rest(&mut bench, 60.0);
    as_played(&bench);
    // The same feed, which rests, on a second card.
    let mut again = Alone::of(bench.feed.clone(), SIZE);
    assert!(bench.feed.busy());
    // The bench holds the time: it goes on by hand, over the seconds in which the paint comes in.
    for _ in 0..600 {
        bench
            .feed
            .hold(bench.feed.now() + Duration::from_millis(17));
        again.draw();
    }
    assert_eq!(again.size(), bench.size());
    let by = apart(&blocks(&again.pixels(), again.size()[0]), &seen(&bench));
    println!("{by:.2} apart on another card");
    assert!(by <= played().limit);
}

#[test]
fn a_change_does_not_make_the_old_wall_shine() {
    let songs = [1, 2].map(|key| {
        let place = (key as usize - 1, 2);
        let song = common::song(key, colourful(), Some(steady()), 60.0);
        Arc::new(Song {
            place,
            ..Arc::into_inner(song).unwrap()
        })
    });
    for (next, at) in [(Some(songs[1].clone()), 0.0), (None, 5.0)] {
        let mut inputs = stage(songs[0].clone(), SIZE, 30.0);
        inputs.layout.words = Rect::default();
        let mut bench = open(inputs, true);
        bench.run(10.0);
        let before = bench.pixels();
        bench
            .feed
            .hold(bench.feed.now() + Duration::from_millis(17));
        go(&bench, at, true, next);
        assert!(bench.draw());
        let after = bench.pixels();
        let mut apart: Vec<u8> = outside(&bench.feed.get().layout, bench.size())
            .into_iter()
            .flat_map(|i| [0, 1, 2].map(|c| before[i][c].abs_diff(after[i][c])))
            .collect();
        apart.sort_unstable();
        let most = apart[apart.len() * 99 / 100];
        assert!(most <= 4, "{most} at 99%, to {at} s");
    }
}

#[test]
fn a_late_cover_repaints_the_wall() {
    let red = || Cover::plain([190, 40, 30]);
    let late = |cover| song(1, cover, Some(loud()), 100.0);
    let mut bench = open(stage(late(Cover::plain([90; 3])), SIZE, 20.0), true);
    bench.run(1.0);
    let grey = seen(&bench);
    let song = late(red());
    go(&bench, 21.0, true, Some(song.clone()));
    bench.run(3.0);
    rest(&mut bench, 24.0);
    let fresh = opened(stage(song, SIZE, 24.0), 24.0);
    let by = apart(&seen(&bench), &seen(&fresh));
    println!("{by:.2} apart");
    assert!(by <= played().limit && apart(&grey, &seen(&bench)) > 8.0);
}

#[test]
fn another_size_never_shows_a_bare_wall() {
    let song = song(1, colourful(), Some(loud()), 100.0);
    let mut bench = open(stage(song.clone(), SIZE, 60.0), true);
    bench.run(0.5);
    let mut at = 60.5;
    for size in [[1000, 700], [700, 900]] {
        bench.place = size;
        change(&bench, |inputs| {
            lay_out(&mut inputs.layout, size.map(|v| v as f32), 1.0, 0.6);
        });
        go(&bench, at, true, None);
        for _ in 0..150 {
            bench.run(1.0 / 60.0);
            // On a chip that shares its memory it has fewer pixels, in the same shape.
            let [w, h] = [0, 1].map(|i| bench.size()[i] as f32 / size[i] as f32);
            assert!((w - h).abs() < 0.01 && w <= 1.0);
            is_painted(&bench);
        }
        at += 2.5;
        rest(&mut bench, at);
        let fresh = opened(stage(song.clone(), size, at), at);
        let by = apart(&seen(&bench), &seen(&fresh));
        println!("{by:.2} apart at {size:?}");
        assert!(by <= played().limit);
    }
}

#[test]
fn a_step_in_quality_is_not_seen() {
    let song = song(1, colourful(), Some(loud()), 100.0);
    let mut inputs = stage(song, [1000, 700], 60.0);
    inputs.clock.playing = false;
    let mut alone = Alone::new(inputs);
    alone.rest();
    let cells = |alone: &Alone| grid(&alone.pixels(), alone.size(), [50, 35]);
    let (before, wide) = (cells(&alone), alone.size()[0]);
    let inputs = Inputs {
        quality: 0.6,
        ..(*alone.feed.get()).clone()
    };
    alone.feed.set(inputs);
    while alone.feed.busy() {
        alone.draw();
        let by = apart(&before, &cells(&alone));
        assert!(by <= 4.0, "a step in quality changes it by {by}");
        std::thread::sleep(Duration::from_millis(3));
    }
    assert!(alone.size()[0] < wide);
    let sheet = alone.scene.course.shown().unwrap();
    for texture in alone.scene.easel.textures(sheet) {
        assert_eq!([texture.width(), texture.height()], alone.size());
    }
    // Where the chip shares the memory, fewer pixels also mean more paint in a picture, after a
    // step and in a scene that is made with so few.
    if alone.scene.easel.shared() {
        let made = Alone::new((*alone.feed.get()).clone());
        let limits = [&alone, &made].map(|alone| alone.scene.course.in_one_picture());
        println!("{limits:?} of the wall in one picture, after the step and when made");
        assert!(limits[0] > 0.4, "after the step: {}", limits[0]);
        assert!(limits[1] > 0.4, "when made: {}", limits[1]);
    }
}

#[test]
fn the_sleeve_keeps_enough_pixels() {
    for (window, shared) in [
        ([320, 400], true),
        ([320, 400], false),
        ([900, 420], true),
        ([1600, 1000], true),
        ([3840, 2160], false),
    ] {
        let mut layout = common::inputs(song(1, Cover::plain([0; 3]), None, 1.0), [1.0; 2]).layout;
        lay_out(&mut layout, window.map(|v| v as f32), 1.0, 0.6);
        let wide = |quality: f32| {
            let [w, _] = size(window, &layout, shared, quality);
            layout.sleeve.w * w as f32 / window[0] as f32
        };
        for quality in [0.6, 0.36] {
            assert!(wide(quality) >= wide(1.0).min(LEAST) - 1.0, "{window:?}");
        }
        assert!(window[0] < 1000 || wide(0.6) < 0.8 * wide(1.0));
    }
}

#[test]
fn a_melt_runs_through_when_still() {
    let song = song(1, colourful(), Some(loud()), 100.0);
    let mut inputs = stage(song, SIZE, 0.0);
    inputs.layout.still = true;
    let mut bench = open(inputs, true);
    let tick = |bench: &mut Bench, second: u32| {
        bench.feed.stir();
        (0..60)
            .map(|i| {
                let past = Duration::from_secs_f64(1.0 / 60.0);
                bench.feed.hold(bench.feed.now() + past);
                let drawn = bench.draw();
                assert!(drawn || i > 0, "no picture at {second} s");
                drawn
            })
            .collect::<Vec<bool>>()
    };
    let mut all = Vec::new();
    for second in 0..12 {
        let drawn = tick(&mut bench, second);
        if second < 5 {
            assert_eq!(drawn.iter().filter(|d| **d).count(), 1, "at {second} s");
        }
        all.extend(drawn);
    }
    // One picture alone, or a melt without a gap.
    let runs: Vec<usize> = all
        .split(|drawn| !drawn)
        .map(<[bool]>::len)
        .filter(|&run| run > 1)
        .collect();
    assert_eq!(runs.len(), 1, "{runs:?}");
    assert!((132..=175).contains(&runs[0]), "{runs:?}");
}

/// The scene itself, in real time.
struct Alone {
    card: Card,
    feed: Arc<Feed>,
    woken: Arc<AtomicUsize>,
    scene: PaintedWall,
    target: Image,
    place: [u32; 2],
}

impl Alone {
    fn new(inputs: Inputs) -> Self {
        let woken = Arc::new(AtomicUsize::new(0));
        let count = woken.clone();
        let wake = move || {
            count.fetch_add(1, SeqCst);
        };
        let place = inputs.layout.size.map(|side| side as u32);
        Self {
            woken,
            ..Self::of(Feed::new(inputs, Arc::new(wake)), place)
        }
    }

    fn of(feed: Arc<Feed>, place: [u32; 2]) -> Self {
        let card = Card::open();
        let scene = PaintedWall::new(feed.clone(), &card.device, &card.queue).unwrap();
        let target = Kit::new(&card.device).target(scene.size(place), FORMAT);
        Self {
            card,
            feed,
            woken: Arc::default(),
            scene,
            target,
            place,
        }
    }

    fn size(&self) -> [u32; 2] {
        [self.target.texture.width(), self.target.texture.height()]
    }

    fn pixels(&self) -> Vec<[u8; 4]> {
        self.card.read(&self.target.texture).as_chunks().0.to_vec()
    }

    fn strokes(&self) -> f32 {
        strokes(&self.pixels(), self.size(), &self.feed.get().layout)
    }

    fn draw(&mut self) {
        let size = self.scene.size(self.place);
        let fresh = size != self.size();
        let Card { device, queue } = &self.card;
        if fresh {
            self.target = Kit::new(device).target(size, FORMAT);
        }
        let mut encoder = device.create_command_encoder(&Default::default());
        let mut frame = Frame {
            device,
            queue,
            encoder: &mut encoder,
            target: &self.target.view,
            size,
            fresh,
        };
        if self.scene.draw(&mut frame).unwrap() {
            queue.submit([encoder.finish()]);
            device.poll(wgpu::PollType::Poll).unwrap();
        }
    }

    fn rest(&mut self) {
        let start = Instant::now();
        while self.feed.busy() {
            assert!(start.elapsed().as_secs() < 30, "it does not rest");
            self.draw();
            std::thread::sleep(Duration::from_millis(3));
        }
    }

    fn set(&self, song: Arc<Song>) {
        let inputs = Inputs {
            song,
            ..(*self.feed.get()).clone()
        };
        self.feed.set(inputs);
    }
}

static GATE: Mutex<()> = Mutex::new(());
static MADE: AtomicUsize = AtomicUsize::new(0);

fn held_back(song: &Arc<Song>, wall: &Wall, kept: &[Arc<Prepared>]) -> Prepared {
    drop(GATE.lock().unwrap());
    MADE.fetch_add(1, SeqCst);
    prepare(song, wall, kept)
}

#[test]
fn a_late_worker_wakes_it() {
    let songs: Vec<_> = (1..=12)
        .map(|key| song(key, colourful(), None, 60.0))
        .collect();
    let mut inputs = stage(songs[0].clone(), SIZE, 5.0);
    inputs.clock.playing = false;
    let mut alone = Alone::new(inputs);
    alone.rest();
    alone.scene.prepares = Prepares::new(held_back);
    let gate = GATE.lock().unwrap();
    alone.set(songs[1].clone());
    alone.rest();
    assert!(alone.scene.prepares.making(&songs[1]));
    for song in &songs[2..] {
        alone.set(song.clone());
        alone.draw();
        std::thread::sleep(Duration::from_millis(15));
    }
    alone.rest();
    assert!(alone.scene.prepares.making(&songs[1]));
    assert_eq!(alone.scene.shown.key, 1);
    assert_eq!((alone.woken.load(SeqCst), MADE.load(SeqCst)), (0, 0));
    drop(gate);
    let start = Instant::now();
    while alone.scene.shown.key != 12 {
        assert!(start.elapsed().as_secs() < 30, "the last song never comes");
        alone.rest();
        std::thread::sleep(Duration::from_millis(3));
    }
    alone.rest();
    assert!(alone.woken.load(SeqCst) > 0);
    // The one that was under way, and the last.
    assert_eq!(MADE.load(SeqCst), 2);
}

#[test]
fn leaving_frees_it() {
    let first = song(1, Cover::plain([90, 60, 30]), None, 60.0);
    let mut alone = Alone::new(stage(first, SIZE, 0.0));
    alone.draw();
    // To the knife.
    alone.set(song(2, Cover::plain([20, 60, 90]), None, 60.0));
    let start = Instant::now();
    while !alone.scene.course.changes() {
        assert!(start.elapsed().as_secs() < 30, "no knife comes");
        std::thread::sleep(Duration::from_millis(13));
        alone.draw();
    }
    // Two hours in a file of few samples.
    let mut builder = RowsBuilder::new(StreamSpec {
        rate: 60,
        channels: 1,
    });
    for _ in 0..120 {
        builder.feed(&[0.1; 60 * 60]);
    }
    let long = Some(Arc::new(builder.finish().unwrap()));
    let long = song(3, Cover::plain([60, 90, 30]), long, 7200.0);
    alone.set(long.clone());
    std::thread::sleep(Duration::from_millis(15));
    alone.draw();
    assert!(
        alone.scene.prepares.making(&long),
        "the worker was too quick"
    );
    // The worker holds the song as long as it runs, and no longer.
    let (feed, work) = (Arc::downgrade(&alone.feed), Arc::downgrade(&long));
    drop((alone, long));
    let start = Instant::now();
    let gone = |left: &dyn Fn() -> usize, seconds: u64, what: &str| {
        while left() > 0 {
            assert!(start.elapsed().as_secs() < seconds, "{what} is still there");
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    gone(&|| feed.strong_count(), 2, "the feed");
    gone(&|| work.strong_count(), 20, "the worker");
    println!("the worker ended after {:?}", start.elapsed());
}

/// The luminance under the words at the 99th percentile, the lightness of the darkest hundredth
/// of the wall, and its median chroma.
struct Found {
    what: String,
    coloured: bool,
    words: f32,
    /// From the darkest to the brightest inside the words' box.
    relief: f32,
    dark: f32,
    chroma: f32,
}

type Named = (&'static str, fn() -> Cover);

fn everywhere() -> &'static [Found] {
    static ALL: OnceLock<Vec<Found>> = OnceLock::new();
    ALL.get_or_init(|| {
        let covers: [Named; 6] = [
            ("black", || Cover::plain([0; 3])),
            ("letters", letters),
            ("white", || Cover::plain([255; 3])),
            ("grey", || Cover::plain([128; 3])),
            ("yellow", || Cover::plain([255, 230, 20])),
            ("colours", colourful),
        ];
        let mut all = Vec::new();
        for size in [
            [320, 400],
            [420, 880],
            [794, 1000],
            [900, 420],
            [1600, 1000],
        ] {
            for (name, cover) in covers {
                let first = song(1, cover(), Some(loud()), 100.0);
                let mut bench = open(stage(first, size, 0.0), true);
                let mut look = |bench: &Bench, when: &str| {
                    let pixels = bench.pixels();
                    // Blocks of 4x4, since the grain is no darkness.
                    let [w, h] = bench.size();
                    let cells = [w / 4, h / 4];
                    let means = grid(&pixels, [w, h], cells);
                    let mut tones: Vec<[f32; 3]> = outside(&bench.feed.get().layout, cells)
                        .into_iter()
                        .map(|i| lab(means[i].map(|v| v.round() as u8)))
                        .collect();
                    tones.sort_by(|a, b| a[0].total_cmp(&b[0]));
                    let mut chroma: Vec<f32> = tones.iter().map(|t| t[1].hypot(t[2])).collect();
                    chroma.sort_by(f32::total_cmp);
                    let (least, most) = bench.range(bench.feed.get().layout.words);
                    all.push(Found {
                        what: format!("{name}, {size:?}, {when}"),
                        coloured: matches!(name, "yellow" | "colours"),
                        words: most,
                        relief: most - least,
                        dark: tones[tones.len() / 100][0],
                        chroma: chroma[chroma.len() / 2],
                    });
                };
                bench.run(0.1);
                look(&bench, "0 s");
                for at in [20.0, 60.0] {
                    go(&bench, at, true, None);
                    bench.run(1.6);
                    look(&bench, "later");
                }
                let (now, words) = (bench.feed.now(), bench.feed.get().layout.words);
                change(&bench, |inputs| {
                    let at = [words.x + words.w / 2.0, words.y + words.h / 2.0];
                    inputs.hand = Some(Touch { at, when: now });
                });
                bench.run(1.2);
                look(&bench, "lamp over the words");
                let next = song(2, cover(), Some(loud()), 100.0);
                go(&bench, 0.0, true, Some(next));
                change(&bench, |inputs| {
                    lay_out(&mut inputs.layout, size.map(|v| v as f32), 1.0, 1.0);
                });
                bench.run(0.3);
                look(&bench, "longer words");
                bench.run(1.6);
                look(&bench, "knife");
            }
        }
        all
    })
}

#[test]
fn words_can_be_read() {
    let mut worst = [f32::MAX; 2];
    for Found {
        what,
        words,
        relief,
        ..
    } in everywhere()
    {
        // On white the paint keeps its relief: a limit that cut every pixel would leave it flat.
        if what.starts_with("white") {
            println!("{what}: {relief} of relief under the words");
            assert!(*relief >= 0.016, "{what}: the paint is flat, {relief}");
        }
        let title = 1.05 / (words + 0.05);
        // The album is white at .88 over the picture, mixed as the screen has it.
        let album = ((0.88 + 0.12 * encode(*words)) * 255.0).round() as u8;
        let album = (luminance([album, album, album, 255]) + 0.05) / (words + 0.05);
        assert!(title >= 6.0, "{what}: the title has {title}:1");
        assert!(album >= 4.5, "{what}: the album has {album}:1");
        worst = [worst[0].min(title), worst[1].min(album)];
    }
    println!("the least contrast is {worst:?}");
}

#[test]
fn the_wall_is_never_black() {
    let mut worst = f32::MAX;
    for room in everywhere() {
        assert!(room.dark >= 0.165, "{}: {}", room.what, room.dark);
        assert!(
            !room.coloured || room.chroma >= 0.02,
            "{}: chroma {}",
            room.what,
            room.chroma
        );
        worst = worst.min(room.dark);
    }
    println!("the darkest wall has a lightness of {worst:.3}");
}

/// Pictures to look at: `PHLOW_PICTURES=DIR cargo test -p phlow-scenes some_pictures -- --ignored`
#[test]
#[ignore = "it writes files"]
fn some_pictures() {
    let side = 600;
    keep("cover", shapes(side).as_chunks().0);
    // The song, for the same pictures of the approved page.
    if let Some(folder) = std::env::var_os("PHLOW_PICTURES").map(PathBuf::from) {
        let rows = loud();
        let all: Vec<u8> = Row::ALL
            .iter()
            .flat_map(|&row| rows.row(row))
            .copied()
            .collect();
        std::fs::write(folder.join("loud.bin"), all).unwrap();
        let parts = serde_json::json!(rows.parts()).to_string();
        std::fs::write(folder.join("loud-parts.json"), parts).unwrap();
    }
    let made: [Named; 3] = [
        ("colours", colourful),
        ("white", || Cover::plain([255; 3])),
        ("yellow", || Cover::plain([250, 214, 0])),
    ];
    let mut covers: Vec<(String, Cover)> = made
        .into_iter()
        .map(|(name, cover)| (name.to_owned(), cover()))
        .collect();
    // Others of 500x500, as raw RGBA.
    if let Some(folder) = std::env::var_os("PHLOW_COVERS") {
        for file in std::fs::read_dir(folder).unwrap() {
            let path = file.unwrap().path();
            let rgba = std::fs::read(&path).unwrap();
            let name = path.file_stem().unwrap().to_str().unwrap().to_owned();
            covers.push((name, Cover::read(&rgba, [500; 2], false).unwrap()));
        }
    }
    let mut places = Vec::new();
    for (name, cover) in covers {
        let first = common::song(1, cover, Some(loud()), 100.0);
        for size in [[1600, 1000], [420, 880], [800, 500]] {
            for at in [1.0, 30.0, 60.0] {
                let mut bench = open(stage(first.clone(), size, at - 1.0), true);
                bench.run(1.0);
                let what = format!("{name}-{}-{at}", size[0]);
                keep(&what, &bench.pixels());
                let layout = bench.feed.get().layout;
                let rect = |r: Rect| [r.x, r.y, r.w, r.h];
                let title = place(&Space {
                    size: layout.size,
                    bar: layout.bar,
                    ratio: 1.0,
                })
                .words
                .title;
                places.push(serde_json::json!({
                    "name": what, "cover": name, "at": at, "window": size, "pixels": bench.size(),
                    "sleeve": rect(layout.sleeve), "words": rect(layout.words), "title": title,
                }));
            }
        }
        let mut bench = open(stage(first.clone(), [1600, 1000], 59.0), true);
        bench.run(1.0);
        let (when, words) = (bench.feed.now(), bench.feed.get().layout.words);
        let at = [words.x + words.w / 2.0, words.y + words.h / 2.0];
        change(&bench, |inputs| inputs.hand = Some(Touch { at, when }));
        bench.run(1.0);
        keep(&format!("{name}-hand"), &bench.pixels());
        let next = Song {
            key: 2,
            seed: "Nobody\nA Record\nSong 2".into(),
            record: first.record.clone(),
            cover: first.cover.clone(),
            rows: first.rows.clone(),
            length: first.length,
            place: first.place,
        };
        go(&bench, 0.0, true, Some(Arc::new(next)));
        // The knife takes 3.6 s, and comes when the new song is ready.
        bench.run(1.95);
        keep(&format!("{name}-knife"), &bench.pixels());
    }
    if let Some(folder) = std::env::var_os("PHLOW_PICTURES").map(PathBuf::from) {
        let places = serde_json::json!(places).to_string();
        std::fs::write(folder.join("places.json"), places).unwrap();
    }
}

/// The next song, prepared before it is asked for, so that the pictures do not depend on how
/// quick the worker is.
fn then(bench: &mut Bench, next: &Arc<Song>) {
    change(bench, |inputs| inputs.next = Some(next.clone()));
    bench.run(1.0 / 60.0);
    std::thread::sleep(Duration::from_secs(1));
}

/// The same pictures before and after a change of the drawing:
/// `PHLOW_PICTURES=DIR cargo test --release -p phlow-scenes the_same_pictures -- --ignored`
#[test]
#[ignore = "it writes files"]
fn the_same_pictures() {
    let covers: [Named; 3] = [
        ("dark", letters),
        ("pale", || Cover::plain([244, 240, 232])),
        ("colours", colourful),
    ];
    for (name, cover) in covers {
        for size in [[1600, 1000], [420, 880]] {
            let of = |key: u64, record: &str, length: f64| {
                let one = common::song(key, cover(), Some(loud()), length);
                Arc::new(Song {
                    record: record.into(),
                    seed: format!("{record}\nSong {key}").into(),
                    place: (400, 1000),
                    ..Arc::into_inner(one).unwrap()
                })
            };
            let save = |bench: &Bench, when: &str| {
                let [w, h] = bench.size();
                keep(
                    &format!("{name}-{}-{when}-{w}x{h}", size[0]),
                    &bench.pixels(),
                );
            };
            let first = of(1, "one", 100.0);
            let mut inputs = stage(first, size, 58.0);
            lay_out(&mut inputs.layout, size.map(|v| v as f32), 1.0, 1.0);
            let mut bench = open(inputs, true);
            println!("on {}", bench.card.device.adapter_info().name);
            bench.run(2.0);
            rest(&mut bench, 60.0);
            save(&bench, "rest");
            let (when, words) = (bench.feed.now(), bench.feed.get().layout.words);
            let at = [words.x + words.w / 2.0, words.y + words.h / 2.0];
            change(&bench, |inputs| inputs.hand = Some(Touch { at, when }));
            go(&bench, 60.0, true, None);
            bench.run(1.2);
            save(&bench, "words");
            // Back in the song: it is painted again out of sight, then melts in.
            go(&bench, 20.0, true, None);
            bench.run(0.7);
            save(&bench, "melt");
            bench.run(3.0);
            rest(&mut bench, 24.0);
            save(&bench, "back");
            // The same record: scraped, then a knife.
            let second = of(2, "one", 100.0);
            go(&bench, 24.0, true, None);
            then(&mut bench, &second);
            go(&bench, 0.0, true, Some(second));
            bench.run(1.4);
            save(&bench, "knife");
            // Another song in the middle of the change: both walls are baked into one.
            let third = of(3, "two", 100.0);
            then(&mut bench, &third);
            go(&bench, 0.0, true, Some(third));
            bench.run(0.2);
            save(&bench, "baked");
            bench.run(1.3);
            save(&bench, "baked-knife");
            // And one more before that is over, on the same record again.
            let fourth = of(4, "two", 100.0);
            then(&mut bench, &fourth);
            go(&bench, 0.0, true, Some(fourth));
            bench.run(1.5);
            save(&bench, "twice");
            bench.run(6.0);
            rest(&mut bench, 14.0);
            save(&bench, "after");
            // An hour: the times of the paint are far from 0.
            let long = of(5, "three", 3600.0);
            go(&bench, 14.0, true, None);
            then(&mut bench, &long);
            go(&bench, 3000.0, true, Some(long));
            bench.run(6.0);
            save(&bench, "hour-wet");
            rest(&mut bench, 3007.0);
            save(&bench, "hour");
        }
    }
}

// ---- Where it hangs

fn stands(w: f32, h: f32, bar: f32, ratio: f32) -> Place {
    place(&Space {
        size: [w, h],
        bar,
        ratio,
    })
}

#[test]
fn the_sleeve_hangs_as_approved() {
    for (w, h, bar, want, title) in [
        (1600.0, 1000.0, 896.0, [505.0, 112.0, 591.0], 39.0),
        (3840.0, 2160.0, 2056.0, [1242.0, 305.0, 1357.0], 46.0),
        (320.0, 400.0, 292.0, [64.0, 20.0, 193.0], 22.0),
    ] {
        let Place { sleeve: s, words } = stands(w, h, bar, 1.0);
        for (got, want) in [s.x, s.y, s.w].into_iter().zip(want) {
            assert!((got - want).abs() <= 1.0, "{w}x{h}: {s:?}");
        }
        assert_eq!(s.w, s.h);
        assert!(
            (words.title - title).abs() < 0.1,
            "{w}x{h}: {}",
            words.title
        );
        assert!(words.centred && words.stand == Stand::Top);
    }
    let Place { sleeve, words } = stands(900.0, 420.0, 316.0, 1.0);
    assert_eq!(sleeve.w, 234.0);
    assert!(words.at.x > sleeve.x + sleeve.w && !words.centred && words.stand == Stand::Middle);
}

#[test]
fn every_cover_fits() {
    for (w, h, bar) in [
        (1600.0, 1000.0, 896.0),
        (3840.0, 2160.0, 2056.0),
        (320.0, 400.0, 292.0),
        (900.0, 420.0, 316.0),
        (420.0, 880.0, 776.0),
        (640.0, 400.0, 296.0),
    ] {
        for ratio in [0.25, 1.0, 4.0] {
            let Place {
                sleeve: s,
                words:
                    Words {
                        at: t,
                        title,
                        credit,
                        ..
                    },
            } = stands(w, h, bar, ratio);
            let what = format!("{w}x{h} {ratio}: {s:?} {t:?}");
            for r in [s, t] {
                assert!(
                    r.x >= 0.0 && r.y >= 0.0 && r.x + r.w <= w && r.y + r.h <= bar,
                    "{what}"
                );
            }
            assert!(s.x + s.w <= t.x || s.y + s.h <= t.y, "{what}");
            assert!((s.w / s.h / ratio - 1.0).abs() < 0.05, "{what}");
            // One line of the title and the credit always have room.
            assert!(
                t.w >= 180.0 && t.h >= 1.16 * title + 5.0 + 1.3 * credit,
                "{what}"
            );
        }
    }
}
