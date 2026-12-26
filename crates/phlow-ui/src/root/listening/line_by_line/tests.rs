//! Tests of Line by Line: its picture put together as the window does it, and the
//! pointer in a real (test) window.

use std::path::Path;
use std::sync::RwLock;
use std::time::{Duration, Instant};

use crossbeam_channel::unbounded;
use gpui::{Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px, size};
use image::{Rgba, RgbaImage};
use phlow_audio::{AudioCmd, AudioEvent, NullSink, PlaybackStatus, QueueItem, QueueKey};
use phlow_library::{
    AlbumId, ArtistId, AudioFormat, LibraryConfig, LibraryEvent, RawAlbum, RawArtist, RawTrack, Snapshot, TrackId,
};
use phlow_theme::builtin_glass;

use super::pulse::{POINTS, Ruled};
use super::*;
use crate::art::to_render;
use crate::bridge::UiEvent;
use crate::experiments::Experiments;
use crate::flat::Finish;
use crate::glass::pad_edges;
use crate::player::SavedVolume;
use crate::shell::{MotionPref, UiInputs};

// ------------------------------------------------------------------ the picture

fn paint(art: &RgbaImage, ruled: Ruled, plan: Plan, ground: Ground) -> Sheet {
    let cover = Cover::new(to_render(pad_edges(art)), 1).unwrap();
    super::paint(&cover, ruled, plan, ground, &Off::new(false)).unwrap()
}

/// Reassemble only in the proof so the reference renderer samples the same
/// full-size coordinates as before, including its floating-point rounding.
fn whole_bed(sheet: &Sheet) -> RenderImage {
    let stride = sheet.cols as usize * 4;
    let mut bytes = Vec::with_capacity(sheet.bed_rows() * stride);
    for (i, strip) in sheet.strips().enumerate() {
        let start = (strip.body.start - strip.stored.start) * stride;
        bytes.extend_from_slice(&sheet.bed.as_bytes(i).unwrap()[start..start + strip.body.len() * stride]);
    }
    let full = RgbaImage::from_raw(sheet.cols, sheet.bed_rows() as u32, bytes).unwrap();
    RenderImage::new(vec![image::Frame::new(full)])
}

/// What the window shows of a sheet, in device pixels.
fn compose(sheet: &Sheet, lines: &[f32], beat: &Beat) -> RgbaImage {
    let (w, h) = ((sheet.plan.w * sheet.plan.scale) as u32, (sheet.plan.h * sheet.plan.scale) as u32);
    let bed = whole_bed(sheet);
    let low = bed.as_bytes(0).unwrap().last_chunk::<4>().unwrap();
    let ground = Rgba([low[2], low[1], low[0], 255]);
    let mut out = RgbaImage::from_pixel(w, h, ground);
    let mut put = |image: &RenderImage, face: usize, place: [f32; 4], shows: [f32; 4], much: f32| {
        let (size, bytes) = (image.size(face), image.as_bytes(face).unwrap());
        let (iw, ih) = (size.width.0 as f32, size.height.0 as f32);
        for y in shows[1].max(0.0) as u32..(shows[3].max(0.0) as u32).min(h) {
            for x in shows[0].max(0.0) as u32..(shows[2].max(0.0) as u32).min(w) {
                let u = (x as f32 + 0.5 - place[0]) / (place[2] - place[0]) * iw - 0.5;
                let v = (y as f32 + 0.5 - place[1]) / (place[3] - place[1]) * ih - 0.5;
                let at = |x: f32, y: f32| {
                    let i = (y.clamp(0.0, ih - 1.0) as usize * iw as usize + x.clamp(0.0, iw - 1.0) as usize) * 4;
                    [bytes[i + 2], bytes[i + 1], bytes[i], bytes[i + 3]].map(f32::from)
                };
                let (fx, fy) = (u - u.floor(), v - v.floor());
                let four = [
                    (at(u.floor(), v.floor()), (1.0 - fx) * (1.0 - fy)),
                    (at(u.floor() + 1.0, v.floor()), fx * (1.0 - fy)),
                    (at(u.floor(), v.floor() + 1.0), (1.0 - fx) * fy),
                    (at(u.floor() + 1.0, v.floor() + 1.0), fx * fy),
                ];
                let c: [f32; 4] = std::array::from_fn(|k| four.iter().map(|(c, m)| c[k] * m).sum());
                let a = c[3] / 255.0 * much;
                let p = out.get_pixel_mut(x, y);
                for k in 0..3 {
                    p.0[k] = (f32::from(p.0[k]) * (1.0 - a) + c[k] * a).round() as u8;
                }
            }
        }
    };
    let all = [0.0, 0.0, sheet.size.0, sheet.size.1];
    put(&bed, 0, all, all, 1.0);
    for (s, much) in raise(sheet, lines, beat, (1.0, 1.0)) {
        put(sheet.rows[s.line].image.as_ref().unwrap(), s.face, s.place, s.shows, much);
    }
    out
}

/// Four drums to a line, on `lines` lines.
fn drummed(lines: usize) -> Ruled {
    let heights = (0..lines * POINTS).map(|i| (-((i % (POINTS / 4)) as f32) / 26.0).exp()).collect();
    Ruled { edges: (0..=lines).map(|i| i as f32 * 2.0).collect(), heights, seconds: lines as f32 * 2.0 }
}

/// A cover with something at every edge and in the middle.
fn art() -> RgbaImage {
    RgbaImage::from_fn(400, 400, |x, y| {
        let edge = x < 24 || y < 24 || x >= 376 || y >= 376;
        if edge { Rgba([230, 60, 40, 255]) } else { Rgba([40, (x / 3) as u8 + 60, (y / 3) as u8 + 90, 255]) }
    })
}

/// Bright lines on a dark card, that move in the middle of it and nowhere else.
fn lined() -> RgbaImage {
    RgbaImage::from_fn(400, 400, |x, y| {
        let up = 14.0 * (-((x as f32 - 200.0) / 16.0).powi(2)).exp();
        let on = (110..290).contains(&x) && (90..310).contains(&y) && (y as f32 + up).rem_euclid(8.0) < 3.0;
        if on { Rgba([240; 4]) } else { Rgba([4, 6, 8, 255]) }
    })
}

const ROOM: Ground = Ground { color: [0.02, 0.02, 0.03], tinge: [0.02, 0.02, 0.03], paper: false };
const PAPER: Ground = Ground { color: [0.93, 0.92, 0.90], tinge: [0.12, 0.11, 0.10], paper: true };

/// The music is at `here`.
fn beat(here: f32) -> Beat {
    Beat { here, around: here, wave: 1.0, energy: 1.0, ..Beat::default() }
}

/// The ridges of the line `i`, without the light on them.
fn ridges(sheet: &Sheet, raised: &[(Stroke, f32)], i: usize) -> Vec<Stroke> {
    let own = raised.iter().filter(|(s, _)| s.line == i && sheet.rows[i].ridges.iter().any(|r| r.face == s.face));
    let mut own: Vec<Stroke> = own.map(|(s, _)| *s).collect();
    own.sort_by(|a, b| a.shows[0].total_cmp(&b.shows[0]));
    own
}

fn tall(s: &Stroke) -> f32 {
    s.shows[3] - s.place[1]
}

#[test]
fn a_ridge_stands_on_its_line_and_no_picture_leaves_its_own_columns() {
    let sheet = paint(&art(), drummed(60), Plan::new(1200.0, 800.0, 700.0, 1.0, 0.0), ROOM);
    let beat = Beat { loud: 1.0, light: true, ..beat(20.3) };
    let raised = raise(&sheet, &[1.0; 60], &beat, (1.0, 1.0));
    let of = |i: usize| ridges(&sheet, &raised, i);
    for (i, row) in sheet.rows.iter().enumerate() {
        assert!(!of(i).is_empty(), "every line has drums");
        assert!(of(i).windows(2).all(|p| p[0].shows[2] <= p[1].shows[0]), "two pieces overlap");
        assert!(of(i).iter().all(|s| s.shows[3] == row.foot && s.shows[1] < row.foot));
        assert!(of(i).iter().all(|s| s.place[0] < s.shows[0] && s.place[2] > s.shows[2]));
    }
    let high = |i: usize| of(i).iter().map(tall).fold(0.0, f32::max);
    assert!(high(20) > high(50) * 1.5, "the lines at the music are the high ones: {} and {}", high(20), high(50));
    let count = |i: usize| raised.iter().filter(|(s, _)| s.line == i).count();
    assert!(count(50) == of(50).len() && count(20) > of(20).len(), "the light is only near the music");
    // In the order of the lines, or one would stand before the next one.
    let lies = |s: &Stroke| sheet.rows[s.line].ridges.iter().any(|r| r.lies && (r.face == s.face || r.glow == s.face));
    assert!([true, false].into_iter().all(|on| raised.iter().filter(|(s, _)| lies(s) == on).is_sorted_by_key(|(s, _)| s.line)));
    let down = raise(&sheet, &[0.0; 60], &beat, (1.0, 1.0));
    assert!(down.is_empty(), "a line that lies flat costs nothing");
}

/// Pressed together, two ridges show the same rows of the cover, and one that is stretched
/// hides some for good.
#[test]
fn away_from_the_music_each_row_of_the_cover_is_seen_once_and_in_its_place() {
    for (art, bare) in [(art(), 0.0), (lined(), 1.0)] {
        let sheet = paint(&art, drummed(60), Plan::new(1200.0, 800.0, 700.0, 1.0, bare), ROOM);
        // Without a drum, as they are most of the time.
        let raised = raise(&sheet, &[1.0; 60], &Beat { energy: 0.0, ..beat(5.0) }, (1.0, 1.0));
        for i in 30..60 {
            for s in ridges(&sheet, &raised, i) {
                let r = sheet.rows[i].ridges.iter().find(|r| r.face == s.face).unwrap();
                assert!((tall(&s) - r.tall).abs() < 0.12 * r.tall + 1.0, "{} of {}", tall(&s), r.tall);
            }
        }
    }
}

/// While the music rests, no outline is torn: what is seen of the cover is the bed.
#[test]
fn a_cover_at_rest_is_the_cover() {
    let (art, plan) = (art(), Plan::new(1200.0, 800.0, 700.0, 1.0, 0.0));
    let sheet = paint(&art, drummed(60), plan, ROOM);
    let beat = Beat { energy: 0.0, ..beat(30.5) };
    let raised = raise(&sheet, &[LOW; 60], &beat, (1.0, 1.0));
    let (left, right) = (plan.cover.0, plan.cover.0 + plan.cover.2);
    assert!(raised.iter().all(|(s, _)| s.shows[2] <= left + 1.0 || s.shows[0] >= right - 1.0), "nothing stands on it");
    assert!(!raised.is_empty(), "but beside it");
    let seen = compose(&sheet, &[LOW; 60], &beat);
    let (x, y, side) = plan.cover;
    let mut off = 0.0;
    for (u, v) in (0..2500).map(|i| ((i % 50) as f32 / 50.0 + 0.012, (i / 50) as f32 / 65.0 + 0.012)) {
        let (a, b) = (seen.get_pixel((x + u * side) as u32, (y + v * side) as u32), art.get_pixel((u * 400.0) as u32, (v * 400.0) as u32).0);
        off += a.0.iter().zip(b).map(|(a, b)| f32::from(a.abs_diff(b))).sum::<f32>() / 3.0 / 2500.0;
    }
    assert!(off < 6.0, "it is {off} away");
}

/// A thread is as thin as a pixel, so a picture that is pressed together loses parts of it.
#[test]
fn what_still_stands_at_rest_is_whole_and_as_bright_as_before() {
    for (art, bare) in [(art(), 0.0), (lined(), 1.0)] {
        let plan = Plan::new(1200.0, 800.0, 700.0, 1.0, bare);
        let sheet = paint(&art, drummed(60), plan, ROOM);
        let beat = Beat { energy: 0.0, ..beat(30.5) };
        for (s, seen) in raise(&sheet, &[LOW; 60], &beat, (1.0, 1.0)) {
            let r = sheet.rows[s.line].ridges.iter().find(|r| r.face == s.face).unwrap();
            assert!(seen == 1.0 && tall(&s) > 0.85 * r.tall - 1.0, "{} of {}", tall(&s), r.tall);
        }
        let light = |level: f32| {
            let seen = compose(&sheet, &[level; 60], &beat);
            let (x, y, side) = plan.cover;
            let all = (0..40_000).map(|i| seen.get_pixel((x + side * (0.05 + 0.9 * (i % 200) as f32 / 200.0)) as u32, (y + side * (0.05 + 0.8 * (i / 200) as f32 / 200.0)) as u32).0);
            all.map(|p| f32::from(p[1])).sum::<f32>() / 40_000.0
        };
        let (rests, plays) = (light(LOW), light(1.0));
        assert!(rests > 0.9 * plays, "{rests} at rest, {plays} with the music");
    }
}

#[test]
fn going_to_rest_and_back_is_one_movement_however_often_it_turns() {
    // Of the light and the height of the ridges on the cover and beside it.
    for lies in [true, false] {
        let steps: Vec<_> = (0..=200).map(|i| stand(lies, i as f32 / 200.0)).collect();
        assert!(steps.windows(2).all(|p| p[0].0 <= p[1].0 && p[0].1 <= p[1].1 && p[1].0 - p[0].0 < 0.02 && p[1].1 - p[0].1 < 0.05));
        assert_eq!(steps[200], (1.0, 1.0));
    }
    assert_eq!(stand(true, LOW).1, 0.0);
    // Beside the cover a line that is still flat is torn, and hardly seen. At rest it is whole.
    assert!(stand(false, 0.15 * LOW).1 < 0.2 && stand(false, LOW).1 == 1.0);
    let mut lines = Lines::new(60, 1.0);
    let mut before = lines.at.clone();
    for frame in 0..400 {
        // Space, every 40 to 160 milliseconds.
        if [0, 6, 13, 17, 20, 29, 33].contains(&(frame % 40)) {
            let up = frame % 2 == 0;
            lines.go(if up { 1.0 } else { LOW }, |i| i as f32 * if up { UP } else { DOWN }, if up { RISE } else { SINK });
        }
        lines.step(1.0 / 160.0);
        let far = lines.at.iter().zip(&before).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(far < 0.04, "{far} in one frame");
        before.clone_from(&lines.at);
    }
}

#[test]
fn a_wave_in_the_hand_is_higher_and_lit() {
    let sheet = paint(&art(), drummed(60), Plan::new(1200.0, 800.0, 700.0, 1.0, 0.0), ROOM);
    let of = |held: f32| {
        let raised = raise(&sheet, &[1.0; 60], &Beat { held, energy: 0.0, light: true, ..beat(30.5) }, (1.0, 1.0));
        let high = ridges(&sheet, &raised, 30).iter().map(tall).fold(0.0, f32::max);
        (high, raised.len() - (0..60).map(|i| ridges(&sheet, &raised, i).len()).sum::<usize>())
    };
    let (free, held) = (of(0.0), of(1.0));
    assert!(held.0 > 1.2 * free.0 && free.1 == 0 && held.1 > 20, "{free:?} and {held:?}");
}

#[test]
fn the_point_knows_how_bright_the_cover_is_under_it() {
    let art = RgbaImage::from_fn(400, 400, |x, _| Rgba(if x < 200 { [250, 250, 250, 255] } else { [12, 12, 12, 255] }));
    let plan = Plan::new(1200.0, 800.0, 700.0, 1.5, 0.0);
    let sheet = paint(&art, drummed(60), plan, ROOM);
    let (x, y, side) = plan.cover;
    let at = |u: f32, v: f32| sheet.light_at((x + u * side) * 1.5, (y + v * side) * 1.5);
    for v in [0.1, 0.4, 0.7, 0.9] {
        assert!(at(0.2, v) > 0.85 && at(0.8, v) < 0.15, "{} and {}", at(0.2, v), at(0.8, v));
    }
    assert!([(-1e4, -1e4), (1e6, 1e6)].into_iter().all(|(u, v)| at(u, v).is_finite()));
}

#[test]
fn a_wave_on_the_first_lines_stays_on_the_cover() {
    let plan = Plan::new(1200.0, 800.0, 700.0, 1.0, 0.0);
    let sheet = paint(&art(), drummed(40), plan, ROOM);
    for (here, held) in (0..60).map(|i| i as f32 / 10.0).flat_map(|here| [(here, 0.0), (here, 1.0)]) {
        // The hand has no drums.
        let beat = Beat { held, energy: 1.0 - held, loud: 1.0, ..beat(here) };
        for line in (0..400).map(|i| i as f32 / 50.0) {
            let (x, y) = crest(&sheet, &[1.0; 40], &beat, (1.0, 1.0), line);
            let on = x > plan.cover.0 && x < plan.cover.0 + plan.cover.2;
            assert!(y > if on { plan.cover.1 } else { 0.0 }, "{here}: {x} {y}");
        }
    }
}

#[test]
fn the_crest_is_where_the_line_is_drawn() {
    for (art, bare) in [(art(), 0.0), (lined(), 1.0)] {
        let sheet = paint(&art, drummed(60), Plan::new(1200.0, 800.0, 700.0, 1.0, bare), ROOM);
        let beat = beat(20.3);
        let lines = vec![1.0; 60];
        let raised = raise(&sheet, &lines, &beat, (1.0, 1.0));
        let image = sheet.rows[20].image.as_ref().unwrap();
        let mut highest = 0.0f32;
        for s in ridges(&sheet, &raised, 20) {
            let x = ((s.shows[0] + s.shows[2]) / 2.0).floor() + 0.5;
            let along = (x - sheet.plan.span.0) / sheet.plan.span.1;
            let (cx, cy) = crest(&sheet, &lines, &beat, (1.0, 1.0), 20.0 + along);
            assert!((cx - x).abs() < 0.1);
            // From the top down, the first row that hides what is behind it.
            let (size, bytes) = (image.size(s.face), image.as_bytes(s.face).unwrap());
            let (w, h) = (size.width.0 as usize, size.height.0 as usize);
            let col = (x - s.place[0]) as usize;
            let top = (0..h).position(|y| bytes[(y * w + col) * 4 + 3] > 140).unwrap() as f32;
            let seen = s.place[1] + top * (s.place[3] - s.place[1]) / h as f32;
            assert!((seen - cy).abs() < 3.0, "{bare}: drawn at {seen}, said to be at {cy}");
            highest = highest.max(sheet.rows[20].foot - cy);
        }
        assert!(highest > 20.0, "{highest}");
    }
    // The lines of a drawing lie flat at its sides, and so do ours.
    let sheet = paint(&lined(), drummed(60), Plan::new(1200.0, 800.0, 700.0, 1.0, 1.0), ROOM);
    let up = |x: f32| {
        let line = 30.0 + (x - sheet.plan.span.0) / sheet.plan.span.1;
        let beat = Beat { energy: 0.0, ..beat(30.5) };
        sheet.rows[30].foot - crest(&sheet, &[1.0; 60], &beat, (1.0, 1.0), line).1
    };
    let most = |from: usize, to: usize| (from..to).map(|x| up(x as f32)).fold(0.0, f32::max);
    assert!(most(560, 640) > 2.0 * most(420, 520), "{} and {}", most(560, 640), most(420, 520));
    let sheet = paint(&art(), even(200.0, 60), Plan::new(1200.0, 800.0, 700.0, 1.0, 0.0), ROOM);
    let flat = crest(&sheet, &vec![1.0; sheet.ruled.lines()], &Beat::default(), (0.5, 0.5), 7.5);
    assert_eq!(flat, (300.0, (sheet.rows[7].foot * 0.5).round() - sheet.thread() * 0.5), "the thread is over its foot");
}

/// A dark card, a bright one, and a cover that is no drawing on a card.
#[test]
fn only_a_drawing_on_a_dark_card_is_brought_closer() {
    let of = |art: RgbaImage| bare(&art.pixels().flat_map(|c| [c.0[2], c.0[1], c.0[0], 255]).collect::<Vec<_>>(), 400, 400);
    let (dark, mut bright) = (lined(), lined());
    bright.pixels_mut().for_each(|p| *p = p.0.map(|v| 255 - v).into());
    assert_eq!((of(dark), of(bright), of(art()), of(RgbaImage::new(400, 400))), (1.0, 0.0, 0.0, 0.0));
}

/// Whichever thread painted which part. A fault of the compiler is the same every time as
/// well, so this cannot show one: see `packaging/codegen.toml`.
#[test]
fn a_sheet_is_the_same_every_time() {
    let one = || paint(&art(), drummed(60), Plan::new(1200.0, 800.0, 700.0, 1.0, 0.0), ROOM);
    let bytes = |sheet: Sheet| {
        let all = sheet.images().collect::<Vec<_>>();
        all.iter().flat_map(|i| (0..i.frame_count()).flat_map(|n| i.as_bytes(n).unwrap().to_vec())).collect::<Vec<u8>>()
    };
    let first = bytes(one());
    assert!((0..3).all(|_| bytes(one()) == first));
}

#[test]
fn the_light_does_not_follow_a_single_hit() {
    // A drum once a line, watched every tenth of a second.
    let pace = 6.0;
    let at = |t: f32| struck(t / pace, 0.5, pace);
    let all: Vec<f32> = (0..=600).map(|i| at(i as f32 / 10.0)).collect();
    let fastest = all.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
    assert!(fastest <= 1.5 / SWELL * 0.1 + 1e-4, "{fastest} in a tenth of a second");
    let drum = 0.5 * pace;
    assert!(at(drum - AHEAD) == 0.0 && at(drum - AHEAD + SWELL) > 0.99);
    let down = at(drum - AHEAD + SWELL + 2.5);
    assert!((0.0..0.1).contains(&down), "{down} is left after 2.5 s");
    // What is at the point of light: one hit that lasts a twentieth of a second.
    let loud = louder(0.0, 1.0, 0.05);
    assert!(loud < 0.15, "{loud}");
    let (mut up, mut down) = (0.0, 1.0);
    for _ in 0..80 {
        up = louder(up, 1.0, 0.01);
    }
    for _ in 0..250 {
        down = louder(down, 0.0, 0.01);
    }
    assert!((0.85..0.95).contains(&up) && down < 0.12, "{up} and {down}");
    // However long the frames are.
    assert!((louder(louder(0.2, 1.0, 0.008), 1.0, 0.008) - louder(0.2, 1.0, 0.016)).abs() < 1e-3);
}

#[test]
fn a_drum_lifts_its_own_piece_at_its_own_time() {
    let sheet = paint(&art(), drummed(60), Plan::new(1200.0, 800.0, 700.0, 1.0, 0.0), ROOM);
    let first = |here: f32, piece: usize| {
        let raised = raise(&sheet, &[1.0; 60], &Beat { around: 20.0, ..beat(here) }, (1.0, 1.0));
        let r = sheet.rows[20].ridges.iter().find(|r| r.piece == piece).unwrap();
        tall(ridges(&sheet, &raised, 20).iter().find(|s| s.face == r.face).unwrap())
    };
    let piece = sheet.rows[20].ridges.iter().max_by(|a, b| a.tall.total_cmp(&b.tall)).unwrap().piece;
    let peak = sheet.peaks[piece];
    assert!(first(20.0 + peak + 0.02, piece) > first(20.0 + peak - 0.1, piece));
    // The moment the engine is at falls in the same place on every line.
    assert!((struck(3.4, 0.35, 2.0) - struck(9.4, 0.35, 2.0)).abs() < 1e-3);
}

#[test]
fn all_of_the_cover_is_there_in_every_window() {
    let windows = [
        (800.0, 500.0, 400.0, 1.0, ROOM),
        (390.0, 620.0, 500.0, 1.0, PAPER),
        (420.0, 700.0, 640.0, 1.25, ROOM),
        (600.0, 400.0, 310.0, 1.0, PAPER),
    ];
    for (w, h, foot, scale, ground) in windows {
        let plan = Plan::new(w, h, foot, scale, 0.0);
        let (x, y, side) = plan.cover;
        assert!(x >= -0.01 && x + side <= w + 0.01 && y >= 0.0 && y + side <= foot, "{w} x {h}: {:?}", plan.cover);
        let sheet = paint(&art(), even(200.0, plan.most()), plan, ground);
        let seen = compose(&sheet, &vec![1.0; sheet.ruled.lines()], &Beat::default());
        // Its red edge is drawn on all four sides, down every line.
        let red = |x: f32, y: f32| {
            let near = (0..12).map(|d| seen.get_pixel((x * scale) as u32, ((y * scale) as u32 + d).min(seen.height() - 1)).0);
            near.map(|p| i32::from(p[0]) - i32::from(p[1])).max().unwrap()
        };
        let middle = (x + side / 2.0, y + side / 2.0);
        let edges = [(0.03, 0.5), (0.97, 0.5), (0.5, 0.02), (0.5, 0.95)];
        for (sx, sy) in edges.map(|(u, v)| (x + side * u, y + side * v)) {
            assert!(red(sx, sy) > 60, "{w} x {h}, paper {}: {sx} {sy} is {}", ground.paper, red(sx, sy));
        }
        assert!(red(middle.0, middle.1) < 40);
    }
}

#[test]
fn a_sheet_has_a_bound_on_what_it_uploads() {
    let sheet = paint(&art(), drummed(112), Plan::new(3840.0, 2160.0, 1960.0, 1.0, 0.0), ROOM);
    assert_eq!(sheet.bed.frame_count(), 12);
    let mb = |sheet: &Sheet| sheet.bytes() as f32 / 1e6;
    assert!(mb(&sheet) < 82.0, "{} MB", mb(&sheet));
    let less = paint(&art(), drummed(112), Plan::new(1440.0, 900.0, 790.0, 1.5, 0.0), ROOM);
    assert!(mb(&less) < 48.0, "{} MB", mb(&less));
    assert_eq!(sheet.images().count(), 1 + sheet.rows.iter().filter(|r| r.image.is_some()).count());
}

#[test]
fn the_wipe_uploads_only_what_it_reaches_and_joins_at_the_same_pixel() {
    let plan = Plan::new(1201.0, 801.0, 740.0, 1.25, 0.0);
    let sheet = paint(&art(), even(200.0, plan.most()), plan, ROOM);
    let count = sheet.bed.frame_count();
    assert!(count > 1);
    let full = whole_bed(&sheet);
    let stride = sheet.cols as usize * 4;
    for (i, strip) in sheet.strips().enumerate() {
        // Both gutters contain their neighbour's actual pixels.
        let range = strip.stored.start * stride..strip.stored.end * stride;
        assert_eq!(sheet.bed.as_bytes(i).unwrap(), &full.as_bytes(0).unwrap()[range]);
        let through = |y| bed_parts(&sheet, 0.0, y, (1.0, 1.0)).count();
        assert_eq!(through(strip.body.start as f32), i);
        assert_eq!(through(strip.body.start as f32 + 1.0), i + 1);
    }
    for fit in [0.61, 1.0, 1.27, 2.0] {
        let bottom = (sheet.size.1 * fit).round();
        let mut next = 0.0;
        for (_, at, shows) in bed_parts(&sheet, 0.0, bottom, (1.0, fit)) {
            assert!(at[1] <= shows[1] && at[3] >= shows[3]);
            assert_eq!(shows[1], next);
            next = shows[3];
        }
        assert_eq!(next, bottom);
    }
}

/// MiB of this process that are no file, in memory or swapped out.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn held() -> f32 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let kib = |name: &str| -> f32 {
        let line = status.lines().find_map(|l| l.strip_prefix(name)).unwrap();
        line.trim().trim_end_matches(" kB").parse().unwrap()
    };
    (kib("RssAnon:") + kib("VmSwap:")) / 1024.0
}

/// Memory is of the whole process, so a test of it needs one to itself. Whether this
/// is that one. If not, `test` has been run in another by now, and was fine.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn alone(test: &str) -> bool {
    if std::env::var_os("LINES_ALONE").is_some() {
        return true;
    }
    let name = format!("{}::{test}", module_path!().split_once("::").unwrap().1);
    let mut child = std::process::Command::new(std::env::current_exe().unwrap());
    let out = child.args(["--exact", &name, "--nocapture"]).env("LINES_ALONE", "1").output().unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&out.stderr));
    false
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[test]
fn a_bed_goes_back_to_the_system_when_it_is_dropped() {
    if !alone("a_bed_goes_back_to_the_system_when_it_is_dropped") {
        return;
    }
    // From here on, glibc keeps what is smaller than this.
    drop(std::hint::black_box(vec![1u8; 24 << 20]));
    let before = held();
    let mut bed: Vec<_> = (0..8).map(|_| work::apart::<u8>(2 << 20)).collect();
    assert!(held() < before + 3.0, "what is not written to is not there yet");
    for strip in &mut bed {
        strip.fill(1);
    }
    let with = held();
    drop(std::hint::black_box(bed));
    assert!(with > before + 15.0 && held() < before + 1.0, "{before} MiB, {with} with it, {} after", held());
}

/// Where Linux gives out memory in pages of 2 MiB, each strip took as much again.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[test]
fn a_bed_takes_no_more_memory_than_its_pixels() {
    let bed = work::apart::<u8>(5 << 19);
    let at = bed.as_ptr() as usize + bed.len() / 2;
    let maps = std::fs::read_to_string("/proc/self/smaps").unwrap();
    let mut inside = false;
    let flags = maps.lines().find_map(|line| {
        let ends = line.split(' ').next().and_then(|range| range.split_once('-'));
        if let Some((a, b)) = ends.and_then(|(a, b)| Some((usize::from_str_radix(a, 16).ok()?, usize::from_str_radix(b, 16).ok()?))) {
            inside = (a..b).contains(&at);
        }
        line.strip_prefix("VmFlags:").filter(|_| inside)
    });
    let large = Path::new("/sys/kernel/mm/transparent_hugepage").exists();
    assert!(!large || flags.unwrap().split(' ').any(|f| f == "nh"), "{flags:?}");
}

/// glibc kept the ridges of three sheets for as long as the app ran.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[test]
fn a_studio_that_tidies_up_keeps_nothing() {
    if !alone("a_studio_that_tidies_up_keeps_nothing") {
        return;
    }
    let studio = Studio::new();
    let before = held();
    // As ridges are: too small to be mapped, and the last of them is still in use.
    let made = studio.run(|| (0..400).map(|_| vec![1u8; 100 << 10]).chain([vec![1u8; 8]]).collect::<Vec<_>>()).unwrap();
    let mut made = std::hint::black_box(made);
    let last = made.pop();
    drop(made);
    let kept = held();
    studio.tidy();
    studio.run(|| ());
    assert!(kept > before + 30.0 && held() < before + 5.0, "{before} MiB, {kept} kept, {} after", held());
    drop(last);
}

/// Once, each of GPUI's workers came to keep the size of a whole sheet.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[test]
fn sheets_leave_the_memory_of_one_behind_whichever_worker_asked_for_them() {
    if !alone("sheets_leave_the_memory_of_one_behind_whichever_worker_asked_for_them") {
        return;
    }
    let (studio, sprite) = (Studio::new(), to_render(pad_edges(&art())));
    let plan = Plan::new(1200.0, 900.0, 860.0, 1.0, 0.0);
    let work = move |sprite: Arc<RenderImage>| {
        move || super::paint(&Cover::new(sprite, 1).unwrap(), drummed(50), plan, ROOM, &Off::new(false)).unwrap()
    };
    let (send, sheets) = std::sync::mpsc::channel();
    // They stay, as GPUI's do.
    let workers: Vec<_> = (0..14)
        .map(|_| {
            let (ask, asked) = std::sync::mpsc::channel::<Arc<RenderImage>>();
            let (studio, send) = (studio.clone(), send.clone());
            std::thread::spawn(move || asked.iter().for_each(|sprite| send.send(studio.run(work(sprite)).unwrap()).unwrap()));
            ask
        })
        .collect();
    let mut after = Vec::new();
    let mut large = 0.0;
    for worker in &workers {
        worker.send(sprite.clone()).unwrap();
        let sheet = sheets.recv().unwrap();
        // The window uploads a copy of each picture.
        let copies: Vec<_> = sheet.images().map(|i| i.as_bytes(0).unwrap().to_vec()).collect();
        large = sheet.bytes() as f32 / 1024.0 / 1024.0;
        drop((sheet, copies));
        after.push(held());
    }
    println!("a sheet of {large:.1} MiB, then {after:.1?} MiB");
    assert!(after[13] - after[2] < large, "a sheet of {large:.1} MiB, and after each: {after:.1?} MiB");
}

#[test]
fn the_place_under_the_pointer_is_the_moment_that_is_drawn_there() {
    let plan = Plan::new(1200.0, 800.0, 700.0, 1.0, 0.0);
    let ruled = drummed(60);
    for t in [0.1, 7.3, 61.9, 119.5] {
        let line = ruled.line_at(t);
        let x = plan.span.0 + plan.span.1 * line.fract();
        let y = plan.zone.0 + (line.floor() + 0.2) * plan.pitch(60);
        assert!((ruled.time_at(plan.line_at(x, y, 60)) - t).abs() < 0.02, "{t}");
    }
    assert_eq!(plan.line_at(-50.0, -50.0, 60), 0.0);
    assert!(plan.line_at(9e3, 9e3, 60) < 60.0);
}

#[test]
fn lines_come_to_rest_where_they_are_sent() {
    let mut lines = Lines::new(80, 0.0);
    lines.go(1.0, |i| (i as f32 - 30.0).abs() * UP, RISE);
    let mut frames = 0;
    while lines.busy {
        lines.step(1.0 / 60.0);
        frames += 1;
        assert!(frames < 200, "still moving");
        assert!(lines.at.iter().all(|a| (-0.2..1.7).contains(a)));
    }
    assert_eq!(lines.at, vec![1.0; 80]);
}

#[test]
fn a_far_jump_takes_hardly_longer_than_a_near_one() {
    let frames = |off: f32| {
        let mut glide = Glide { off, speed: 0.0 };
        (1..200).find(|_| !glide.step(1.0 / 80.0, TRAVEL, 0.01)).unwrap()
    };
    let (near, far) = (frames(3.0), frames(90.0));
    assert!(far < near * 3 / 2 && far < 90, "{near} and {far} frames");
}

#[test]
fn every_frame_is_shown_for_as_many_refreshes_as_the_others() {
    let hertz = |n: u64| Duration::from_nanos(1_000_000_000 / n);
    let ticks = |target, n| LineByLine::ticks(target, hertz(n));
    assert_eq!([60, 120, 144, 160].map(|n| ticks(PACE, n)), [1, 2, 2, 2]);
    assert_eq!([60, 160].map(|n| ticks(SLOW, n)), [2, 5]);

    let (began, tick) = (Instant::now(), hertz(160));
    let mut due = began;
    for _ in 0..1000 {
        due = LineByLine::next_due(Some(due), due + tick / 4, 2, tick);
    }
    assert_eq!(due, began + tick * 2000, "timers that are late do not add up");
    let late = due + tick * 3;
    assert_eq!(LineByLine::next_due(Some(due), late, 2, tick), late + tick * 2, "nothing is made up for");
}

/// Plays for `seconds` with a frame every `every`. Returns the seconds until `done`.
fn load_until(load: &mut Load, every: f32, seconds: f32, done: impl Fn(&Load) -> bool) -> Option<f32> {
    let mut gone = 0.0;
    while gone < seconds {
        let asked = if load.slow { SLOW } else { PACE };
        load.frame(every, Some(asked), true);
        gone += every;
        if done(load) {
            return Some(gone);
        }
    }
    None
}

#[test]
fn a_machine_that_was_busy_for_a_while_gets_everything_back() {
    let mut load = Load::default();
    assert_eq!(load_until(&mut load, 0.0167, 60.0, |l| l.slow), None, "nothing is wrong");
    assert!(load_until(&mut load, 0.06, 5.0, |l| l.slow).is_some());
    assert_eq!(load_until(&mut load, 0.06, 60.0, |l| !l.slow), None, "it is still busy");
    // The pace of a slow machine on a display of 60 Hz is no reason to stay one.
    let back = load_until(&mut load, 0.0334, 60.0, |l| !l.slow).unwrap();
    assert!((AGAIN.0 - 0.1..AGAIN.0 + 0.1).contains(&back), "{back}");
}

#[test]
fn a_machine_that_is_slow_is_asked_less_and_less_often() {
    let mut load = Load::default();
    let mut waits = Vec::new();
    for _ in 0..7 {
        load_until(&mut load, 0.05, 10.0, |l| l.slow).unwrap();
        waits.push(load_until(&mut load, 0.0334, 400.0, |l| !l.slow).unwrap().round());
    }
    assert_eq!(waits, [10.0, 20.0, 40.0, 80.0, 160.0, 320.0, 320.0]);
    assert_eq!(load_until(&mut load, 0.0167, WELL + 1.0, |l| l.slow), None);
    assert_eq!(load.needs, AGAIN.0, "a minute without trouble makes it a fast one");
}

#[test]
fn frames_that_were_not_timed_for_it_say_nothing_about_a_slow_machine() {
    let mut load = Load { slow: true, ..Load::default() };
    for asked in [None, Some(QUIET), Some(PACE)] {
        (0..2000).for_each(|_| load.frame(0.0167, asked, true));
    }
    assert!(load.slow && load.well == 0.0);
}

/// Shows real songs on their covers. LINES_PROOF is a folder with a file `list`: on
/// each line a name, a song, a cover as raw RGBA, its side, the window's width,
/// height, playbar and scale, `room` or `paper`, and the seconds that are played.
/// LINES_AT has the parts of the song to show instead, as in `0.1,0.4`, or `play` for the
/// music at those seconds, `rest` for it resting there, and `hold` for the wave in a hand
/// that has it far from there.
#[test]
#[ignore = "looks at songs that are given to it"]
fn proof() {
    let folder = std::path::PathBuf::from(std::env::var("LINES_PROOF").unwrap());
    let said = std::env::var("LINES_AT").unwrap_or_default();
    for row in std::fs::read_to_string(folder.join("list")).unwrap().lines() {
        let p: Vec<&str> = row.split('\t').collect();
        let n = |i: usize| p[i].parse::<f32>().unwrap();
        let art = RgbaImage::from_raw(n(3) as u32, n(3) as u32, std::fs::read(folder.join(p[2])).unwrap()).unwrap();
        let bgra: Vec<u8> = art.pixels().flat_map(|c| [c.0[2], c.0[1], c.0[0], 255]).collect();
        let spot = crate::ground::spot(|x, y| {
            let c = art.get_pixel((x * art.width() as f32) as u32, (y * art.height() as f32) as u32).0;
            [c[0], c[1], c[2]]
        });
        let room = crate::ground::even(Some(&phlow_library::pick_palette(&art)), spot, &builtin_glass().tokens);
        let room = [room.r, room.g, room.b];
        let ground = if p[8] == "paper" { Ground { tinge: room, ..PAPER } } else { Ground { color: room, tinge: room, paper: false } };
        let bare = if ground.paper { 0.0 } else { bare(&bgra, art.width() as usize, art.height() as usize) };
        let plan = Plan::new(n(4), n(5), n(6), n(7), bare);
        let began = Instant::now();
        let mut ear = Ear::open(Path::new(p[1])).unwrap();
        while !ear.step(WORK).unwrap() {}
        let song = ear.finish().0.unwrap();
        let heard = began.elapsed();
        let ruled = song.ruled(plan.most());
        let began = Instant::now();
        let sheet = paint(&art, ruled, plan, ground);
        let painted = began.elapsed();
        println!(
            "{}: heard in {heard:?}, painted in {painted:?}, {} lines of {:.2} s, ground {:.2?}, bare {:.2}, cover {:?}, {:.1} MB",
            p[0], sheet.ruled.lines(), sheet.ruled.pace(), ground.color, bare, plan.cover, sheet.bytes() as f32 / 1e6,
        );
        let show = |name: &str, seconds: f32, way: &str| {
            let here = sheet.ruled.line_at(seconds);
            let much = f32::from(u8::from(way == "play"));
            let held = f32::from(u8::from(way == "hold"));
            let around = if way == "hold" { sheet.ruled.lines() as f32 * 0.7 } else { here };
            let beat = Beat { around, energy: much, held, loud: 0.6 * much, light: true, ..beat(here) };
            let level = |i: usize| match way {
                "play" => 1.0,
                "hold" => LOW + (1.0 - LOW) * swell(i as f32 + 0.5 - around),
                _ => LOW,
            };
            let lines: Vec<f32> = (0..sheet.ruled.lines()).map(level).collect();
            let raised = raise(&sheet, &lines, &beat, (1.0, 1.0));
            println!("  {name}: {} pictures in {} layers", raised.len(), raised.chunk_by(|a, b| a.1 == b.1).count());
            let seen = compose(&sheet, &lines, &beat);
            std::fs::write(folder.join(format!("{name}-{}x{}.rgba", seen.width(), seen.height())), seen.as_raw()).unwrap();
        };
        for at in if said.is_empty() { "play" } else { &said }.split(',') {
            match at.parse::<f32>() {
                Ok(part) => show(&format!("{}-{:02.0}", p[0], part * 100.0), part * sheet.ruled.seconds, "play"),
                Err(_) => show(&format!("{}-{at}", p[0]), n(9), at),
            }
        }
    }
}

// ------------------------------------------------------------------ in a window

const SONG: TrackId = TrackId(11);
const NEXT: TrackId = TrackId(12);
const LONG: u64 = 40_000;

struct App<'a> {
    root: Entity<PhlowRoot>,
    cx: &'a mut VisualTestContext,
    data: tempfile::TempDir,
}

impl Drop for App<'_> {
    fn drop(&mut self) {
        crate::root::tests::close_test_window(&self.root, self.cx);
    }
}

/// Forty seconds with a drum on every half second.
fn drums(path: &Path) {
    let rate = 11_025u32;
    let samples: Vec<u8> = (0..rate * 40)
        .flat_map(|i| {
            let t = (i % (rate / 2)) as f32 / rate as f32;
            let v = (t * 75.0 * std::f32::consts::TAU).sin() * (-t * 14.0).exp() * 0.8;
            ((v * 32_000.0) as i16).to_le_bytes()
        })
        .collect();
    let mut wav = b"RIFF".to_vec();
    wav.extend((36 + samples.len() as u32).to_le_bytes());
    wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    wav.extend(rate.to_le_bytes());
    wav.extend((rate * 2).to_le_bytes());
    wav.extend(b"\x02\0\x10\0data");
    wav.extend((samples.len() as u32).to_le_bytes());
    wav.extend(samples);
    std::fs::write(path, wav).unwrap();
}

/// The listening view of a song without a cover, that plays.
fn open(cx: &mut TestAppContext, motion: MotionPref, finish: Finish) -> App<'_> {
    open_titled(cx, motion, finish, "Song")
}

/// The same, with songs called `title` and a number.
fn open_titled<'a>(cx: &'a mut TestAppContext, motion: MotionPref, finish: Finish, title: &str) -> App<'a> {
    let data = tempfile::tempdir().unwrap();
    let file = data.path().join("drums.wav");
    drums(&file);
    let path: Arc<Path> = file.into();
    let artist = RawArtist { id: ArtistId(1), name: "Tester".into(), sort_name: "tester".into() };
    let album = RawAlbum { id: AlbumId(1), title: "Drums".into(), artist: ArtistId(1), year: None, cover: None, palette: None };
    let tracks = [SONG, NEXT].map(|id| RawTrack {
        id,
        path: path.clone(),
        title: format!("{title} {}", id.0).into(),
        artist: "Tester".into(),
        album: AlbumId(1),
        track_no: Some(id.0 as u32),
        disc_no: None,
        year: None,
        original_year: None,
        genre: None,
        duration_ms: LONG,
        format: AudioFormat::Flac,
    });
    let snap = Arc::new(Snapshot::from_parts(tracks.into(), vec![album], vec![artist], 1));
    let (library, _) = phlow_library::spawn(LibraryConfig { data_dir: data.path().to_path_buf(), roots: vec![] });
    let (audio, _) = phlow_audio::spawn(Box::new(NullSink::new()), true);
    let inputs = UiInputs {
        library,
        library_events: unbounded::<LibraryEvent>().1,
        audio,
        audio_events: unbounded::<AudioEvent>().1,
        settings: crate::settings::SettingsInputs::alone(crate::settings::Saved::default()),
        shared: Arc::new(RwLock::new(snap.clone())),
        viewport: (1200.0, 800.0),
        roots: vec![],
        theme: Arc::new(builtin_glass()),
        motion,
        portal: crossbeam_channel::never(),
        on_battery: || false,
        media: crossbeam_channel::never(),
        volume: SavedVolume::default(),
        save_volume: unbounded().0,
        browse: None,
        save_browse: unbounded().0,
        experiments: Experiments::parse("playbar,line-by-line").unwrap(),
        save_experiments: unbounded().0,
        finish,
        save_finish: unbounded().0,
        at_quit: None,
        started: Instant::now(),
        pose: None,
        bench: None,
    };
    cx.update(|cx| cx.bind_keys(crate::shell::key_bindings()));
    let (root, cx) = cx.add_window_view(|window, cx| PhlowRoot::new(window, cx, inputs));
    cx.simulate_resize(size(px(1200.0), px(800.0)));
    root.update(cx, |r, cx| r.set_snapshot(snap, Instant::now(), cx));
    let mut app = App { root, cx, data };
    let items = [SONG, NEXT].map(|t| QueueItem { key: QueueKey(t.0 as u64), track: t, path: path.clone() });
    app.hears(AudioEvent::Queue { items: items.to_vec().into(), cursor: Some(0) });
    app.plays(SONG, true, 0);
    app.cx.simulate_keystrokes("f");
    app.until("a sheet of the song", |r| r.line_by_line.shown.as_ref().is_some_and(|s| s.made.heard));
    app
}

impl App<'_> {
    fn hears(&mut self, e: AudioEvent) {
        self.root.update(self.cx, |r, cx| {
            r.inbox.lock().unwrap().push(UiEvent::Audio(e));
            r.drain(cx);
        });
        self.cx.run_until_parked();
    }

    fn plays(&mut self, track: TrackId, playing: bool, position_ms: u64) {
        self.hears(AudioEvent::Status(PlaybackStatus {
            key: Some(QueueKey(track.0 as u64)),
            track: Some(track),
            playing,
            position_ms,
            at: Instant::now(),
            duration_ms: LONG,
            end_ms: None,
            volume: 0.5,
            muted: true,
            delay: Duration::ZERO,
        }));
        self.root.update(self.cx, |r, _| r.sent.borrow_mut().clear());
    }

    fn frame(&mut self) {
        self.cx.executor().advance_clock(Duration::from_millis(30));
        self.cx.update(|window, cx| {
            window.refresh();
            window.simulate_next_frame(cx);
        });
        self.cx.run_until_parked();
    }

    fn until(&mut self, what: &str, done: impl Fn(&PhlowRoot) -> bool) {
        for _ in 0..600 {
            self.frame();
            if self.read(&done) {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("there was never {what}");
    }

    fn read<R>(&mut self, f: impl FnOnce(&PhlowRoot) -> R) -> R {
        self.root.read_with(self.cx, |r, _| f(r))
    }

    fn seeks(&mut self) -> Vec<u64> {
        // Seeks are sent at most so often.
        std::thread::sleep(Duration::from_millis(120));
        self.cx.executor().advance_clock(Duration::from_millis(120));
        self.cx.run_until_parked();
        let sent = self.read(|r| r.sent.borrow_mut().drain(..).collect::<Vec<_>>());
        sent.into_iter().filter_map(|c| if let AudioCmd::SeekTo { ms, .. } = c { Some(ms) } else { None }).collect()
    }

    fn press(&mut self, x: f32, y: f32) {
        // A slow machine may have left the view alone for so long that it rests.
        self.root.update(self.cx, |r, cx| r.stir(cx));
        self.frame();
        self.cx.simulate_mouse_down(point(px(x), px(y)), MouseButton::Left, Modifiers::default());
    }

    fn drag(&mut self, x: f32, y: f32) {
        self.cx.simulate_mouse_move(point(px(x), px(y)), MouseButton::Left, Modifiers::default());
    }

    fn release(&mut self, x: f32, y: f32) {
        self.cx.simulate_mouse_up(point(px(x), px(y)), MouseButton::Left, Modifiers::default());
    }
}

#[gpui::test]
fn a_click_pauses_and_goes_nowhere(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let mut app = open(cx, MotionPref::Reduced, Finish::Glass);
    app.press(500.0, 200.0);
    app.drag(502.0, 202.0);
    app.release(502.0, 202.0);
    let sent = app.read(|r| r.sent.borrow_mut().drain(..).collect::<Vec<_>>());
    assert!(matches!(sent[..], [AudioCmd::Toggle]), "{sent:?}");
    assert!(app.seeks().is_empty() && app.read(|r| !r.holding_line_by_line()));
}

#[gpui::test]
fn letting_go_of_a_line_goes_to_its_moment_and_nothing_before_that_does(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let mut app = open(cx, MotionPref::Reduced, Finish::Glass);
    assert!(app.read(|r| !r.line_by_line.shown.as_ref().unwrap().sheet.ruled.heights.is_empty()));
    app.press(500.0, 200.0);
    app.drag(700.0, 420.0);
    app.frame();
    let around = app.read(|r| {
        assert!(r.holding_line_by_line() && r.line_by_line.lens == 1.0);
        let s = r.line_by_line.shown.as_ref().unwrap();
        (s.around, under(&s.sheet.plan, 420.0, s.lines.at.len()))
    });
    assert_eq!(around.0, around.1, "the wave is where the hand is");
    let (lines, beat) = app.read(|r| r.line_by_line.stance()).unwrap();
    let near = around.0 as usize;
    assert!(beat.held == 1.0 && lines[near] > 0.95, "it stands");
    assert!(lines.iter().enumerate().filter(|(i, _)| i.abs_diff(near) > 14).all(|(_, at)| (at - LOW).abs() < 0.01), "and nothing else does");
    assert!(app.seeks().is_empty());
    let there = app.read(|r| r.moment_at(700.0, 420.0)).unwrap();
    app.release(700.0, 420.0);
    assert_eq!(app.seeks(), [there]);
    app.frame();
    assert!(app.read(|r| !r.holding_line_by_line() && r.line_by_line.stance().unwrap().0.iter().all(|at| *at == 1.0)));
}

#[gpui::test]
fn a_drag_that_comes_back_to_where_it_began_is_no_click(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let mut app = open(cx, MotionPref::Reduced, Finish::Glass);
    let there = app.read(|r| r.moment_at(500.0, 200.0)).unwrap();
    app.press(500.0, 200.0);
    app.drag(600.0, 300.0);
    app.drag(500.0, 200.0);
    app.release(500.0, 200.0);
    assert!(app.read(|r| !r.sent.borrow().iter().any(|c| matches!(c, AudioCmd::Toggle))));
    assert_eq!(app.seeks(), [there]);
}

#[gpui::test]
fn b_goes_back_to_where_the_music_was_before_the_drag(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let mut app = open(cx, MotionPref::Reduced, Finish::Glass);
    app.plays(SONG, false, 9_000);
    app.press(500.0, 200.0);
    app.drag(700.0, 420.0);
    app.release(700.0, 420.0);
    assert_eq!(app.seeks().len(), 1);
    app.cx.simulate_keystrokes("b");
    assert_eq!(app.seeks(), [9_000]);
    app.cx.simulate_keystrokes("b");
    assert!(app.seeks().is_empty(), "once");
}

/// A Mac window is dragged by its top: a click there is for no line, and only wakes.
#[gpui::test]
fn the_top_of_a_mac_window_is_not_for_the_lines(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let mut app = open(cx, MotionPref::Reduced, Finish::Glass);
    let mac = crate::layout::DRAG_HEIGHT > 0.0;
    app.press(600.0, 10.0);
    assert_eq!(app.read(|r| r.holding_line_by_line()), !mac);
    app.drag(700.0, 10.0);
    app.release(700.0, 10.0);
    assert_eq!(app.seeks().len(), usize::from(!mac));
    // Below it every line is there as ever.
    app.press(600.0, 40.0);
    app.drag(700.0, 40.0);
    app.release(700.0, 40.0);
    assert_eq!(app.seeks().len(), 1);

    app.root.update(app.cx, |r, cx| {
        r.immersive.leave_alone();
        cx.notify();
    });
    app.frame();
    assert!(app.read(|r| r.immersive.rests()));
    app.cx.simulate_mouse_down(point(px(600.0), px(10.0)), MouseButton::Left, Modifiers::default());
    app.release(600.0, 10.0);
    assert!(app.read(|r| !r.immersive.rests()) && app.seeks().is_empty());
}

#[gpui::test]
fn escape_and_the_playbar_and_another_song_take_the_line_away(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let mut app = open(cx, MotionPref::Reduced, Finish::Glass);
    let silent = |app: &mut App| {
        let sent = app.read(|r| r.sent.borrow().iter().any(|c| matches!(c, AudioCmd::Toggle)));
        !sent && app.seeks().is_empty()
    };
    app.press(500.0, 200.0);
    app.drag(700.0, 420.0);
    app.cx.simulate_keystrokes("escape");
    assert!(app.read(|r| r.listening() && !r.holding_line_by_line()), "Escape only lets go of the line");
    app.release(700.0, 420.0);
    assert!(silent(&mut app));

    app.press(500.0, 200.0);
    app.drag(500.0, 780.0);
    app.release(500.0, 780.0);
    assert!(silent(&mut app));

    app.press(500.0, 200.0);
    app.drag(700.0, 420.0);
    app.plays(NEXT, true, 0);
    app.frame();
    assert!(app.read(|r| !r.holding_line_by_line()));
    app.release(700.0, 420.0);
    assert!(silent(&mut app));
}

#[gpui::test]
fn the_next_song_comes_over_the_last_and_every_picture_is_given_back(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let mut app = open(cx, MotionPref::Full, Finish::Flat);
    app.until("rest after the first sheet", |r| r.line_by_line.turn.is_none());
    app.plays(NEXT, true, 0);
    for _ in 0..600 {
        app.frame();
        let shown = app.read(|r| {
            let l = &r.line_by_line;
            let (new, old) = (l.shown.as_ref().expect("the cover never goes"), l.before.as_ref());
            // Until all of the new one is there, the old one lies under it on the same cover.
            assert!(l.turn.is_none() || old.is_some_and(|o| o.made.cover == new.made.cover && o.made.plan == new.made.plan));
            new.made.track == NEXT && l.turn.is_none()
        });
        if shown {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(app.read(|r| r.line_by_line.before.is_none() && r.line_by_line.shown.as_ref().unwrap().made.track == NEXT));
    // Not all of them in one frame, which that would make late.
    let left = |app: &mut App| app.read(|r| r.line_by_line.gone.len());
    let mut last = left(&mut app);
    assert!(last > GIVEN, "{last}");
    while last > 0 {
        app.frame();
        assert_eq!(left(&mut app), last.saturating_sub(GIVEN));
        last = left(&mut app);
    }
    app.root.update(app.cx, |r, _| {
        r.graveyard.clear();
        let held = r.line_by_line.shown.as_ref().unwrap().sheet.images().count();
        r.clear_line_by_line();
        assert_eq!(r.graveyard.len(), held);
        assert!(r.line_by_line.shown.is_none() && r.line_by_line.painting.is_none() && r.line_by_line.timer.is_none());
        assert!(r.line_by_line.songs.len() == 2, "what was heard is kept");
        assert!(r.line_by_line.studio.is_some(), "the next sheet has the memory of this one");
    });
    assert!(app.data.path().exists());
}

#[gpui::test]
fn out_of_sight_only_one_sheet_is_kept(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let mut app = open(cx, MotionPref::Full, Finish::Glass);
    app.until("rest after the first sheet", |r| r.line_by_line.turn.is_none());
    app.plays(NEXT, true, 0);
    app.until("both sheets", |r| r.line_by_line.before.is_some());
    app.cx.simulate_visibility_change(gpui::WindowVisibility::Hidden);
    app.read(|r| {
        let l = &r.line_by_line;
        let s = l.shown.as_ref().unwrap();
        assert!(s.made.track == NEXT && s.lines.at.iter().all(|a| *a == s.level), "the new one is all there");
        assert!(l.before.is_none() && l.turn.is_none() && l.painting.is_none() && l.coming.is_none() && l.gone.is_empty());
        assert!(r.graveyard.is_empty(), "no frame comes that would empty it");
    });
    app.cx.simulate_visibility_change(gpui::WindowVisibility::Visible);
    app.frame();
    assert!(app.read(|r| r.line_by_line.turn.is_none() && r.line_by_line.shown.is_some()));
}

/// Where a desktop does not say that a window is out of sight, only the frames stay away.
#[gpui::test]
fn a_change_that_no_frame_ends_is_ended_all_the_same(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let mut app = open(cx, MotionPref::Full, Finish::Glass);
    app.until("rest after the first sheet", |r| r.line_by_line.turn.is_none() && r.line_by_line.gone.is_empty());
    app.plays(NEXT, true, 0);
    app.until("both sheets", |r| r.line_by_line.before.is_some());
    let old = app.read(|r| Arc::downgrade(&r.line_by_line.before.as_ref().unwrap().sheet.bed));

    // With frames it takes its time.
    app.cx.executor().advance_clock(UNSEEN);
    app.cx.run_until_parked();
    assert!(app.read(|r| r.line_by_line.turn.is_some() && r.line_by_line.before.is_some()));

    app.root.update(app.cx, |r, _| r.line_by_line.last = Instant::now().checked_sub(2 * UNSEEN));
    app.cx.executor().advance_clock(UNSEEN);
    app.cx.run_until_parked();
    app.read(|r| {
        let l = &r.line_by_line;
        assert!(l.turn.is_none() && l.before.is_none() && l.gone.is_empty() && r.graveyard.is_empty());
        assert!(l.shown.as_ref().unwrap().made.track == NEXT);
    });
    assert!(old.upgrade().is_none(), "nobody has the old sheet any more");

    // The frames may also end the turn, and stop while the old sheet is still going.
    app.plays(SONG, true, 0);
    app.until("both sheets again", |r| r.line_by_line.before.is_some());
    let old = app.read(|r| Arc::downgrade(&r.line_by_line.before.as_ref().unwrap().sheet.bed));
    app.until("the old one on its way out", |r| r.line_by_line.turn.is_none() && !r.line_by_line.gone.is_empty());
    app.root.update(app.cx, |r, _| r.line_by_line.last = Instant::now().checked_sub(2 * UNSEEN));
    app.cx.executor().advance_clock(UNSEEN);
    app.cx.run_until_parked();
    app.read(|r| {
        let l = &r.line_by_line;
        assert!(l.gone.is_empty() && r.graveyard.is_empty(), "{} and {} are left", l.gone.len(), r.graveyard.len());
        assert!(l.watch.is_none(), "there is nothing left to watch");
    });
    assert!(old.upgrade().is_none(), "nor the one after it");
}

#[gpui::test]
fn a_pause_in_the_middle_of_a_change_comes_to_rest(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let mut app = open(cx, MotionPref::Full, Finish::Glass);
    app.until("rest after the first sheet", |r| r.line_by_line.turn.is_none() && r.line_by_line.gone.is_empty());
    app.plays(NEXT, true, 0);
    app.until("the change", |r| r.line_by_line.turn.is_some());
    app.plays(NEXT, false, 100);
    app.until("rest", |r| {
        let l = &r.line_by_line;
        l.turn.is_none() && l.gone.is_empty() && l.painting.is_none() && l.timer.is_none() && l.due.is_none()
            && l.shown.as_ref().is_some_and(|s| s.made.track == NEXT && !s.lines.busy && s.energy == 0.0)
    });
    app.cx.executor().advance_clock(UNSEEN);
    app.cx.run_until_parked();
    app.read(|r| {
        let l = &r.line_by_line;
        assert!(l.before.is_none() && l.coming.is_none() && l.gone.is_empty(), "one sheet");
        assert!(l.shown.as_ref().unwrap().lines.at.iter().all(|a| (a - LOW).abs() < 1e-3), "all of it lies down");
        assert!(l.watch.is_none() && l.timer.is_none() && l.due.is_none());
    });
}

#[gpui::test]
fn taking_hold_of_the_picture_far_from_the_music_is_no_blink(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let mut app = open(cx, MotionPref::Full, Finish::Glass);
    app.plays(SONG, false, 2_000);
    app.until("rest", |r| {
        let l = &r.line_by_line;
        l.turn.is_none() && l.gone.is_empty() && l.shown.as_ref().is_some_and(|s| !s.lines.busy && s.energy == 0.0)
    });
    app.root.update(app.cx, |r, _| {
        let (key, window) = (r.player.key().unwrap(), r.last_size);
        let l = &mut r.line_by_line;
        let s = l.shown.as_mut().unwrap();
        // The hand is where the music is, and the wave 30 lines from there.
        let y = s.sheet.plan.zone.0 + s.here * s.sheet.plan.pitch(s.lines.at.len());
        s.around = under(&s.sheet.plan, y, s.lines.at.len()) + 30.0;
        l.grip = Some(Grip { key, at: (0.0, 0.0), moved: true, active: false, window });
        l.aim = Some((600.0, y));
        let began = Instant::now();
        l.last = Some(began);
        let (mut was, mut arrived, mut there) = ((1.0, 1.0), None, None);
        let mut busy = true;
        for frame in 1..=400 {
            busy = r.move_lines(SONG, began + Duration::from_secs_f64(f64::from(frame) / 160.0));
            let l = &r.line_by_line;
            let is = (l.wave.0, l.warm.0);
            assert!((is.0 - was.0).abs() <= 0.2 && (is.1 - was.1).abs() <= 0.2, "frame {frame}: {was:?} to {is:?}");
            was = is;
            if frame == 40 {
                assert!(is.1 < 0.01, "the warm line has given way: {is:?}");
            }
            if is.0 < 0.15 {
                arrived.get_or_insert(frame);
            }
            if l.travel.off == 0.0 && l.travel.speed == 0.0 {
                let since = frame - *there.get_or_insert(frame);
                assert!(since < 40 || is.0 > 0.99 && is.1 > 0.99, "{since} frames after the wave: {is:?}");
            }
        }
        assert!(arrived.is_some_and(|frame| frame <= 40), "the wave gives way: {arrived:?}");
        assert!(there.is_some() && !busy && was == (1.0, 1.0), "and all comes to rest: {was:?}");
    });
}

/// Under the name there is only a soft patch. The cover ends in its own edge.
fn the_foot_is_left(cx: &mut TestAppContext, title: &str, width: f32) {
    cx.executor().allow_parking();
    let mut app = open_titled(cx, MotionPref::Reduced, Finish::Glass, title);
    app.cx.simulate_resize(size(px(width), px(800.0)));
    app.until("a sheet for this window", |r| r.line_by_line.shown.as_ref().is_some_and(|s| s.sheet.plan.w == width));
    app.root.update(app.cx, |r, cx| {
        r.immersive.leave_alone();
        cx.notify();
    });
    app.until("rest with the name", |r| r.immersive.rests() && r.listening_awake(Instant::now()) == 0.0 && r.line_by_line.name.is_some());
    app.frame();
    let plan = app.read(|r| r.line_by_line.shown.as_ref().unwrap().sheet.plan);
    let (quads, scale) = app.cx.update(|window, _| (window.painted_quads(), window.scale_factor()));
    let (x, y, side) = plan.cover;
    assert!(!quads.is_empty());
    for quad in quads {
        let shown = quad.bounds.intersect(&quad.content_mask.bounds);
        let (left, top) = (shown.origin.x.0 / scale, shown.origin.y.0 / scale);
        let (wide, tall) = (shown.size.width.0 / scale, shown.size.height.0 / scale);
        // The ground of the whole window lies under the cover.
        let whole = wide >= plan.w - 1.0 && tall >= plan.h - 1.0;
        let on = left < x + side && left + wide > x && top < y + side && top + tall > y;
        assert!(whole || !on || wide < side / 4.0, "{title:?} at {width}: {wide} by {tall} at {left}, {top} covers the cover");
    }
}

#[gpui::test]
fn a_short_name_leaves_the_foot_of_the_cover_alone(cx: &mut TestAppContext) {
    the_foot_is_left(cx, "So", 1200.0);
}

#[gpui::test]
fn a_long_name_leaves_the_foot_of_the_cover_alone(cx: &mut TestAppContext) {
    the_foot_is_left(cx, "A title that has many more words than one line of the window has room for", 1200.0);
}

#[gpui::test]
fn a_huge_name_leaves_the_foot_of_the_cover_alone_in_a_narrow_window(cx: &mut TestAppContext) {
    the_foot_is_left(cx, &"word ".repeat(600), 500.0);
}

#[gpui::test]
fn a_change_of_songs_is_no_time_for_fewer_frames(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let mut app = open(cx, MotionPref::Full, Finish::Glass);
    app.until("rest after the first sheet", |r| r.line_by_line.turn.is_none());
    app.plays(NEXT, false, 0);
    app.until("the next sheet", |r| r.line_by_line.turn.is_some());
    app.root.update(app.cx, |r, _| (r.line_by_line.calm, r.line_by_line.loud) = (5.0, 0.0));
    app.frame();
    assert!(app.read(|r| r.line_by_line.turn.is_some() && r.line_by_line.calm == 0.0));
}

#[test]
fn the_song_that_plays_is_not_forgotten_for_the_next_one() {
    let mut l = LineByLine::default();
    let all = |l: &LineByLine| l.songs.iter().map(|(t, _)| t.0).collect::<Vec<_>>();
    (1..=6).for_each(|t| l.remember(TrackId(t), None, None));
    // The first of them is played again.
    l.remember(TrackId(7), None, Some(TrackId(1)));
    assert_eq!(all(&l), [1, 3, 4, 5, 6, 7]);
    l.remember(TrackId(8), None, Some(TrackId(7)));
    assert_eq!(all(&l), [3, 4, 5, 6, 7, 8]);
}

#[gpui::test]
fn a_book_for_a_title_does_not_stop_the_window(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    cx.update(|window, _| {
        let look = Look { family: "Inter".into(), weight: 600.0, size: 40.0, line: 45.0, tracking: NAME_TRACKING };
        let title = "A title that has a few more words than there is room for";
        let room = 0.6 * full_line(title, &look, window).width();
        assert_eq!(two_lines(title, &look, room, window).unwrap().len(), 2);
        let began = Instant::now();
        assert!(two_lines(&"word ".repeat(6000), &look, room, window).is_none());
        assert!(began.elapsed() < Duration::from_secs(2), "{:?}", began.elapsed());
    });
}

#[gpui::test]
fn a_sheet_that_nobody_waits_for_is_called_off(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let app = open(cx, MotionPref::Reduced, Finish::Glass);
    let now = Instant::now();
    let handle = app.cx.update(|window, _| window.window_handle());
    app.root.update(app.cx, |r, cx| {
        let shown = r.line_by_line.shown.take().unwrap();
        let made = shown.made.clone();
        r.graveyard.extend(shown.sheet.images());
        let off = |r: &PhlowRoot| r.line_by_line.painting.as_ref().unwrap().off.clone();

        r.paint_lines(made.clone(), now, handle, cx);
        let first = off(r);
        r.paint_lines(made.clone(), now, handle, cx);
        assert!(Arc::ptr_eq(&first, &off(r)) && !first.load(Relaxed), "the same sheet is not begun twice");

        // A window of another size takes the place of the first at once.
        let plan = Plan::new(1000.0, 700.0, 600.0, 1.0, 0.0);
        r.paint_lines(For { plan, ..made.clone() }, now, handle, cx);
        let second = off(r);
        assert!(first.load(Relaxed) && !second.load(Relaxed));

        // With a sheet in the window the next song has to settle first.
        r.line_by_line.shown = Some(shown);
        assert!(r.paint_lines(For { track: NEXT, ..made.clone() }, now, handle, cx));
        assert!(second.load(Relaxed) && r.line_by_line.painting.is_none());

        r.paint_lines(For { track: NEXT, ..made }, now + SETTLED, handle, cx);
        let third = off(r);
        r.clear_line_by_line();
        assert!(third.load(Relaxed), "leaving the view ends its work");
    });
    app.cx.run_until_parked();
    assert!(app.data.path().exists());
}

#[gpui::test]
fn nothing_moves_while_the_song_is_paused(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let mut app = open(cx, MotionPref::Full, Finish::Glass);
    app.plays(SONG, false, 9_000);
    app.until("rest", |r| {
        let l = &r.line_by_line;
        l.turn.is_none() && l.shown.as_ref().is_some_and(|s| !s.lines.busy && s.energy == 0.0)
    });
    app.frame();
    assert!(app.read(|r| r.line_by_line.timer.is_none() && r.line_by_line.due.is_none()));
    let at = app.read(|r| r.line_by_line.shown.as_ref().unwrap().lines.at.clone());
    assert!(at.iter().all(|a| (a - LOW).abs() < 1e-3), "a pause leaves the lines lower");
}

// ------------------------------------------------------------------ what comes along

/// Everything the window asks of a sheet, at every height, size and place.
fn finite(sheet: &Sheet) {
    let n = sheet.ruled.lines();
    for fit in [(1.0, 1.0), (0.01, 3.0), (7.0, 0.02)] {
        for here in [0.0, n as f32 / 2.0, n as f32 - 0.0001] {
            for at in [0.0, 0.4, 1.0, 1.6] {
                let beat = Beat { around: here + 3.0, held: at, loud: 1.0, light: true, ..beat(here) };
                let lines = vec![at; n];
                for (s, much) in raise(sheet, &lines, &beat, fit) {
                    assert!(s.place.iter().chain(&s.shows).chain([&much]).all(|v| v.is_finite()), "{s:?}");
                    assert!(s.face < sheet.rows[s.line].image.as_ref().unwrap().frame_count());
                }
                for line in [-5.0, 0.0, here, n as f32 + 9.0] {
                    let c = crest(sheet, &lines, &beat, fit, line);
                    assert!(c.0.is_finite() && c.1.is_finite(), "{c:?}");
                    assert!(sheet.light_at(c.0, c.1).is_finite());
                }
            }
        }
        for gone in [0.0, 0.3, 9.0] {
            coming(sheet, &Turn { from: 0.0, gone, rate: 1.0 }, fit);
        }
        bed_parts(sheet, 0.0, sheet.size.1 * fit.1, fit).count();
    }
}

#[test]
fn any_cover_window_and_song_can_be_painted() {
    type Of = fn(usize) -> Ruled;
    let songs: [(&str, Of); 6] = [
        ("nothing", |most| even(0.0, most)),
        ("three hours", |most| even(10_800.0, most)),
        ("one line", |_| drummed(1)),
        ("112 lines", |_| drummed(112)),
        ("silence", |_| Ruled { heights: vec![0.0; 50 * POINTS], ..drummed(50) }),
        ("no numbers", |_| Ruled { heights: vec![f32::NAN; 50 * POINTS], ..drummed(50) }),
    ];
    let busy = |w, h| RgbaImage::from_fn(w, h, |x, y| Rgba([(x * 7) as u8, (y * 13) as u8, (x ^ y) as u8, (x * y) as u8]));
    let sprite = |i: RgbaImage| Arc::new(RenderImage::new(vec![image::Frame::new(i)]));
    let mut covers: Vec<(String, Arc<RenderImage>)> = [(1, 1), (2, 2), (9, 9), (7, 3000), (3000, 7), (17, 900), (300, 300), (1601, 40)]
        .map(|(w, h)| (format!("{w}x{h}"), sprite(busy(w, h))))
        .into();
    covers.push(("lined".to_owned(), sprite(lined())));
    let go = |cover: &Arc<RenderImage>, song: Of, (w, h): (f32, f32), scale: f32, bare: f32, paper| {
        let plan = Plan::new(w, h, h - 90.0, scale, bare);
        let cover = Cover::new(cover.clone(), 1).or_else(|| Cover::new(cover.clone(), 0)).unwrap();
        let sheet = super::paint(&cover, song(plan.most()), plan, if paper { PAPER } else { ROOM }, &Off::new(false)).unwrap();
        finite(&sheet);
    };
    for (name, cover) in &covers {
        for (song, of) in songs {
            go(cover, of, (420.0, 330.0), 1.0, if name == "lined" { 1.0 } else { 0.0 }, song == "silence");
        }
    }
    for window in [(1.0, 1.0), (1.0, 900.0), (900.0, 1.0), (90.0, 2500.0), (2500.0, 90.0), (0.4, 0.4)] {
        for scale in [1.0, 1.25, 3.0] {
            go(&covers[6].1, songs[3].1, window, scale, 0.0, false);
            go(&covers[8].1, songs[3].1, window, scale, 1.0, false);
        }
    }
    go(&covers[6].1, songs[3].1, (3840.0, 2160.0), 1.0, 0.0, false);
}

/// Everything a hand can do, in any order, from the same start each time.
fn rough(cx: &mut TestAppContext, seed: u32, finish: Finish) {
    cx.executor().allow_parking();
    let mut app = open(cx, MotionPref::Full, finish);
    let mut s = seed;
    let mut roll = move |n: u32| {
        s ^= s << 13;
        s ^= s >> 17;
        s ^= s << 5;
        s % n
    };
    let mut done = Vec::new();
    let (mut at, mut track, mut playing) = (0u64, SONG, true);
    for _ in 0..150 {
        let what = roll(22);
        done.push(what);
        let (x, y) = (roll(1300) as f32 - 50.0, roll(900) as f32 - 50.0);
        match what {
            0 if roll(2) == 0 => app.cx.simulate_keystrokes("v"),
            1 if roll(4) == 0 || !app.read(|r| r.listening()) => app.cx.simulate_keystrokes("f"),
            2 => app.cx.simulate_keystrokes("b"),
            3 if app.read(|r| r.holding_line_by_line()) => app.cx.simulate_keystrokes("escape"),
            4 | 5 => app.press(x, y),
            6..=8 => app.drag(x, y),
            9 => app.release(x, y),
            10 => {
                playing = !playing;
                app.plays(track, playing, at);
            }
            11 | 12 => {
                track = if track == SONG { NEXT } else { SONG };
                app.plays(track, playing, 0);
            }
            13 => {
                at = u64::from(roll(45_000));
                app.plays(track, playing, at);
            }
            14 => app.cx.simulate_resize(size(px(320.0 + roll(1600) as f32), px(400.0 + roll(800) as f32))),
            15 => app.root.update(app.cx, |r, _| r.motion = if r.motion == MotionPref::Full { MotionPref::Reduced } else { MotionPref::Full }),
            _ => {}
        }
        for _ in 0..roll(4) {
            app.frame();
        }
        if !app.read(|r| r.listening()) {
            app.cx.simulate_keystrokes("f");
        }
        if roll(5) == 0 && app.read(|r| r.line_by_line_on()) {
            app.until("a sheet", |r| r.line_by_line.shown.is_some());
        }
        if roll(3) == 0 {
            std::thread::sleep(Duration::from_millis(u64::from(roll(30))));
        }
        app.read(|r| {
            let l = &r.line_by_line;
            for s in l.shown.iter().chain(&l.before) {
                assert_eq!(s.lines.at.len(), s.sheet.ruled.lines(), "{done:?}");
                assert!(s.lines.at.iter().all(|a| a.is_finite()) && s.around.is_finite() && s.energy.is_finite());
            }
            assert!(l.turn.is_some() || l.before.is_none(), "{done:?}");
            assert!(l.loud.is_finite() && l.mark.at.0.is_finite());
        });
    }
    // Whatever happened, it comes to rest with the right song.
    app.cx.simulate_resize(size(px(1200.0), px(800.0)));
    app.root.update(app.cx, |r, _| r.motion = MotionPref::Full);
    app.plays(track, false, 5_000);
    app.release(10.0, 10.0);
    for _ in 0..8 {
        if app.read(|r| r.line_by_line_on()) {
            break;
        }
        let key = if app.read(|r| r.listening()) { "v" } else { "f" };
        app.cx.simulate_keystrokes(key);
        app.frame();
    }
    app.until("rest", |r| {
        let l = &r.line_by_line;
        l.turn.is_none() && l.painting.is_none() && l.timer.is_none() && l.due.is_none()
            && l.shown.as_ref().is_some_and(|s| s.made.track == track && !s.lines.busy && s.energy == 0.0)
    });
    app.cx.simulate_keystrokes("f");
    app.frame();
    app.read(|r| {
        let l = &r.line_by_line;
        assert!(!r.listening() && l.shown.is_none() && l.painting.is_none() && l.timer.is_none() && l.hearing.is_none());
    });
}

#[gpui::test]
fn a_rough_hand_breaks_nothing_in_glass(cx: &mut TestAppContext) {
    rough(cx, 0x1234_5678, Finish::Glass);
}

#[gpui::test]
fn a_rough_hand_breaks_nothing_in_flat(cx: &mut TestAppContext) {
    rough(cx, 0x0bad_cafe, Finish::Flat);
}

#[gpui::test]
fn the_ground_is_the_same_at_rest_and_fades_to_that_of_the_next_sheet(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let mut app = open(cx, MotionPref::Full, Finish::Glass);
    app.until("the sheet all the way down", |r| r.line_by_line.turn.is_none());
    let own = crate::ground::even(None, None, &builtin_glass().tokens);
    let own = [own.r, own.g, own.b];
    let ground = |app: &mut App<'_>| app.read(|r| r.line_by_line.ground([1.0; 3]));
    assert_eq!(ground(&mut app), own);
    app.root.update(app.cx, |r, cx| {
        r.immersive.leave_alone();
        cx.notify();
    });
    app.until("rest", |r| r.immersive.rests());
    assert_eq!(ground(&mut app), own);

    app.plays(NEXT, true, 0);
    app.until("the next sheet", |r| r.line_by_line.before.is_some());
    app.root.update(app.cx, |r, _| {
        let l = &mut r.line_by_line;
        l.before.as_mut().unwrap().made.ground.color = [0.2; 3];
        l.shown.as_mut().unwrap().made.ground.color = [0.1; 3];
        let last = l.shown.as_ref().unwrap().lines.at.len();
        let comes = l.turn.unwrap().begins(last as f32, last);
        assert!(comes > 0.1, "it begins with the music, and that is far from the end: {comes}");
        let mut at = |gone: f32| {
            l.turn.as_mut().unwrap().gone = gone;
            l.ground([1.0; 3])[0]
        };
        assert_eq!(at(0.0), 0.2);
        assert_eq!(at(comes), 0.2, "it is still over the old one");
        assert!((at(comes + FADE / 2.0) - 0.15).abs() < 0.001);
        assert!((at(comes + FADE) - 0.1).abs() < 1e-6);
        l.turn = None;
        assert_eq!(l.ground([1.0; 3])[0], 0.1, "and it is the new one's from then on");
    });
}
