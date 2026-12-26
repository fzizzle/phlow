//! The artist directory without a window: the colours beside a name,
//! where the rows stand, whose record lights the room, and the way there and back.

use crate::common;

use common::{built, catalogue};
use phlow_ui::artists::{Directory, first_with_art, sample, swatches};
use phlow_ui::layout::frame;
use phlow_ui::ruler::FALLBACK_CELL_COLOR;
use phlow_ui::state::{Action, Browse, Key, ScopeOrigin, View};

#[test]
fn swatches_follow_album_order() {
    let s = built();
    let beta = s.artists.iter().position(|a| &*a.name == "Beta").unwrap() as u32;
    assert_eq!(swatches(&s, beta).len(), 1);

    // In the artist's own order, and grey for a record without a palette.
    let s = catalogue();
    let of = |name: &str| s.artists.iter().position(|a| &*a.name == name).unwrap() as u32;
    let a = &s.artists[of("Artist A") as usize];
    assert_eq!(a.albums.iter().map(|&i| &*s.albums[i as usize].title).collect::<Vec<_>>(), ["Blue", "Glass"]);
    let bg = |i: u32| s.albums[i as usize].palette.as_ref().map_or(FALLBACK_CELL_COLOR, |p| p.background);
    assert_eq!(swatches(&s, of("Artist A")), [bg(a.albums[0]), bg(a.albums[1])]);
    assert_eq!(swatches(&s, of("Artist A"))[0], [20, 40, 120]);
    assert_eq!(swatches(&s, of("Artist B")), [FALLBACK_CELL_COLOR]);
    assert_eq!(swatches(&s, 99), [[0u8; 3]; 0], "an artist that is gone");
}

#[test]
fn many_records_are_sampled_evenly_with_both_ends() {
    let many: Vec<[u8; 3]> = (0..40).map(|i| [i, 0, 0]).collect();
    for max in [7, 12] {
        let some = sample(&many, max);
        assert_eq!(some.len(), max);
        assert_eq!((some[0], some[max - 1]), (many[0], many[39]));
        let steps: Vec<u8> = some.windows(2).map(|w| w[1][0] - w[0][0]).collect();
        let (least, most) = (steps.iter().min().unwrap(), steps.iter().max().unwrap());
        assert!(most - least <= 1, "{max}: {steps:?}");
    }
    assert_eq!(sample(&many[..7], 7), many[..7]);
    assert_eq!(sample(&many[..3], 7), many[..3]);
    assert!(sample(&[], 7).is_empty());
}

#[test]
fn the_first_record_with_art_lights_the_room() {
    let s = catalogue();
    let of = |name: &str| s.artists.iter().position(|a| &*a.name == name).unwrap() as u32;
    let title = |a: Option<u32>| a.map(|i| s.albums[i as usize].title.to_string());
    for name in ["Artist A", "Artist B", "Artist C"] {
        let artist = &s.artists[of(name) as usize];
        let first = artist.albums.iter().copied().find(|&a| s.albums[a as usize].cover.is_some());
        assert_eq!(title(first_with_art(&s, of(name))), title(first), "{name}");
    }
    assert_eq!(title(first_with_art(&s, of("Artist A"))).as_deref(), Some("Blue"));
    assert_eq!(first_with_art(&s, 99), None);
}

#[test]
fn rows_have_their_height_and_end_above_the_letters() {
    for (w, h, row, top, most) in
        [(1600.0, 1000.0, 76.0, 104.0, 12), (840.0, 1400.0, 64.0, 76.0, 7), (420.0, 880.0, 64.0, 76.0, 7)]
    {
        let f = frame(w, h);
        let d = Directory::new(&f);
        // A Mac window has its header lower, and the list keeps clear of it.
        let top = f32::max(top, f.header_top() + f.header_button() + 14.0);
        assert_eq!((d.row, d.list.y, d.most), (row, top, most), "{w}");
        assert_eq!((d.list.w, d.list.x), (f.reading, (w - f.reading) / 2.0), "{w}");
        assert_eq!(d.list.y + d.list.h, f.index_top - 16.0, "{w}: the letters and the deck stay clear");
        // The rows follow one another inside the list's own margin.
        assert_eq!(d.span(0), (8.0, 8.0 + row));
        assert_eq!(d.span(3).0, d.span(2).1);
        assert_eq!(d.height(10), d.span(9).1 + 8.0);
        // A row in the middle of the list, as a scroll position.
        assert_eq!(d.centre(50) + d.list.h / 2.0, d.span(50).0 + row / 2.0);
        // Those on screen and no more.
        let seen = d.visible(d.centre(50), 100);
        assert!(seen.contains(&50) && seen.len() <= (d.list.h / row).ceil() as usize + 1, "{w}: {seen:?}");
        assert_eq!(d.visible(0.0, 2), 0..2);
        assert_eq!(d.visible(0.0, 0), 0..0);
    }
    // However short the window is, a row fits.
    assert!(Directory::new(&frame(420.0, 200.0)).list.h >= 64.0);
}

#[test]
fn scope_limits_the_stack() {
    let s = built();
    let mut b = Browse::new(&s);
    b.set_view(View::Albums { scope: Some(s.artists[0].id) }, &s);
    assert_eq!(b.album_ids_in_scope(&s).len(), s.artists[0].albums.len());
    assert_eq!(b.order(&s).len(), s.artists[0].albums.len());
}

#[test]
fn back_returns_to_the_same_row() {
    let s = catalogue();
    let mut b = Browse::new(&s);
    b.key(Key::Digit(2), &s);
    b.key(Key::Home, &s);
    for _ in 0..3 {
        b.key(Key::Down, &s);
    }
    b.key(Key::Enter, &s);
    assert_eq!(*b.view(), View::Albums { scope: Some(s.artists[3].id) });
    assert_eq!(b.key(Key::Esc, &s), Action::SetView(View::Artists));
    assert_eq!((b.view(), b.artist_focus), (&View::Artists, 3));
    // A scope from under a cover goes back to all the covers.
    b.open_artist(s.artists[3].id, ScopeOrigin::Albums, &s);
    assert_eq!(b.key(Key::Esc, &s), Action::SetView(View::Albums { scope: None }));
}

#[test]
fn the_directory_opens_on_the_artist_of_the_record_in_front() {
    let s = catalogue();
    let mut b = Browse::new(&s);
    let of = |slot: usize| s.albums[slot].artist_idx;
    b.set_front(4, &s);
    b.key(Key::Digit(2), &s);
    assert_eq!((b.artist_focus, b.artist_focus_id), (of(4), Some(s.artists[of(4) as usize].id)));
    // It is open already: the row the keyboard went to stays.
    b.key(Key::Home, &s);
    b.key(Key::Digit(2), &s);
    assert_eq!(b.artist_focus, 0);
    // Another record in front meanwhile.
    b.key(Key::Digit(1), &s);
    b.set_front(6, &s);
    b.key(Key::Digit(2), &s);
    assert_eq!(b.artist_focus, of(6));
    // From an artist's records, that artist.
    b.open_artist(s.artists[5].id, ScopeOrigin::Albums, &s);
    b.key(Key::Digit(2), &s);
    assert_eq!((b.view(), b.artist_focus), (&View::Artists, 5));
}

/// The covers wait behind the directory at the record that was in front, not at
/// the one with the same number among all of them.
#[test]
fn back_to_the_directory_keeps_the_record_in_front() {
    let s = catalogue();
    let mut b = Browse::new(&s);
    let artist_a = s.albums[6].artist_idx;
    b.open_artist(s.artists[artist_a as usize].id, ScopeOrigin::Directory, &s);
    b.set_front(1, &s);
    b.album_target = 1;
    assert_eq!(b.front(&s), Some(6));
    b.key(Key::Esc, &s);
    assert_eq!((b.view(), b.front(&s), b.album_target), (&View::Artists, Some(6), 6));
}
