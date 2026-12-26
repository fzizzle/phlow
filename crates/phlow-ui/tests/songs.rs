//! The Songs table without a window: its sort keys, its one order on screen,
//! the selection in it, what it plays, and where its rows and columns stand.

use std::sync::Arc;

use phlow_audio::KeySeq;
use phlow_library::{
    AlbumId, ArtistId, AudioFormat, Column, RawAlbum, RawArtist, RawTrack, Snapshot, SortKey, TrackId, synthetic,
};
use phlow_ui::songs::{COLUMNS, Sheet, SongsState, SongsTable, Want, click_header, fades, format_duration};
use phlow_ui::{Key, frame};

fn sk(column: Column, descending: bool) -> SortKey {
    SortKey { column, descending }
}

/// Songs as (id, title, artist, album, year, number).
type Song = (i64, &'static str, &'static str, &'static str, Option<i32>, u32);

const SONGS: [Song; 6] = [
    (1, "Delta", "Beta", "Late", Some(2010), 1),
    (2, "Alpha", "Beta", "Late", Some(2010), 2),
    (3, "Zulu", "Beta", "Early", Some(1990), 1),
    (4, "Mike", "Ant", "Only", None, 1),
    (5, "Bravo", "Ant", "Only", None, 2),
    (6, "Kilo", "Cat", "Last", Some(2001), 1),
];

fn library(songs: &[Song], generation: u64) -> Arc<Snapshot> {
    let id = |t: &str| t.bytes().fold(7i64, |h, b| h * 31 + b as i64);
    let (mut artists, mut albums) = (Vec::<RawArtist>::new(), Vec::<RawAlbum>::new());
    for (_, _, artist, album, year, _) in songs {
        if artists.iter().all(|a| &*a.name != *artist) {
            artists.push(RawArtist { id: ArtistId(id(artist)), name: (*artist).into(), sort_name: (*artist).into() });
        }
        if albums.iter().all(|a| &*a.title != *album) {
            albums.push(RawAlbum {
                id: AlbumId(id(album)),
                title: (*album).into(),
                artist: ArtistId(id(artist)),
                year: *year,
                cover: None,
                palette: None,
            });
        }
    }
    let tracks = songs.iter().map(|&(n, title, artist, album, year, no)| RawTrack {
        id: TrackId(n),
        path: std::path::Path::new("/nowhere").join(title).into(),
        title: title.into(),
        artist: artist.into(),
        album: AlbumId(id(album)),
        track_no: Some(no),
        disc_no: None,
        year,
        original_year: None,
        genre: None,
        duration_ms: 1000 * n as u64,
        format: AudioFormat::Flac,
    });
    Arc::new(Snapshot::from_parts(tracks.collect(), albums, artists, generation))
}

fn titles(t: &SongsTable) -> Vec<String> {
    (0..t.len()).map(|row| t.song(row).title.to_string()).collect()
}

/// A table that shows `songs` in the library's order.
fn shown(songs: &[Song]) -> (Arc<Snapshot>, SongsState) {
    let (s, mut t) = (library(songs, 1), SongsState::default());
    let done = t.sort(&s).run();
    assert!(t.finish(done).0);
    (s, t)
}

#[test]
fn header_clicks() {
    let mut k = vec![];
    click_header(&mut k, Column::Title, false);
    assert_eq!(k, vec![sk(Column::Title, false)]);
    click_header(&mut k, Column::Title, false);
    assert_eq!(k, vec![sk(Column::Title, true)]);
    click_header(&mut k, Column::Year, true);
    assert_eq!(k.len(), 2);
    for c in [Column::Genre, Column::Album, Column::Artist] {
        click_header(&mut k, c, true);
    }
    assert_eq!(k.len(), 4);
}

#[test]
fn a_header_that_sorts_already_reverses_in_its_place() {
    let mut k = vec![sk(Column::Artist, false), sk(Column::Year, false)];
    click_header(&mut k, Column::Year, true);
    assert_eq!(k, [sk(Column::Artist, false), sk(Column::Year, true)]);
    // Without Shift one column sorts. The first one turns around.
    click_header(&mut k, Column::Artist, false);
    assert_eq!(k, [sk(Column::Artist, true)]);
    click_header(&mut k, Column::Year, false);
    assert_eq!(k, [sk(Column::Year, false)]);
}

#[test]
fn durations() {
    assert_eq!(format_duration(61_000), "1:01");
    assert_eq!(format_duration(3_726_000), "1:02:06");
    assert_eq!(format_duration(999), "0:00");
}

#[test]
fn equal_songs_keep_the_library_s_order() {
    let s = library(&SONGS, 1);
    let sorted = |keys: &[SortKey]| titles(&SongsTable::sorted(s.clone(), keys));
    // By artist, year, album and number when no header was clicked.
    assert_eq!(sorted(&[]), ["Mike", "Bravo", "Zulu", "Delta", "Alpha", "Kilo"]);
    assert_eq!(sorted(&[sk(Column::Artist, true)]), ["Kilo", "Zulu", "Delta", "Alpha", "Mike", "Bravo"]);
    // Songs without a year come last either way.
    assert_eq!(sorted(&[sk(Column::Year, false)]), ["Zulu", "Kilo", "Delta", "Alpha", "Mike", "Bravo"]);
    assert_eq!(sorted(&[sk(Column::Year, true)]), ["Delta", "Alpha", "Kilo", "Zulu", "Mike", "Bravo"]);
}

#[test]
fn rows_and_songs_find_each_other() {
    let s = Arc::new(synthetic(3_000, 4));
    let t = SongsTable::sorted(s.clone(), &[sk(Column::Title, true), sk(Column::Artist, false)]);
    assert_eq!(t.len(), 3_000);
    for row in 0..t.len() {
        assert_eq!(t.row(t.song(row).id), Some(row));
    }
    assert_eq!(t.row(TrackId(99_999)), None);
}

#[test]
fn selection_survives_resort() {
    let (s, mut t) = shown(&SONGS);
    t.select(TrackId(2));
    assert_eq!(t.selected_row(), Some(4));
    t.click(Column::Year, false);
    let done = t.sort(&s).run();
    assert_eq!(t.selected_row(), Some(4), "the old order stays until the new one is there");
    t.finish(done);
    assert_eq!(titles(t.table().unwrap())[3], "Alpha");
    assert_eq!((t.selected, t.selected_row()), (Some(TrackId(2)), Some(3)));
}

#[test]
fn sorts_that_finish_in_reverse_show_only_the_newest() {
    let (s, mut t) = shown(&SONGS);
    t.select(TrackId(1));
    t.click(Column::Title, false);
    let first = t.sort(&s);
    t.click(Column::Year, false);
    let second = t.sort(&s);
    let (first, second) = (first.run(), second.run());
    assert!(t.finish(second).0);
    let by_year = titles(t.table().unwrap());
    assert_eq!(by_year, ["Zulu", "Kilo", "Delta", "Alpha", "Mike", "Bravo"]);
    let (shown, spare) = t.finish(first);
    assert!(!shown, "an old sort came late");
    assert!(spare.is_some(), "it is handed back, to be freed elsewhere");
    assert_eq!(titles(t.table().unwrap()), by_year);
    assert_eq!(t.selected_row(), Some(2));

    // A song comes in before it, with the sort of the old library still out.
    let late = t.sort(&s);
    let mut more = SONGS.to_vec();
    more.insert(0, (7, "Yankee", "Dog", "First", Some(1980), 1));
    let s = library(&more, 2);
    let done = t.sort(&s).run();
    assert!(t.finish(done).0);
    assert!(!t.finish(late.run()).0);
    assert_eq!(t.table().unwrap().len(), 7);
    assert_eq!((t.selected, t.selected_row()), (Some(TrackId(1)), Some(3)));
}

#[test]
fn a_selected_song_that_goes_away_is_not_selected_any_more() {
    let (_, mut t) = shown(&SONGS);
    t.select(TrackId(4));
    let s = library(&SONGS[..3], 2);
    let done = t.sort(&s).run();
    assert_eq!(t.selected, Some(TrackId(4)));
    t.finish(done);
    assert_eq!((t.selected, t.selected_row()), (None, None));
    // Only what is on screen can be selected.
    t.select(TrackId(5));
    assert_eq!(t.selected, None);
}

#[test]
fn keys_walk_the_order_on_screen() {
    let s = Arc::new(synthetic(500, 4));
    let mut t = SongsState::default();
    assert!(!t.step(Key::Down), "nothing to walk yet");
    let done = t.sort(&s).run();
    t.finish(done);
    (t.first, t.page) = (40, 20);
    let mut press = |key| {
        let moved = t.step(key);
        (moved, t.selected_row().unwrap())
    };
    assert_eq!(press(Key::Down), (true, 40), "the first song in view, when none is selected");
    assert_eq!(press(Key::Down), (true, 41));
    assert_eq!(press(Key::Up), (true, 40));
    assert_eq!(press(Key::PageDown), (true, 60));
    assert_eq!(press(Key::PageUp), (true, 40));
    assert_eq!(press(Key::End), (true, 499));
    assert_eq!(press(Key::Down), (false, 499));
    assert_eq!(press(Key::PageUp), (true, 479));
    assert_eq!(press(Key::Home), (true, 0));
    assert_eq!(press(Key::Up), (false, 0));
    assert_eq!(press(Key::Left), (false, 0));
}

/// The queue is the whole table as it stands, whatever row starts it.
#[test]
fn the_queue_is_the_order_on_screen_with_keys_of_its_own() {
    let s = library(&SONGS, 1);
    let t = SongsTable::sorted(s, &[sk(Column::Title, false)]);
    let seq = KeySeq::new();
    let reserved = seq.reserve(t.len());
    let after = seq.next();
    let items = t.queue(reserved);
    let order: Vec<i64> = items.iter().map(|i| i.track.0).collect();
    assert_eq!(order, [2, 5, 1, 6, 4, 3]);
    assert!(items.windows(2).all(|w| w[0].key.0 + 1 == w[1].key.0));
    assert!(items.iter().all(|i| i.key.0 < after.0), "reserved before anything that was asked for later");
    assert_eq!(&*items[0].path, std::path::Path::new("/nowhere/Alpha"));
}

#[test]
fn five_columns_from_640_and_two_lines_below() {
    for (w, h, two) in [(1600.0, 1000.0, false), (840.0, 1400.0, false), (640.0, 900.0, false), (639.0, 900.0, true), (420.0, 880.0, true)] {
        let f = frame(w, h);
        let t = Sheet::new(&f);
        assert_eq!(t.two_lines, two, "{w}");
        let columns: Vec<Column> = t.cells().iter().map(|c| c.column).collect();
        if two {
            assert_eq!(columns, [Column::Title, Column::Artist, Column::Duration]);
            assert!(t.row >= 22.0 + 20.0 + 8.0, "room for both lines");
        } else {
            assert_eq!(columns, COLUMNS);
            assert_eq!(t.row, 32.0);
            // Side by side with space between, inside the surface.
            let cells = t.cells();
            assert!(cells.windows(2).all(|c| c[0].x + c[0].w + 12.0 <= c[1].x), "{w}: {cells:?}");
            assert!(cells[0].x >= 30.0 && cells[4].x + cells[4].w <= t.panel.w - 12.0, "{w}: {cells:?}");
            assert!(cells[0].w > cells[1].w && cells[0].w > cells[2].w, "the title has the most room");
            assert!(cells.iter().all(|c| c.w >= 40.0), "{w}: {cells:?}");
        }
        assert!(t.panel.x >= 12.0 && t.panel.x + t.panel.w <= w - 12.0);
    }
}

#[test]
fn the_last_song_stands_clear_of_the_deck() {
    for (w, h) in [(1600.0, 1000.0), (840.0, 1400.0), (420.0, 880.0), (360.0, 480.0)] {
        let f = frame(w, h);
        let t = Sheet::new(&f);
        assert!(t.panel.y >= 70.0, "under the header");
        assert!(t.panel.y + t.panel.h <= f.player_top - 12.0);
        let bottom = t.list.y + t.list.h;
        assert!(t.list.y >= t.panel.y + t.head && bottom <= t.panel.y + t.panel.h);
        // At the end of a long list the last row is whole.
        let n = 100_000;
        let pos = t.height(n) - f64::from(t.list.h);
        let (top, end) = t.span(n - 1);
        assert!(top - pos >= 0.0 && end - pos <= f64::from(t.list.h), "{w}x{h}");
        let seen = t.visible(pos, n);
        assert_eq!(seen.end, n);
        assert!(seen.len() as f32 <= t.list.h / t.row + 2.0, "only rows in sight: {seen:?}");
        assert!(t.visible(0.0, n).start == 0 && t.visible(0.0, 0).is_empty());
    }
}

/// Rows slide out under the headers, so they fade there as they do at the end.
#[test]
fn rows_fade_at_both_ends_of_the_table() {
    assert_eq!(fades(0.0, 900.0), (0.0, 20.0), "nothing is above the first row");
    assert_eq!(fades(7.5, 900.0), (7.5, 20.0));
    assert_eq!(fades(3_000_000.0, 5.0), (12.0, 5.0));
}

/// The thumb stands beside the rows, not on them.
#[test]
fn the_thumb_has_room_of_its_own_at_every_width() {
    for (w, h) in [(1600.0, 1000.0), (840.0, 1400.0), (420.0, 880.0), (320.0, 560.0)] {
        let s = Sheet::new(&frame(w, h));
        assert!(s.cells().iter().all(|c| c.x + c.w <= s.panel.w - 24.0), "{w}");
        assert_eq!((s.mark(true), s.mark(false)), ((6.0, 14.0), (6.0, 6.0)));
    }
}

/// Room for a message over the deck comes off the end of the table.
#[test]
fn a_shorter_table_keeps_its_top() {
    for (w, h) in [(420.0, 880.0), (320.0, 400.0)] {
        let s = Sheet::new(&frame(w, h));
        let short = s.shortened(42.0);
        assert_eq!((short.panel.y, short.list.y, short.row), (s.panel.y, s.list.y, s.row));
        assert_eq!((s.panel.h - short.panel.h, s.list.h - short.list.h), (42.0, 42.0), "{w}");
        assert!(short.list.h >= 40.0, "{w}: {}", short.list.h);
    }
}

/// Columns that sort without a header of their own, in the free space of the
/// compact one.
#[test]
fn hidden_columns_that_sort_show_between_the_headers() {
    let s = Sheet::new(&frame(420.0, 880.0));
    let want = |column, rank, word| Want { column, rank, word, sign: 24.0 };
    let (album, year) = (want(Column::Album, 1, 42.0), want(Column::Year, 0, 30.0));
    let apart = |heads: &[(phlow_ui::songs::Cell, bool)], from: f32, to: f32| {
        let mut at = from;
        for (cell, _) in heads {
            assert!(cell.x >= at + 10.0 - 0.01 && cell.w > 0.0, "{heads:?}");
            at = cell.x + cell.w;
        }
        assert!(heads.is_empty() || at + 10.0 <= to + 0.01, "{heads:?} in {from}..{to}");
    };
    let one = s.squeezed(160.0, 320.0, &[year]);
    assert_eq!((one[0].0.column, one[0].0.x, one[0].0.w, one[0].1), (Column::Year, 180.0, 59.0, true));
    let both = s.squeezed(160.0, 320.0, &[album, year]);
    assert_eq!(both.iter().map(|(c, word)| (c.column, *word)).collect::<Vec<_>>(), [(Column::Album, true), (Column::Year, true)]);
    apart(&both, 160.0, 320.0);
    // With less room the word of the later key goes first, then the other, then
    // the later key.
    for (to, words) in [(285.0, vec![(Column::Album, false), (Column::Year, true)]),
        (245.0, vec![(Column::Album, false), (Column::Year, false)]),
        (210.0, vec![(Column::Year, false)]),
        (190.0, vec![])]
    {
        let heads = s.squeezed(160.0, to, &[album, year]);
        assert_eq!(heads.iter().map(|(c, word)| (c.column, *word)).collect::<Vec<_>>(), words, "{to}");
        apart(&heads, 160.0, to);
    }
}
