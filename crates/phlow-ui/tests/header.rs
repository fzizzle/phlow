//! Header geometry: the three views on the left, search and the tools on the right.

use phlow_ui::header::{Control, Rect, header_layout};
use phlow_ui::layout::frame;

/// Tops of the header, wide and compact. A Mac window is dragged by what is above it.
const TOP: (f32, f32) = if cfg!(target_os = "macos") { (32.0, 32.0) } else { (20.0, 12.0) };

fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect { x, y, w, h }
}

fn at(l: &phlow_ui::header::HeaderLayout, c: Control) -> Rect {
    l.controls.iter().find(|(k, _)| *k == c).map(|(_, r)| *r).unwrap()
}

#[test]
fn wide_header_at_1600() {
    let l = header_layout(&frame(1600.0, 1000.0), false);
    assert_eq!(l.left, rect(32.0, TOP.0, 136.0, 48.0));
    assert_eq!(l.tools, rect(1476.0, TOP.0, 92.0, 48.0));
    assert_eq!(l.search, rect(1420.0, TOP.0, 48.0, 48.0));
    assert_eq!(at(&l, Control::Albums), rect(35.0, TOP.0 + 3.0, 42.0, 42.0));
    assert_eq!(at(&l, Control::Artists), rect(79.0, TOP.0 + 3.0, 42.0, 42.0));
    assert_eq!(at(&l, Control::Songs), rect(123.0, TOP.0 + 3.0, 42.0, 42.0));
    assert_eq!(at(&l, Control::Search), rect(1423.0, TOP.0 + 3.0, 42.0, 42.0));
    assert_eq!(at(&l, Control::Keyboard), rect(1479.0, TOP.0 + 3.0, 42.0, 42.0));
    assert_eq!(at(&l, Control::Settings), rect(1523.0, TOP.0 + 3.0, 42.0, 42.0));
    assert!(l.controls.iter().all(|(c, _)| *c != Control::Back));
}

#[test]
fn compact_header_at_420_and_840() {
    let l = header_layout(&frame(420.0, 880.0), false);
    assert_eq!(l.left, rect(16.0, TOP.1, 130.0, 46.0));
    assert_eq!(l.tools, rect(316.0, TOP.1, 88.0, 46.0));
    assert_eq!(l.search, rect(264.0, TOP.1, 46.0, 46.0));
    assert_eq!(at(&l, Control::Albums), rect(19.0, TOP.1 + 3.0, 40.0, 40.0));
    let l = header_layout(&frame(840.0, 1400.0), false);
    assert_eq!(l.tools, rect(736.0, TOP.1, 88.0, 46.0));
    assert_eq!(l.search, rect(684.0, TOP.1, 46.0, 46.0));
}

#[test]
fn back_joins_the_left_group_when_scoped() {
    let l = header_layout(&frame(1600.0, 1000.0), true);
    assert_eq!(l.left, rect(32.0, TOP.0, 180.0, 48.0));
    assert_eq!(at(&l, Control::Back), rect(35.0, TOP.0 + 3.0, 42.0, 42.0));
    assert_eq!(at(&l, Control::Albums), rect(79.0, TOP.0 + 3.0, 42.0, 42.0));
    let order: Vec<Control> = l.controls.iter().map(|(c, _)| *c).collect();
    assert_eq!(order, Control::ALL);
}

#[test]
fn everything_fits_at_every_width_and_the_gear_is_last() {
    for w in (320..=1600).step_by(5) {
        let w = w as f32;
        for back in [false, true] {
            let l = header_layout(&frame(w, 700.0), back);
            assert_eq!(l.controls.len(), if back { 7 } else { 6 }, "{w}");
            for pair in l.controls.windows(2) {
                let (a, b) = (pair[0].1, pair[1].1);
                assert!(a.x + a.w <= b.x && a.w >= 40.0, "{w}, {back}: {pair:?}");
            }
            let (c, gear) = *l.controls.last().unwrap();
            assert!(c == Control::Settings && gear.x + gear.w <= w, "{w}");
            assert!(l.left.x >= 0.0 && l.left.x + l.left.w < l.search.x && l.search.x + l.search.w < l.tools.x, "{w}: {l:?}");
        }
    }
}

#[test]
fn controls_carry_labels_shortcuts_and_glyphs() {
    use phlow_ui::icons::Glyph;
    assert_eq!((Control::Albums.tip(), Control::Albums.key()), ("Albums", "1"));
    assert_eq!((Control::Artists.tip(), Control::Artists.key()), ("Artists", "2"));
    assert_eq!((Control::Songs.tip(), Control::Songs.key()), ("Songs", "3"));
    assert_eq!((Control::Search.tip(), Control::Search.key()), ("Search", "/"));
    assert_eq!((Control::Keyboard.tip(), Control::Keyboard.key()), ("Keyboard shortcuts", "?"));
    let key = if cfg!(target_os = "macos") { "Cmd ," } else { "Ctrl ," };
    assert_eq!((Control::Settings.tip(), Control::Settings.key()), ("Settings", key));
    assert_eq!((Control::Back.tip(), Control::Back.key()), ("Back", "Esc"));
    assert_eq!(Control::Back.aria_keys(), "Escape");
    assert_eq!(Control::Songs.glyph(), Glyph::Songs);
    let ids: std::collections::HashSet<_> = Control::ALL.iter().map(|c| c.id()).collect();
    assert_eq!(ids.len(), Control::ALL.len());
}
