//! The wall over the Songs table without a window: its parts, its colours, where
//! its slices stand, the picture of it, and what keeping a part does to the table.

use std::sync::Arc;

use image::{Rgba, RgbaImage};
use phlow_library::{
    AlbumId, ArtistId, AudioFormat, Column, CoverKey, CoverPalette, RawAlbum, RawArtist, RawTrack, Snapshot, TrackId,
};
use phlow_ui::frame;
use phlow_ui::songs::{Sheet, SongsState, SongsTable};
use phlow_ui::wall::{
    Grid, LENS_HEIGHT, LENS_OVER, Lens, Place, Tiles, cover_at, ground, grouped, labels_that_fit, mark_in, name_of,
    paint, part_at, songs, stretch_name,
};

const RED: [u8; 3] = [200, 30, 30];
const BLUE: [u8; 3] = [30, 60, 200];
const GREY: [u8; 3] = [120, 120, 120];

/// Keep IDs stable across scans even when a different record takes the same slot.
type Record<'a> = (usize, &'a str, &'a str, i32, Option<[u8; 3]>);

fn library(records: &[Record<'_>], each: usize, generation: u64) -> Arc<Snapshot> {
    let mut artists: Vec<RawArtist> = Vec::new();
    let mut albums = Vec::new();
    let mut tracks = Vec::new();
    for (id, title, artist, year, colour) in records {
        let i = *id;
        let at = artists.iter().position(|a| &*a.name == *artist).unwrap_or(artists.len());
        if at == artists.len() {
            artists.push(RawArtist { id: ArtistId(at as i64), name: (*artist).into(), sort_name: (*artist).into() });
        }
        let palette =
            |c| CoverPalette { background: c, primary: c, secondary: c, accent: c, light: false, thumbhash: vec![] };
        albums.push(RawAlbum {
            id: AlbumId(i as i64),
            title: (*title).into(),
            artist: ArtistId(at as i64),
            year: Some(*year),
            cover: colour.map(|_| CoverKey(i as u128)),
            palette: colour.map(palette),
        });
        tracks.extend((0..each).map(|n| RawTrack {
            id: TrackId((i * 100 + n) as i64),
            path: std::path::Path::new("/nowhere/song.flac").into(),
            title: format!("{title} {n}").into(),
            artist: (*artist).into(),
            album: AlbumId(i as i64),
            track_no: Some(n as u32 + 1),
            disc_no: None,
            year: Some(*year),
            original_year: None,
            genre: None,
            duration_ms: 60_000 * (n as u64 + 1),
            format: AudioFormat::Flac,
        }));
    }
    Arc::new(Snapshot::from_parts(tracks, albums, artists, generation))
}

fn four() -> Arc<Snapshot> {
    let records = [
        (0, "Blue one", "Ant", 1971, Some(BLUE)),
        (1, "Red one", "Ant", 1984, Some(RED)),
        (2, "Plain", "Bee", 1979, Some(GREY)),
        (3, "Bare", "Cat", 1985, None),
    ];
    library(&records, 4, 1)
}

/// A table with a wall over it.
fn walled(s: &Arc<Snapshot>) -> SongsState {
    let mut t = SongsState::default();
    t.wall = true;
    resort(&mut t, s);
    t
}

fn resort(t: &mut SongsState, s: &Arc<Snapshot>) {
    let done = t.sort(s).run();
    assert!(t.finish(done).0);
}

fn parts(t: &SongsState) -> Vec<(String, usize)> {
    t.table().unwrap().parts().iter().map(|p| (p.label.to_string(), p.count)).collect()
}

fn pairs(all: &[(&str, usize)]) -> Vec<(String, usize)> {
    all.iter().map(|(l, n)| (l.to_string(), *n)).collect()
}

#[test]
fn every_order_is_divided_by_what_it_sorts() {
    let s = four();
    let mut t = walled(&s);
    assert_eq!(parts(&t), pairs(&[("A", 8), ("B", 4), ("C", 4)]), "by album artist at first");
    t.click(Column::Year, false);
    resort(&mut t, &s);
    assert_eq!(parts(&t), pairs(&[("1970s", 8), ("1980s", 8)]));
    t.click(Column::Year, false);
    resort(&mut t, &s);
    assert_eq!(parts(&t), pairs(&[("1980s", 8), ("1970s", 8)]));
    t.click(Column::Duration, false);
    resort(&mut t, &s);
    assert_eq!(parts(&t), pairs(&[("1 min", 4), ("2 min", 4), ("3 min", 4), ("4 min", 4)]));
    t.turn_colour();
    resort(&mut t, &s);
    assert_eq!(parts(&t), pairs(&[("Red", 4), ("Blue", 4), ("Grey", 4), ("No cover", 4)]));
    // The headers sort again, as they did.
    t.turn_colour();
    assert_eq!(t.keys.first().map(|k| k.column), Some(Column::Duration));
    t.turn_colour();
    t.click(Column::Title, false);
    assert!(!t.by_colour());
}

#[test]
fn a_table_without_a_wall_counts_nothing() {
    let s = four();
    let mut t = SongsState::default();
    resort(&mut t, &s);
    let table = t.table().unwrap();
    assert_eq!((table.len(), table.parts().len(), table.records()), (16, 0, 0));
}

#[test]
fn keeping_a_part_narrows_the_table_and_the_way_back_widens_it() {
    let s = four();
    let mut t = walled(&s);
    let all: Vec<TrackId> = (0..16).map(|row| t.table().unwrap().song(row).id).collect();
    t.select(all[9]);
    let part = t.table().unwrap().parts()[0].clone();
    assert!(t.keep(&part.label, &part.ranges, 120.0));
    resort(&mut t, &s);
    let table = t.table().unwrap().clone();
    assert_eq!((table.len(), table.of(), table.records()), (8, 16, 2));
    assert_eq!((table.row(all[3]), table.row(all[9])), (Some(3), None));
    assert_eq!(t.selected, None, "it was left out");
    // One letter is no division, so its names are. One name is none either.
    assert_eq!(parts(&t), []);
    // All of it, or none, is nothing to keep.
    let everything = [0..4, 4..table.len()];
    assert!(!t.keep("All", &everything, 0.0) && !t.keep("None", &[], 0.0));
    let one = 0..1;
    assert!(t.keep("One", &[one], 7.0));
    resort(&mut t, &s);
    assert_eq!((t.table().unwrap().len(), t.kept().len()), (1, 2));
    let back = t.widen(false).unwrap();
    resort(&mut t, &s);
    assert_eq!((t.table().unwrap().len(), back.scroll), (8, 7.0));
    assert!(t.stands_as(&back));
    let back = t.widen(false).unwrap();
    assert_eq!((back.scroll, back.selected), (120.0, Some(all[9])));
    t.click(Column::Year, false);
    resort(&mut t, &s);
    assert!(!t.stands_as(&back), "the rows are in another order");
    assert!(t.widen(false).is_none());
}

#[test]
fn a_queue_is_only_what_was_kept() {
    let s = four();
    let mut t = walled(&s);
    let two = 2..4;
    assert!(t.keep("Two", &[two], 0.0));
    resort(&mut t, &s);
    let keys = phlow_audio::KeySeq::new();
    assert_eq!(t.table().unwrap().queue(keys.reserve(2)).len(), 2);
}

#[test]
fn a_song_that_leaves_the_library_leaves_what_was_kept() {
    let s = four();
    let mut t = walled(&s);
    let range = 0..8;
    t.keep("A", &[range], 0.0);
    let fewer = library(&[(0, "Blue one", "Ant", 1971, Some(BLUE)), (4, "New", "Bee", 1999, None)], 4, 2);
    resort(&mut t, &fewer);
    let table = t.table().unwrap();
    assert_eq!(table.len(), 4);
    for n in 0..4 {
        assert!(table.row(TrackId(n)).is_some());
        assert!(table.row(TrackId(400 + n)).is_none());
    }
}

#[test]
fn a_stretch_is_called_by_its_ends() {
    let s = four();
    let t = walled(&s);
    let parts = t.table().unwrap().parts();
    assert_eq!(part_at(parts, 8), Some(1));
    assert_eq!(name_of(parts, &(0..3)).as_deref(), Some("A"));
    assert_eq!(name_of(parts, &(3..13)).as_deref(), Some("A – C"));
    assert_eq!(name_of(&[], &(0..1)), None);
    assert_eq!(
        (grouped(999), grouped(3104), songs(1), songs(1_234_567)),
        ("999".into(), "3,104".into(), "1 song".into(), "1,234,567 songs".into())
    );
}

#[test]
fn what_a_drag_keeps_is_named_by_what_is_in_it() {
    let records = [
        (0, "Blue one", "Ant", 1971, Some(BLUE)),
        (1, "Red one", "Ant", 1984, Some(RED)),
        (2, "Plain", "Abe", 1979, Some(GREY)),
        (3, "Bare", "Cat", 1985, None),
        (4, "Last", "Cow", 1985, None),
    ];
    let s = library(&records, 4, 1);
    let mut t = walled(&s);
    let name = |t: &SongsState, range: std::ops::Range<usize>| {
        stretch_name(t.table().unwrap(), &t.keys, t.by_colour(), &range)
    };
    // Abe has rows 0 to 4, Ant to 12, Cat to 16 and Cow to 20.
    assert_eq!(name(&t, 5..6), "Blue one 1", "a song");
    assert_eq!(name(&t, 5..8), "Blue one", "a record, or a part of it");
    assert_eq!(name(&t, 5..12), "Ant");
    assert_eq!(name(&t, 1..14), "Abe – Cat");
    assert_eq!(name(&t, 0..12), "A", "a letter only when all of it is kept");
    assert_eq!(name(&t, 0..20), "A – C");
    t.click(Column::Title, false);
    resort(&mut t, &s);
    assert_eq!(name(&t, 1..3), "Bare 1 – Bare 2");
    t.click(Column::Year, false);
    resort(&mut t, &s);
    assert_eq!(name(&t, 3..6), "1971 – 1979");
    assert_eq!(name(&t, 13..20), "1985");
    assert_eq!(name(&t, 0..8), "1970s");
    t.turn_colour();
    resort(&mut t, &s);
    assert_eq!(name(&t, 1..6), "Red – Blue");
    assert_eq!(name(&t, 13..18), "Cat – Cow");
    assert_eq!(name(&t, 12..20), "No cover");
}

#[test]
fn labels_give_way_to_those_with_more_songs() {
    assert_eq!(labels_that_fit(&[10.0, 10.0, 10.0], &[1, 1, 1], 5.0, 40.0), [0, 1, 2]);
    assert_eq!(labels_that_fit(&[10.0, 10.0, 10.0], &[1, 9, 5], 5.0, 39.0), [1, 2]);
    assert_eq!(labels_that_fit(&[50.0, 10.0], &[9, 1], 5.0, 20.0), [1]);
}

#[test]
fn slices_fill_the_wall_and_find_their_songs() {
    for (n, records) in [(1, 1), (9, 1), (9, 9), (150, 12), (3100, 276), (50_000, 4_000)] {
        for (w, h) in [(1188.0, 40.0), (1188.0, 260.0), (308.0, 96.0)] {
            let g = Grid::new(n, records, w, h);
            let about = format!("{n} of {records} in {w}x{h}: {g:?}");
            assert!(g.per * g.shelves >= n, "{about}");
            assert!(g.per as f32 * g.w <= w + 0.5, "{about}");
            assert!((g.h + g.gap) * g.shelves as f32 <= h + 0.5, "{about}");
            for i in [0, n / 3, n - 1] {
                let r = g.slice(i);
                assert!(r.x >= 0.0 && r.y + r.h <= h, "{about}");
                // Songs far from the left are only found to a rounding.
                let found = g.at(r.x + r.w / 2.0, r.y + 1.0, false).unwrap();
                assert!(found.abs_diff(i) <= usize::from(n > 10_000), "{i} is {found}: {about}");
            }
            let all: f32 = g.pieces(&(0..n)).iter().map(|r| r.w).sum();
            assert!((all / g.w - n as f32).abs() < n as f32 * 0.001 + 0.1, "{about}");
            assert_eq!(g.at(-50.0, -50.0, true), Some(0));
            assert_eq!(g.at(w + 50.0, h + 50.0, true), Some(n - 1));
            assert_eq!(g.at(-1.0, 1.0, false), None);
        }
    }
    // One record is a square, and nine of one song each stand beside each other.
    let one = Grid::new(9, 1, 1188.0, 260.0);
    assert!((one.w * 9.0 - one.h).abs() < 0.1);
    assert_eq!(one.at(one.h + 20.0, 10.0, false), None, "nothing stands there");
    assert_eq!(Grid::new(9, 9, 1188.0, 260.0).shelves, 1);
    assert!(Grid::new(3100, 276, 1188.0, 260.0).shelves > 3);
}

#[test]
fn the_wall_leaves_the_table_its_rows() {
    let (mut opened, mut words_only) = (0, 0);
    for w in [320.0, 420.0, 640.0, 840.0, 1280.0, 2560.0] {
        for h in [320.0, 400.0, 480.0, 560.0, 640.0, 900.0, 1400.0] {
            let sheet = Sheet::new(&frame(w, h));
            for open in [false, true] {
                let Some(p) = Place::over(&sheet, open) else { continue };
                let table = sheet.lowered(p.room());
                let least = if sheet.two_lines { 3.0 } else { 5.0 } * sheet.row;
                assert!(table.list.h >= least, "{w}x{h}: {table:?}");
                assert!(p.panel.y + p.panel.h < table.panel.y);
                assert_eq!(table.panel.y + table.panel.h, sheet.panel.y + sheet.panel.h);
                assert_eq!(p.labels.is_some(), open && p.opens);
                if let Some(art) = p.art.filter(|_| p.labels.is_none()) {
                    // The lens stands over its strip, and clear of the buttons.
                    let button = p.button(None);
                    assert!(art.y - LENS_OVER >= button.y + button.h);
                    assert!(art.y - LENS_OVER + LENS_HEIGHT < p.panel.y + p.panel.h);
                }
                if let Some(art) = p.labels.or(p.art) {
                    assert!(art.y + art.h <= p.panel.y + p.panel.h && art.x + art.w <= p.panel.x + p.panel.w);
                }
                opened += usize::from(p.labels.is_some());
                words_only += usize::from(p.art.is_none());
            }
        }
    }
    assert!(opened > 0 && words_only > 0);
}

/// Strips of songs of records of ten: a library as people have them, and a large
/// one, in a narrow window and in wide ones.
fn strips() -> impl Iterator<Item = (Grid, Lens)> {
    [3_200, 30_000].into_iter().flat_map(|n| {
        [300.0, 830.0, 1200.0].map(|w| {
            let grid = Grid::new(n, n / 10, w, 40.0);
            (grid, Lens::new(&grid, n / 10).expect("its songs are narrow"))
        })
    })
}

#[test]
fn a_pixel_is_less_than_a_song_in_the_lens() {
    for (grid, mut lens) in strips() {
        let middle = grid.n as f32 * grid.w / 2.0;
        lens.enter(middle.round());
        let (left, right) = lens.span();
        assert!(right - left <= 280.0 && right - left <= grid.n as f32 * grid.w / 2.0 + 0.1);
        let mut before = lens.row(&grid, middle.round());
        for x in 1..=lens.reach() as usize {
            lens.follow(middle.round() + x as f32);
            let row = lens.row(&grid, middle.round() + x as f32);
            assert!(row - before <= 1, "{before} to {row} in {lens:?}");
            before = row;
        }
        assert_eq!(lens.centre, middle.round(), "the hand did not leave it");
    }
}

#[test]
fn the_lens_never_jumps() {
    for (grid, mut lens) in strips() {
        let end = (grid.n as f32 * grid.w).ceil() as i32;
        // At its fastest it goes along the strip at twice the pace of the hand.
        let most = (2.0 / grid.w).ceil() as usize + 1;
        lens.follow(0.0);
        let mut before = lens.row(&grid, 0.0);
        for x in (0..=end).chain((0..=end).rev()) {
            lens.follow(x as f32);
            let row = lens.row(&grid, x as f32);
            assert!(row.abs_diff(before) <= most, "{before} to {row} at {x} in {lens:?}");
            before = row;
            let (left, right) = lens.span();
            assert!(left >= 0.0 && right <= end as f32, "{lens:?}");
            assert!(left <= x as f32 && x as f32 <= right + 1.0, "the pointer is on it: {x} in {lens:?}");
        }
        assert_eq!(before, 0);
        // Up it never goes back, nor down on the way back.
        for step in [1, -1] {
            let from = if step == 1 { 0 } else { end };
            let rows: Vec<usize> = (0..=end)
                .map(|i| {
                    lens.follow((from + step * i) as f32);
                    lens.row(&grid, (from + step * i) as f32)
                })
                .collect();
            assert!(rows.windows(2).all(|w| (w[1] as i64 - w[0] as i64) * step as i64 >= 0));
        }
    }
}

#[test]
fn what_comes_next_can_be_seen_in_the_lens() {
    // Of 30,000 songs those that a pixel stands for take up more of the lens.
    for (grid, mut lens) in strips().filter(|(grid, _)| grid.n < 10_000) {
        let end = grid.n as f32 * grid.w;
        lens.enter(0.0);
        let steps = end as i32;
        for x in (0..=steps).chain((0..=steps).rev()).map(|x| x as f32) {
            lens.follow(x);
            let (left, right) = lens.span();
            // A whole cover, or as much as a narrow lens has room for.
            let least = LENS_HEIGHT.min(0.2 * (right - left));
            assert!(x - left >= least || left == 0.0, "{x} in {lens:?}");
            assert!(right - x >= least || right >= end - 0.1, "{x} in {lens:?}");
        }
    }
}

#[test]
fn the_lens_shows_whole_covers() {
    let lens = Lens::new(&Grid::new(3100, 259, 780.0, 48.0), 259).unwrap();
    assert!((lens.fine * 3100.0 / 259.0 - LENS_HEIGHT).abs() < 0.1, "a usual record is as wide as high: {lens:?}");
}

#[test]
fn a_record_shows_its_cover_once_and_where_it_is_seen() {
    let seen = (100.0, 380.0);
    let at = |from: f32, to: f32| cover_at((from, to), seen, 56.0);
    assert_eq!(at(150.0, 206.0), 150.0);
    assert_eq!(at(150.0, 170.0), 132.0, "of a short record the middle of the cover");
    assert_eq!(at(150.0, 350.0), 222.0, "in the middle of a long one");
    assert_eq!(at(-900.0, 300.0), 100.0, "which may be outside the lens");
    assert_eq!(at(200.0, 1400.0), 324.0);
    assert_eq!(at(-900.0, 1400.0), 222.0);
    assert_eq!(at(-900.0, 120.0), 64.0, "but it leaves with its record");
    assert_eq!(at(360.0, 1400.0), 360.0);
}

#[test]
fn a_mark_is_whole_beside_a_round_corner() {
    let within = (10.0, 270.0);
    assert_eq!(mark_in((100.0, 160.0), within, 5.0), (100.0, 160.0));
    assert_eq!(mark_in((0.0, 60.0), within, 5.0), (10.0, 60.0));
    assert_eq!(mark_in((0.0, 5.0), within, 5.0), (10.0, 15.0));
    assert_eq!(mark_in((275.0, 280.0), within, 5.0), (265.0, 270.0));
}

#[test]
fn the_ground_beside_a_cover_is_one_quiet_colour_of_it() {
    let cover = |f: &dyn Fn(u32) -> [u8; 3]| {
        ground(&RgbaImage::from_fn(64, 64, |x, _| {
            let [r, g, b] = f(x);
            Rgba([r, g, b, 255])
        }))
    };
    let halves = |x: u32| if x < 32 { [200, 100, 50] } else { [100, 200, 50] };
    assert_eq!(cover(&halves), [90, 90, 30], "between its two edges, and darker");
    let framed = |c: u8| move |x: u32| if (2..62).contains(&x) { halves(x) } else { [c; 3] };
    assert_eq!(cover(&framed(0)), [90, 90, 30], "without the thin frame round it");
    assert_eq!(cover(&framed(255)), [90, 90, 30]);
    // An even edge goes on as it is.
    assert_eq!(cover(&|x| if (20..44).contains(&x) { [200, 30, 30] } else { [4; 3] }), [4; 3]);
    assert_eq!(cover(&|_| [250; 3]), [250; 3]);
    assert_eq!(ground(&RgbaImage::new(1, 1)), [0; 3]);
}

#[test]
fn every_song_can_be_reached() {
    for (grid, lens) in strips() {
        // The pointer goes from pixel to pixel. With a hundred songs on each it has
        // to stand between them too, as it does on Wayland.
        let steps = if grid.w < 0.02 { 4 } else { 1 };
        let at = |i: i32| i as f32 / steps as f32;
        let end = (grid.n as f32 * grid.w).ceil() as i32 * steps;
        let mut reached = vec![false; grid.n];
        // Everywhere that it can come in, and from there on.
        let mut seen = std::collections::HashSet::new();
        let mut next: Vec<(i32, Lens)> = (0..=end)
            .map(|i| {
                let mut lens = lens;
                lens.enter(at(i));
                (i, lens)
            })
            .collect();
        while let Some((i, lens)) = next.pop() {
            if !seen.insert((i, (lens.centre * 16.0) as i32)) {
                continue;
            }
            reached[lens.row(&grid, at(i))] = true;
            for to in [i - 1, i + 1] {
                if (0..=end).contains(&to) {
                    let mut lens = lens;
                    lens.follow(at(to));
                    next.push((to, lens));
                }
            }
        }
        let missing = reached.iter().filter(|r| !**r).count();
        assert_eq!(missing, 0, "of {} in {:?}", grid.n, lens);
    }
}

#[test]
fn ends_snap_to_records() {
    let grid = Grid::new(3200, 320, 830.0, 40.0);
    let lens = Lens::new(&grid, 320).unwrap();
    let runs: Vec<usize> = (0..320).map(|i| i * 10).collect();
    // An end holds on to a record from within five pixels, which are 0.9 songs.
    assert!((lens.fine - 5.6).abs() < 0.01, "{lens:?}");
    assert_eq!(lens.keep(&runs, 3200, 20.8, 49.3), 20..50);
    assert_eq!(lens.keep(&runs, 3200, 49.3, 20.8), 20..50, "whichever way the hand went");
    assert_eq!(lens.keep(&runs, 3200, 19.3, 50.8), 20..50);
    assert_eq!(lens.keep(&runs, 3200, 21.5, 47.5), 21..48, "and lets go of it farther in");
    assert_eq!(lens.keep(&runs, 3200, 3198.9, 3200.0), 3198..3200, "never nothing");
    assert_eq!(lens.keep(&runs, 3200, 0.2, 0.4), 0..1);
}

#[test]
fn no_lens_where_songs_are_wide() {
    assert!(Lens::new(&Grid::new(250, 25, 830.0, 40.0), 25).is_none());
    assert!(Lens::new(&Grid::new(300, 30, 830.0, 40.0), 30).is_some());
    assert!(Lens::new(&Grid::new(0, 0, 830.0, 40.0), 0).is_none());
    // Two long records are all of a short strip, and can be hit as they are.
    assert!(Lens::new(&Grid::new(100, 2, 830.0, 40.0), 2).is_none());
    // Songs that stand alone are as good as records, and have more room.
    let alone = Lens::new(&Grid::new(3200, 320, 830.0, 40.0), 3200).unwrap();
    assert!(alone.fine >= 10.0, "{alone:?}");
}

fn tile(colour: [u8; 3], other: [u8; 3]) -> (u32, Arc<RgbaImage>) {
    let half = |x: u32, _| {
        Rgba(if x < 32 { [colour[0], colour[1], colour[2], 255] } else { [other[0], other[1], other[2], 255] })
    };
    (64, Arc::new(RgbaImage::from_fn(64, 64, half)))
}

fn picture(table: &SongsTable, grid: &Grid, w: u32, h: u32, tiles: &Tiles) -> RgbaImage {
    paint(table, grid, (w, h), tiles)
}

#[test]
fn songs_of_one_record_join_into_its_cover() {
    let s = library(&[(0, "One", "Ant", 1990, Some(RED))], 4, 1);
    let t = walled(&s);
    let table = t.table().unwrap();
    let grid = Grid::new(4, 1, 400.0, 105.0);
    let tiles = Tiles::from([(CoverKey(0), tile([255, 0, 0], [0, 0, 255]))]);
    let p = picture(table, &grid, 400, 105, &tiles);
    // The left half of the cover, its right half, and nothing after it.
    assert_eq!(p.get_pixel(20, 50).0, [255, 0, 0, 255]);
    assert_eq!(p.get_pixel(80, 50).0, [0, 0, 255, 255]);
    assert_eq!(p.get_pixel(200, 50).0[3], 0);
    assert_eq!(p.get_pixel(20, 103).0[3], 0, "the gap under the shelf");
}

#[test]
fn a_cover_that_is_missing_is_the_colour_of_its_record() {
    let s = four();
    let t = walled(&s);
    let table = t.table().unwrap();
    let grid = Grid::new(16, 4, 160.0, 25.0);
    let p = picture(table, &grid, 160, 25, &Tiles::new());
    // Inside the first and the last song. The last record has no art at all.
    assert_eq!(p.get_pixel(1, 10).0[..3], BLUE);
    let last = grid.slice(15);
    assert_eq!(p.get_pixel((last.x + last.w - 1.0) as u32, 10).0, [0x35, 0x43, 0x4B, 255]);
    let empty = SongsTable::sorted(Arc::new(Snapshot::from_parts(vec![], vec![], vec![], 1)), &[]);
    assert_eq!(paint(&empty, &Grid::new(0, 0, 10.0, 10.0), (10, 10), &Tiles::new()).dimensions(), (10, 10));
}

/// More songs than pixels: the picture costs by its size.
#[test]
fn a_large_library_is_still_one_picture() {
    let s = phlow_library::synthetic(20_000, 1);
    let t = walled(&s.into());
    let table = t.table().unwrap();
    let grid = Grid::new(table.len(), table.records(), 600.0, 60.0);
    let p = picture(table, &grid, 600, 60, &Tiles::new());
    assert!((0..590).all(|x| p.get_pixel(x, 5).0[3] == 255));
}
