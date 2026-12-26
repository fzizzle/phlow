//! The answers of the approved page are in `reference`; `page.cjs` there makes them.

use std::f64::consts::{PI, TAU};
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Instant;

use phlow_audio::{Row, RowsBuilder, SongRows, StreamSpec};
use serde_json::{Value, json};

use super::*;
use crate::common::{Bench, Card, inputs, luminance, song, stereo};
use crate::{Clock, Layout, colour};

/// Above the lower edge of the window.
const BAR: f32 = 110.0;

// ---- Made-up covers

struct Fixture {
    name: String,
    size: [usize; 2],
    rgba: Vec<u8>,
    answer: Value,
}

fn whole(v: &Value) -> Vec<i64> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_i64().unwrap())
        .collect()
}

fn colour_of(v: &Value) -> [i64; 3] {
    whole(v).try_into().unwrap()
}

/// As `fixtures.js` of the approved page draws them, in whole numbers.
fn draw_shapes(cover: &Value) -> Vec<u8> {
    let size = whole(&cover["size"]);
    let (w, h) = (size[0], size[1]);
    let mut rgba = vec![255u8; (w * h * 4) as usize];
    let mut each = |change: &mut dyn FnMut(i64, i64, &mut [u8])| {
        for y in 0..h {
            for x in 0..w {
                change(x, y, &mut rgba[((y * w + x) * 4) as usize..][..3]);
            }
        }
    };
    let put = |pixel: &mut [u8], colour: [i64; 3]| {
        for (to, v) in pixel.iter_mut().zip(colour) {
            *to = v as u8;
        }
    };
    for shape in cover["shapes"].as_array().unwrap() {
        let has = |name: &str| shape.get(name).map(whole);
        let colour = || colour_of(&shape["color"]);
        if let Some(at) = has("rect") {
            let colour = colour();
            each(&mut |x, y, pixel| {
                if x >= at[0] && x < at[0] + at[2] && y >= at[1] && y < at[1] + at[3] {
                    put(pixel, colour);
                }
            });
        }
        if let Some(at) = has("disc") {
            let colour = colour();
            each(&mut |x, y, pixel| {
                if (x - at[0]).pow(2) + (y - at[1]).pow(2) <= at[2] * at[2] {
                    put(pixel, colour);
                }
            });
        }
        if let Some(at) = has("ramp") {
            let [p, q] = [0, 1].map(|i| colour_of(&shape["colors"][i]));
            each(&mut |x, y, pixel| {
                if x >= at[0] && x < at[0] + at[2] && y >= at[1] && y < at[1] + at[3] {
                    let down = y - at[1];
                    let last = at[3] - 1;
                    put(
                        pixel,
                        [0, 1, 2].map(|i| (p[i] * (last - down) + q[i] * down) / last),
                    );
                }
            });
        }
        if let Some(at) = has("line") {
            let colour = colour();
            let (dx, dy) = (at[2] - at[0], at[3] - at[1]);
            let n = dx * dx + dy * dy;
            each(&mut |x, y, pixel| {
                let t = (x - at[0]) * dx + (y - at[1]) * dy;
                let d = (x - at[0]) * dy - (y - at[1]) * dx;
                if t >= 0 && t <= n && 4 * d * d <= at[4] * at[4] * n {
                    put(pixel, colour);
                }
            });
        }
        if let Some(at) = has("type") {
            let colour = colour();
            for (k, bits) in (0..).zip(whole(&shape["letters"])) {
                each(&mut |x, y, pixel| {
                    let i = (x - at[0] - k * at[2] * 6).div_euclid(at[2]);
                    let j = (y - at[1]).div_euclid(at[2]);
                    let inside = (0..5).contains(&i) && (0..5).contains(&j);
                    if inside && bits >> (j * 5 + i) & 1 == 1 {
                        put(pixel, colour);
                    }
                });
            }
        }
        if let Some(grain) = shape.get("grain").and_then(Value::as_i64) {
            let mut q = shape["seed"].as_i64().unwrap();
            each(&mut |_, _, pixel| {
                q = (q * 1_103_515_245 + 12_345) % (1 << 31);
                let v = (q >> 16) % (2 * grain + 1) - grain;
                for to in pixel {
                    *to = (i64::from(*to) + v).clamp(0, 255) as u8;
                }
            });
        }
    }
    rgba
}

fn drawings() -> Vec<Fixture> {
    let file: Value = serde_json::from_str(include_str!("reference/covers.json")).unwrap();
    let covers = file["covers"].as_array().unwrap();
    assert_eq!(covers.len(), 12);
    covers
        .iter()
        .map(|cover| Fixture {
            name: cover["name"].as_str().unwrap().into(),
            size: [0, 1].map(|i| cover["size"][i].as_u64().unwrap() as usize),
            rgba: draw_shapes(cover),
            answer: cover["answer"].clone(),
        })
        .collect()
}

fn paint([w, h]: [u32; 2], colour: impl Fn(i32, i32) -> [u8; 3]) -> Vec<u8> {
    (0..h as i32)
        .flat_map(|y| (0..w as i32).map(move |x| (x, y)))
        .flat_map(|(x, y)| {
            let [r, g, b] = colour(x, y);
            [r, g, b, 255]
        })
        .collect()
}

/// The covers of the four pictures that are compared with the page.
fn painted(which: usize) -> ([u32; 2], Vec<u8>) {
    let disc = |x: i32, y: i32, cx: i32, cy: i32, r: i32| (x - cx).pow(2) + (y - cy).pow(2) < r * r;
    match which {
        0 => {
            let size = [512; 2];
            let colour = |x, y| {
                if disc(x, y, 200, 220, 90) {
                    [236, 214, 190]
                } else if x + y / 3 < 330 {
                    [196, 44, 34]
                } else {
                    [32, 62, 168]
                }
            };
            (size, paint(size, colour))
        }
        1 => {
            let size = [512; 2];
            let colour = |x: i32, y: i32| {
                if (300..351).contains(&x) && (190..241).contains(&y) {
                    [240, 130, 30]
                } else {
                    [10, 14, 30]
                }
            };
            (size, paint(size, colour))
        }
        2 => {
            let size = [512; 2];
            let colour = |x: i32, y: i32| {
                let body = (205..307).contains(&x) && y > 270;
                if disc(x, y, 256, 200, 60) || body {
                    [34, 30, 36]
                } else {
                    [250, 249, 246]
                }
            };
            (size, paint(size, colour))
        }
        _ => {
            let size = [512, 456];
            let colour = |x: i32, y: i32| {
                if disc(x, y, 330, 180, 70) {
                    [230, 190, 70]
                } else if y > 300 + (x - 200).abs() / 4 {
                    [40, 70, 52]
                } else {
                    [(90 + y / 6) as u8, (130 + y / 8) as u8, 150]
                }
            };
            (size, paint(size, colour))
        }
    }
}

fn cover_of((size, rgba): &([u32; 2], Vec<u8>)) -> Cover {
    Cover::read(rgba, *size, true).unwrap()
}

// ---- Made-up songs

/// Each song is measured once.
fn loud() -> Arc<SongRows> {
    static ROWS: OnceLock<Arc<SongRows>> = OnceLock::new();
    ROWS.get_or_init(|| {
        stereo(92.0, |t| {
            let tone = |hz: f64| (t * hz * TAU).sin();
            let swell = 0.7 + 0.3 * (t / 7.0).sin();
            let kick = 0.9 * (-9.0 * (t % 0.5)).exp() * tone(52.0);
            let middle = 0.3 * tone(110.0) + kick;
            let lead = 0.25 * tone([440.0, 660.0, 880.0, 330.0][(t * 2.0) as usize % 4]);
            let hat = 0.3 * (-30.0 * (t % 0.25)).exp() * tone(8000.0) + 0.06 * tone(3000.0);
            let side = (0.1 + 0.9 * (t / 9.0).sin().powi(2)) * (lead + hat);
            [1.0, -1.0].map(|way| (0.3 * swell * (middle + lead + hat + way * side)) as f32)
        })
    })
    .clone()
}

fn soft() -> Arc<SongRows> {
    static ROWS: OnceLock<Arc<SongRows>> = OnceLock::new();
    ROWS.get_or_init(|| {
        stereo(124.0, |t| {
            let tone = |hz: f64| (t * hz * TAU).sin();
            let swell = 0.6 + 0.4 * (t / 5.0).sin();
            let middle = tone(220.0) + 0.5 * tone(330.0) + 0.3 * tone(1200.0) + 0.3 * tone(90.0);
            let side = 0.6 * (t / 11.0).cos().powi(2) * tone(275.0);
            [1.0, -1.0].map(|way| (0.07 * swell * (middle + way * side)) as f32)
        })
    })
    .clone()
}

/// The page is asked for a second after the last row, which has to be in the song.
fn length(rows: &SongRows) -> f64 {
    rows.frames() as f64 / 60.0 + 2.0
}

fn seconds(rows: &SongRows) -> [f64; 20] {
    let last = (rows.frames() - 1) as f64 / 60.0;
    std::array::from_fn(|i| match i {
        0 => 0.0,
        1 => 0.31,
        18 => last,
        19 => last + 1.0,
        _ => last * i as f64 / 18.7 + 0.0137 * i as f64,
    })
}

/// Song, second and cover of the four pictures.
const PICTURES: [(usize, f64, usize); 4] =
    [(0, 40.0, 0), (0, 70.0, 1), (1, 100.0, 2), (0, 20.0, 3)];
const WINDOW: [u32; 2] = [960, 600];

fn songs() -> [Arc<SongRows>; 2] {
    [loud(), soft()]
}

fn silence(frames: usize) -> SongRows {
    let mut builder = RowsBuilder::new(StreamSpec {
        rate: 60,
        channels: 1,
    });
    builder.feed(&vec![0.0; frames]);
    builder.finish().unwrap()
}

/// What `page.cjs` reads. Run it when a song, a cover or a second changes:
/// `cargo test -p phlow-scenes write_the_songs -- --ignored`
#[test]
#[ignore = "it writes a file"]
fn write_the_songs() {
    let hex = |bytes: &[u8]| -> String { bytes.iter().map(|v| format!("{v:02x}")).collect() };
    let songs = songs().map(|rows| {
        let all: Vec<u8> = Row::ALL
            .iter()
            .flat_map(|&row| rows.row(row))
            .copied()
            .collect();
        json!({
            "frames": rows.frames(),
            "length": length(&rows),
            "rows": hex(&all),
            "seconds": seconds(&rows),
        })
    });
    let pictures = PICTURES.map(|(song, second, cover)| {
        let (size, rgba) = painted(cover);
        json!({
            "song": song,
            "second": second,
            "window": WINDOW,
            "cover": { "size": size, "rgba": hex(&rgba) },
        })
    });
    let folder = match std::env::var_os("CARGO_TARGET_DIR") {
        Some(folder) => PathBuf::from(folder),
        None => PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target"),
    };
    let text = json!({ "songs": songs, "pictures": pictures }).to_string();
    std::fs::write(folder.join("counterpoint.json"), text).unwrap();
}

fn reference(name: &str) -> Vec<u8> {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/src/counterpoint/reference/");
    std::fs::read(format!("{folder}{name}")).unwrap()
}

// ---- What a cover gives

#[test]
fn the_drawings_are_those_of_the_file() {
    for cover in drawings() {
        let sum = cover.rgba.iter().fold(2_166_136_261u32, |sum, &v| {
            (sum ^ u32::from(v)).wrapping_mul(16_777_619)
        });
        assert_eq!(cover.answer["checksum"], sum, "{}", cover.name);
    }
}

#[test]
fn covers_give_the_look_of_the_reference() {
    for cover in drawings() {
        let look = choose(&cover.rgba, cover.size[0], cover.size[1]);
        let seen = json!({ "inks": look.inks, "crop": look.crop, "tones": look.tones });
        for part in ["inks", "crop", "tones"] {
            assert_eq!(seen[part], cover.answer[part], "{part} of {}", cover.name);
        }
    }
}

#[test]
fn odd_covers_have_a_look() {
    let mut dice = 7u64;
    let mut noise = || {
        dice = dice * 16_807 % 2_147_483_647;
        (dice >> 16) as u8
    };
    let noise: Vec<u8> = (0..128 * 128)
        .flat_map(|_| [noise(), noise(), noise(), 255])
        .collect();
    let plain = |v: u8| paint([128, 128], |_, _| [v; 3]);
    // The crop and the tones that the page gives.
    let odd = [
        (
            [1, 1],
            paint([1, 1], |_, _| [128; 3]),
            [0.52, 0.56, 0.5, 0.87, 0.28, 0.73],
        ),
        (
            [1, 128],
            paint([1, 128], |_, y| [y as u8 * 2, 60, 40]),
            [0.5, 0.5, 0.5, 0.84, 0.08, 0.53],
        ),
        (
            [128, 1],
            paint([128, 1], |x, _| [x as u8 * 2, 60, 40]),
            [0.5, 0.5, 0.54, 0.84, 0.08, 0.53],
        ),
        (
            [2, 2],
            paint([2, 2], |x, y| [200 * x as u8, 90 * y as u8, 40]),
            [0.56, 0.46, 0.54, 0.84, 0.04, 0.49],
        ),
        (
            [128, 32],
            paint([128, 32], |x, y| [x as u8 * 2, y as u8 * 7, 40]),
            [0.46, 0.57, 0.54, 0.85, 0.04, 0.8],
        ),
        ([128, 128], plain(0), [0.5, 0.49, 0.27, 0.64, 0.04, 0.49]),
        ([128, 128], plain(255), [0.5, 0.5, 0.54, 0.9, 0.49, 0.94]),
        ([128, 128], plain(119), [0.5, 0.5, 0.54, 0.85, 0.24, 0.69]),
        ([128, 128], noise, [0.48, 0.48, 0.38, 0.89, 0.08, 0.92]),
    ];
    for (i, ([w, h], rgba, known)) in odd.into_iter().enumerate() {
        let look = choose(&rgba, w, h);
        let seen = [look.crop.as_slice(), &look.tones].concat();
        assert_eq!(seen, known, "cover {i}");
        assert!(look.crop.iter().all(|v| (0.0..=1.0).contains(v)));
        assert!(look.tones[1] - look.tones[0] >= 0.44);
        assert!(colour::lab(look.inks[0])[0] >= 0.25, "cover {i}: {look:?}");
    }
}

#[test]
fn a_large_cover_is_reduced() {
    let read = |size: [u32; 2], colour: fn(i32, i32) -> [u8; 3]| {
        reduce(picture(&cover_of(&(size, paint(size, colour)))))
    };
    let (rgba, w, h) = read([512, 457], |x, _| [x as u8, 0, 0]);
    assert_eq!((w, h, rgba.len()), (128, 114, 128 * 114 * 4));
    // The mean of 0 to 3 is 1.5: halves go to the even side, as in the page's picture.
    assert_eq!([rgba[0], rgba[4]], [2, 6]);
    let small = |x: i32, y: i32| [x as u8, y as u8, 9];
    assert_eq!(read([100, 40], small), (paint([100, 40], small), 100, 40));
    let quarters = |x: i32, y: i32| {
        [[200, 10, 20], [30, 180, 40]][(x > 255) as usize].map(|v: u8| v / (1 + (y > 255) as u8))
    };
    let (rgba, w, h) = read([512, 512], quarters);
    assert_eq!((w, h), (128, 128));
    assert!(
        rgba == paint([128, 128], |x, y| {
            [[200, 10, 20], [30, 180, 40]][(x > 31 + 32) as usize]
                .map(|v: u8| v / (1 + (y > 63) as u8))
        })
    );
}

/// `cargo test --release -p phlow-scenes how_long -- --ignored --nocapture`
#[test]
#[ignore = "a timing"]
fn how_long_a_look_takes() {
    let covers = drawings();
    let mut took: Vec<f64> = (0..10)
        .flat_map(|_| &covers)
        .map(|cover| {
            let start = Instant::now();
            std::hint::black_box(choose(&cover.rgba, cover.size[0], cover.size[1]));
            start.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    took.sort_by(f64::total_cmp);
    println!(
        "a look takes {:.2} ms, at most {:.2}",
        took[took.len() / 2],
        took[took.len() - 1]
    );
}

// ---- Where everything is

/// In the order of `page.cjs`, and which of them are angles.
fn numbers(pose: &Pose) -> Vec<(f64, bool)> {
    let straight = [pose.progress, pose.power, pose.beat, pose.air, pose.drive];
    let waves = [
        pose.width, pose.low, pose.mid, pose.high, pose.tilt, pose.rock, pose.roll,
    ];
    let round = [pose.disc, pose.lights[0], pose.lights[1]];
    let straight = straight.into_iter().chain(pose.tone).chain(waves);
    let round = round.into_iter().chain(pose.sheens);
    straight
        .map(|v| (v, false))
        .chain(round.map(|v| (v, true)))
        .collect()
}

#[test]
fn the_pose_is_that_of_the_page() {
    let bytes = reference("poses.bin");
    let known: Vec<f64> = bytes
        .as_chunks()
        .0
        .iter()
        .map(|v| f64::from_le_bytes(*v))
        .collect();
    let mut widths = Vec::new();
    let mut known = known.as_chunks::<23>().0.iter();
    // The soft song has nothing in its highest band but rounding, which each kind of processor
    // does in its own way, and a band is measured against its own loudest row.
    for (rows, slack) in songs().into_iter().zip([0.0, 0.02]) {
        let sums = Sums::new(&rows).unwrap();
        for second in seconds(&rows) {
            let heard = Heard {
                rows: &rows,
                sums: &sums,
            };
            let pose = Pose::at(Some(heard), second, length(&rows), false);
            let known = known.next().unwrap();
            for (i, ((seen, round), known)) in numbers(&pose).into_iter().zip(known).enumerate() {
                let near = slack + if round { 1e-3 } else { 1e-4 };
                assert!(
                    (seen - known).abs() < near,
                    "number {i} at {second}: {seen}, not {known}"
                );
            }
            widths.push(known[9]);
        }
    }
    assert!(known.next().is_none());
    let span =
        widths.iter().copied().fold(0.0, f64::max) - widths.iter().copied().fold(1.0, f64::min);
    assert!(span >= 0.2, "the width spans only {span}");
}

#[test]
fn a_second_gives_one_pose() {
    let rows = loud();
    let sums = Sums::new(&rows).unwrap();
    let at = |second| {
        let heard = Heard {
            rows: &rows,
            sums: &sums,
        };
        Pose::at(Some(heard), second, 92.0, false)
    };
    let first = at(61.3);
    for second in [0.0, 91.0, 61.2, 5.0] {
        assert!(at(second) != first);
    }
    assert_eq!(at(61.3), first);
}

#[test]
fn songs_without_numbers() {
    let zeros = [1, 119, 600].map(silence);
    assert!(zeros[0].frames() == 1 && zeros[1].frames() == 119);
    for length in [0.0, 10.0, -3.0, f64::NAN] {
        for second in [0.0, 5.0, 11.0, 1e9, -4.0, f64::NAN] {
            for still in [false, true] {
                let none = Pose::at(None, second, length, still);
                assert!(numbers(&none).iter().all(|(v, _)| v.is_finite()));
                for rows in &zeros {
                    let sums = Sums::new(rows).unwrap();
                    let heard = Heard { rows, sums: &sums };
                    let pose = Pose::at(Some(heard), second, length, still);
                    assert!(numbers(&pose).iter().all(|(v, _)| v.is_finite()));
                    assert_eq!(pose.progress, none.progress);
                }
            }
        }
    }
    assert_eq!(Pose::at(None, 5.0, 10.0, false).progress, 0.5);
    assert_eq!(Pose::at(None, 5.0, 0.0, false).progress, 0.0);
}

#[test]
fn it_goes_the_shorter_way() {
    let mut from = Pose::at(None, 0.0, 10.0, false);
    let mut to = Pose::at(None, 10.0, 10.0, false);
    (from.disc, to.disc) = (209.7, 0.0);
    (from.lights[1], to.sheens[0]) = (-40.0, 77.0);
    assert_eq!(from.toward(&to, 0.0), from);
    assert_eq!(from.toward(&to, 1.0), to);
    let (mut last, mut way) = (from.disc, 0.0);
    for i in 1..=100 {
        let disc = from.toward(&to, f64::from(i) / 100.0).disc;
        assert!((disc - 209.7).abs() <= PI || disc.abs() <= PI, "{disc}");
        way += ((disc - last + PI).rem_euclid(TAU) - PI).abs();
        last = disc;
    }
    assert!(
        (way - 209.7 % TAU).abs() < 1e-6 && (way - 2.355).abs() < 1e-3,
        "{way}"
    );
    assert!((from.toward(&to, 0.5).progress - 0.5).abs() < 1e-9);
}

// ---- The place

#[test]
fn the_sleeve_stands_as_on_the_page() {
    let known = [
        ([1600.0, 1000.0], 890.0, [540.0, 134.6, 520.0], [74.5, 26.0]),
        (
            [3840.0, 2160.0],
            2050.0,
            [1358.4, 362.5, 1123.2],
            [160.9, 44.0],
        ),
        ([900.0, 420.0], 310.0, [363.5, 45.3, 173.0], [31.3, 14.0]),
        ([420.0, 880.0], 758.0, [71.4, 213.5, 277.2], [42.0, 14.9]),
        ([320.0, 400.0], 288.0, [83.0, 44.5, 154.0], [29.8, 14.0]),
    ];
    for (size, bar, sleeve, type_size) in known {
        let Place {
            sleeve: seen,
            words,
        } = place(&Space {
            size,
            bar,
            ratio: 1.0,
        });
        let seen = [seen.x, seen.y, seen.w, seen.h];
        let [x, y, side] = sleeve;
        let near = |a: f32, b: f32, by: f32| (a - b).abs() <= by;
        assert!(
            seen.iter()
                .zip([x, y, side, side])
                .all(|(&a, b)| near(a, b, 0.2)),
            "{size:?}: {seen:?}"
        );
        assert!(
            near(words.title, type_size[0], 0.1) && near(words.credit, type_size[1], 0.1),
            "{size:?}: {words:?}"
        );
        assert!(words.long[1] < words.long[0] && words.long[0] < words.title);
    }
}

#[test]
fn every_cover_fits() {
    let sizes = [
        [320.0, 400.0],
        [420.0, 880.0],
        [900.0, 420.0],
        [1600.0, 1000.0],
        [3840.0, 2160.0],
    ];
    for size in sizes {
        for ratio in [0.25, 1.0, 4.0] {
            let bar = size[1] - BAR;
            let Place { sleeve, words } = place(&Space { size, bar, ratio });
            let what = format!("{size:?}, {ratio}: {sleeve:?} {words:?}");
            assert!((sleeve.w / sleeve.h - ratio).abs() < 0.01, "{what}");
            assert!(sleeve.x >= 0.0 && sleeve.y >= 0.0, "{what}");
            assert!(sleeve.x + sleeve.w <= size[0], "{what}");
            assert!(words.at.y > sleeve.y + sleeve.h, "{what}");
            let lines = 1.04 * words.title + 0.014 * size[1] + 1.3 * words.credit;
            assert!(words.at.y + lines <= bar, "{what}");
        }
    }
}

// ---- The picture

/// The song from its beginning in a window of this size, laid out as the app does it.
fn stage(song: Arc<Song>, size: [u32; 2]) -> Inputs {
    let size = size.map(|side| side as f32);
    let ratio = song.cover.ratio;
    let mut inputs = inputs(song, size);
    lay_out(&mut inputs.layout, size, ratio);
    inputs
}

fn lay_out(layout: &mut Layout, size: [f32; 2], ratio: f32) {
    let bar = size[1] - BAR;
    let Place { sleeve, words } = place(&Space { size, bar, ratio });
    (layout.size, layout.bar) = (size, bar);
    (layout.sleeve, layout.words) = (sleeve, words.at);
}

/// A bench whose time stands.
fn bench(scene: &Scene, inputs: Inputs, size: [u32; 2]) -> Bench {
    let start = inputs.clock.at;
    let bench = Bench::new(scene, inputs, size);
    bench.feed.hold(start);
    bench
}

/// Changes the inputs and draws them at this second, a little later.
fn show(bench: &mut Bench, second: f64, playing: bool, change: impl FnOnce(&mut Inputs)) {
    let now = bench.feed.now() + Duration::from_millis(17);
    bench.feed.hold(now);
    let mut inputs = (*bench.feed.get()).clone();
    inputs.clock = Clock {
        position: second,
        at: now,
        playing,
    };
    change(&mut inputs);
    bench.feed.set(inputs);
    assert!(bench.draw());
}

/// The same song in its place, with these rows.
fn measured(song: &Song, rows: Arc<SongRows>) -> Arc<Song> {
    Arc::new(Song {
        key: song.key,
        record: song.record.clone(),
        seed: song.seed.clone(),
        cover: song.cover.clone(),
        rows: Some(rows),
        length: song.length,
        place: song.place,
    })
}

fn inside(rect: Rect, by: f32, x: f32, y: f32) -> bool {
    x > rect.x + by && x < rect.x + rect.w - by && y > rect.y + by && y < rect.y + rect.h - by
}

/// The pixels with their middles in the window.
fn spots(bench: &Bench) -> impl Iterator<Item = ([f32; 2], [u8; 4])> {
    let ([w, h], size) = (bench.size(), bench.feed.get().layout.size);
    let (x, y) = (size[0] / w as f32, size[1] / h as f32);
    let at = move |i: usize| {
        let (i, w) = (i as u32, w);
        [((i % w) as f32 + 0.5) * x, ((i / w) as f32 + 0.5) * y]
    };
    bench
        .pixels()
        .into_iter()
        .enumerate()
        .map(move |(i, pixel)| (at(i), pixel))
}

#[test]
fn it_draws_everything() {
    let sizes = [
        [320, 400],
        [420, 880],
        [900, 420],
        [1600, 1000],
        [2560, 600],
    ];
    let covers = [
        cover_of(&([128, 512], paint([128, 512], |x, y| [x as u8, y as u8, 90]))),
        cover_of(&painted(0)),
        cover_of(&([512, 128], paint([512, 128], |x, y| [x as u8, y as u8, 90]))),
        cover_of(&([1, 1], vec![200, 90, 30, 255])),
        Cover::plain([70, 74, 80]),
    ];
    let first = song(1, Cover::plain([9; 3]), None, 0.0);
    let mut bench = bench(&SCENE, stage(first, sizes[0]), sizes[0]);
    assert!(bench.draw());
    for (key, cover) in (2..).zip(covers) {
        let quiet = song(key, cover, None, 0.0);
        let loud = measured(&quiet, loud());
        for size in sizes {
            for song in [&quiet, &loud] {
                for quality in [1.0, 0.36] {
                    bench.place = size;
                    show(&mut bench, 30.0, true, |inputs| {
                        lay_out(
                            &mut inputs.layout,
                            size.map(|side| side as f32),
                            song.cover.ratio,
                        );
                        inputs.song = song.clone();
                        inputs.quality = quality;
                    });
                }
            }
        }
        // Before the window has a place for anything.
        show(&mut bench, 31.0, false, |inputs| {
            inputs.layout.sleeve = Rect::default();
            inputs.layout.size = [0.0; 2];
        });
    }
}

#[test]
fn it_moves_and_rests() {
    let song = song(1, cover_of(&painted(0)), Some(loud()), 92.0);
    let mut bench = bench(&SCENE, stage(song, [640, 400]), [640, 400]);
    show(&mut bench, 20.0, true, |_| ());
    let first = bench.pixels();
    assert!(bench.feed.busy());
    show(&mut bench, 24.0, true, |_| ());
    assert!(bench.pixels() != first);
    show(&mut bench, 20.0, false, |_| ());
    assert!(bench.pixels() == first);
    assert!(!bench.feed.busy());
    bench.feed.hold(bench.feed.now() + Duration::from_secs(5));
    assert!(!bench.draw());
}

/// The largest difference of the means of cells of 48x48 pixels, in any channel.
fn jump(size: [u32; 2], a: &[[u8; 4]], b: &[[u8; 4]]) -> f64 {
    let wide = size[0] as usize;
    let across = wide.div_ceil(48);
    let mut cells = vec![([0i64; 3], 0i64); across * size[1].div_ceil(48) as usize];
    for (i, (a, b)) in a.iter().zip(b).enumerate() {
        let (sum, count) = &mut cells[i / wide / 48 * across + i % wide / 48];
        for ((sum, a), b) in sum.iter_mut().zip(a).zip(b) {
            *sum += i64::from(*a) - i64::from(*b);
        }
        *count += 1;
    }
    let means = cells
        .iter()
        .flat_map(|(sum, count)| sum.map(|sum| sum as f64 / *count as f64));
    means.map(f64::abs).fold(0.0, f64::max)
}

#[test]
fn late_numbers_do_not_make_it_jump() {
    const SIZE: [u32; 2] = [640, 400];
    let bare = song(1, cover_of(&painted(0)), None, 124.0);
    let full = measured(&bare, soft());
    for (playing, still) in [(true, false), (false, false), (true, true)] {
        let what = format!("playing {playing}, still {still}");
        let mut late = bench(&SCENE, stage(bare.clone(), SIZE), SIZE);
        show(&mut late, 120.0, playing, |inputs| {
            inputs.layout.still = still
        });
        let clock = late.feed.get().clock;
        let mut early = stage(full.clone(), SIZE);
        (early.clock, early.layout.still) = (clock, still);
        let mut early = bench(&SCENE, early, SIZE);
        let mut last = late.pixels();
        late.feed.set(Inputs {
            song: full.clone(),
            ..(*late.feed.get()).clone()
        });
        let mut largest: f64 = 0.0;
        for i in 1..=90 {
            let passed = f64::from(i) / 60.0;
            let now = clock.at + Duration::from_secs_f64(passed);
            late.feed.hold(now);
            early.feed.hold(now);
            late.draw();
            early.draw();
            let pixels = late.pixels();
            if still {
                assert!(!late.feed.busy(), "{what}: it is there in one picture");
                break;
            }
            largest = largest.max(jump(SIZE, &last, &pixels));
            last = pixels;
            if !playing {
                assert!(late.feed.busy() == (passed < 1.19), "{what}: {passed}");
            }
        }
        assert!(largest <= 10.0, "{what}: it jumps by {largest}");
        assert!(still || largest > 0.1, "{what}: nothing moved");
        let same = late
            .pixels()
            .iter()
            .zip(early.pixels())
            .all(|(a, b)| a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 1));
        assert!(same, "{what}: it ends elsewhere");
    }
}

/// The scene with a stock that gives back half the light.
fn dimmed(feed: Arc<Feed>) -> Arc<Build> {
    Arc::new(move |device, queue| {
        let mut scene = Counterpoint::new(feed.clone(), device, queue)?;
        let mut look = scene.shown.look.clone();
        look.crop[3] *= 0.5;
        scene.shown = Arc::new(Prepared {
            song: scene.shown.song.clone(),
            look,
            sums: Sums::new(&loud()),
        });
        Ok(Box::new(scene))
    })
}

#[test]
fn wide_covers_show_their_sheets() {
    let size = [1600, 1000];
    let shape = [512, 171];
    let cover = cover_of(&(shape, paint(shape, |x, y| [(x / 3) as u8, y as u8, 120])));
    let song = song(1, cover, Some(loud()), 92.0);
    let both = [
        SCENE,
        Scene {
            build: dimmed,
            ..SCENE
        },
    ]
    .map(|scene| {
        let mut bench = bench(&scene, stage(song.clone(), size), size);
        show(&mut bench, 45.0, true, |_| ());
        bench
    });
    let sleeve = both[0].feed.get().layout.sleeve;
    let other = both[1].pixels();
    let (mut sheets, mut all) = (0, 0);
    for (([x, y], pixel), other) in spots(&both[0]).zip(other) {
        if !inside(sleeve, 0.0, x, y) {
            all += 1;
            sheets += i32::from(pixel.iter().zip(other).any(|(a, b)| a.abs_diff(b) > 3));
        }
    }
    let share = f64::from(sheets) / f64::from(all);
    println!("beside a wide cover {:.1}% are sheets", share * 100.0);
    assert!(share >= 0.04, "{share}");
}

const GROUND: [u8; 3] = [225, 215, 200];

/// The scene with a cover that is only ground, but the colours and the detail of its song's.
fn bare(feed: Arc<Feed>) -> Arc<Build> {
    Arc::new(move |device, queue| {
        let mut scene = Counterpoint::new(feed.clone(), device, queue)?;
        let size = [scene.cover.texture.width(), scene.cover.texture.height()];
        let ground = cover_of(&(size, paint(size, |_, _| GROUND)));
        scene.cover = scene.kit.upload(queue, picture(&ground));
        let views = [&scene.cover.view, &scene.silk.view, &scene.grain.view];
        scene.images = scene.kit.images(&scene.pass, &views);
        Ok(Box::new(scene))
    })
}

/// How far two scenes with the same inputs are apart at each pixel, all channels together.
fn between(other: fn(Arc<Feed>) -> Arc<Build>, inputs: &Inputs) -> ([u32; 2], Vec<f64>) {
    let size = inputs.layout.size.map(|side| side as u32);
    let mut size_drawn = size;
    let [a, b] = [SCENE.build, other].map(|build| {
        let mut bench = bench(&Scene { build, ..SCENE }, inputs.clone(), size);
        assert!(bench.draw());
        size_drawn = bench.size();
        bench.pixels()
    });
    let apart = |(a, b): (&[u8; 4], &[u8; 4])| -> f64 {
        a.iter()
            .zip(b)
            .map(|(a, b)| f64::from(a.abs_diff(*b)))
            .sum()
    };
    (size_drawn, a.iter().zip(&b).map(apart).collect())
}

#[test]
fn the_detail_keeps_its_shape() {
    let (size, shape) = ([1600, 1000], [512, 256]);
    let rgba = paint(shape, |x, y| {
        // Its middle lies between four points.
        let (dx, dy) = (2 * x - 511, 2 * y - 255);
        if dx * dx + dy * dy <= 80 * 80 {
            [40, 30, 30]
        } else {
            GROUND
        }
    });
    let song = song(1, cover_of(&(shape, rgba)), None, 60.0);
    let look = prepared(&song, &(), &[]).look;
    let mut inputs = stage(song, size);
    inputs.layout.sleeve.x = size[0] as f32;
    let (drawn, apart) = between(bare, &inputs);

    let pose = Pose::at(None, 0.0, 60.0, false);
    let print = Print::new(&pose, &look, &inputs.layout, drawn, shape);
    let [step, x0, y0, _] = print.frame;
    let sheet = print.sheets[2];
    // The disc on the middle sheet: its middle, and its radius in pixels.
    let on_sheet = |of: f64, long: f64| (0.5 - of) * long / 256.0 / (look.crop[2] * 0.42);
    let (qx, qy) = (on_sheet(look.crop[0], 512.0), on_sheet(look.crop[1], 256.0));
    let (sin, cos) = sheet.angle.sin_cos();
    let middle = [
        (sheet.at[0] + sheet.radius * (cos * qx + sin * qy) - x0) / step,
        (sheet.at[1] + sheet.radius * (cos * qy - sin * qx) - y0) / step,
    ];
    let radius = 40.0 / 256.0 / (look.crop[2] * 0.42) * sheet.radius / step;
    // Where the difference ends in this direction, over a few lines beside each other. `page` is
    // how far the approved page's own two pictures are apart there: little below, where the light
    // is held for the words.
    let edge = |dx: f64, dy: f64, page: f64| -> f64 {
        let along = |far: f64| -> f64 {
            let one = |aside: i32| {
                let x = middle[0] + dx * far - dy * f64::from(aside);
                let y = middle[1] + dy * far + dx * f64::from(aside);
                apart[y as usize * drawn[0] as usize + x as usize]
            };
            (-3..=3).map(one).sum()
        };
        let full = along(radius * 0.85);
        println!("the disc shows by {:.1}, on the page by {page}", full / 7.0);
        assert!((full / 7.0 / page - 1.0).abs() < 0.15, "not as on the page");
        let mut far = radius * 0.85;
        while along(far) > full / 2.0 {
            far += 0.25;
            assert!(far < radius * 1.3, "it has no edge");
        }
        far
    };
    let (right, high) = (
        edge(1.0, 0.0, 75.3),
        edge(0.0, 1.0, 18.4) + edge(0.0, -1.0, 123.4),
    );
    println!("the disc reaches {right} to the right of {radius:.1}, and is {high} high");
    assert!((right / high * 2.0 - 1.0).abs() < 0.05, "{right}, {high}");
    assert!(
        (right / radius - 1.0).abs() < 0.05,
        "{right} is not {radius}"
    );
}

#[test]
fn edges_stay_smooth() {
    let song = song(1, cover_of(&painted(0)), None, 60.0);
    let look = prepared(&song, &(), &[]).look;
    let print = |second: f64, layout: &Layout, size: [u32; 2]| {
        let pose = Pose::at(None, second, 60.0, false);
        Print::new(&pose, &look, layout, size, [512, 512])
    };
    let slow = fit([1600, 1000], MOST, 0.36);
    for (window, size) in [
        ([480, 300], [480, 300]),
        ([1600, 1000], slow),
        ([1920, 1080], [1349, 758]),
    ] {
        let layout = stage(song.clone(), window).layout;
        for second in [0.0, 30.0, 60.0] {
            for sheet in print(second, &layout, size).sheets {
                assert!(sheet.edge >= 0.58 * sheet.px, "{size:?}: {sheet:?}");
            }
            if size == [1349, 758] {
                assert_eq!(print(second, &layout, size).sheets[3].edge, 0.0038);
            }
        }
    }

    // In the picture. Room and grain are the same in both, so the difference is all sheet.
    for quality in [1.0, 0.36] {
        let mut inputs = stage(song.clone(), [480, 300]);
        inputs.quality = quality;
        inputs.layout.sleeve = Rect {
            x: 480.0,
            y: 42.0,
            w: 156.0,
            h: 156.0,
        };
        let (size, apart) = between(dimmed, &inputs);
        let print = print(0.0, &inputs.layout, size);
        let [step, x0, y0, _] = print.frame;
        let disc = print.sheets[3];
        let radius = disc.radius / step;
        let (cx, cy) = ((disc.at[0] - x0) / step, (disc.at[1] - y0) / step);
        let (mut rows, mut smooth) = (0, 0);
        for y in 0..size[1] {
            let off = (f64::from(y) + 0.5 - cy) / radius;
            if off.abs() > 0.7 {
                continue;
            }
            // The first pixel whose middle is inside the left rim.
            let rim = cx - radius * (1.0 - off * off).sqrt();
            let first = (rim + 0.5).floor() as usize;
            let row = &apart[(y * size[0]) as usize..][..size[0] as usize];
            let most = row[first..first + 4].iter().copied().fold(0.0, f64::max);
            let part = 0.05 * most..=0.8 * most;
            rows += 1;
            smooth += i32::from(row[first - 3..first + 4].iter().any(|v| part.contains(v)));
        }
        let share = f64::from(smooth) / f64::from(rows);
        println!("at quality {quality}, {share:.2} of {rows} rows have a soft edge");
        assert!(rows > 30 && share >= 0.6, "{share} of {rows}");
    }
}

#[test]
fn nothing_is_drawn_under_the_sleeve() {
    let song = song(1, cover_of(&painted(0)), Some(loud()), 92.0);
    let ground = prepared(&song, &(), &[]).look.inks[0];
    let mut bench = bench(&SCENE, stage(song, WINDOW), WINDOW);
    show(&mut bench, 30.0, true, |_| ());
    let layout = bench.feed.get().layout;
    let small = 0.01 * layout.size[1];
    let (mut ring, mut same) = (0, 0);
    for ([x, y], pixel) in spots(&bench) {
        if inside(layout.sleeve, small + 0.6, x, y) {
            assert_eq!(pixel[..3], ground, "at {x}, {y}");
        } else if inside(layout.sleeve, 0.0, x, y) && !inside(layout.sleeve, small - 0.6, x, y) {
            ring += 1;
            same += i32::from(pixel[..3] == ground);
        }
    }
    assert!(ring > 1000 && same * 50 < ring, "{same} of {ring}");
}

/// What was measured of a picture.
struct Seen {
    what: String,
    /// The luminance behind the words, at the 99th percentile.
    words: f32,
    /// The median lightness outside the sleeve.
    room: f32,
}

/// The twelve covers and a white one, in three windows and at three seconds.
fn everywhere() -> &'static [Seen] {
    static SEEN: OnceLock<Vec<Seen>> = OnceLock::new();
    SEEN.get_or_init(|| {
        let mut covers: Vec<(String, Cover)> = drawings()
            .into_iter()
            .map(|cover| {
                let [w, h] = cover.size;
                let by = 512 / w.max(h);
                let size = [w * by, h * by].map(|side| side as u32);
                let rgba = paint(size, |x, y| {
                    let at = (y as usize / by * w + x as usize / by) * 4;
                    cover.rgba[at..][..3].try_into().unwrap()
                });
                (cover.name, cover_of(&(size, rgba)))
            })
            .collect();
        covers.push((
            "white".into(),
            cover_of(&([512; 2], vec![255; 512 * 512 * 4])),
        ));
        let first = song(0, Cover::plain([9; 3]), None, 92.0);
        let mut bench = bench(&SCENE, stage(first, [420, 880]), [420, 880]);
        let mut seen = Vec::new();
        for (key, (name, cover)) in (1..).zip(covers) {
            let song = song(key, cover, Some(loud()), 92.0);
            for size in [[794, 1000], [420, 880], [1600, 1000]] {
                bench.place = size;
                for second in [0.0, 30.0, 90.0] {
                    show(&mut bench, second, true, |inputs| {
                        lay_out(
                            &mut inputs.layout,
                            size.map(|side| side as f32),
                            song.cover.ratio,
                        );
                        inputs.song = song.clone();
                    });
                    let layout = bench.feed.get().layout;
                    let (mut words, mut room) = (Vec::new(), Vec::new());
                    for ([x, y], pixel) in spots(&bench).step_by(3) {
                        if inside(layout.words, 0.0, x, y) {
                            words.push(luminance(pixel));
                        }
                        if !inside(layout.sleeve, 0.0, x, y) {
                            room.push(pixel);
                        }
                    }
                    words.sort_by(f32::total_cmp);
                    let [r, g, b, _] = {
                        let middle = room.len() / 2;
                        // By luminance, which goes with the lightness closely enough.
                        *room
                            .select_nth_unstable_by(middle, |a, b| {
                                luminance(*a).total_cmp(&luminance(*b))
                            })
                            .1
                    };
                    seen.push(Seen {
                        what: format!("{name} at {size:?}, {second} s"),
                        words: words[words.len() * 99 / 100],
                        room: colour::lab([r, g, b])[0],
                    });
                }
            }
        }
        seen
    })
}

#[test]
fn words_can_be_read() {
    let mut worst = [f32::MAX; 2];
    for Seen { what, words, .. } in everywhere() {
        let title = 1.05 / (words + 0.05);
        // The album is white at .88 over the picture, mixed as the screen has it.
        let back = colour::encode(*words);
        let album = ((0.88 + 0.12 * back) * 255.0).round() as u8;
        let album = (luminance([album, album, album, 255]) + 0.05) / (words + 0.05);
        assert!(title >= 7.0, "{what}: the title has {title}:1");
        assert!(album >= 4.5, "{what}: the album has {album}:1");
        worst = [worst[0].min(title), worst[1].min(album)];
    }
    println!(
        "the least contrast is {:.2}, and {:.2} for the album",
        worst[0], worst[1]
    );
}

#[test]
fn the_room_is_never_black() {
    let mut worst = f32::MAX;
    for Seen { what, room, .. } in everywhere() {
        assert!(*room >= 0.17, "{what}: {room}");
        worst = worst.min(*room);
    }
    println!("the darkest room has a lightness of {worst:.3}");
}

#[test]
fn leaving_frees_it() {
    let size = [320, 200];
    let first = song(1, Cover::plain([90, 60, 30]), None, 60.0);
    let inputs = stage(first, size);
    // Two hours in a file of few samples.
    let mut builder = RowsBuilder::new(StreamSpec {
        rate: 60,
        channels: 1,
    });
    for _ in 0..120 {
        builder.feed(&[0.1; 60 * 60]);
    }
    let long = Some(Arc::new(builder.finish().unwrap()));
    let long = song(2, cover_of(&painted(0)), long, 7200.0);

    let card = Card::open();
    let feed = Feed::new(inputs.clone(), Arc::new(|| {}));
    let mut scene = Counterpoint::new(feed.clone(), &card.device, &card.queue).unwrap();
    feed.set(Inputs {
        song: long.clone(),
        ..inputs
    });
    let target = Kit::new(&card.device).target(size, FORMAT);
    let mut encoder = card.device.create_command_encoder(&Default::default());
    let mut frame = Frame {
        device: &card.device,
        queue: &card.queue,
        encoder: &mut encoder,
        target: &target.view,
        size,
        fresh: true,
    };
    assert!(scene.draw(&mut frame).unwrap());
    assert!(scene.prepares.making(&long), "the worker was too quick");
    let feed = {
        let weak = Arc::downgrade(&feed);
        drop((feed, scene));
        weak
    };
    let start = Instant::now();
    while feed.strong_count() > 0 {
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "the feed is still there"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// A picture as the means of cells of 6x6 pixels.
fn cells(pixels: &[[u8; 4]]) -> Vec<[f32; 3]> {
    let [w, h] = WINDOW.map(|side| side as usize);
    let mut cells = vec![[0.0; 3]; (w / 6) * (h / 6)];
    for (i, pixel) in pixels.iter().enumerate() {
        let cell = &mut cells[i / w / 6 * (w / 6) + i % w / 6];
        for (sum, &v) in cell.iter_mut().zip(pixel) {
            *sum += f32::from(v) / 36.0;
        }
    }
    cells
}

#[test]
fn it_looks_like_the_page() {
    let bytes = reference("page.bin");
    let one = 16 + 160 * 100 * 3;
    assert_eq!(bytes.len(), one * PICTURES.len());
    let mut wrong = Vec::new();
    for (i, ((which, second, cover), known)) in PICTURES
        .into_iter()
        .zip(bytes.chunks_exact(one))
        .enumerate()
    {
        let rows = songs()[which].clone();
        let long = length(&rows);
        let song = song(1, cover_of(&painted(cover)), Some(rows), long);
        let mut bench = bench(&SCENE, stage(song, WINDOW), WINDOW);
        show(&mut bench, second, false, |_| ());
        let sleeve = bench.feed.get().layout.sleeve;
        let (rect, known) = known.split_at(16);
        let rect: Vec<f32> = rect
            .as_chunks()
            .0
            .iter()
            .map(|v| f32::from_le_bytes(*v))
            .collect();
        for (a, b) in [sleeve.x, sleeve.y, sleeve.w, sleeve.h].iter().zip(&rect) {
            assert!(
                (a - b).abs() <= 1.0,
                "picture {i}: {sleeve:?}, not {rect:?}"
            );
        }
        let pixels = bench.pixels();
        let mut apart: Vec<f32> = Vec::new();
        let mut signed = [0.0; 3];
        for (at, (seen, known)) in cells(&pixels)
            .iter()
            .zip(known.as_chunks::<3>().0)
            .enumerate()
        {
            let (x, y) = ((at % 160 * 6) as f32, (at / 160 * 6) as f32);
            // The cell and what is 3 px around it.
            let beside = x + 9.0 <= sleeve.x
                || x - 3.0 >= sleeve.x + sleeve.w
                || y + 9.0 <= sleeve.y
                || y - 3.0 >= sleeve.y + sleeve.h;
            if beside {
                let by = [0, 1, 2].map(|c| seen[c] - f32::from(known[c]));
                for (sum, by) in signed.iter_mut().zip(by) {
                    *sum += by;
                }
                apart.push(by.map(f32::abs).iter().sum::<f32>() / 3.0);
            }
        }
        let count = apart.len() as f32;
        let mean = apart.iter().sum::<f32>() / count;
        apart.sort_by(f32::total_cmp);
        let most = apart[apart.len() * 99 / 100];
        println!(
            "picture {i}: {mean:.2} apart in the mean, {most:.2} at 99%, colours by {:?}",
            signed.map(|v| v / count)
        );
        if mean > 3.0 || most > 12.0 {
            wrong.push(i);
        }
        if let Some(folder) = std::env::var_os("PHLOW_PICTURES") {
            let raw: Vec<u8> = pixels.iter().flatten().copied().collect();
            std::fs::write(PathBuf::from(folder).join(format!("scene-{i}.rgba")), raw).unwrap();
        }
    }
    assert!(
        wrong.is_empty(),
        "pictures {wrong:?} are not those of the page"
    );
}
