use std::time::Instant;

use image::{Rgba, RgbaImage};
use phlow_theme::{Rgba as Color, contrast};
use phlow_ui::art::{
    bake_dim, bake_reflection, bake_room, dim_tone, from_render, light_ceiling, light_disc, missing_art, room_shade,
    to_render,
};
use phlow_ui::layout::frame;

#[test]
fn absent_art_is_terminal_and_reflection_flips_the_bottom() {
    let r = bake_room(None, [16, 20, 25], false);
    assert_eq!(r.dimensions(), (160, 100));
    assert!(r.pixels().all(|p| p.0 == [16, 20, 25, 255]));
    let src = image::RgbaImage::from_fn(100, 100, |_, y| image::Rgba([y as u8, 0, 0, 255]));
    let m = bake_reflection(&src);
    assert_eq!(m.dimensions(), (128, 24));
    assert_eq!(m.get_pixel(0, 0).0, [99, 0, 0, 66]);
    assert_eq!(m.get_pixel(0, 23).0[3], 0);
}

#[test]
fn missing_art_draws_centred_32px_outline_disc() {
    let img = missing_art(224);
    assert_eq!(img.dimensions(), (224, 224));

    let bg = [0x35, 0x43, 0x4B, 255];
    let disc = [0xC6, 0xCF, 0xD1, 255];

    // Corners and centre are background (outline, not filled).
    assert_eq!(img.get_pixel(0, 0).0, bg);
    assert_eq!(img.get_pixel(223, 223).0, bg);
    assert_eq!(img.get_pixel(112, 112).0, bg);
    assert_eq!(img.get_pixel(111, 111).0, bg);

    // Points on the 32 px diameter ring (radius ~15 px around centre 112.0) hit #C6CFD1.
    assert_eq!(img.get_pixel(112 + 15, 112).0, disc);
    assert_eq!(img.get_pixel(112 - 15 - 1, 112).0, disc);
    assert_eq!(img.get_pixel(112, 112 + 15).0, disc);
    assert_eq!(img.get_pixel(112, 112 - 15 - 1).0, disc);

    // Just outside the 32 px disc (radius 18) is back to background.
    assert_eq!(img.get_pixel(112 + 18, 112).0, bg);
    assert_eq!(img.get_pixel(112, 112 + 18).0, bg);
}

#[test]
fn bake_dim_size_and_tone_math() {
    // Black input: grayscale(0.88) -> 0, brightness(0.26) -> 0, contrast(0.94) about mid-grey -> ~8.
    let black = RgbaImage::from_pixel(512, 512, Rgba([0, 0, 0, 255]));
    let dim_black = bake_dim(&black);
    assert_eq!(dim_black.dimensions(), (224, 224));
    let p = dim_black.get_pixel(112, 112).0;
    assert_eq!(p[3], 255);
    assert!((7..=8).contains(&p[0]), "expected ~8 from 0.94 contrast lift, got {p:?}");
    assert_eq!(p[0], p[1]);
    assert_eq!(p[1], p[2]);

    // White input: 255 * 0.26 = 66.3; (66.3 - 127.5) * 0.94 + 127.5 = 69.972 -> ~70.
    let white = RgbaImage::from_pixel(512, 512, Rgba([255, 255, 255, 255]));
    let dim_white = bake_dim(&white);
    assert_eq!(dim_white.dimensions(), (224, 224));
    let p = dim_white.get_pixel(112, 112).0;
    assert!((69..=71).contains(&p[0]), "expected ~70 for white side face, got {p:?}");
    assert_eq!(p[0], p[1]);
    assert_eq!(p[1], p[2]);

    // Pure red input: mostly desaturated (88% grey), darkened, low contrast.
    let red = RgbaImage::from_pixel(300, 300, Rgba([255, 0, 0, 255]));
    let dim_red = bake_dim(&red);
    assert_eq!(dim_red.dimensions(), (224, 224));
    let p = dim_red.get_pixel(112, 112).0;
    assert!(p[0] > p[1], "12% original red should remain warmer than green: {p:?}");
    assert_eq!(p[1], p[2]);
    assert!(p[0] < 45, "red side face should be darkened: {p:?}");
}

#[test]
fn bake_room_blurs_saturates_and_dims_pale_covers() {
    let split = RgbaImage::from_fn(256, 256, |x, _| {
        if x < 128 { Rgba([90, 35, 25, 255]) } else { Rgba([20, 60, 100, 255]) }
    });
    let normal = bake_room(Some(&split), [16, 20, 25], false);
    let pale = bake_room(Some(&split), [16, 20, 25], true);
    assert!(normal.pixels().all(|p| luminance(p) < light_ceiling(1.0)), "the light ceiling leaves it alone");
    assert_eq!(normal.dimensions(), (160, 100));
    assert_eq!(pale.dimensions(), (160, 100));
    assert!(normal.pixels().all(|p| p.0[3] == 255));
    assert!(pale.pixels().all(|p| p.0[3] == 255));

    // Pale cover brightness (0.66) is measurably darker than normal (0.96).
    let avg_luma = |im: &RgbaImage| -> f32 {
        let luma = |p: &Rgba<u8>| 0.2126 * p.0[0] as f32 + 0.7152 * p.0[1] as f32 + 0.0722 * p.0[2] as f32;
        im.pixels().map(luma).sum::<f32>() / im.pixels().len() as f32
    };
    let ln = avg_luma(&normal);
    let lp = avg_luma(&pale);
    assert!(lp < ln * 0.75, "expected pale luma {lp} < 0.75 * normal {ln}");

    // Sigma-13 blur softens the vertical split across the middle.
    let left = normal.get_pixel(78, 50).0;
    let right = normal.get_pixel(81, 50).0;
    assert!(
        (left[0] as i32 - right[0] as i32).abs() < 30,
        "blur should soften centre seam: left={left:?}, right={right:?}"
    );
}

fn linear(c: u8) -> f32 {
    let c = c as f32 / 255.0;
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn luminance(p: &Rgba<u8>) -> f32 {
    0.2126 * linear(p.0[0]) + 0.7152 * linear(p.0[1]) + 0.0722 * linear(p.0[2])
}

/// Middle of row `y` of the field, as a fraction of its height.
fn at(y: u32) -> f32 {
    (y as f32 + 0.5) / 100.0
}

/// What a plain cover of colour `c` bakes to without a ceiling.
fn unlit(c: [u8; 3], light: bool) -> [f32; 3] {
    let c = c.map(f32::from);
    let l = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    c.map(|c| ((l + (c - l) * 1.55) * if light { 0.66 } else { 0.96 }).clamp(0.0, 255.0))
}

#[test]
fn the_light_ceiling_falls_from_the_header_without_a_boundary() {
    for (v, want) in [(0.0, 0.102), (0.06, 0.088_354), (0.25, 0.065_831), (0.5, 0.058_688), (1.0, 0.058)] {
        assert!((light_ceiling(v) - want).abs() < 1e-5, "{v}: {}", light_ceiling(v));
    }
    let all: Vec<f32> = (0..=1000).map(|i| light_ceiling(i as f32 / 1000.0)).collect();
    let steps: Vec<f32> = all.windows(2).map(|w| w[0] - w[1]).collect();
    assert!(steps.iter().all(|s| *s >= -1e-7), "never brighter further down");
    assert!(steps.windows(2).all(|w| (w[0] - w[1]).abs() < 3e-6), "the slope has no corner either");
}

#[test]
fn a_dark_room_is_baked_as_before_the_ceiling() {
    let dark = RgbaImage::from_fn(256, 256, |x, y| Rgba([20 + (x / 8) as u8, 30 + (y / 8) as u8, 62 - (x / 8) as u8, 255]));
    let room = bake_room(Some(&dark), [16, 20, 25], false);
    assert!(room.enumerate_pixels().all(|(_, y, p)| luminance(p) < light_ceiling(at(y))), "the cover is dark enough");
    let got = [(0, 0), (80, 10), (159, 30), (40, 50), (100, 70), (0, 99), (159, 99)].map(|(x, y)| {
        let [r, g, b, _] = room.get_pixel(x, y).0;
        [r, g, b]
    });
    // Read from the bake before it had a ceiling (b74d8b1).
    let before =
        [[17, 33, 68], [33, 34, 49], [48, 38, 30], [21, 45, 55], [32, 50, 39], [9, 58, 60], [42, 56, 23]];
    assert_eq!(got, before);
}

#[test]
fn a_bright_room_keeps_its_hue_under_the_ceiling() {
    for cover in [[255, 255, 255], [0xE8; 3], [255, 0xD2, 0], [90, 200, 240], [240, 120, 160]] {
        let src = RgbaImage::from_pixel(64, 64, Rgba([cover[0], cover[1], cover[2], 255]));
        for light in [false, true] {
            let room = bake_room(Some(&src), [16, 20, 25], light);
            // A plain cover bakes to one colour.
            let free = unlit(cover, light).map(|c| c.round() as u8);
            let free = Rgba([free[0], free[1], free[2], 255]);
            assert!(luminance(&free) > light_ceiling(0.0), "{cover:?} is bright: {free:?}");
            for y in 0..100 {
                let (p, v) = (room.get_pixel(80, y), at(y));
                // The ceiling holds from the first row to the last.
                let (is, most) = (luminance(p), light_ceiling(v));
                assert!(is <= most && is > most * 0.95, "row {y} of {cover:?}: {is} under {most}");
                // The same colour, only less of it, to two 8-bit steps: both
                // colours compared are whole ones.
                let dim = is / luminance(&free);
                for c in 0..3 {
                    let (lo, hi) = (linear(p.0[c].saturating_sub(2)), linear(p.0[c].saturating_add(2)));
                    let want = linear(free.0[c]) * dim;
                    assert!((lo..=hi).contains(&want), "row {y} of {cover:?}: {p:?} from {free:?}");
                }
            }
        }
    }
}

#[test]
fn a_white_room_falls_off_without_a_band() {
    let white = RgbaImage::from_pixel(64, 64, Rgba([255; 4]));
    for light in [false, true] {
        let room = bake_room(Some(&white), [16, 20, 25], light);
        let g: Vec<i32> = (0..100).map(|y| room.get_pixel(0, y).0[0] as i32).collect();
        let steps: Vec<i32> = g.windows(2).map(|w| w[0] - w[1]).collect();
        assert!(steps.iter().all(|s| (0..=2).contains(s)), "a little darker with each row, or the same: {g:?}");
        assert!((15..=30).contains(&(g[0] - g[99])), "{g:?}");
        assert!(steps.windows(2).all(|w| (w[1] - w[0]).abs() <= 1), "{steps:?}");
    }
}

/// White text on the finished room: the field under the shade, and the pool of
/// light over the caption.
#[test]
fn text_reads_on_the_palest_rooms() {
    let shade = room_shade(320, 200);
    let over = |c: &Rgba<u8>, under: Color| {
        Color::rgb8(c.0[0], c.0[1], c.0[2], c.0[3] as f32 / 255.0).over(under)
    };
    for cover in [[255, 255, 255], [0xE8; 3], [255, 0xD2, 0]] {
        let src = RgbaImage::from_pixel(64, 64, Rgba([cover[0], cover[1], cover[2], 255]));
        for light in [false, true] {
            let room = bake_room(Some(&src), [16, 20, 25], light);
            for (w, h) in [(840.0, 1400.0), (420.0, 880.0), (1600.0, 1000.0)] {
                let f = frame(w, h);
                let artist = f.cap_top + f.title_line;
                let pool = Color::white(0x14 as f32 / 255.0);
                // Where, white of the text, what lies on the room there, and the least contrast.
                for (from, to, text, lit, least) in [
                    (f.cap_top, artist, 1.0, pool, 3.0),
                    (artist, f.cap_top + f.cap_h, 0.72, pool, 4.5),
                    (f.song_top, f.song_top + f.song_h, 0xD6 as f32 / 255.0, Color::white(0.0), 4.5),
                    (f.song_top, f.song_top + f.song_h, 1.0, Color::white(0x1F as f32 / 255.0), 4.5),
                ] {
                    for y in from as u32..to as u32 {
                        let v = y as f32 / h;
                        let field = room.get_pixel(80, (v * 100.0) as u32);
                        let ground = Color::rgb8(field.0[0], field.0[1], field.0[2], 1.0);
                        let ground = lit.over(over(shade.get_pixel(160, (v * 200.0) as u32), ground));
                        let is = contrast(Color::white(text), ground);
                        assert!(is >= least, "{cover:?} at {w}x{h}, y {y}: {is} for white {text}");
                    }
                }
            }
        }
    }
}

#[test]
fn bake_reflection_handles_tiny_images_and_alpha_stops() {
    // 4x4 image has floor(0.10 * 4) == 0, so max(1, 0) = 1 row is mirrored.
    let tiny = RgbaImage::from_fn(4, 4, |_, y| Rgba([y as u8 * 60, 10, 20, 255]));
    let m = bake_reflection(&tiny);
    assert_eq!(m.dimensions(), (128, 24));
    assert_eq!(m.get_pixel(0, 0).0, [180, 10, 20, 66]);
    assert_eq!(m.get_pixel(0, 23).0[3], 0);

    // Alpha decreases monotonically across the stops (.26 -> .10 -> .025 -> 0).
    let a0 = m.get_pixel(0, 0).0[3];
    let a30 = m.get_pixel(0, 7).0[3];
    let a70 = m.get_pixel(0, 16).0[3];
    let a100 = m.get_pixel(0, 23).0[3];
    assert!(a0 > a30 && a30 > a70 && a70 > a100);
    assert!((24..=27).contains(&a30), "30% stop should be ~25.5, got {a30}");
    assert!((5..=8).contains(&a70), "70% stop should be ~6.4, got {a70}");
}

#[test]
fn room_shade_composites_vertical_stops_ellipse_and_vignette() {
    let shade = room_shade(160, 100);
    assert_eq!(shade.dimensions(), (160, 100));

    // Transparent overlay everywhere (never opaque).
    assert!(shade.pixels().all(|p| p.0[3] < 255));

    // Vertical stops: top (0%) and lower-mid (63%) are denser than upper-mid (38%).
    let a_top = shade.get_pixel(80, 0).0[3];
    let a_mid = shade.get_pixel(80, 38).0[3];
    let a_low = shade.get_pixel(80, 63).0[3];
    assert!(a_top > a_mid, "top alpha {a_top} should exceed 38% alpha {a_mid}");
    assert!(a_low > a_mid, "63% alpha {a_low} should exceed 38% alpha {a_mid}");

    // Vignette makes bottom corners denser than bottom centre.
    let a_bottom_center = shade.get_pixel(80, 99).0[3];
    let a_bottom_corner = shade.get_pixel(0, 99).0[3];
    assert!(
        a_bottom_corner > a_bottom_center,
        "corner alpha {a_bottom_corner} should exceed bottom centre {a_bottom_center}"
    );

    // White ellipse at (50%, 30%) lifts RGB luminance near (50%, 30%) vs far edge at same row.
    let center = shade.get_pixel(80, 30).0;
    let edge = shade.get_pixel(0, 30).0;
    let c_bright = center[0] as u32 + center[1] as u32 + center[2] as u32;
    let e_bright = edge[0] as u32 + edge[1] as u32 + edge[2] as u32;
    assert!(
        c_bright > e_bright,
        "white ellipse should brighten (50%,30%) center {center:?} over edge {edge:?}"
    );
}

#[test]
#[ignore = "timing benchmark: run with --release -- --ignored --nocapture"]
fn bake_timings_512_under_5ms() {
    let src = RgbaImage::from_fn(512, 512, |x, y| {
        Rgba([
            ((x * 255) / 512) as u8,
            ((y * 255) / 512) as u8,
            (((x ^ y) * 255) / 512) as u8,
            255,
        ])
    });

    // Warm up once before measuring.
    let _ = bake_dim(&src);
    let _ = bake_reflection(&src);
    let _ = bake_room(Some(&src), [16, 20, 25], false);
    let _ = missing_art(224);
    let _ = room_shade(160, 100);

    let iters = 20u32;

    let t0 = Instant::now();
    for _ in 0..iters {
        let _ = std::hint::black_box(bake_dim(&src));
    }
    let dim_ms = t0.elapsed().as_secs_f64() * 1000.0 / iters as f64;

    let t0 = Instant::now();
    for _ in 0..iters {
        let _ = std::hint::black_box(bake_reflection(&src));
    }
    let ref_ms = t0.elapsed().as_secs_f64() * 1000.0 / iters as f64;

    let t0 = Instant::now();
    for _ in 0..iters {
        let _ = std::hint::black_box(bake_room(Some(&src), [16, 20, 25], false));
    }
    let room_ms = t0.elapsed().as_secs_f64() * 1000.0 / iters as f64;

    let t0 = Instant::now();
    for _ in 0..iters {
        let _ = std::hint::black_box(missing_art(224));
    }
    let missing_ms = t0.elapsed().as_secs_f64() * 1000.0 / iters as f64;

    let t0 = Instant::now();
    for _ in 0..iters {
        let _ = std::hint::black_box(room_shade(160, 100));
    }
    let shade_ms = t0.elapsed().as_secs_f64() * 1000.0 / iters as f64;

    println!(
        "512x512 bakes (avg of {iters}): bake_dim={dim_ms:.3} ms, bake_reflection={ref_ms:.3} ms, bake_room={room_ms:.3} ms, missing_art(224)={missing_ms:.3} ms, room_shade(160x100)={shade_ms:.3} ms"
    );

    assert!(dim_ms < 5.0, "bake_dim took {dim_ms:.3} ms >= 5 ms");
    assert!(ref_ms < 5.0, "bake_reflection took {ref_ms:.3} ms >= 5 ms");
    assert!(room_ms < 5.0, "bake_room took {room_ms:.3} ms >= 5 ms");
    assert!(missing_ms < 5.0, "missing_art took {missing_ms:.3} ms >= 5 ms");
    assert!(shade_ms < 5.0, "room_shade took {shade_ms:.3} ms >= 5 ms");
}

#[test]
fn a_light_disc_follows_its_stops_and_ends_clear_inside_the_sprite() {
    let d = light_disc(128, &[(0.0, 0x17), (0.55, 0x08), (0.78, 0x00)]);
    assert_eq!(d.dimensions(), (128, 128));
    assert!(d.pixels().all(|p| p.0[..3] == [255, 255, 255]), "white everywhere, so filtering never darkens");
    let a = |x: u32, y: u32| d.get_pixel(x, y).0[3] as i32;
    assert!((a(64, 64) - 0x17).abs() <= 1);
    assert!((a(64 + 35, 64) - 0x08).abs() <= 1, "{}", a(99, 64));
    assert_eq!(a(64 + 51, 64), 0);
    for k in 0..128 {
        assert_eq!((a(k, 0), a(0, k), a(k, 127), a(127, k)), (0, 0, 0, 0));
    }
}

#[test]
fn a_flat_placeholder_dims_like_a_baked_face() {
    let src = RgbaImage::from_pixel(64, 64, Rgba([0x35, 0x43, 0x4B, 255]));
    let baked = bake_dim(&src).get_pixel(100, 100).0;
    assert_eq!(dim_tone([0x35, 0x43, 0x4B]), [baked[0], baked[1], baked[2]]);
}

#[test]
fn a_sprite_reads_back_as_the_picture_it_was_made_from() {
    let src = RgbaImage::from_fn(8, 8, |x, y| Rgba([x as u8, y as u8, 200, 255]));
    assert_eq!(from_render(&to_render(src.clone())), Some(src));
}
