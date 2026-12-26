use phlow_ui::layout::{SizeClass, frame, size_class};

/// The Mac window keeps its buttons and what it is dragged by above everything else.
const MAC: bool = cfg!(target_os = "macos");

#[test]
fn primary_column_matches_opus() {
    let f = frame(840., 1400.);
    assert_eq!(f.class, SizeClass::Compact);
    let top = if MAC { 96. } else { 76. };
    assert_eq!((f.cover, f.art_top, f.reading, f.cap_top), (420., top, 560., top + 436.));
    assert_eq!((f.song_top, f.song_h, f.row, f.index_top), (top + 493., 723. - top, 48., 1228.));
    assert_eq!((f.player_top, f.player_w, f.player_h), (1292., 600., 96.));
}

#[test]
fn both_sides_of_breakpoint_and_short_windows() {
    assert_eq!(size_class(899.), SizeClass::Compact);
    assert_eq!(size_class(900.), SizeClass::Wide);
    let sizes = if MAC {
        [
            (320., 600., 125., 88., 286., 428.),
            (420., 880., 284., 96., 453., 708.),
            (1600., 1000., 440., 86., 612., 820.),
            (2560., 1440., 634., 115., 835., 1260.),
        ]
    } else {
        [
            (320., 600., 144., 64., 281., 428.),
            (420., 880., 284., 76., 433., 708.),
            (1600., 1000., 440., 72., 598., 820.),
            (2560., 1440., 634., 115., 835., 1260.),
        ]
    };
    for (w, h, c, top, songs, index) in sizes {
        let f = frame(w, h);
        assert_eq!((f.cover, f.art_top, f.song_top, f.index_top), (c, top, songs, index));
        assert!(f.song_top + f.song_h < f.index_top);
        assert!(f.index_top + 52. <= f.player_top);
    }
}

#[test]
fn wide_and_compact_table_details() {
    // Tall wide threshold: art_top only adds round(0.03 * H) strictly above 1100.
    let at_1100 = frame(1600., 1100.);
    assert_eq!(at_1100.art_top, if MAC { 86. } else { 72. });
    assert_eq!(at_1100.title_line, 40.);
    assert_eq!(at_1100.cap_h, 62.);
    assert_eq!(at_1100.row, 40.);
    assert_eq!(at_1100.ref_h, 44.);
    assert_eq!(at_1100.player_w, 1216.);
    assert_eq!(at_1100.player_h, 80.);
    assert_eq!(at_1100.reading, 880.);
    assert_eq!((at_1100.header_top(), at_1100.header_inset(), at_1100.header_button()), (if MAC { 32. } else { 20. }, 32., 42.));

    let above_1100 = frame(1600., 1101.);
    assert_eq!(above_1100.art_top, 72. + (0.03_f32 * 1101.).round());

    // Compact details and reflection height rounding / cap.
    let compact = frame(840., 1400.);
    assert_eq!(compact.w, 840.);
    assert_eq!(compact.h, 1400.);
    assert_eq!(compact.title_line, 30.);
    assert_eq!(compact.cap_h, 49.);
    assert_eq!(compact.ref_h, 42.);
    assert_eq!((compact.header_top(), compact.header_inset(), compact.header_button()), (if MAC { 32. } else { 12. }, 16., 40.));

    let small = frame(320., 600.);
    assert_eq!(small.reading, 288.);
    assert_eq!(small.player_w, 296.);
    assert_eq!((small.ref_h, small.song_h), if MAC { (13., 130.) } else { (14., 135.) });
}

#[test]
fn unusually_short_windows_and_single_record_extension() {
    // The cover gives space to the track list on a short window.
    let short_compact = frame(840., 550.);
    let (cover, song_top, song_h) = if MAC { (88., 249., 117.) } else { (99., 236., 130.) };
    assert_eq!(short_compact.cover, cover);
    assert_eq!(short_compact.index_top, 378.);
    assert_eq!(short_compact.song_top, song_top);
    assert_eq!(short_compact.song_h, song_h);
    assert!(short_compact.song_h >= short_compact.row);
    assert!(short_compact.song_top + short_compact.song_h < short_compact.index_top);
    assert!(!short_compact.content_scrolls());

    // Below one row: floor song_h at one scrollable row and flag vertical scrolling above the deck.
    let tiny = frame(840., 440.);
    assert_eq!(tiny.cover, 88.);
    assert_eq!(tiny.song_h, tiny.row);
    assert!(tiny.content_scrolls());

    // Single record hides the index and extends songs to player_top - 12.
    let f = frame(840., 1400.);
    assert_eq!(f.song_h_for_records(1), f.player_top - 12. - f.song_top);
    assert_eq!(f.song_h_for_records(2), f.song_h);
}

#[test]
fn one_record_has_no_index_mount_and_gets_the_taller_song_list() {
    use phlow_ui::layout::mounts;
    let f = frame(840., 1400.);
    let find = |records: usize, id: &str| mounts(&f, records).into_iter().find(|(i, _)| *i == id).map(|(_, r)| r);

    assert_eq!(find(2, "mount-inlay").unwrap().h, f.song_h);
    let index = find(2, "mount-index").unwrap();
    assert_eq!((index.y, index.h), (f.index_top, 52.));

    for records in [0, 1] {
        assert!(find(records, "mount-index").is_none());
        let inlay = find(records, "mount-inlay").unwrap();
        assert_eq!(inlay.h, f.song_h_for_records(records));
        assert_eq!(inlay.y + inlay.h, f.player_top - 12.);
    }

    // The deck keeps its place whatever the library holds.
    let deck = find(0, "mount-deck").unwrap();
    assert_eq!((deck.x, deck.y, deck.w, deck.h), (120., f.player_top, 600., 96.));
}
