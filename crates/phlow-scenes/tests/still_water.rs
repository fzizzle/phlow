//! The lake on a real card: what it does when the song, the record or the window changes, and
//! whether it looks like the approved page.

use crate::common;

use std::path::PathBuf;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use common::{Bench, inputs, luminance, rows, song};
use phlow_audio::{Row, RowsBuilder, SongRows, StreamSpec};
use phlow_scenes::colour::{hash, lab};
use phlow_scenes::still_water::SCENE;
use phlow_scenes::{Clock, Cover, Inputs, Layout, Place, Rect, Song, Space, Touch};

const WINDOW: [u32; 2] = [960, 600];

/// Hushed for 20 s, then a loud minute with a beat every half second.
static ROWS: LazyLock<Arc<SongRows>> = LazyLock::new(|| {
    rows(60.0, |t| {
        use std::f64::consts::TAU;
        if t < 20.0 {
            return ((t * 220.0 * TAU).sin() * 0.04) as f32;
        }
        // Noise that is the same each time.
        let mut dice = ((t * 48_000.0).round() as u32).wrapping_mul(0x9E37_79B9);
        dice = (dice ^ (dice >> 15)).wrapping_mul(0x85EB_CA6B);
        dice ^= dice >> 13;
        let noise = f64::from(dice) / f64::from(u32::MAX) * 2.0 - 1.0;
        let beat = 0.8 * (t * 50.0 * TAU).sin() * (-12.0 * (t % 0.5)).exp();
        ((t * 110.0 * TAU).sin() * 0.5 + noise * 0.3 + beat).clamp(-1.0, 1.0) as f32
    })
});

type Painted = ([u32; 2], Vec<u8>);

fn paint(size: [u32; 2], colour: impl Fn(u32, u32) -> [u8; 3]) -> Painted {
    let pixels = (0..size[1]).flat_map(|y| (0..size[0]).map(move |x| (x, y)));
    let rgba = pixels.flat_map(|(x, y)| {
        let [r, g, b] = colour(x, y);
        [r, g, b, 255]
    });
    (size, rgba.collect())
}

fn read((size, rgba): &Painted) -> Cover {
    Cover::read(rgba, *size, true).expect("a cover")
}

fn plain(colour: [u8; 3]) -> Cover {
    read(&paint([64, 64], |_, _| colour))
}

fn red_and_blue(size: [u32; 2]) -> Painted {
    paint(size, |x, _| {
        if x < size[0] / 4 * 3 {
            [190, 40, 30]
        } else {
            [30, 60, 170]
        }
    })
}

/// The song on a record of its own: only another record brings the fog.
fn on(record: &str, song: Arc<Song>) -> Arc<Song> {
    let mut song = Arc::into_inner(song).unwrap();
    song.record = record.into();
    Arc::new(song)
}

/// The layout of a window, with nothing on top.
fn stand(size: [u32; 2], ratio: f32) -> Layout {
    let size = size.map(|side| side as f32);
    let bar = size[1] - if size[0] >= 900.0 { 110.0 } else { 112.0 };
    Layout {
        size,
        scale: 1.0,
        sleeve: placed(size, bar, ratio).sleeve,
        words: Rect::default(),
        bar,
        awake: false,
        still: false,
        flat: false,
        covered: false,
        there: 1.0,
    }
}

fn placed(size: [f32; 2], bar: f32, ratio: f32) -> Place {
    (SCENE.place)(&Space { size, bar, ratio })
}

/// The song at a second in a window of this size.
fn at(song: Arc<Song>, size: [u32; 2], position: f64, playing: bool) -> Inputs {
    let ratio = song.cover.ratio;
    let mut inputs = inputs(song, size.map(|side| side as f32));
    inputs.layout = stand(size, ratio);
    inputs.clock.position = position;
    inputs.clock.playing = playing;
    inputs
}

/// Opens it; the time stands until it is run.
fn open(inputs: Inputs) -> Bench {
    let size = inputs.layout.size.map(|side| side as u32);
    let start = inputs.clock.at;
    let bench = Bench::new(&SCENE, inputs, size);
    bench.feed.hold(start);
    bench
}

/// Tells the scene something else.
fn change(bench: &Bench, news: impl FnOnce(&mut Inputs)) {
    let mut inputs = (*bench.feed.get()).clone();
    news(&mut inputs);
    assert!(bench.feed.set(inputs));
}

/// Another song from its beginning, now.
fn play(bench: &Bench, song: Arc<Song>) {
    let clock = Clock {
        position: 0.0,
        at: bench.feed.now(),
        playing: true,
    };
    change(bench, |inputs| {
        let size = inputs.layout.size.map(|side| side as u32);
        inputs.layout = stand(size, song.cover.ratio);
        (inputs.song, inputs.clock) = (song, clock);
    });
}

fn pause(bench: &Bench) {
    let now = bench.feed.now();
    change(bench, |inputs| {
        inputs.clock = Clock {
            position: inputs.clock.heard(now),
            at: now,
            playing: false,
        };
    });
}

/// The largest difference of a channel, and how many pixels differ by more than 4.
fn apart(a: &[[u8; 4]], b: &[[u8; 4]]) -> (u8, usize) {
    assert_eq!(a.len(), b.len());
    let each = a.iter().zip(b).map(|(a, b)| {
        let each = a.iter().zip(b).map(|(a, b)| a.abs_diff(*b));
        each.max().unwrap_or(0)
    });
    each.fold((0, 0), |(most, many), d| {
        (most.max(d), many + usize::from(d > 4))
    })
}

/// The mean of a part of a picture, 0 to 255.
fn mean(pixels: &[[u8; 4]], width: u32, part: [u32; 4]) -> [f32; 3] {
    let [x, y, w, h] = part;
    let mut sum = [0.0; 3];
    for row in y..y + h {
        for pixel in &pixels[(row * width + x) as usize..][..w as usize] {
            for (sum, v) in sum.iter_mut().zip(pixel) {
                *sum += f32::from(*v);
            }
        }
    }
    sum.map(|v| v / (w * h) as f32)
}

/// Whether a part of the window can be seen, or the sleeve is over it.
fn hidden(sleeve: Rect, part: [u32; 4]) -> bool {
    let [x, y, w, h] = part.map(|v| v as f32);
    x + w > sleeve.x && x < sleeve.x + sleeve.w && y + h > sleeve.y && y < sleeve.y + sleeve.h
}

/// Where the pictures of a run go.
fn folder() -> PathBuf {
    let folder = match std::env::var_os("CARGO_TARGET_DIR") {
        Some(folder) => PathBuf::from(folder),
        None => PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target"),
    };
    let folder = folder.join("still-water");
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

fn save(name: &str, [w, h]: [u32; 2], pixels: &[[u8; 4]]) {
    let mut bytes = format!("P6 {w} {h} 255\n").into_bytes();
    bytes.extend(pixels.iter().flat_map(|[r, g, b, _]| [*r, *g, *b]));
    std::fs::write(folder().join(format!("{name}.ppm")), bytes).unwrap();
}

#[test]
fn it_settles_and_then_draws_nothing() {
    let cover = read(&red_and_blue([256, 256]));
    let song = song(1, cover, Some(ROWS.clone()), 60.0);
    let mut bench = open(at(song, WINDOW, 30.0, true));
    bench.run(1.0);
    pause(&bench);
    bench.run(3.0);
    assert!(bench.feed.busy());
    // The last drop may still have some seconds to fade.
    bench.run(5.0);
    assert!(!bench.feed.busy());
    let before = bench.pixels();
    let later = bench.feed.now() + Duration::from_secs(1);
    bench.feed.hold(later);
    assert!(!bench.draw());

    change(&bench, |inputs| {
        inputs.press = Some(Touch {
            at: [200.0, 540.0],
            when: later,
        });
    });
    bench.run(0.5);
    assert!(bench.feed.busy());
    assert!(apart(&before, &bench.pixels()).1 > 500);
    bench.run(8.0);
    assert!(!bench.feed.busy());
    assert!(!bench.draw());
    // The glow of the cover had not come quite to its end.
    assert!(apart(&before, &bench.pixels()).0 <= 1);
}

#[test]
fn without_rows_the_lake_is_calm() {
    // Long, so that the light hardly moves in a second.
    let cover = Arc::new(read(&red_and_blue([256, 256])));
    let unmeasured = |rows: Option<Arc<SongRows>>| {
        let song = song(1, Cover::plain([0; 3]), rows, 3600.0);
        let mut song = Arc::into_inner(song).unwrap();
        song.cover = cover.clone();
        Arc::new(song)
    };
    let mut bench = open(at(unmeasured(None), WINDOW, 30.0, true));
    bench.run(4.0);
    // While it plays the light trails its place by .45 s.
    let mut paused = open(at(unmeasured(None), WINDOW, 33.55, false));
    assert!(paused.draw());
    let (most, _) = apart(&bench.pixels(), &paused.pixels());
    assert!(most <= 4, "{most}");

    let start = bench.feed.now();
    let drawn = (1..=60)
        .filter(|i| {
            bench
                .feed
                .hold(start + Duration::from_secs_f64(f64::from(*i) / 60.0));
            bench.draw()
        })
        .count();
    assert!((19..=21).contains(&drawn), "{drawn}");

    let before = bench.pixels();
    change(&bench, |inputs| {
        inputs.song = unmeasured(Some(ROWS.clone()))
    });
    bench.run(1.0 / 60.0);
    let (most, _) = apart(&before, &bench.pixels());
    assert!(most <= 4, "{most}");
    bench.run(3.0);
    let (_, many) = apart(&before, &bench.pixels());
    assert!(many > 50_000, "{many}");
}

#[test]
fn ten_quick_changes_end_on_the_last_cover() {
    let green = [40, 150, 60];
    let colours = [
        [200, 40, 30],
        [30, 60, 170],
        [240, 240, 236],
        [10, 10, 14],
        [230, 160, 30],
        [90, 40, 120],
        [30, 150, 160],
        [128, 128, 128],
        [180, 60, 110],
        green,
    ];
    let record = |key: usize| {
        let song = song(key as u64, plain(colours[key]), None, 60.0);
        on(&format!("Record {key}"), song)
    };
    let mut bench = open(at(record(0), WINDOW, 10.0, true));
    bench.run(1.0);
    // Of what is not under the sleeve.
    let seen = |bench: &Bench| {
        let (pixels, sleeve) = (bench.pixels(), bench.feed.get().layout.sleeve);
        let under = [sleeve.x, sleeve.y, sleeve.w, sleeve.h].map(|v| v as u32);
        let whole = [0, 0, WINDOW[0], WINDOW[1]];
        let part = |part: [u32; 4]| {
            let area = (part[2] * part[3]) as f32;
            (mean(&pixels, WINDOW[0], part).map(|v| v * area), area)
        };
        let ((all, area), (hidden, less)) = (part(whole), part(under));
        [0, 1, 2].map(|i| (all[i] - hidden[i]) / (area - less))
    };
    let mut last = seen(&bench);
    let mut step = |bench: &mut Bench| {
        bench.run(1.0 / 60.0);
        let now = seen(bench);
        let most = (0..3).map(|i| (now[i] - last[i]).abs()).fold(0.0, f32::max);
        assert!(most <= 8.0, "a step of {most}");
        last = now;
    };
    for key in 1..10 {
        play(&bench, record(key));
        (0..6).for_each(|_| step(&mut bench));
    }
    (0..126).for_each(|_| step(&mut bench));

    let mut alone = open(at(record(9), WINDOW, 2.1, true));
    alone.run(1.0 / 60.0);
    // Right under the sleeve.
    let part = [400, 400, 160, 60];
    let got = mean(&bench.pixels(), WINDOW[0], part);
    let want = mean(&alone.pixels(), WINDOW[0], part);
    let near = got.iter().zip(want).all(|(g, w)| (g - w).abs() <= 4.0);
    assert!(near, "{got:?} is not {want:?}");
    assert!(got[1] > got[0] + 10.0, "{got:?} is not green");
}

/// The other cover is in front for the most part when the next one comes. The first and the last
/// look alike, so that only a change of the one that shows makes a step.
#[test]
fn a_cover_that_still_shows_is_not_replaced() {
    let colours = [[60, 140, 70], [200, 60, 50], [70, 150, 60]];
    let record = |key: usize| song(key as u64, plain(colours[key]), None, 60.0);
    let mut bench = open(at(record(0), WINDOW, 10.0, true));
    bench.run(1.0);
    play(&bench, record(1));
    bench.run(1.2);
    let part = [400, 400, 160, 60];
    let seen = |bench: &Bench| mean(&bench.pixels(), WINDOW[0], part);
    let mut last = seen(&bench);
    play(&bench, record(2));
    let mut largest = 0.0f32;
    for _ in 0..120 {
        bench.run(1.0 / 60.0);
        let now = seen(&bench);
        largest = (0..3).fold(largest, |most, i| most.max((now[i] - last[i]).abs()));
        last = now;
    }
    println!("largest step in the reflection: {largest}");
    assert!(largest <= 8.0, "a step of {largest}");
    assert!(last[1] > last[0] + 10.0, "{last:?} is not green");
}

#[test]
fn rows_that_come_while_paused_raise_the_shore() {
    let cover = Arc::new(read(&red_and_blue([256, 256])));
    let with = |rows| {
        let mut song = Arc::into_inner(song(1, Cover::plain([0; 3]), rows, 60.0)).unwrap();
        song.cover = cover.clone();
        Arc::new(song)
    };
    let mut bench = open(at(with(None), WINDOW, 30.0, false));
    bench.run(0.5);
    assert!(!bench.feed.busy());
    let before = bench.pixels();
    change(&bench, |inputs| inputs.song = with(Some(ROWS.clone())));
    bench.run(1.0);
    assert!(bench.feed.busy());
    bench.run(1.5);
    assert!(!bench.feed.busy());
    assert!(!bench.draw());
    assert!(apart(&before, &bench.pixels()).1 > 500);

    // Without motion the first picture is the last.
    let still = |rows| {
        let mut inputs = at(with(rows), WINDOW, 30.0, false);
        inputs.layout.still = true;
        let mut bench = open(inputs);
        assert!(bench.draw());
        assert!(!bench.feed.busy());
        bench
    };
    let mut bench = still(None);
    let before = bench.pixels();
    change(&bench, |inputs| inputs.song = with(Some(ROWS.clone())));
    bench.run(1.0 / 60.0);
    assert!(!bench.feed.busy());
    assert!(apart(&before, &bench.pixels()).1 > 500);
    let (most, _) = apart(&still(Some(ROWS.clone())).pixels(), &bench.pixels());
    assert!(most <= 1, "{most}");
}

#[test]
fn words_can_be_read() {
    for size in [[420, 880], [1600, 1000]] {
        let song = song(1, plain([255; 3]), Some(ROWS.clone()), 60.0);
        let mut bench = open(at(song, size, 30.0, true));
        bench.run(0.5);
        let [w, h] = size.map(|side| side as f32);
        let layout = bench.feed.get().layout;
        let words = placed(layout.size, layout.bar, 1.0).words.at;
        change(&bench, |inputs| inputs.layout.words = words);
        bench.run(1.0);
        let (least, most) = bench.range(words);
        // Light water keeps its shape there: a hard limit would make one flat tone of it.
        let spread = most - least;
        println!("{size:?}: {spread} from the darkest to the brightest under the words");
        assert!(spread >= 0.04, "{size:?}: the water is flat, {spread}");
        // The artist's line is white too, but only .77 of it covers the water.
        let under = 255.0 * most.powf(1.0 / 2.2);
        let artist = (255.0 * 0.77 + under * 0.23) as u8;
        let contrast = (luminance([artist, artist, artist, 255]) + 0.05) / (most + 0.05);
        println!("{size:?}: {most} under the words, {contrast} to the artist's line");
        assert!(contrast >= 4.5, "{size:?}: {contrast}");

        change(&bench, |inputs| {
            inputs.layout.words = Rect::default();
            inputs.layout.awake = true;
        });
        bench.run(1.0);
        let foot = Rect {
            x: 0.0,
            y: h - 110.0,
            w,
            h: 110.0,
        };
        let (_, most) = bench.range(foot);
        assert!(most <= 0.10, "{size:?}: {most} under the bar");
        save(&format!("bar-{}", size[0]), size, &bench.pixels());
    }
}

#[test]
fn a_glint_beside_the_words_stays_white() {
    let picture = |words: Rect| {
        let song = song(1, plain([240, 225, 200]), Some(ROWS.clone()), 60.0);
        let mut inputs = at(song, WINDOW, 15.0, true);
        inputs.layout.still = true;
        inputs.layout.words = words;
        let mut bench = open(inputs);
        assert!(bench.draw());
        bench.pixels()
    };
    let free = picture(Rect::default());
    let bright = |i: &usize| luminance(free[*i]) > 0.9;
    let glint: Vec<usize> = (420 * 960..600 * 960).filter(bright).collect();
    assert!(glint.len() > 20, "{} pixels", glint.len());
    // The words begin right under it, by half the height of the artist's line.
    let (x, y) = (glint[0] % 960, glint[glint.len() - 1] / 960);
    let shaded = picture(Rect {
        x: x as f32 - 100.0,
        y: y as f32 + 9.0,
        w: 200.0,
        h: 50.0,
    });
    let part = |pixels: &[[u8; 4]]| {
        let sum = |c: usize| glint.iter().map(|i| f32::from(pixels[*i][c])).sum::<f32>();
        [0, 1, 2].map(|c| sum(c) / glint.len() as f32)
    };
    let (before, now) = (part(&free), part(&shaded));
    let kept = [0, 1, 2].map(|c| now[c] / before[c]);
    println!("a glint keeps {kept:?}");
    assert!(kept.iter().all(|v| *v >= 0.7), "{kept:?}");
    assert!((kept[0] - kept[2]).abs() < 0.02, "{kept:?}");
}

#[test]
fn the_lake_is_never_black() {
    let covers = [
        ("black", paint([64, 64], |_, _| [0; 3])),
        ("white", paint([64, 64], |_, _| [255; 3])),
        ("grey", paint([64, 64], |_, _| [128; 3])),
        ("navy", paint([64, 64], |_, _| [10, 14, 30])),
        ("red and blue", red_and_blue([64, 64])),
    ];
    for (name, cover) in &covers {
        for place in [(0, 8), (7, 8)] {
            for second in [5.0, 40.0] {
                let song = song(1, read(cover), Some(ROWS.clone()), 60.0);
                let mut song = Arc::into_inner(song).unwrap();
                song.place = place;
                let mut bench = open(at(Arc::new(song), WINDOW, second, true));
                bench.run(1.0 / 60.0);
                let sleeve = bench.feed.get().layout.sleeve;
                let pixels = bench.pixels();
                let mut light: Vec<f32> = (0..WINDOW[1])
                    .flat_map(|y| (0..WINDOW[0]).map(move |x| [x, y, 1, 1]))
                    .filter(|part| !hidden(sleeve, *part))
                    .map(|[x, y, ..]| {
                        let [r, g, b, _] = pixels[(y * WINDOW[0] + x) as usize];
                        lab([r, g, b])[0]
                    })
                    .collect();
                light.sort_by(f32::total_cmp);
                let middle = light[light.len() / 2];
                println!("{name}, song {}, {second} s: {middle}", place.0);
                assert!(middle >= 0.17, "{name}, {place:?}, {second} s: {middle}");
            }
        }
    }
}

/// While the sleeve comes or goes one sees the lake behind it.
#[test]
fn a_sleeve_on_its_way_leaves_no_box() {
    let song = song(1, read(&red_and_blue([64, 64])), Some(ROWS.clone()), 60.0);
    let mut bench = open(at(song, WINDOW, 12.0, true));
    bench.run(1.0 / 60.0);
    let sleeve = bench.feed.get().layout.sleeve;
    let colours = |bench: &Bench| {
        let pixels = bench.pixels();
        let x = (sleeve.x + sleeve.w / 2.0) as u32;
        let column = (sleeve.y + 40.0) as u32..(sleeve.y + sleeve.h - 40.0) as u32;
        let mut all: Vec<_> = column
            .map(|y| pixels[(y * WINDOW[0] + x) as usize])
            .collect();
        all.sort_unstable();
        all.dedup();
        all.len()
    };
    assert_eq!(colours(&bench), 1, "what nobody sees is painted");
    change(&bench, |inputs| inputs.layout.there = 0.9);
    bench.run(1.0 / 60.0);
    let seen = colours(&bench);
    assert!(seen > 20, "a box of {seen} colours");
}

#[test]
fn a_still_picture_takes_one_draw() {
    let song = song(1, read(&red_and_blue([256, 256])), Some(ROWS.clone()), 60.0);
    let mut inputs = at(song, WINDOW, 40.0, true);
    inputs.layout.still = true;
    let start = inputs.clock.at;
    let mut bench = open(inputs);
    // The brightest place above the sleeve's middle, right of it or left.
    let light = |pixels: &[[u8; 4]]| {
        let bright = |i: &usize| pixels[*i][..3].iter().map(|v| u32::from(*v)).sum::<u32>();
        let most = (0..960 * 370).map(|i| bright(&i)).max().unwrap();
        let there: Vec<usize> = (0..960 * 370).filter(|i| bright(i) == most).collect();
        there.iter().map(|i| i % 960).sum::<usize>() as f32 / there.len() as f32
    };
    assert!(bench.draw());
    assert!(!bench.feed.busy());
    let first = bench.pixels();
    // It crosses .9 of the width in the whole song.
    let place = |along: f32| 480.0 + (along - 0.5) * 0.9 * 960.0;
    let got = light(&first);
    assert!(
        (got - place(40.0 / 60.0)).abs() < 12.0,
        "the light is at {got}"
    );
    assert!(!bench.draw());
    bench.feed.stir();
    // Early for another picture, but the target is new.
    bench.place = [961, 600];
    assert!(bench.draw());
    bench.place = WINDOW;
    bench.feed.stir();
    assert!(bench.draw());
    assert_eq!(apart(&first, &bench.pixels()), (0, 0));

    bench.feed.hold(start + Duration::from_secs(5));
    assert!(!bench.draw());
    bench.feed.stir();
    assert!(bench.draw());
    assert!(!bench.feed.busy());
    let got = light(&bench.pixels());
    assert!(
        (got - place(45.0 / 60.0)).abs() < 12.0,
        "the light is at {got}"
    );
}

#[test]
fn every_size_draws() {
    let covers = [
        read(&red_and_blue([128, 512])),
        read(&red_and_blue([512, 128])),
        Cover::plain([190, 197, 200]),
    ];
    let songs = covers.map(|cover| song(1, cover, Some(ROWS.clone()), 60.0));
    for size in [[320, 400], [320, 1200], [2560, 600]] {
        for song in &songs {
            for quality in [1.0, 0.36] {
                let mut inputs = at(song.clone(), size, 30.0, true);
                inputs.quality = quality;
                let mut bench = open(inputs);
                bench.run(2.0 / 60.0);
                let [w, h] = bench.size();
                let pixels = bench.pixels();
                let mean = mean(&pixels, w, [0, 0, w, h]);
                assert!(mean.iter().sum::<f32>() > 30.0, "{size:?}: {mean:?}");
            }
        }
    }
    let mut bench = open(at(songs[0].clone(), [900, 700], 30.0, true));
    for i in 1..=30 {
        let size = [900 - i * 17, 700 + i * 9];
        bench.place = size;
        change(&bench, |inputs| inputs.layout = stand(size, 0.25));
        bench.run(1.0 / 60.0);
        assert_eq!(bench.size(), size);
    }

    // What was made for the old size must be gone: without motion two pictures of a second are
    // the same.
    let still = |size: [u32; 2], quality| {
        let mut inputs = at(songs[0].clone(), size, 30.0, true);
        inputs.layout.still = true;
        inputs.quality = quality;
        let mut bench = open(inputs);
        assert!(bench.draw());
        bench
    };
    for (size, quality) in [([390, 970], 1.0), ([900, 700], 0.36)] {
        let mut bench = still([900, 700], 1.0);
        bench.place = size;
        change(&bench, |inputs| {
            inputs.layout = Layout {
                still: true,
                ..stand(size, 0.25)
            };
            inputs.quality = quality;
        });
        assert!(bench.draw());
        let fresh = still(size, quality);
        assert_eq!(bench.size(), fresh.size());
        let (most, _) = apart(&bench.pixels(), &fresh.pixels());
        assert!(most <= 1, "{size:?} at {quality}: {most}");
    }
}

// ---- Beside the approved page

/// A part of a run: this record from this second, for so many pictures.
struct Leg {
    /// Of `Shot::covers`.
    record: usize,
    from: f64,
    pictures: u32,
    playing: bool,
    /// Before the first of its pictures.
    press: Option<[f32; 2]>,
}

struct Shot {
    window: [u32; 2],
    covers: Vec<Painted>,
    place: (usize, usize),
    legs: Vec<Leg>,
}

fn shots() -> Vec<Shot> {
    let leg = |record, from, pictures| Leg {
        record,
        from,
        pictures,
        playing: true,
        press: None,
    };
    let shot = |covers, legs| Shot {
        window: WINDOW,
        covers,
        place: (0, 1),
        legs,
    };
    let night = paint([512, 512], |x, y| {
        // On the grid that the colours are read from. A smaller one, of a tenth of the side, lies
        // just where the palette changes its mind, and the page reads covers a little otherwise.
        let inside = |v: u32| (224..288).contains(&v);
        if inside(x) && inside(y) {
            [240, 140, 40]
        } else {
            [10, 14, 30]
        }
    });
    let pale = paint([512, 512], |x, y| {
        [240 - (x / 11) as u8, 225, 200 + (y / 11) as u8]
    });
    let whole = red_and_blue([512, 512]);
    vec![
        shot(vec![whole.clone()], vec![leg(0, 1.0, 180)]),
        shot(vec![whole.clone()], vec![leg(0, 26.0, 240)]),
        Shot {
            place: (7, 8),
            ..shot(vec![night], vec![leg(0, 40.0, 180)])
        },
        shot(
            vec![whole.clone(), pale],
            vec![leg(0, 26.0, 60), leg(1, 0.0, 51)],
        ),
        shot(
            vec![whole],
            vec![
                leg(0, 29.0, 60),
                Leg {
                    playing: false,
                    ..leg(0, 30.0, 240)
                },
            ],
        ),
        Shot {
            window: [420, 840],
            ..shot(
                vec![red_and_blue([512, 256])],
                vec![
                    leg(0, 30.0, 90),
                    Leg {
                        press: Some([80.0, 760.0]),
                        ..leg(0, 31.5, 30)
                    },
                ],
            )
        },
    ]
}

/// The record of all shots: its clouds start where the page's do.
const RECORD: &str = "Nobody\nA Record";

/// For `reference.cjs`, which has the commands.
#[test]
#[ignore = "writes a file for the reference pictures"]
fn write_the_scenes() {
    use serde_json::json;
    let hex = |bytes: &[u8]| bytes.iter().map(|v| format!("{v:02x}")).collect::<String>();
    let names = [
        ("loudness", Row::Loudness),
        ("sub", Row::Sub),
        ("bass", Row::Bass),
        ("lowmid", Row::LowMid),
        ("presence", Row::Presence),
        ("air", Row::Air),
        ("onset", Row::Onset),
    ];
    let data: serde_json::Map<String, serde_json::Value> = names
        .iter()
        .map(|(name, row)| (name.to_string(), hex(ROWS.row(*row)).into()))
        .collect();
    let shots: Vec<_> = shots()
        .iter()
        .map(|shot| {
            let covers: Vec<_> = shot
                .covers
                .iter()
                .map(|(size, rgba)| json!({ "size": size, "rgba": hex(rgba) }))
                .collect();
            let legs: Vec<_> = shot
                .legs
                .iter()
                .map(|leg| {
                    json!({
                        "record": leg.record,
                        "from": leg.from,
                        "pictures": leg.pictures,
                        "playing": leg.playing,
                        "press": leg.press,
                    })
                })
                .collect();
            json!({
                "window": shot.window,
                "place": shot.place,
                "covers": covers,
                "legs": legs,
            })
        })
        .collect();
    let all = json!({
        "id": format!("{:04x}", hash(RECORD) % 400),
        "length": 60.0,
        "rows": data,
        "shape": ROWS.shape(),
        "shots": shots,
    });
    std::fs::write(folder().join("scenes.json"), all.to_string()).unwrap();
}

/// The same run in the app.
fn run(shot: &Shot) -> Bench {
    let song_of = |record: usize| {
        let cover = read(&shot.covers[record]);
        let song = song(record as u64, cover, Some(ROWS.clone()), 60.0);
        let mut song = Arc::into_inner(song).unwrap();
        assert_eq!(&*song.record, RECORD);
        if record > 0 {
            song.record = "Another".into();
        }
        song.place = shot.place;
        Arc::new(song)
    };
    let first = &shot.legs[0];
    let mut bench = open(at(song_of(first.record), shot.window, first.from, true));
    let mut record = first.record;
    for (i, leg) in shot.legs.iter().enumerate() {
        if leg.record != record {
            record = leg.record;
            play(&bench, song_of(record));
        } else if !leg.playing {
            pause(&bench);
        }
        if let Some(at) = leg.press {
            let when = bench.feed.now();
            change(&bench, |inputs| inputs.press = Some(Touch { at, when }));
        }
        assert!(i == 0 || bench.feed.get().clock.heard(bench.feed.now()) - leg.from < 0.001);
        bench.run(f64::from(leg.pictures) / 60.0);
    }
    bench
}

const CELL: u32 = 6;

#[test]
fn it_looks_like_the_approved_page() {
    let reference = include_bytes!("still_water/reference.bin");
    let mut rest = &reference[..];
    let mut faults = Vec::new();
    for (i, shot) in shots().iter().enumerate() {
        let bench = run(shot);
        let pixels = bench.pixels();
        let [w, h] = shot.window;
        save(&format!("app-{}", i + 1), shot.window, &pixels);
        let (cells, after) = rest.split_at((w / CELL * (h / CELL) * 3) as usize);
        rest = after;
        let sleeve = bench.feed.get().layout.sleeve;
        // The page draws under its sleeve too.
        let mut apart = Vec::new();
        let mut map = Vec::new();
        for (n, want) in cells.as_chunks::<3>().0.iter().enumerate() {
            let n = n as u32;
            let part = [n % (w / CELL) * CELL, n / (w / CELL) * CELL, CELL, CELL];
            let got = mean(&pixels, w, part);
            let off: [f32; 3] =
                std::array::from_fn(|c| (got[c].round() - f32::from(want[c])).abs());
            let seen = !hidden(sleeve, part);
            if seen {
                apart.push((
                    off.iter().sum::<f32>() / 3.0,
                    off.into_iter().fold(0.0, f32::max),
                ));
            }
            let [r, g, b] = off.map(|v| if seen { (v * 10.0).min(255.0) as u8 } else { 0 });
            map.push([r, g, b, 255]);
        }
        let all = apart.len() as f32;
        let mean = apart.iter().map(|(mean, _)| mean).sum::<f32>() / all;
        let near = apart.iter().filter(|(_, most)| *most <= 12.0).count() as f32 / all;
        println!(
            "picture {}: mean {mean:.2}, {:.2}% near",
            i + 1,
            near * 100.0
        );
        if mean > 3.0 || near < 0.99 {
            save(&format!("apart-{}", i + 1), [w / CELL, h / CELL], &map);
            faults.push(format!(
                "{}: mean {mean:.2}, {:.2}% near",
                i + 1,
                near * 100.0
            ));
        }
    }
    assert!(rest.is_empty());
    assert!(faults.is_empty(), "{faults:?}");
}

/// What the drawing asks of the window's thread. Run alone and in release.
#[test]
#[ignore = "measures time"]
fn what_a_draw_costs() {
    let cover = red_and_blue([512, 512]);
    let mut bench = open(at(
        song(1, read(&cover), Some(ROWS.clone()), 60.0),
        [2699, 1518],
        30.0,
        true,
    ));
    bench.run(1.0);
    let timed = |bench: &mut Bench| {
        let next = bench.feed.now() + Duration::from_secs_f64(1.0 / 60.0);
        bench.feed.hold(next);
        let start = std::time::Instant::now();
        bench.draw();
        start.elapsed().as_secs_f64() * 1e3
    };
    let mut usual: Vec<f64> = (0..600).map(|_| timed(&mut bench)).collect();
    usual.sort_by(f64::total_cmp);
    println!("usual: {:.3} ms, 99%: {:.3}", usual[300], usual[594]);
    // Half an hour, fed in pieces of a second.
    let rate = 24_000;
    let mut builder = RowsBuilder::new(StreamSpec { rate, channels: 1 });
    let second: Vec<f32> = (0..rate).map(|i| (i as f32 * 0.03).sin() * 0.3).collect();
    (0..1800).for_each(|_| builder.feed(&second));
    let long = Arc::new(builder.finish().expect("rows"));
    play(&bench, song(2, read(&cover), Some(long), 1800.0));
    println!(
        "another record, half an hour long: {:.3} ms",
        timed(&mut bench)
    );
    assert!(luminance(bench.pixels()[0]).is_finite());
}

/// Three moments with the sleeve in its place, for people to look at.
#[test]
#[ignore = "writes pictures"]
fn show_the_lake() {
    // A made-up cover: a low sun over two hills. `u` and `v` go from 0 to 1.
    let drawing = |u: f32, v: f32| -> [f32; 3] {
        let edge = |d: f32| (0.5 - d / 0.004).clamp(0.0, 1.0);
        let mix =
            |a: [f32; 3], b: [f32; 3], t: f32| std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t);
        let mut c = mix([20.0, 62.0, 92.0], [214.0, 150.0, 104.0], v * v);
        let from_sun = ((u - 0.62).powi(2) + (v - 0.42).powi(2)).sqrt();
        c = mix(c, [240.0, 116.0, 48.0], edge(from_sun - 0.2));
        let hill = 0.68 + 0.07 * (u * 5.0 + 0.6).sin();
        c = mix(c, [34.0, 84.0, 88.0], edge(hill - v));
        let hill = 0.82 + 0.05 * (u * 7.0 + 3.0).sin();
        mix(c, [16.0, 36.0, 50.0], edge(hill - v))
    };
    let cover = paint([512, 512], |x, y| {
        drawing((x as f32 + 0.5) / 512.0, (y as f32 + 0.5) / 512.0).map(|v| v as u8)
    });
    let size = [1600, 1000];
    for (name, place, from) in [
        ("hushed", (0, 8), 7.0),
        ("storm", (2, 8), 28.0),
        ("evening", (7, 8), 41.0),
    ] {
        let song = song(1, read(&cover), Some(ROWS.clone()), 60.0);
        let mut song = Arc::into_inner(song).unwrap();
        song.place = place;
        let mut bench = open(at(Arc::new(song), size, from, true));
        bench.run(3.0);
        let mut pixels = bench.pixels();
        let sleeve = bench.feed.get().layout.sleeve;
        let [x, y, w, h] = [sleeve.x, sleeve.y, sleeve.w, sleeve.h].map(|v| v as usize);
        for (row, column) in (0..h).flat_map(|row| (0..w).map(move |column| (row, column))) {
            let (u, v) = (column as f32 / w as f32, row as f32 / h as f32);
            let [r, g, b] = drawing(u, v).map(|v| v as u8);
            pixels[(y + row) * size[0] as usize + x + column] = [r, g, b, 255];
        }
        save(name, size, &pixels);
    }
}

/// Pale water with the shade of the words, which should be no plate and have no edge.
#[test]
#[ignore = "writes pictures"]
fn show_the_shade_of_the_words() {
    let pale = paint([512, 512], |x, y| {
        [240 - (x / 11) as u8, 225, 200 + (y / 11) as u8]
    });
    for (name, from) in [("shade-hushed", 7.0), ("shade-storm", 28.0)] {
        let size = [1920, 1200];
        let mut inputs = at(
            song(1, read(&pale), Some(ROWS.clone()), 60.0),
            size,
            from,
            true,
        );
        let layout = inputs.layout;
        let at = placed(layout.size, layout.bar, 1.0).words.at;
        // Two lines of ordinary length.
        inputs.layout.words = Rect {
            y: at.y + at.h - 108.0,
            w: 520.0,
            h: 108.0,
            ..at
        };
        let mut bench = open(inputs);
        bench.run(3.0);
        save(name, size, &bench.pixels());
    }
}

/// Deterministic reference captures for changes to the lake renderer.
#[test]
#[ignore = "writes comparison pictures"]
fn compare_lake_pictures() {
    let dark = paint([512, 512], |x, y| {
        if (224..288).contains(&x) && (224..288).contains(&y) {
            [240, 140, 40]
        } else {
            [10, 14, 30]
        }
    });
    let pale = paint([512, 512], |x, y| {
        [240 - (x / 11) as u8, 225, 200 + (y / 11) as u8]
    });
    let colours = red_and_blue([512, 256]);
    let covers = [&dark, &pale, &colours];
    let songs: [Arc<Song>; 3] = std::array::from_fn(|i| {
        on(
            &format!("Record {i}"),
            song(i as u64, read(covers[i]), Some(ROWS.clone()), 60.0),
        )
    });
    for size in [[1600, 1000], [420, 880]] {
        for i in 0..songs.len() {
            let current = songs[i].clone();
            let next = songs[(i + 1) % songs.len()].clone();
            let mut bench = open(at(current, size, 28.0, true));
            bench.run(2.0);
            let name = format!("{}x{}-{i}", size[0], size[1]);
            save(&format!("{name}-steady"), size, &bench.pixels());
            let layout = bench.feed.get().layout;
            let at = placed(layout.size, layout.bar, 1.0).words.at;
            change(&bench, |inputs| {
                inputs.layout.words = Rect {
                    x: at.x,
                    y: at.y + at.h * 0.4,
                    w: at.w * 0.8,
                    h: at.h * 0.6,
                }
            });
            bench.run(0.5);
            save(&format!("{name}-words"), size, &bench.pixels());
            play(&bench, next);
            bench.run(0.75);
            save(&format!("{name}-change"), size, &bench.pixels());
        }
    }
}
