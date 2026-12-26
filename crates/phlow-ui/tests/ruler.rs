use crate::common;

use common::catalogue;
use phlow_library::{AlbumId, Bucket, Order};
use phlow_ui::SizeClass;
use phlow_ui::header::Rect;
use phlow_ui::ruler::{
    FALLBACK_CELL_COLOR, LetterRow, LetterWindow, Strip, alphabet_window, follow_alphabet_window, page, playhead_x,
    shaded, show_ruler, strip_cell, strip_hit, strip_runs,
};

#[test]
fn physical_cells_and_hits_have_defined_ends() {
    let mut end = 0;
    for i in 0..276 {
        let (x, right) = strip_cell(i, 276, 840);
        assert_eq!(x, end);
        end = right;
    }
    assert_eq!(end, 840);
    assert_eq!(strip_hit(0.5, 0), None);
    assert_eq!(strip_hit(1., 276), Some(275));
    assert_eq!(strip_hit(-0.2, 276), Some(0));
    assert_eq!(playhead_x(1.5, 4, 560.), 280.);
}

#[test]
fn compact_pages_do_not_bounce_back_or_escape_the_scope() {
    assert_eq!(alphabet_window(Bucket(26)), 20..27);
    assert_eq!((page(0, -1), page(0, 1), page(19, 1)), (0, 7, 20));
    let s = catalogue();
    let order = Order::from_rows(vec![6, 1], &s);
    assert_eq!(order.first(s.albums[6].bucket), Some(0));
    assert_eq!(order.album(0), Some(6));
}

#[test]
fn strip_cell_handles_wide_products_and_degenerate_inputs() {
    assert_eq!(strip_cell(0, 0, 840), (0, 0));
    assert_eq!(strip_cell(0, 10, 0), (0, 0));

    // When n exceeds phys_width, non-empty cells still tile 0..W with no gaps.
    let w = 100;
    let n = 1000;
    let mut end = 0;
    for i in 0..n {
        let (x, right) = strip_cell(i, n, w);
        assert_eq!(x, end);
        assert!(right <= w);
        end = right;
    }
    assert_eq!(end, w);

    // Large counts and widths do not overflow.
    let (x, right) = strip_cell(1_000_000 - 1, 1_000_000, u32::MAX / 2);
    assert!(x <= right);
    assert_eq!(right, u32::MAX / 2);
}

#[test]
fn strip_hit_and_playhead_handle_boundaries() {
    assert_eq!(strip_hit(0.0, 4), Some(0));
    assert_eq!(strip_hit(0.2499, 4), Some(0));
    assert_eq!(strip_hit(0.25, 4), Some(1));
    assert_eq!(strip_hit(0.9999, 4), Some(3));
    assert_eq!(strip_hit(1.5, 4), Some(3));
    assert_eq!(strip_hit(f64::NAN, 4), None);

    assert_eq!(playhead_x(0.0, 0, 560.0), 0.0);
    assert_eq!(playhead_x(0.0, 4, 560.0), 70.0);
    assert_eq!(playhead_x(3.0, 4, 560.0), 490.0);
}

#[test]
fn alphabet_window_and_paging_rules() {
    assert_eq!(alphabet_window(Bucket(0)), 0..7);
    assert_eq!(alphabet_window(Bucket(3)), 0..7);
    assert_eq!(alphabet_window(Bucket(4)), 1..8);
    assert_eq!(alphabet_window(Bucket(13)), 10..17);
    assert_eq!(alphabet_window(Bucket(23)), 20..27);

    // No recenter while selection stays inside the current 7-letter window.
    let mut start = page(0, 1); // 7..14
    assert_eq!(start, 7);
    start = follow_alphabet_window(start, Bucket(10));
    assert_eq!(start, 7);
    start = follow_alphabet_window(start, Bucket(13));
    assert_eq!(start, 7);
    // Selection leaving the window recenters on it.
    start = follow_alphabet_window(start, Bucket(14));
    assert_eq!(start, 11);
    start = follow_alphabet_window(start, Bucket(2));
    assert_eq!(start, 0);

    // Paging steps by 7 and clamps to 0..=20.
    assert_eq!(page(20, -1), 13);
    assert_eq!(page(6, -1), 0);
    assert_eq!(page(14, 1), 20);
    assert_eq!(page(10, 0), 10);

    // Empty and single-record album orders omit the ruler.
    assert!(!show_ruler(0));
    assert!(!show_ruler(1));
    assert!(show_ruler(2));
}

#[test]
fn strip_runs_cover_pixels_and_skip_zero_width_cells() {
    let s = catalogue();
    let order = s.album_order.as_ref();

    // Normal case: fewer albums (8) than pixels (840).
    let runs = strip_runs(order, &s, 840);
    assert_eq!(runs.first().unwrap().x, 0);
    assert_eq!(runs.last().unwrap().right, 840);
    for pair in runs.windows(2) {
        assert_eq!(pair[0].right, pair[1].x);
        assert!(pair[0].right > pair[0].x);
    }
    // Album 0 ("Amber") has no palette -> fallback colour.
    assert_eq!(runs[0].color, FALLBACK_CELL_COLOR);
    // Album 1 ("Blue") has palette background [20, 40, 120].
    assert_eq!(runs[1].color, [20, 40, 120]);

    // Dense case: more albums (8) than pixels (3) skips zero-width cells and emits
    // only the final visible colour per pixel.
    let dense = strip_runs(order, &s, 3);
    assert_eq!(dense.len(), 3);
    assert_eq!(dense[0].x, 0);
    assert_eq!(dense[0].right, 1);
    assert_eq!(dense[1].x, 1);
    assert_eq!(dense[1].right, 2);
    assert_eq!(dense[2].x, 2);
    assert_eq!(dense[2].right, 3);
    // Verify each pixel matches the unique non-zero-width cell from strip_cell.
    for px in 0..3u32 {
        let cell_idx = (0..order.len())
            .find(|&i| {
                let (a, b) = strip_cell(i, order.len(), 3);
                a == px && b == px + 1
            })
            .unwrap();
        let album_idx = order.album(cell_idx).unwrap() as usize;
        let expected = s.albums[album_idx]
            .palette
            .as_ref()
            .map(|p| p.background)
            .unwrap_or(FALLBACK_CELL_COLOR);
        assert_eq!(dense[px as usize].color, expected);
    }

    // Empty order or zero width produces no runs.
    let empty = Order::from_rows(vec![], &s);
    assert!(strip_runs(&empty, &s, 840).is_empty());
    assert!(strip_runs(order, &s, 0).is_empty());
}

/// What is painted and what is pressed share one origin and one width, both
/// whole in device pixels.
#[test]
fn the_playhead_stands_on_the_record_that_a_press_there_brings() {
    for (left, width, scale) in [(16.0_f32, 388.0_f32, 1.5_f32), (140.3, 560.0, 1.5), (360.0, 880.0, 1.25), (16.0, 388.0, 1.0)] {
        for n in [2_usize, 3, 9, 276, 388] {
            let strip = Strip::new(left, width, scale);
            assert!((strip.left() * scale - (strip.left() * scale).round()).abs() < 0.01);
            assert!((strip.width() * scale - strip.pixels() as f32).abs() < 0.01);
            for i in 0..n {
                let at = strip.playhead(i as f64, n);
                assert_eq!(strip.hit(at, n), Some(i), "{i} of {n} at {scale}");
                let (from, to) = strip_cell(i, n, strip.pixels());
                let px = (at - strip.left()) * scale;
                assert!(px > from as f32 - 1.0 && px < to as f32 + 1.0);
            }
            // Beyond the ends the first and the last record stay.
            assert_eq!(strip.hit(left - 50.0, n), Some(0));
            assert_eq!(strip.hit(left + width + 50.0, n), Some(n - 1));
        }
        assert_eq!(Strip::new(left, width, scale).hit(left, 0), None);
    }
}

#[test]
fn the_strip_is_a_shade_darker_than_the_covers() {
    // #080614 at .16 over each colour.
    assert_eq!(shaded([255, 255, 255]), [215, 215, 217]);
    assert_eq!(shaded([0, 0, 0]), [1, 1, 3]);
    assert_eq!(shaded([8, 6, 20]), [8, 6, 20]);
}

#[test]
fn wide_shows_every_letter_and_compact_seven_between_two_arrows() {
    let at = Rect { x: 360.0, y: 700.0, w: 880.0, h: 30.0 };
    let row = LetterRow::new(at, SizeClass::Wide, 5);
    assert_eq!((row.letters(), row.earlier(), row.later()), (0..27, None, None));
    assert_eq!(row.rect(0).x, 360.0);
    assert!((row.rect(26).x + row.rect(26).w - 1240.0).abs() < 0.01);
    assert_eq!((row.at(360.0), row.at(1239.9), row.at(0.0), row.at(5000.0)), (0, 26, 0, 26));

    let at = Rect { x: 16.0, y: 700.0, w: 388.0, h: 30.0 };
    let row = LetterRow::new(at, SizeClass::Compact, 8);
    assert_eq!(row.letters(), 8..15);
    assert_eq!(row.earlier(), Some(Rect { w: 40.0, ..at }));
    assert_eq!(row.later(), Some(Rect { x: 364.0, w: 40.0, ..at }));
    assert_eq!(row.rect(8), Rect { x: 56.0, w: 44.0, ..at });
    assert_eq!(row.rect(14), Rect { x: 320.0, w: 44.0, ..at });
    for letter in row.letters() {
        let r = row.rect(letter);
        assert_eq!((row.at(r.x + 0.1), row.at(r.x + r.w - 0.1)), (letter, letter));
    }
    // A held pointer that has left the letters stays on the last one.
    assert_eq!((row.at(20.0), row.at(390.0)), (8, 14));
}

/// Paging away is not undone by anything but another choice of record.
#[test]
fn the_letters_stay_where_they_were_paged_to() {
    let (amber, blue, zebra) = (Some(AlbumId(1)), Some(AlbumId(2)), Some(AlbumId(3)));
    let mut w = LetterWindow::default();
    assert_eq!(w.follow(amber, Bucket(13)), 10, "centred at first");
    assert_eq!(w.follow(blue, Bucket(16)), 10, "still among the letters shown");
    assert_eq!((w.page(1), w.page(1)), (17, 20));
    for _ in 0..3 {
        assert_eq!(w.follow(blue, Bucket(16)), 20);
    }
    assert_eq!(w.follow(zebra, Bucket(26)), 20, "one of those shown was chosen");
    assert_eq!(w.page(-1), 13);
    assert_eq!(w.follow(blue, Bucket(16)), 13);
    assert_eq!(w.page(-1), 6);
    assert_eq!(w.follow(zebra, Bucket(26)), 20, "and now one that was not");
    // Nothing in front: nothing to follow.
    assert_eq!(w.follow(None, Bucket(0)), 20);
}
