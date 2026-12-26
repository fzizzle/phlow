//! The 24-unit icon paths parse into PathBuilder segments.

use phlow_ui::icons::{Glyph, Paint, Seg, parse_path, parts};

#[test]
fn relative_moves_and_lines() {
    assert_eq!(
        parse_path("M3.5 6.5v11m17-11v11"),
        [Seg::Move(3.5, 6.5), Seg::Line(3.5, 17.5), Seg::Move(20.5, 6.5), Seg::Line(20.5, 17.5)]
    );
    assert_eq!(
        parse_path("m4 12 5 5L20 6"),
        [Seg::Move(4.0, 12.0), Seg::Line(9.0, 17.0), Seg::Line(20.0, 6.0)]
    );
    assert_eq!(
        parse_path("M20 12H4m6-6-6 6 6 6"),
        [
            Seg::Move(20.0, 12.0),
            Seg::Line(4.0, 12.0),
            Seg::Move(10.0, 6.0),
            Seg::Line(4.0, 12.0),
            Seg::Line(10.0, 18.0)
        ]
    );
}

#[test]
fn packed_numbers_curves_arcs_and_close() {
    let segs = parse_path("M2 19c0-6.4 14-6.4 14 0 0 .7-.5 1-1 1H3q-1 0-1-1Z");
    assert_eq!(segs[0], Seg::Move(2.0, 19.0));
    assert_eq!(segs[1], Seg::Cubic { c1: (2.0, 12.6), c2: (16.0, 12.6), to: (16.0, 19.0) });
    assert_eq!(segs[2], Seg::Cubic { c1: (16.0, 19.7), c2: (15.5, 20.0), to: (15.0, 20.0) });
    assert_eq!(segs[3], Seg::Line(3.0, 20.0));
    assert_eq!(segs[4], Seg::Quad { c: (2.0, 20.0), to: (2.0, 19.0) });
    assert_eq!(segs[5], Seg::Close);
    let arc = parse_path("M15 5a3.3 3.3 0 0 1 0 6.5");
    assert_eq!(
        arc[1],
        Seg::Arc { r: (3.3, 3.3), rot: 0.0, large: false, sweep: true, to: (15.0, 11.5) }
    );
    // A close returns the pen to the subpath start for the next relative move.
    assert_eq!(parse_path("M3 4.5v8l5-4Zm1 1")[4], Seg::Move(4.0, 5.5));
}

fn ends(g: Glyph) -> Vec<(f32, f32)> {
    parts(g)
        .iter()
        .flat_map(|p| p.segs.iter())
        .filter_map(|s| match *s {
            Seg::Move(x, y) | Seg::Line(x, y) => Some((x, y)),
            Seg::Quad { to, .. } | Seg::Cubic { to, .. } | Seg::Arc { to, .. } => Some(to),
            Seg::Close => None,
        })
        .collect()
}

#[test]
fn every_glyph_fits_the_24_unit_box() {
    for g in Glyph::ALL {
        let pts = ends(*g);
        assert!(!pts.is_empty(), "{g:?} has no geometry");
        for (x, y) in pts {
            assert!((-0.01..=24.01).contains(&x) && (-0.01..=24.01).contains(&y), "{g:?} ({x}, {y})");
        }
    }
}

#[test]
fn transport_glyphs_are_filled_and_previous_mirrors_next() {
    for g in [Glyph::Play, Glyph::Pause, Glyph::Next, Glyph::Previous] {
        assert!(parts(g).iter().all(|p| p.paint == Paint::Fill), "{g:?}");
    }
    assert!(parts(Glyph::Albums).iter().all(|p| p.paint == Paint::Stroke));
    let next = ends(Glyph::Next);
    let prev = ends(Glyph::Previous);
    assert_eq!(next.len(), prev.len());
    for ((nx, ny), (px, py)) in next.iter().zip(&prev) {
        assert!((24.0 - nx - px).abs() < 1e-4 && (ny - py).abs() < 1e-4);
    }
}

#[test]
fn rects_and_circles_become_closed_outlines() {
    // Albums: a 10 x 16 rounded rect (four lines, four corner arcs) plus two bars.
    let rect = &parts(Glyph::Albums)[0].segs;
    assert_eq!(rect.iter().filter(|s| matches!(s, Seg::Arc { .. })).count(), 4);
    assert_eq!(rect.last(), Some(&Seg::Close));
    // Search: a circle (two half arcs) and the handle.
    let circle = &parts(Glyph::Search)[0].segs;
    assert_eq!(circle.iter().filter(|s| matches!(s, Seg::Arc { .. })).count(), 2);
    let Seg::Move(x, y) = circle[0] else { panic!("{:?}", circle[0]) };
    assert!((x - 4.0).abs() < 1e-5 && (y - 10.6).abs() < 1e-5);
}

/// Two coats would show where they overlap once the icon is dimmed.
#[test]
fn a_filled_shape_with_a_round_rim_is_one_coat() {
    for g in [Glyph::Queue, Glyph::Speaker, Glyph::Muted, Glyph::NoSound] {
        assert_eq!(parts(g).iter().filter(|p| p.paint == Paint::Fill).count(), 1, "{g:?}");
    }
    // The arrow (3 4.5), (8 8.5), (3 12.5), with 0.9 of rim around it.
    let arrow = &parts(Glyph::Queue).iter().find(|p| p.paint == Paint::Fill).unwrap().segs;
    let near = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3;
    let arcs: Vec<_> = arrow.iter().filter(|s| matches!(s, Seg::Arc { r: (0.9, 0.9), large: false, .. })).collect();
    assert_eq!(arcs.len(), 3, "{arrow:?}");
    let on = |at| arrow.iter().any(|s| matches!(s, Seg::Move(x, y) | Seg::Line(x, y) if near((*x, *y), at)));
    assert!(on((2.1, 12.5)) || on((2.1, 4.5)), "{arrow:?}");
    assert_eq!(arrow.iter().filter(|s| **s == Seg::Close).count(), 1);
    // The speaker is hollow at two of its corners: no arc goes around those.
    let body = &parts(Glyph::Speaker).iter().find(|p| p.paint == Paint::Fill).unwrap().segs;
    assert_eq!(body.iter().filter(|s| matches!(s, Seg::Arc { .. })).count(), 4, "{body:?}");
}

/// Whether the file or the output is at fault has to show without a word.
#[test]
fn no_sound_is_a_speaker_with_an_exclamation_mark() {
    let (speaker, sign, alert) = (parts(Glyph::Speaker), parts(Glyph::NoSound), parts(Glyph::Alert));
    assert_eq!(sign[0], speaker[0], "the same speaker");
    let mark = &sign[1].segs;
    let [Seg::Move(x, top), Seg::Line(x2, end), Seg::Move(x3, dot), Seg::Line(..)] = mark[..] else { panic!("{mark:?}") };
    assert!(x == x2 && x == x3 && x > 14.0, "upright, beside the speaker: {mark:?}");
    assert!(end - top >= 5.0 && dot - end > 1.8, "a stroke and a dot apart from it: {mark:?}");
    assert_ne!(sign, alert);
}

/// Bars of different heights on one line: nothing else in the set looks like it.
#[test]
fn the_playing_sign_is_an_equaliser() {
    let bars = parts(Glyph::Playing);
    assert!(bars.len() >= 3 && bars.iter().all(|p| p.paint == Paint::Fill));
    let spans: Vec<(f32, f32, f32)> = bars
        .iter()
        .map(|p| {
            let ys = p.segs.iter().filter_map(|s| match *s {
                Seg::Move(_, y) | Seg::Line(_, y) => Some(y),
                _ => None,
            });
            let xs = p.segs.iter().filter_map(|s| match *s {
                Seg::Move(x, _) | Seg::Line(x, _) => Some(x),
                _ => None,
            });
            (xs.fold(f32::MAX, f32::min), ys.clone().fold(f32::MAX, f32::min), ys.fold(0.0, f32::max))
        })
        .collect();
    assert!(spans.windows(2).all(|s| s[0].0 < s[1].0 && (s[0].1 - s[1].1).abs() >= 3.0), "{spans:?}");
    assert!(spans.iter().all(|s| (s.2 - spans[0].2).abs() < 1e-3), "they stand on one line: {spans:?}");
}

#[test]
fn the_sort_signs_point_up_and_down() {
    let (up, down) = (ends(Glyph::Ascending), ends(Glyph::Descending));
    assert!(up.len() == 3 && up[1].1 < up[0].1 && up[1].1 < up[2].1, "{up:?}");
    assert!(down.len() == 3 && down[1].1 > down[0].1 && down[1].1 > down[2].1, "{down:?}");
    assert!(up.iter().zip(&down).all(|(a, b)| a.0 == b.0 && (a.1 + b.1 - 24.0).abs() < 1e-4), "mirrored");
}
