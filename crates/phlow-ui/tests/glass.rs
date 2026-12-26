//! Glass artwork bakes, nine-slice stretching and contrast scrims.

use image::RgbaImage;
use phlow_theme::{Rgba, builtin_glass, contrast};
use phlow_ui::art::bake_room;
use phlow_ui::glass::{
    GlassKind, HEAD_WASH, QUEUE_CURRENT_FILL, QUEUE_HOVER_FILL, QUEUE_REST, RAISED, SCRIM, bake_overlay, band_max,
    dimmed, field_scrim, header_scrim, icon_white, layer_alphas, nine_slice, overlay_spec, panel_backdrop, player_scrim,
    queue_shade, raised_alpha, results_scrim, row_profile, sheet_scrim, words_shade,
};
use phlow_ui::header::{Rect, header_layout};
use phlow_ui::layout::frame;
use phlow_ui::listening::LISTENING_QUEUE_SHADE_ALPHA;
use phlow_ui::player::{deck, parts};
use phlow_ui::search::{field_parts, field_rect};
use phlow_ui::songs::Sheet;

#[test]
fn overlay_is_clear_outside_the_corner_and_follows_the_sheen_inside() {
    let theme = builtin_glass();
    let spec = overlay_spec(&theme, GlassKind::Header, 92.0, 48.0, 13.0, 1.0);
    let img = bake_overlay(&spec);
    assert_eq!(img.dimensions(), (92, 48));
    assert_eq!(img.get_pixel(0, 0).0[3], 0, "outside the rounded corner");
    // Centre: the 165° sheen is at t = 0.5, between 0x0C at .46 and 0x1A at 1.
    let c = img.get_pixel(46, 24).0;
    let want = (0x0C as f32 + (0x1A - 0x0C) as f32 * (0.04 / 0.54)).round() as i32;
    assert!((c[3] as i32 - want).abs() <= 1, "centre alpha {} want {want}", c[3]);
    assert_eq!(&c[..3], &[255, 255, 255]);
    // The 1 px rim brightens the edge; one pixel in is sheen only.
    let edge = img.get_pixel(46, 0).0[3];
    let inside = img.get_pixel(46, 2).0[3];
    assert!(edge > inside + 20, "edge {edge} inside {inside}");
    // The rim is brightest near the top-left (0xF0) and dimmer at the top middle.
    assert!(img.get_pixel(14, 0).0[3] > edge);
}

#[test]
fn player_overlay_adds_the_corner_lights() {
    let theme = builtin_glass();
    let mut spec = overlay_spec(&theme, GlassKind::Player, 600.0, 96.0, 16.0, 1.0);
    assert!(spec.lights);
    let lit = bake_overlay(&spec);
    spec.lights = false;
    let plain = bake_overlay(&spec);
    assert!(lit.get_pixel(40, 20).0[3] > plain.get_pixel(40, 20).0[3] + 5);
    assert!(lit.get_pixel(580, 90).0[3] > plain.get_pixel(580, 90).0[3]);
}

#[test]
fn overlay_snaps_to_device_pixels() {
    let theme = builtin_glass();
    let spec = overlay_spec(&theme, GlassKind::Player, 1216.0, 80.0, 18.0, 1.5);
    assert_eq!((spec.w, spec.h), (1824, 120));
    assert_eq!(spec.radius, 27.0);
}

/// Rim coverage of the top-edge pixels, outermost first, found by baking with
/// and without the sheen's rim over an empty body.
fn rim_profile(scale: f32) -> Vec<f32> {
    let theme = builtin_glass();
    let mut spec = overlay_spec(&theme, GlassKind::Header, 92.0, 48.0, 13.0, scale);
    spec.sheen.stops = vec![(0.0, 0.0)];
    spec.rim.stops = vec![(0.0, 1.0)];
    let img = bake_overlay(&spec);
    (0..5).map(|y| img.get_pixel(spec.w / 2, y).0[3] as f32 / 255.0).collect()
}

#[test]
fn the_rim_is_one_logical_pixel_at_any_scale() {
    for (scale, want) in [
        (1.0, [1.0, 0.0, 0.0, 0.0, 0.0]),
        (1.25, [1.0, 0.25, 0.0, 0.0, 0.0]),
        (1.5, [1.0, 0.5, 0.0, 0.0, 0.0]),
        (2.0, [1.0, 1.0, 0.0, 0.0, 0.0]),
    ] {
        for (got, want) in rim_profile(scale).iter().zip(want) {
            assert!((got - want).abs() < 0.01, "scale {scale}: {:?}", rim_profile(scale));
        }
    }
}

#[test]
fn nine_slice_keeps_corners_and_stretches_the_centre() {
    let same = nine_slice(92.0, 48.0, 14.0, Rect { x: 10.0, y: 20.0, w: 92.0, h: 48.0 });
    for (_, image) in &same {
        assert_eq!(*image, Rect { x: 10.0, y: 20.0, w: 92.0, h: 48.0 });
    }
    let wide = nine_slice(92.0, 48.0, 14.0, Rect { x: 10.0, y: 20.0, w: 200.0, h: 48.0 });
    assert_eq!(wide.len(), 9);
    assert_eq!(wide[0], (Rect { x: 10.0, y: 20.0, w: 14.0, h: 14.0 }, Rect { x: 10.0, y: 20.0, w: 92.0, h: 48.0 }));
    assert_eq!(wide[2].1, Rect { x: 118.0, y: 20.0, w: 92.0, h: 48.0 });
    let (bounds, image) = wide[4];
    assert_eq!(bounds, Rect { x: 24.0, y: 34.0, w: 172.0, h: 20.0 });
    let sx = 172.0 / 64.0;
    assert!((image.x - (24.0 - 14.0 * sx)).abs() < 1e-4 && (image.w - 92.0 * sx).abs() < 1e-4);
    assert!((image.y - 20.0).abs() < 1e-4 && (image.h - 48.0).abs() < 1e-4);
}

/// The contrast of a header icon measured on the finished artwork: the real
/// overlay bake over the scrimmed glass, the button fill and the icon, worst
/// pixel of the glyph box. Written out layer by layer, apart from the code
/// under test.
fn measured(field: [u8; 3], v: f32, panel: Rect, button: Rect, scrim: f32, pressed: bool, hovered: bool) -> f32 {
    let theme = builtin_glass();
    let sheen = bake_overlay(&overlay_spec(&theme, GlassKind::Header, panel.w, panel.h, 13.0, 1.0));
    let glass = SCRIM.with_alpha(scrim).over(panel_backdrop(field, v, theme.glass.header.tint));
    let (cx, cy) = (button.x - panel.x + button.w / 2.0, button.y - panel.y + button.h / 2.0);
    let mut worst = f32::MAX;
    for y in (cy - 10.5) as u32..(cy + 10.5) as u32 {
        for x in (cx - 10.5) as u32..(cx + 10.5) as u32 {
            let t = (y as f32 + 0.5 - (button.y - panel.y)) / button.h;
            let fill = if pressed {
                (0x3A as f32 + (0x1A as f32 - 0x3A as f32) * t) / 255.0
            } else if hovered {
                0x17 as f32 / 255.0
            } else {
                0.0
            };
            let overlay = sheen.get_pixel(x, y).0[3] as f32 / 255.0;
            let ground = Rgba::white(fill).over(Rgba::white(overlay).over(glass));
            // As an 8-bit framebuffer stores it.
            let q = |c: Rgba| Rgba::rgb8((c.r * 255.0).round() as u8, (c.g * 255.0).round() as u8, (c.b * 255.0).round() as u8, 1.0);
            let icon = Rgba::white(if pressed || hovered { 1.0 } else { 0.8 }).over(ground);
            worst = worst.min(contrast(q(icon), q(ground)));
        }
    }
    worst
}

#[test]
fn header_icons_reach_three_to_one_on_the_finished_glass() {
    let theme = builtin_glass();
    for (w, h) in [(420.0, 880.0), (840.0, 1400.0), (1600.0, 1000.0)] {
        let l = header_layout(&frame(w, h), true);
        for field in [[0xE8, 0xE8, 0xE8], [0xFF, 0xFF, 0xFF], [0xFF, 0xD2, 0x00], [0x0E, 0x14, 0x18], [0xFF, 0x2A, 0x6D]] {
            for panel in [l.left, l.search, l.tools] {
                let (v0, v1) = (panel.y / h, (panel.y + panel.h) / h);
                for (_, button) in l.controls.iter().filter(|(_, b)| panel.contains(b.x, b.y)) {
                    for pressed in [false, true] {
                        let buttons = [(*button, pressed)];
                        let a = header_scrim(&theme, panel, &buttons, &[field], (v0, v1));
                        for v in [v0, v1] {
                            for hovered in [false, true] {
                                let c = measured(field, v, panel, *button, a, pressed, hovered);
                                assert!(c >= 3.0, "{w}x{h} {field:X?} pressed {pressed} hovered {hovered}: {c} at scrim {a}");
                            }
                        }
                        assert!(a < 0.75, "{field:X?}: scrim {a} blacks out the glass");
                        if field == [0x0E, 0x14, 0x18] {
                            assert_eq!(a, 0.0, "a dark room needs no scrim");
                        }
                    }
                }
            }
        }
    }
}

/// The deck's artist line and its icons, measured on the finished artwork like
/// the header's icons: sheen, corner lights and the fill under the pointer.
#[test]
fn the_decks_words_and_icons_can_be_read_over_every_room() {
    let theme = builtin_glass();
    let t = &theme.tokens;
    let q = |c: Rgba| Rgba::rgb8((c.r * 255.0).round() as u8, (c.g * 255.0).round() as u8, (c.b * 255.0).round() as u8, 1.0);
    for (w, h) in [(420.0, 880.0), (840.0, 1400.0), (1600.0, 1000.0)] {
        let f = frame(w, h);
        let (d, p) = (deck(&f), parts(&f));
        let panel = Rect { x: d.left, y: d.top, w: d.width, h: d.height };
        let words = [Some(p.title), p.subtitle].into_iter().flatten().collect::<Vec<_>>();
        let buttons = [p.previous, Some(p.play), Some(p.next), p.speaker].into_iter().flatten().collect::<Vec<_>>();
        let art = bake_overlay(&overlay_spec(&theme, GlassKind::Player, panel.w, panel.h, d.radius, 1.0));
        let (v0, v1) = (panel.y / h, (panel.y + panel.h) / h);
        for field in [[0xE8, 0xE8, 0xE8], [0xFF, 0xFF, 0xFF], [0xFF, 0xD2, 0x00], [0x0E, 0x14, 0x18], [0x64, 0x72, 0x7A]] {
            let a = player_scrim(&theme, panel, &words, &buttons, &[field], (v0, v1));
            let worst = |r: &Rect, fill: f32, ink: Rgba| {
                let mut worst = f32::MAX;
                for v in [v0, v1] {
                    let glass = SCRIM.with_alpha(a).over(panel_backdrop(field, v, theme.glass.player.tint));
                    for y in (r.y - panel.y) as u32..(r.y - panel.y + r.h) as u32 {
                        for x in (r.x - panel.x) as u32..(r.x - panel.x + r.w) as u32 {
                            let light = art.get_pixel(x, y).0[3] as f32 / 255.0;
                            let ground = Rgba::white(fill).over(Rgba::white(light).over(glass));
                            worst = worst.min(contrast(q(ink.over(ground)), q(ground)));
                        }
                    }
                }
                worst
            };
            for r in &words {
                let c = worst(r, 0.0, t.text_secondary);
                assert!(c >= 4.5, "{w}x{h} {field:X?}: words at {c}, scrim {a}");
            }
            for r in &buttons {
                for fill in [0.0, 0x17 as f32 / 255.0] {
                    let c = worst(r, fill, t.text_primary);
                    assert!(c >= 3.0, "{w}x{h} {field:X?}: icons at {c}, scrim {a}");
                }
            }
            assert!(a < 0.8, "{field:X?}: scrim {a} blacks out the glass");
            if field == [0x0E, 0x14, 0x18] {
                assert_eq!(a, 0.0, "a dark room needs no scrim");
            }
        }
    }
}

#[test]
fn the_scrim_takes_the_brightest_field_of_a_fade() {
    let theme = builtin_glass();
    let l = header_layout(&frame(840.0, 1400.0), false);
    let scrim = |fields: &[[u8; 3]]| header_scrim(&theme, l.search, &[(l.search, false)], fields, (0.0, 0.05));
    let (dark, pale) = ([16, 20, 25], [0xE8; 3]);
    assert_eq!(scrim(&[dark, pale]), scrim(&[pale]));
    assert!(scrim(&[pale]) > scrim(&[dark]));
}

#[test]
fn icon_whites_follow_the_control_state() {
    assert_eq!(icon_white(true, false, false), 0.80);
    assert_eq!(icon_white(true, true, false), 1.0);
    assert_eq!(icon_white(true, false, true), 1.0);
    assert_eq!(icon_white(false, false, false), 0.55);
    assert_eq!(icon_white(false, false, true), 0.55, "a disabled control does not light up");
}

#[test]
fn band_max_takes_the_brightest_row_in_range() {
    let prof = vec![[10, 10, 10], [200, 10, 10], [10, 200, 10], [250, 250, 250]];
    assert_eq!(band_max(&prof, 0.0, 0.5), [200, 10, 10]);
    assert_eq!(band_max(&prof, 0.5, 0.75), [10, 200, 10]);
    assert_eq!(band_max(&prof, 0.0, 1.0), [250, 250, 250]);
    assert_eq!(band_max(&[], 0.0, 1.0), [0, 0, 0]);
}

#[test]
fn stretched_bakes_get_one_replicated_texel_of_padding() {
    let src = image::RgbaImage::from_fn(3, 2, |x, y| image::Rgba([x as u8 * 10, y as u8 * 100, 7, 255]));
    let p = phlow_ui::glass::pad_edges(&src);
    assert_eq!(p.dimensions(), (5, 4));
    for y in 0..4u32 {
        for x in 0..5u32 {
            let (sx, sy) = (x.saturating_sub(1).min(2), y.saturating_sub(1).min(1));
            assert_eq!(p.get_pixel(x, y), src.get_pixel(sx, sy), "({x},{y})");
        }
    }
}

#[test]
fn padded_bounds_put_the_inner_texels_exactly_on_the_window() {
    // A 162 x 102 padded field over an 840 x 1400 window: one texel is 5.25 x 14.
    let (x, y, w, h) = phlow_ui::glass::padded_bounds((840.0, 1400.0), (162, 102));
    assert!((x + 5.25).abs() < 1e-4 && (y + 14.0).abs() < 1e-4, "{x} {y}");
    assert!((w - 850.5).abs() < 1e-3 && (h - 1428.0).abs() < 1e-3, "{w} {h}");
    // GPUI crops the window part to whole texels: it must start at texel 1 and span 160 x 100.
    assert_eq!(((-x / w) * 162.0).round(), 1.0);
    assert_eq!(((840.0 / w) * 162.0).round(), 160.0);
    assert_eq!(((1400.0 / h) * 102.0).round(), 100.0);
}

/// Two layers over the substrate, as they are painted.
fn crossfaded(strength: f32, mix: f32, (from, to, ground): (f32, f32, f32)) -> f32 {
    let (under, over) = layer_alphas(strength, mix);
    let base = ground + (from - ground) * under;
    base + (to - base) * over
}

#[test]
fn a_dimmed_room_keeps_its_strength_through_a_fade() {
    let colours = (0.9, 0.2, 0.1);
    for strength in [1.0, 0.62, 0.34] {
        for mix in [0.0, 0.25, 0.5, 0.9, 1.0] {
            let want = colours.2 + (colours.0 + (colours.1 - colours.0) * mix - colours.2) * strength;
            let got = crossfaded(strength, mix, colours);
            assert!((got - want).abs() < 1e-4, "{strength} {mix}: {got} for {want}");
        }
    }
}

#[test]
fn glass_is_judged_on_the_room_as_it_is_dimmed() {
    let ground = phlow_theme::Rgba::new(0.0, 0.0, 0.0, 1.0);
    assert_eq!(dimmed([200, 100, 0], 1.0, ground), [200, 100, 0]);
    assert_eq!(dimmed([200, 100, 0], 0.62, ground), [124, 62, 0]);
}

/// Rows of text on the raised surface, resting, pointed at, selected and both,
/// whatever the room behind it.
#[test]
fn small_text_stands_out_from_the_raised_surface() {
    let t = builtin_glass().tokens;
    let clear = Rgba::white(0.0);
    let band = (0.06, 0.9);
    let least = |alpha: f32, field: [u8; 3]| {
        let mut least = f32::MAX;
        for v in 0..=20 {
            let v = band.0 + (band.1 - band.0) * v as f32 / 20.0;
            let surface = t.surface_raised.with_alpha(alpha).over(panel_backdrop(field, v, clear));
            for fills in [vec![], vec![t.hover], vec![t.selected], vec![t.selected, t.hover]] {
                let ground = fills.iter().fold(surface, |g, fill| fill.over(g));
                least = least.min(contrast(t.text_secondary, ground));
            }
        }
        least
    };
    for field in [[255, 255, 255], [0xE8, 0xE8, 0xE8], [0xFF, 0xD2, 0x00], [0x80, 0x80, 0x80]] {
        let alpha = raised_alpha(&t, &[field], band);
        assert!((RAISED..1.0).contains(&alpha), "{field:?}: {alpha}");
        assert!(least(alpha, field) >= 4.5, "{field:?}: {} at {alpha}", least(alpha, field));
    }
    // A dark room shows through as designed.
    assert_eq!((RAISED, raised_alpha(&t, &[[0x20, 0x20, 0x2D]], band)), (0.42, RAISED));
}

/// The table over the rooms of plain covers, as the app bakes and dims them.
#[test]
fn the_table_can_be_read_over_pale_covers() {
    let t = builtin_glass().tokens;
    for cover in [[255, 255, 255], [0xE8, 0xE8, 0xE8], [0xFF, 0xD2, 0x00], [0x20, 0x30, 0x38]] {
        let art = RgbaImage::from_pixel(64, 64, image::Rgba([cover[0], cover[1], cover[2], 255]));
        let profile = row_profile(&bake_room(Some(&art), cover, false));
        for (w, h) in [(1600.0, 1000.0), (840.0, 1400.0), (420.0, 880.0)] {
            let s = Sheet::new(&frame(w, h));
            let band = (s.panel.y / h, (s.panel.y + s.panel.h) / h);
            let light = dimmed(band_max(&profile, band.0, band.1), 0.62, t.room_substrate);
            let alpha = raised_alpha(&t, &[light], band);
            let mut least = f32::MAX;
            for v in 0..=40 {
                let v = band.0 + (band.1 - band.0) * v as f32 / 40.0;
                let i = ((v * profile.len() as f32) as usize).min(profile.len() - 1);
                let room = panel_backdrop(dimmed(profile[i], 0.62, t.room_substrate), v, Rgba::white(0.0));
                let surface = t.surface_raised.with_alpha(alpha).over(room);
                // A row at rest, and one that is selected and pointed at; the
                // song that plays; and the headers on their wash.
                let lit = t.hover.over(t.selected.over(surface));
                for (ink, ground) in [
                    (t.text_secondary, surface),
                    (t.text_secondary, lit),
                    (t.playing, lit),
                    (t.text_secondary, Rgba::white(HEAD_WASH).over(surface)),
                ] {
                    least = least.min(contrast(ink, ground));
                }
            }
            println!("{cover:02X?} {w}x{h}: light {light:?}, alpha {alpha:.3}, least contrast {least:.2}");
            assert!((RAISED..0.75).contains(&alpha) && least >= 4.5, "{cover:02X?} {w}x{h}: {alpha} {least}");
        }
    }
}

/// The whitest that a panel's sheen gets.
fn bright(sheen: &phlow_theme::Sheen) -> f32 {
    sheen.stops.iter().map(|(_, a)| *a).fold(0.0, f32::max)
}

/// The queue's words, resting, pointed at and playing, over the shade of the
/// listening view and on the glass of the popover.
#[test]
fn the_queue_can_be_read_over_every_room() {
    let theme = builtin_glass();
    let t = &theme.tokens;
    for field in [[255, 255, 255], [0xE8, 0xE8, 0xE8], [0xFF, 0xD2, 0x00], [0x64, 0x72, 0x7A], [0x0E, 0x14, 0x18]] {
        for band in [(0.33, 1.0), (0.1, 0.8), (0.55, 0.9)] {
            let shade = queue_shade(t, &[field], band);
            let scrim = sheet_scrim(&theme, &[field], band);
            println!("{field:02X?} {band:?}: shade {shade:.3}, sheet scrim {scrim:.3}");
            assert!((0.40..0.95).contains(&shade), "{field:?}: {shade}");
            assert!(scrim < 0.75, "{field:?}: {scrim}");
            for v in 0..=20 {
                let v = band.0 + (band.1 - band.0) * v as f32 / 20.0;
                let room = t.surface_base.with_alpha(shade).over(panel_backdrop(field, v, Rgba::white(0.0)));
                let sheet = SCRIM.with_alpha(scrim).over(panel_backdrop(field, v, theme.glass.sheet.tint));
                let sheet = Rgba::white(bright(&theme.glass.sheet.sheen)).over(sheet);
                for ground in [room, sheet] {
                    for (ink, fill, least) in [
                        (Rgba::white(QUEUE_REST), 0.0, 4.5),
                        (Rgba::white(QUEUE_REST), QUEUE_HOVER_FILL, 4.5),
                        (Rgba::white(1.0), QUEUE_CURRENT_FILL, 4.5),
                        (t.text_secondary, QUEUE_HOVER_FILL, 3.0),
                    ] {
                        let c = contrast(ink, Rgba::white(fill).over(ground));
                        assert!(c >= least, "{field:?} at {v}: {c}");
                    }
                }
            }
        }
    }
    // Over a dark room the shade is the design's and the glass needs nothing.
    assert_eq!(queue_shade(t, &[[0x20, 0x20, 0x2D]], (0.1, 0.8)), LISTENING_QUEUE_SHADE_ALPHA);
    assert_eq!(sheet_scrim(&theme, &[[0x20, 0x20, 0x2D]], (0.1, 0.8)), 0.0);
}

#[test]
fn a_search_can_be_read_over_every_room() {
    let theme = builtin_glass();
    let t = &theme.tokens;
    for field in [[255, 255, 255], [0xE8, 0xE8, 0xE8], [0xFF, 0xD2, 0x00], [0x64, 0x72, 0x7A], [0x0E, 0x14, 0x18]] {
        for (w, h) in [(420.0, 880.0), (1600.0, 1000.0)] {
            let f = frame(w, h);
            let rect = field_rect(&f, true);
            let band = (rect.y / h, (rect.y + rect.h) / h);
            let scrim = field_scrim(&theme, &f, rect, &[field], band);
            assert!(scrim < 0.75, "{field:?}: {scrim}");
            // How white the finished glass is made under the words and the signs.
            let overlay = bake_overlay(&overlay_spec(&theme, GlassKind::Header, rect.w, rect.h, 13.0, 1.0));
            let white = |r: Rect, ink: (f32, f32)| {
                let (cx, cy) = (r.x - rect.x + r.w / 2.0, r.y - rect.y + r.h / 2.0);
                let xs = (cx - ink.0 / 2.0) as u32..(cx + ink.0 / 2.0) as u32;
                let ys = (cy - ink.1 / 2.0) as u32..(cy + ink.1 / 2.0) as u32;
                xs.flat_map(|x| ys.clone().map(move |y| (x, y))).map(|(x, y)| overlay.get_pixel(x, y).0[3]).max().unwrap() as f32 / 255.0
            };
            let p = field_parts(&f, rect);
            let (text, sign, close) = (white(p.text, (p.text.w, 22.0)), white(p.glyph, (21.0, 21.0)), white(p.close, (17.0, 17.0)));
            let glass = |v, tint, scrim| SCRIM.with_alpha(scrim).over(panel_backdrop(field, v, tint));
            for v in [band.0, band.1] {
                for (what, ink, sheen, least) in [
                    ("text", t.text_primary, text, 4.5),
                    ("sign", Rgba::white(0.65), sign, 3.0),
                    ("close", Rgba::white(0.80), close, 3.0),
                ] {
                    let c = contrast(ink, Rgba::white(sheen).over(glass(v, theme.glass.header.tint, scrim)));
                    assert!(c >= least, "{field:?}: {what} {c}");
                }
            }
            let band = (0.08, 0.7);
            let scrim = results_scrim(&theme, &[field], band);
            println!("{field:02X?} {w}x{h}: results scrim {scrim:.3}");
            for v in 0..=10 {
                let v = band.0 + (band.1 - band.0) * v as f32 / 10.0;
                let ground = Rgba::white(bright(&theme.glass.results.sheen)).over(glass(v, theme.glass.results.tint, scrim));
                for (ink, fill, least) in [
                    (t.text_primary, t.selected.a, 4.5),
                    (t.text_secondary, t.selected.a, 4.5),
                    (Rgba::white(0.65), t.selected.a, 3.0),
                ] {
                    let c = contrast(ink, Rgba::white(fill).over(ground));
                    assert!(c >= least, "{field:?} at {v}: {c}");
                }
            }
        }
    }
    assert_eq!(results_scrim(&theme, &[[0x20, 0x20, 0x2D]], (0.1, 0.7)), 0.0);
}

#[test]
fn words_on_the_bare_room_get_the_shade_they_need() {
    let t = builtin_glass().tokens;
    for field in [[255, 255, 255], [0xE8, 0xE8, 0xE8], [0xFF, 0xD2, 0x00]] {
        for (ink, least) in [(t.text_primary, 3.0), (t.text_secondary, 4.5)] {
            for band in [(0.31, 0.35), (0.40, 0.47), (0.79, 0.86)] {
                let a = words_shade(&[field], band, ink, least);
                for v in [band.0, (band.0 + band.1) / 2.0, band.1] {
                    let ground = SCRIM.with_alpha(a).over(panel_backdrop(field, v, Rgba::white(0.0)));
                    assert!(contrast(ink, ground) >= least, "{field:?} at {v}: {}", contrast(ink, ground));
                }
            }
        }
    }
    assert_eq!(words_shade(&[[0x20, 0x20, 0x2D]], (0.3, 0.4), t.text_secondary, 4.5), 0.0);
}
