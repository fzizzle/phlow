//! Text fitting without a window: tracking after shaping, and where a line is
//! cut. What a font makes of it is measured in the app's own window.

use gpui::{FontFeatures, FontId, GlyphId, LineLayout, ShapedGlyph, ShapedGlyphs, ShapedRun, point, px};
use phlow_ui::text::{cut_line, faces, mark_runs, level, stepped_weight, tight, tracked};

/// Glyphs of 10 px each for the clusters at `at`, in paint order.
fn shaped(at: &[usize]) -> LineLayout {
    let glyphs = at.iter().enumerate().map(|(i, &index)| ShapedGlyph {
        id: GlyphId(1),
        position: point(px(i as f32 * 10.), px(0.)),
        index,
        is_emoji: false,
    });
    LineLayout {
        font_size: px(20.),
        width: px(at.len() as f32 * 10.),
        ascent: px(15.),
        descent: px(5.),
        runs: vec![ShapedRun { font_id: FontId(0), glyphs: ShapedGlyphs::from_vec(glyphs.collect()) }],
        len: 99,
    }
}

fn xs(line: &LineLayout) -> Vec<f32> {
    line.runs.iter().flat_map(|r| r.glyphs.iter()).map(|g| f32::from(g.position.x)).collect()
}

#[test]
fn tracking_moves_each_letter_once() {
    let line = tracked(&shaped(&[0, 1, 2, 3]), "abcd", -1.0);
    assert_eq!(xs(&line), [0., 9., 18., 27.]);
    assert_eq!(f32::from(line.width), 37.);
    assert_eq!(xs(&tracked(&shaped(&[0, 1]), "ab", 0.0)), [0., 10.]);
}

/// The dot of an i would touch the bar of the T before it.
#[test]
fn a_dot_after_a_t_is_not_drawn_closer() {
    let at = |text: &str| shaped(&text.char_indices().map(|(i, _)| i).collect::<Vec<_>>());
    for pair in ["Ti", "Tj", "Tï", "Țî", "Ťí", "Ті", "Τί"] {
        let text = format!("a{pair}b");
        assert_eq!(xs(&tracked(&at(&text), &text, -1.0)), [0., 9., 19., 28.], "{pair}");
        assert_eq!(xs(&tracked(&at(&text), &text, 1.0)), [0., 11., 22., 33.], "{pair}: apart as any other");
    }
    for pair in ["To", "Th", "Tı", "iT", "Li", "ti"] {
        let text = format!("a{pair}b");
        assert_eq!(xs(&tracked(&at(&text), &text, -1.0)), [0., 9., 18., 27.], "{pair}");
    }
    // Its accent may be a glyph of its own.
    assert_eq!(xs(&tracked(&shaped(&[0, 1, 1, 4]), "Ti\u{301}b", -1.0)), [0., 10., 20., 29.]);
}

#[test]
fn marks_stay_on_their_letter() {
    // "e" with a combining acute: two glyphs, one cluster.
    let line = tracked(&shaped(&[0, 0, 3]), "e\u{301}x", -1.0);
    assert_eq!(xs(&line), [0., 10., 19.]);
}

#[test]
fn joined_scripts_are_left_joined() {
    let arabic = "سلام";
    let at: Vec<usize> = arabic.char_indices().map(|(i, _)| i).rev().collect();
    let line = tracked(&shaped(&at), arabic, -1.0);
    assert_eq!(xs(&line), [0., 10., 20., 30.]);
    assert_eq!(f32::from(line.width), 40.);
}

/// Hebrew is shaped from its first letter, which stands at the right end. The
/// left end of the line must not move, or the text would run into what stands
/// before it.
#[test]
fn a_line_set_from_the_right_keeps_its_left_edge() {
    let hebrew = "שלום";
    let mut line = shaped(&[0, 2, 4, 6]);
    let from_the_right = line.runs[0].glyphs.iter().cloned().map(|mut g| {
        g.position.x = px(30.) - g.position.x;
        g
    });
    line.runs[0].glyphs = ShapedGlyphs::from_vec(from_the_right.collect());
    let line = tracked(&line, hebrew, -1.0);
    assert_eq!(xs(&line), [27., 18., 9., 0.]);
    assert_eq!(f32::from(line.width), 37.);
}

/// GPUI stands a line as high as the tallest font in it, so a Korean word would
/// push its row down. The baseline belongs to the face the line is set in.
#[test]
fn a_borrowed_letter_does_not_move_the_baseline() {
    let mut line = shaped(&[0, 3]);
    (line.ascent, line.descent) = (px(19.), px(4.));
    let (line, font) = (level(line, px(15.), px(-5.)), shaped(&[0, 3]));
    assert_eq!((line.ascent, line.descent), (font.ascent, font.descent));
    assert_eq!(xs(&line), xs(&font));
}

/// GPUI leaves a letter out when a box of the font's height from the top of the
/// line misses the mask. In a tall line the box ended above the feet of a g, and
/// the fade at the end of a list cut them off.
#[test]
fn a_tall_line_is_painted_in_a_box_that_ends_with_its_letters() {
    let line = shaped(&[0]);
    assert_eq!(tight(&line, 30.0), (5.0, 20.0), "down to the letters, and as high as they are");
    assert_eq!(tight(&line, 20.0), (0.0, 20.0));
    assert_eq!(tight(&line, 16.0), (-2.0, 20.0), "letters stand out of a low line on both sides");
}

/// Ten units per character.
fn wide(s: &str) -> f32 {
    s.chars().count() as f32 * 10.
}

#[test]
fn a_line_is_cut_only_when_it_must_be() {
    assert_eq!(cut_line("Short", 50., wide), None);
    assert_eq!(cut_line("Shorter", 50., wide).as_deref(), Some("Shor…"));
    assert_eq!(cut_line("One two three", 50., wide).as_deref(), Some("One…"), "no space before the dots");
    assert_eq!(cut_line("Anything", 5., wide).as_deref(), Some("…"));
}

#[test]
fn a_cut_never_splits_a_letter_from_its_marks() {
    // Family emoji and a letter with two marks are each one letter.
    let family = "👨‍👩‍👧";
    let text = format!("ab{family}cdef");
    let cut = cut_line(&text, 60., wide).unwrap();
    assert_eq!(cut, "ab…");
    let marks = "o\u{302}\u{323}o\u{302}\u{323}o\u{302}\u{323}";
    assert_eq!(cut_line(marks, 50., wide).unwrap(), "o\u{302}\u{323}…");
}

#[test]
fn a_mark_ends_where_the_line_is_cut() {
    let text = "The Masterplan";
    assert_eq!(mark_runs(text, None), [(14, false)]);
    assert_eq!(mark_runs(text, Some(0..3)), [(3, true), (11, false)]);
    assert_eq!(mark_runs(text, Some(4..14)), [(4, false), (10, true)]);
    assert_eq!(mark_runs(text, Some(4..10)), [(4, false), (6, true), (4, false)]);
    // Cut inside the mark, whose ellipsis is marked too, and before it.
    let cut = "The Mas…";
    assert_eq!(mark_runs(cut, Some(4..10)), [(4, false), (6, true)]);
    assert_eq!(mark_runs("Th…", Some(4..10)), [(5, false)]);
    // Never inside a letter.
    assert_eq!(mark_runs("né…", Some(2..9)).iter().map(|r| r.0).sum::<usize>(), 6);
    assert_eq!(mark_runs("", Some(0..0)), []);
}

#[test]
fn weights_between_the_steps_go_where_css_sends_them() {
    let of = [400., 450., 500., 630., 700., 950., 350.].map(stepped_weight);
    assert_eq!(of, [400., 500., 500., 700., 700., 900., 300.]);
}

/// The first line in a face costs 10 ms, so each is asked for once, up front.
/// Digits of one width count as a face of their own.
#[test]
fn every_face_is_warmed_once() {
    let faces: Vec<(String, f32, bool)> = faces(&phlow_theme::builtin_glass())
        .into_iter()
        .map(|f| (f.family.to_string(), f.weight.0, f.features != FontFeatures::default()))
        .collect();
    let (letters, figures) = (false, true);
    assert_eq!(
        faces,
        [
            ("Inter Display", 700., letters),
            ("Inter", 500., letters),
            ("Inter", 600., letters),
            ("Inter Display", 600., letters),
            // What a search looked for.
            ("Inter", 700., letters),
            // That it found nothing.
            ("Inter", 400., letters),
            ("Inter", 500., figures),
        ]
        .map(|(f, w, d)| (f.to_owned(), w, d))
    );
}
