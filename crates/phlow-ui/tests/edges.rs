//! The stack dissolves into the room at the window's edges.

use image::{Rgba, RgbaImage};
use phlow_ui::art::bake_room;
use phlow_ui::stack::{Backdrop, Ground, edge_bands};

const WINDOW: (f32, f32) = (1000., 500.);

fn ramp_image() -> RgbaImage {
    // Red rises left to right, green top to bottom.
    RgbaImage::from_fn(160, 100, |x, y| Rgba([x as u8, y as u8, 0, 255]))
}

/// A room showing one field, without a shade.
fn still(img: &RgbaImage) -> Backdrop<'_> {
    Backdrop { from: Ground::Pixels(img), to: Ground::Pixels(img), mix: 1., shade: None, strength: 1., under: [0.; 3] }
}

fn near(a: [f32; 3], b: [f32; 3], tol: f32) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() <= tol / 255.)
}

#[test]
fn bands_cover_the_range_without_gaps_or_overlap() {
    let img = ramp_image();
    let room = still(&img);
    let bands = edge_bands(&room, (76., 404.), WINDOW, 0.07, 1.);
    assert_eq!(bands.first().unwrap().y, 76.);
    let mut y = 76.0f32;
    for b in &bands {
        assert!((b.y - y).abs() < 1e-3 && b.h > 0.);
        y = b.y + b.h;
    }
    assert!((y - 404.).abs() < 1e-3);
    assert!(edge_bands(&room, (404., 404.), WINDOW, 0.07, 1.).is_empty());
}

#[test]
fn each_end_takes_the_rooms_own_colour_there() {
    let img = ramp_image();
    let bands = edge_bands(&still(&img), (0., 500.), WINDOW, 0.14, 1.);
    let mid = bands.iter().find(|b| b.y <= 250. && b.y + b.h > 250.).unwrap();
    let row = (mid.y + mid.h / 2.) / 500. * 100. - 0.5;
    assert!(near(mid.left.0, [0., row / 255., 0.], 1.), "{:?}", mid.left);
    assert!(near(mid.left.1, [(0.14 * 160. - 0.5) / 255., row / 255., 0.], 1.), "{:?}", mid.left);
    assert!(near(mid.right.0, [159. / 255., row / 255., 0.], 1.), "{:?}", mid.right);
    assert!(near(mid.right.1, [(0.86 * 160. - 0.5) / 255., row / 255., 0.], 1.), "{:?}", mid.right);
}

#[test]
fn two_fields_blend_by_the_rooms_own_mix_and_the_shade_lies_on_top() {
    let shade = RgbaImage::from_pixel(160, 100, Rgba([0, 0, 0, 51]));
    let (from, to) = (Ground::Flat([1., 0., 0.]), Ground::Flat([0., 1., 0.]));
    let room = Backdrop { from, to, mix: 0.25, shade: Some(&shade), strength: 1., under: [0.; 3] };
    let bands = edge_bands(&room, (0., 500.), WINDOW, 0.07, 1.);
    // .75 red + .25 green, under black at .2.
    for b in &bands {
        for c in [b.left.0, b.left.1, b.right.0, b.right.1] {
            assert!(near(c, [0.6, 0.2, 0.], 0.5), "{c:?}");
        }
    }
}

#[test]
fn a_steep_room_gets_thin_rows_and_a_calm_one_does_not() {
    // Blue has little luminance, so the light ceiling leaves it alone: a cover
    // that goes from blue to black makes a steep room.
    let split = RgbaImage::from_fn(64, 64, |_, y| Rgba([0, 0, if y < 16 { 120 } else { 0 }, 255]));
    let room = bake_room(Some(&split), [24, 24, 24], false);
    let calm = RgbaImage::from_pixel(160, 100, Rgba([90, 90, 90, 255]));
    for (w, h) in [(1600., 1000.), (840., 1400.), (420., 880.)] {
        for scale in [1., 1.5, 2.] {
            let reach = (48., h * 0.5);
            let bands = edge_bands(&still(&room), reach, (w, h), 0.14, scale);
            for pair in bands.windows(2) {
                assert!((pair[0].y + pair[0].h - pair[1].y).abs() < 1e-3, "a gap at {}", pair[1].y);
                let device = pair[1].y * scale;
                assert!((device - device.round()).abs() < 1e-2, "{device} is not a whole pixel");
                for (a, b) in [(pair[0].left.0, pair[1].left.0), (pair[0].right.0, pair[1].right.0)] {
                    assert!(near(a, b, 1.6), "{w}x{h} at {scale}: a stair at {} from {a:?} to {b:?}", pair[1].y);
                }
            }
            let plain = edge_bands(&still(&calm), reach, (w, h), 0.14, scale).len();
            assert_eq!(plain, ((reach.1 - reach.0) / 4f32).ceil() as usize);
            assert!(bands.len() > plain, "{w}x{h} at {scale}: no row was split");
            assert!(bands.len() < 3 * plain, "{} rows for {plain}", bands.len());
        }
    }
}

/// Coming back from a view that dims the room, the edges dim with it.
#[test]
fn the_edges_follow_a_dimmed_room() {
    let grey = Ground::Flat([0.8; 3]);
    let room = Backdrop { from: grey, to: grey, mix: 1., shade: None, strength: 0.5, under: [0.2, 0., 0.] };
    let bands = edge_bands(&room, (0., 100.), WINDOW, 0.07, 1.);
    assert!(near(bands[0].left.0, [0.5, 0.4, 0.4], 0.01), "{:?}", bands[0]);
}
