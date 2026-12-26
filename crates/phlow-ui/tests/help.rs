//! What the sheet of shortcuts lists, and where its parts stand. That
//! the list is true is tested in a window, in `root/tests/help.rs`.

use phlow_ui::help::{SHORTCUTS, help_layout, keycaps};
use phlow_ui::frame;

#[test]
fn sheet_lists_every_key_in_order() {
    let keys: Vec<_> = SHORTCUTS.iter().map(|r| r.0).collect();
    assert_eq!(keys.first(), Some(&"1 / 2 / 3"));
    assert_eq!(keys.last(), Some(&"Esc"));
    for key in ["/", "Q", "F", "↑ / ↓", "?"] {
        assert!(keys.contains(&key), "{key}");
    }
    for (i, key) in keys.iter().enumerate() {
        assert!(!keys[..i].contains(key), "{key} twice");
    }
}

#[test]
fn a_row_is_drawn_as_the_keys_it_names() {
    assert_eq!(keycaps("1 / 2 / 3"), [vec!["1"], vec!["2"], vec!["3"]]);
    assert_eq!(keycaps("Shift ← →"), [["Shift", "←", "→"]]);
    assert_eq!(keycaps("Shift A–Z"), [["Shift", "A–Z"]]);
    assert_eq!(keycaps("/"), [["/"]]);
}

/// Over the records it leaves the cover in front alone, where there is room
/// under it. Everywhere else it is in the middle.
#[test]
fn the_sheet_leaves_the_front_cover_free() {
    let f = frame(840.0, 1400.0);
    let l = help_layout(&f, true);
    assert_eq!(l.panel.y, f.song_top);
    assert!(l.panel.y + l.panel.h <= f.index_top - 12.0);
    assert_eq!(l.panel.x * 2.0 + l.panel.w, 840.0);
    let middle = |l: &phlow_ui::help::HelpLayout, h: f32| (l.panel.y * 2.0 + l.panel.h - h).abs() <= 1.0;
    assert!(middle(&help_layout(&f, false), 1400.0), "there is no cover in a list");
    for (w, h) in [(1600.0, 1000.0), (420.0, 880.0), (420.0, 640.0)] {
        assert!(middle(&help_layout(&frame(w, h), true), h), "{w}x{h}: no room under the cover");
    }
}

#[test]
fn the_sheet_stays_in_the_window_and_its_rows_in_the_sheet() {
    for (w, h, columns) in [(1600.0, 1000.0, 2), (840.0, 1400.0, 2), (420.0, 880.0, 1), (320.0, 400.0, 1)] {
        let l = help_layout(&frame(w, h), false);
        assert!(l.panel.x >= 16.0 && l.panel.x + l.panel.w <= w - 16.0, "{w}: {:?}", l.panel);
        assert!(l.panel.y >= 16.0 && l.panel.y + l.panel.h <= h - 16.0, "{h}: {:?}", l.panel);
        assert!((l.panel.x * 2.0 + l.panel.w - w).abs() <= 1.0 && (l.panel.y * 2.0 + l.panel.h - h).abs() <= 1.0);
        assert_eq!(l.rows.len(), SHORTCUTS.len());
        let mut lefts: Vec<f32> = l.rows.iter().map(|r| r.x).collect();
        lefts.dedup();
        assert_eq!(lefts.len(), columns, "{w}x{h}: read down, then across");
        for (i, r) in l.rows.iter().enumerate() {
            assert!(r.x >= 0.0 && r.x + r.w <= l.body.w + 0.1, "{w}: {r:?} in {:?}", l.body);
            assert!(r.y >= 0.0 && r.y + r.h <= l.content + 0.1 && r.h >= 38.0);
            assert!(l.rows[..i].iter().all(|o| o.x != r.x || o.y + o.h <= r.y + 0.1), "no two in one place");
        }
        // Clear of its head and of its own rounded end.
        assert!(l.body.y >= l.close.y + l.close.h && l.body.y + l.body.h <= l.panel.y + l.panel.h - 12.0 + 0.1);
        assert!(l.close.x + l.close.w <= l.panel.x + l.panel.w);
    }
    // All of it shows in the sizes that matter. A small window scrolls it.
    for (w, h) in [(1600.0, 1000.0), (840.0, 1400.0), (420.0, 880.0)] {
        let l = help_layout(&frame(w, h), true);
        assert!(l.content <= l.body.h + 0.1, "{w}x{h}: {} in {}", l.content, l.body.h);
    }
    let small = help_layout(&frame(320.0, 400.0), true);
    assert!(small.content > small.body.h + 100.0);
}
