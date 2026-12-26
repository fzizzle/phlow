//! The measured rows of a song, against the reference in `rows/golden.py`.

use phlow_audio::{Loudness, Row, RowsBuilder, SongRows, StreamSpec};
use std::f64::consts::TAU;
use std::time::{Duration, Instant};

const GOLDEN: &[u8] = include_bytes!("rows/golden.bin");
const FRAMES: usize = 1200;

fn golden_row(row: Row) -> &'static [u8] {
    &GOLDEN[80 + row as usize * FRAMES..][..FRAMES]
}

/// The test sound of `golden.py`: 16-bit samples of both sides.
fn sound(rate: u32) -> Vec<i32> {
    let r = rate as f64;
    let (mut left, mut right) = (1u32, 77777u32);
    let click = (rate as usize * 2399 + 60) / 120;
    let mut out = Vec::new();
    for i in 0..20 * rate as usize + 123 {
        for s in [&mut left, &mut right] {
            *s = s.wrapping_mul(1664525).wrapping_add(1013904223);
        }
        let t = i as f64 / r;
        let (mut a, mut b) = (0.0, 0.0);
        if (2.0..6.0).contains(&t) {
            let u = (t - 2.0) % 0.5;
            a = 0.8 * (-12.0 * u).exp() * (0.6 * (TAU * 50.0 * u).sin() + 0.4 * (TAU * 110.0 * u).sin());
            b = a;
        } else if (6.0..10.0).contains(&t) {
            let f = [300.0, 1000.0, 4000.0, 9000.0][t as usize - 6];
            a = 0.25 * (TAU * f * (t - t.floor())).sin();
            b = a;
        } else if (10.0..14.0).contains(&t) {
            let j = ((t - 10.0) / 0.37).floor();
            let u = t - 10.0 - 0.37 * j;
            a = 0.3 * (-30.0 * u).exp() * ((left >> 16) as f64 / 32768.0 - 1.0);
            b = a * [1.0, 0.0, -1.0][j as usize % 3];
        } else if (14.0..18.0).contains(&t) {
            let u = t - 14.0;
            let p = TAU * 100.0 * 4.0 / 120f64.ln() * (120f64.powf(u / 4.0) - 1.0);
            a = 0.9 * 10f64.powf((-50.0 + 12.5 * u) / 20.0) * p.sin();
            b = a;
        }
        if i == click {
            (a, b) = (0.9, 0.9);
        }
        for (v, state) in [(a, left), (b, right)] {
            let noise = if t >= 2.0 { ((state >> 16) % 65) as i32 - 32 } else { 0 };
            out.push((v * 32000.0).round_ties_even() as i32 + noise);
        }
    }
    out
}

fn samples(rate: u32) -> Vec<f32> {
    sound(rate).into_iter().map(|s| s as f32 / 32768.0).collect()
}

fn measure(samples: &[f32], rate: u32, channels: u16, packet: usize) -> Option<SongRows> {
    let mut rows = RowsBuilder::new(StreamSpec { rate, channels });
    samples.chunks(packet * channels as usize).for_each(|p| rows.feed(p));
    rows.finish()
}

/// A tone or a chord in mono at 8 kHz.
fn tones(seconds: usize, level: f64, hz: &[f64]) -> Vec<f32> {
    (0..seconds * 8000)
        .map(|i| {
            let t = i as f64 / 8000.0;
            (hz.iter().map(|f| (TAU * f * t).sin()).sum::<f64>() * level / hz.len() as f64) as f32
        })
        .collect()
}

#[test]
fn the_test_sound_is_the_same() {
    for (i, second) in sound(48_000).chunks(96_000).take(20).enumerate() {
        let sum: i64 = second.iter().map(|s| i64::from(s.abs())).sum();
        let wanted = u32::from_le_bytes(GOLDEN[i * 4..][..4].try_into().unwrap()) as i64;
        assert!((sum - wanted).abs() <= 200, "second {i}: {sum}, not {wanted}");
    }
}

#[test]
fn the_rows_are_those_of_the_reference() {
    let rows = measure(&samples(48_000), 48_000, 2, 1152).unwrap();
    assert_eq!(rows.frames(), FRAMES);
    assert_eq!(rows.seconds(), 20.0);
    for row in Row::ALL {
        let near = if row == Row::Onset { 2 } else { 1 };
        for (i, (&got, &wanted)) in rows.row(row).iter().zip(golden_row(row)).enumerate() {
            assert!(got.abs_diff(wanted) <= near, "{row:?} {i}: {got}, not {wanted}");
        }
    }
}

#[test]
fn the_size_of_the_packets_changes_nothing() {
    let sound = samples(48_000);
    let one = measure(&sound, 48_000, 2, 1).unwrap();
    for packet in [1152, 4096] {
        let other = measure(&sound, 48_000, 2, packet).unwrap();
        for row in Row::ALL {
            assert!(one.row(row) == other.row(row), "{row:?} in packets of {packet}");
        }
        assert_eq!(one.shape(), other.shape());
        assert_eq!(one.parts(), other.parts());
    }
}

#[test]
fn another_sample_rate_gives_the_same_picture() {
    let rows = measure(&samples(44_100), 44_100, 2, 1152).unwrap();
    assert_eq!(rows.frames(), FRAMES);
    for row in Row::ALL {
        let near = match row {
            Row::Onset | Row::Brightness => 8,
            Row::Width => 20,
            _ => 3,
        };
        let far = rows.row(row).iter().zip(golden_row(row)).filter(|(a, b)| a.abs_diff(**b) > near).count();
        assert!(far <= FRAMES / 100, "{row:?}: {far} values are off");
    }
    let peaks = |v: &[u8]| -> Vec<usize> {
        (1..v.len() - 1).filter(|&i| v[i] >= 60 && v[i] >= v[i - 1] && v[i] > v[i + 1]).collect()
    };
    let (got, wanted) = (peaks(rows.row(Row::Onset)), peaks(golden_row(Row::Onset)));
    assert_eq!(got.len(), wanted.len(), "{got:?}, not {wanted:?}");
    assert!(got.iter().zip(&wanted).all(|(a, b)| a.abs_diff(*b) <= 1), "{got:?}, not {wanted:?}");
}

#[test]
fn a_value_is_read_between_its_neighbours() {
    let rows = measure(&samples(48_000)[96_000 * 5..], 48_000, 2, 1152).unwrap();
    for row in Row::ALL {
        let v = rows.row(row);
        let mean = (f32::from(v[0]) + f32::from(v[1])) / 2.0 / 255.0;
        assert!((rows.at(row, 1.0 / 120.0) - mean).abs() < 1e-6, "{row:?}");
        assert_eq!(rows.at(row, -5.0), f32::from(v[0]) / 255.0);
        assert_eq!(rows.at(row, 1e9), f32::from(v[v.len() - 1]) / 255.0);
    }
}

#[test]
fn the_shape_follows_the_loudness() {
    let mut song = tones(3, 0.4, &[440.0]);
    song.extend(tones(3, 0.8, &[440.0]));
    let rows = measure(&song, 8000, 1, 1152).unwrap();
    let shape = rows.shape();
    assert_eq!(shape.len(), 480);
    assert!(shape[20..=220].iter().all(|v| (v - 0.5).abs() <= 0.02), "{shape:?}");
    assert!(shape[260..=460].iter().all(|v| (v - 1.0).abs() <= 0.02), "{shape:?}");
}

#[test]
fn silence_and_very_short_songs_are_no_trouble() {
    let silence = measure(&vec![0.0; 3 * 96_000], 48_000, 2, 1152).unwrap();
    assert!(silence.shape().iter().all(|v| *v == 0.0));
    assert!(silence.row(Row::Width).iter().all(|v| *v == 128));
    let short = measure(&tones(1, 0.5, &[440.0])[..700], 8000, 1, 1152).unwrap();
    assert_eq!(short.frames(), 5);
    assert_eq!(short.shape().len(), 480);
    assert_eq!(short.parts(), [0.0]);
    assert!(measure(&[0.5; 20], 48_000, 2, 1152).is_none());
}

#[test]
fn parts_start_where_the_music_changes() {
    let low = [220.0, 277.0, 330.0];
    let mut song = tones(30, 0.8, &low);
    song.extend(tones(30, 0.4, &[1000.0, 1500.0, 2300.0]));
    song.extend(tones(30, 0.8, &low));
    let rows = measure(&song, 8000, 1, 1152).unwrap();
    let parts = rows.parts();
    assert_eq!(parts.len(), 3, "{parts:?}");
    assert_eq!(parts[0], 0.0);
    assert!((parts[1] - 30.0).abs() <= 1.0 && (parts[2] - 60.0).abs() <= 1.0, "{parts:?}");
}

#[test]
fn samples_that_are_no_numbers_count_as_silence() {
    let mut song = tones(3, 0.5, &[440.0]);
    song[8000..8003].fill(0.0);
    let silent = measure(&song, 8000, 1, 1152).unwrap();
    song[8000..8003].copy_from_slice(&[f32::NAN, f32::INFINITY, f32::MIN]);
    let broken = measure(&song, 8000, 1, 1152).unwrap();
    for row in Row::ALL {
        assert_eq!(broken.row(row), silent.row(row), "{row:?}");
    }
    assert_eq!(broken.shape(), silent.shape());
}

#[test]
fn odd_formats_are_measured_or_left_out() {
    let mono = tones(3, 0.5, &[440.0]);
    let six: Vec<f32> = mono.iter().flat_map(|s| [*s; 6]).collect();
    let (one, all) = (measure(&mono, 8000, 1, 1152).unwrap(), measure(&six, 8000, 6, 1152).unwrap());
    assert_eq!(all.frames(), one.frames());
    for row in Row::ALL {
        assert!(all.row(row).iter().zip(one.row(row)).all(|(a, b)| a.abs_diff(*b) <= 1), "{row:?}");
    }
    let rows = |rate, channels| {
        let mut rows = RowsBuilder::new(StreamSpec { rate, channels });
        rows.feed(&[0.25; 48_000]);
        rows.finish()
    };
    assert!(rows(48_000, 0).is_none(), "no channels");
    assert!(rows(768_000, 1).is_some());
    assert!(rows(768_001, 1).is_none(), "above the highest rate");
}

/// A song whose header is good and whose sound is not, after a while.
#[test]
fn a_song_that_breaks_off_ends_in_an_error() {
    let good = concat!(env!("CARGO_MANIFEST_DIR"), "/../phlow-library/tests/fixtures/lib/Alpha/Fixture One/01.mp3");
    let mut bytes = std::fs::read(good).unwrap();
    for (i, b) in bytes.iter_mut().enumerate().skip(3400) {
        *b = (i as u32).wrapping_mul(2654435761).to_le_bytes()[3];
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("corrupt.mp3");
    std::fs::write(&path, bytes).unwrap();
    let mut song = Loudness::open(&path).unwrap();
    let mut rows = RowsBuilder::new(song.spec());
    let mut fed = 0;
    let end = song.step_with(Duration::MAX, |samples| {
        rows.feed(samples);
        fed += samples.len();
        Ok(())
    });
    assert!(end.is_err() && fed > 0, "{end:?} after {fed} samples");
}

#[test]
fn over_two_hours_there_are_no_rows() {
    // The lowest rate that is measured, so that this takes no time.
    let mut rows = RowsBuilder::new(StreamSpec { rate: 60, channels: 1 });
    let minute = [0.25; 3600];
    (0..121).for_each(|_| rows.feed(&minute));
    assert!(rows.finish().is_none());
}

/// Four minutes at 44.1 kHz. Limits on a Ryzen 7 7800X3D, in release: 300 ms in all, 1 ms
/// for the longest packet, 15 ms at the end. Whatever else the computer does can hold up a
/// packet, but not the same one in every run: the least a packet took is what it costs.
#[test]
#[ignore = "a timing, for a release build on a quiet computer"]
fn how_long_a_song_takes() {
    let sound = samples(44_100);
    let song: Vec<f32> = sound.iter().copied().cycle().take(240 * 88_200).collect();
    let mut least = vec![Duration::MAX; song.len().div_ceil(1152 * 2)];
    for _ in 0..5 {
        let mut rows = RowsBuilder::new(StreamSpec { rate: 44_100, channels: 2 });
        let (mut all, mut longest) = (Duration::ZERO, Duration::ZERO);
        for (packet, least) in song.chunks(1152 * 2).zip(&mut least) {
            let since = Instant::now();
            rows.feed(packet);
            let took = since.elapsed();
            all += took;
            longest = longest.max(took);
            *least = took.min(*least);
        }
        let since = Instant::now();
        let rows = rows.finish().unwrap();
        println!("feed {all:?}, longest packet {longest:?}, finish {:?}", since.elapsed());
        assert_eq!(rows.frames(), 240 * 60);
    }
    println!("longest packet without what held it up: {:?}", least.iter().max().unwrap());
}
