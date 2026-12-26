use phlow_theme::builtin_glass;
use phlow_ui::caption::{
    button_boxes, caption_layout, fit_title, fit_title_for_theme, fit_title_steps, fit_title_steps_f32,
    sanitize_caption_line,
};
use phlow_ui::{SizeClass, frame};

#[test]
fn faces_and_text_have_disjoint_bounds() {
    // The Mac window keeps a region to drag it by over the header, and the cover under both.
    let mac = |y, over| if cfg!(target_os = "macos") { y + over } else { y };
    for (w, h, left, right, y, text_x, room) in [
        (840., 1400., 168., 634., mac(508., 20.), 216., 408.),
        (420., 880., 16., 366., mac(372., 20.), 64., 292.),
        (1600., 1000., 520., 1042., mac(529., 14.), 572., 456.),
    ] {
        let c = caption_layout(&frame(w, h));
        assert_eq!(c.artist_button, (left, y));
        assert_eq!(c.append_button, (right, y));
        assert_eq!((c.text_left, c.text_width), (text_x, room));
        assert!(left + 41. < text_x && text_x + room < right - 3.);
    }
}

/// The faces follow the outer edges of the caption at any scale.
/// GPUI rounds each length it is given by itself, so all of them have to be
/// whole: the target's origin and the face's place inside it.
#[test]
fn the_buttons_follow_the_caption() {
    for scale in [1.0_f32, 1.25, 1.5, 1.75, 2.0] {
        for (w, h) in [(840., 1400.), (420., 880.), (1600., 1000.), (1111., 777.), (853.3, 1001.3)] {
            let f = frame(w, h);
            let bounds = caption_layout(&f);
            let [person, append] = button_boxes(&f, scale);
            let at = |x: f32| (x * scale).round();
            assert_eq!(at(person.face.x), at(bounds.artist_button.0), "{w}x{h} at {scale}");
            assert_eq!(at(append.face.x + append.face.w), at(bounds.append_button.0 + 38.0), "{w}x{h} at {scale}");
            for b in [person, append] {
                for v in [b.hit.x, b.hit.y, b.hit.w, b.hit.h, b.face.x - b.hit.x, b.face.y - b.hit.y, b.face.w, b.face.h] {
                    assert!((v * scale - at(v)).abs() < 0.01, "{v} at {scale}");
                }
                assert!((b.face.w - 38.).abs() * scale <= 0.51 && b.hit.w > 43.99 && b.hit.h > 43.99, "{b:?} at {scale}");
                assert!((b.hit.w - 44.) * scale < 2.0, "no more than rounding asks for");
            }
            let c = caption_layout(&f);
            assert!(person.hit.x + person.hit.w < c.text_left && c.text_left + c.text_width < append.hit.x);
        }
    }
}

#[test]
fn step_down_before_ellipsis() {
    let m = |size: u16| f32::from(size) * 10.;
    assert_eq!(fit_title(SizeClass::Compact, 205., m), (20, false));
    assert_eq!(fit_title(SizeClass::Compact, 170., m), (18, true));
    assert_eq!(fit_title(SizeClass::Wide, 260., m), (26, false));
    assert_eq!(fit_title(SizeClass::Wide, 225., m), (22, false));
}

#[test]
fn fit_title_covers_largest_exact_overflow_and_theme_steps() {
    let m = |size: u16| f32::from(size) * 10.;
    assert_eq!(fit_title(SizeClass::Compact, 230., m), (23, false));
    assert_eq!(fit_title(SizeClass::Wide, 320., m), (32, false));
    assert_eq!(fit_title(SizeClass::Wide, 219., m), (22, true));

    // Theme-aware custom steps.
    assert_eq!(fit_title_steps(&[30, 24, 19], 245., m), (24, false));
    assert_eq!(fit_title_steps(&[30, 24, 19], 180., m), (19, true));

    let mf = |size: f32| size * 10.;
    assert_eq!(
        fit_title_steps_f32(&[32.0, 26.0, 22.0], 260.0, mf),
        (26.0, false)
    );
    assert_eq!(
        fit_title_steps_f32(&[23.0, 20.0, 18.0], 175.0, mf),
        (18.0, true)
    );

    let mut theme = builtin_glass();
    assert_eq!(
        fit_title_for_theme(&theme, SizeClass::Compact, 205.0, mf),
        (20.0, false)
    );
    assert_eq!(
        fit_title_for_theme(&theme, SizeClass::Wide, 260.0, mf),
        (26.0, false)
    );
    theme.type_scale.wide.album_title_steps = [36.0, 28.0, 20.0];
    assert_eq!(
        fit_title_for_theme(&theme, SizeClass::Wide, 290.0, mf),
        (28.0, false)
    );
    assert_eq!(
        fit_title_for_theme(&theme, SizeClass::Wide, 190.0, mf),
        (20.0, true)
    );
}

#[test]
fn caption_layout_stays_disjoint_on_narrow_and_tall_viewports() {
    for (w, h) in [(320., 600.), (899., 1000.), (900., 1000.), (2560., 1440.)] {
        let f = frame(w, h);
        let c = caption_layout(&f);
        assert!(c.artist_button.0 + 41. < c.text_left);
        assert!(c.text_left + c.text_width < c.append_button.0 - 3.);
        assert!(c.text_width > 0.);
        assert_eq!(c.artist_button.1, c.append_button.1);
    }
}

#[test]
fn sanitize_caption_line_replaces_newlines_with_spaces() {
    assert_eq!(sanitize_caption_line("Plain Title"), "Plain Title");
    assert_eq!(sanitize_caption_line("Line 1\nLine 2"), "Line 1 Line 2");
    assert_eq!(
        sanitize_caption_line("Line 1\r\nLine 2\rLine 3"),
        "Line 1 Line 2 Line 3"
    );
}
