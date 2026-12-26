use crate::common;

use std::sync::Arc;

use image::RgbaImage;
use phlow_library::{AlbumId, ArtistId, AudioFormat, CoverKey, CoverPalette, RawAlbum, RawArtist, RawTrack, Snapshot, TrackId, pick_palette, synthetic};
use phlow_ui::filing::{Fact, Filed, Filing, Group, Hue, facts, facts_height, lead, place_facts, place_marks, with_facts};
use phlow_ui::layout::frame_over;
use phlow_ui::{Action, Browse, Key, ScopeOrigin, SizeClass, View, frame};

use common::{catalogue, palette_with_bg, snapshot_with_prepended_album};

struct Record {
    title: &'static str,
    year: Option<i32>,
    original: Option<i32>,
    genres: &'static [&'static str],
    minutes: u64,
    palette: Option<CoverPalette>,
}

const PLAIN: Record = Record { title: "", year: None, original: None, genres: &[], minutes: 0, palette: None };

fn library(records: Vec<Record>) -> Snapshot {
    let artist = RawArtist { id: ArtistId(1), name: "A".into(), sort_name: "A".into() };
    let mut tracks = Vec::new();
    let mut albums = Vec::new();
    for (i, r) in records.into_iter().enumerate() {
        let songs = r.genres.len().max(1);
        for n in 0..songs {
            tracks.push(RawTrack {
                id: TrackId((i * 100 + n) as i64),
                path: std::path::Path::new("/nowhere").into(),
                title: "Song".into(),
                artist: "A".into(),
                album: AlbumId(i as i64),
                track_no: Some(n as u32),
                disc_no: None,
                year: r.year,
                original_year: r.original,
                genre: r.genres.get(n).map(|g| Arc::from(*g)),
                duration_ms: r.minutes * 60_000 / songs as u64,
                format: AudioFormat::Flac,
            });
        }
        albums.push(RawAlbum { id: AlbumId(i as i64), title: r.title.into(), artist: ArtistId(1), year: r.year, cover: None, palette: r.palette });
    }
    Snapshot::from_parts(tracks, albums, vec![artist], 1)
}

fn titles(by: Filing, s: &Snapshot) -> Vec<String> {
    let filed = Filed::new(by, s).unwrap();
    filed.order.rows().iter().map(|&a| s.albums[a as usize].title.to_string()).collect()
}

fn groups(by: Filing, s: &Snapshot) -> Vec<(String, usize, usize)> {
    Filed::new(by, s).unwrap().groups.iter().map(|g| (g.name.to_string(), g.first, g.len)).collect()
}

fn words(facts: &[Fact]) -> Vec<&str> {
    facts.iter().map(|f| &*f.text).collect()
}

#[test]
fn years_are_those_the_music_came_out_and_the_undated_come_last() {
    let s = library(vec![
        Record { title: "Abbey", year: Some(2019), original: Some(1969), ..PLAIN },
        Record { title: "Bare", ..PLAIN },
        Record { title: "Clay", year: Some(1997), ..PLAIN },
        Record { title: "Dune", year: Some(1991), ..PLAIN },
        Record { title: "Echo", year: Some(1997), ..PLAIN },
        Record { title: "Fir", year: Some(2000), ..PLAIN },
    ]);
    assert_eq!(titles(Filing::Year, &s), ["Abbey", "Dune", "Clay", "Echo", "Fir", "Bare"]);
    let g = |name: &str, first, len| (name.to_owned(), first, len);
    assert_eq!(groups(Filing::Year, &s), [g("1960s", 0, 1), g("1990s", 1, 3), g("2000s", 4, 1), g("No year", 5, 1)]);
    let filed = Filed::new(Filing::Year, &s).unwrap();
    assert_eq!([0, 1, 3, 4, 5].map(|slot| filed.group(slot)), [0, 1, 1, 2, 3].map(Some));
    assert_eq!(filed.hint(1).unwrap(), "First album of the 1990s");
    assert_eq!(filed.hint(3).unwrap(), "First album without a year");
    assert_eq!(filed.hint(4), None);
    assert!(Filed::new(Filing::Title, &s).is_none(), "the library has that order itself");
}

#[test]
fn a_record_has_the_genre_of_most_of_its_songs_beside_its_family() {
    let s = library(vec![
        Record { title: "Anna", genres: &["Pop/Rock"], ..PLAIN },
        Record { title: "Bell", genres: &["Jazz", "Hard Bop", "jazz"], ..PLAIN },
        Record { title: "Cave", genres: &["Alternative Rock; Rock"], ..PLAIN },
        Record { title: "Dawn", genres: &["Music Therapy"], ..PLAIN },
        Record { title: "Easy", genres: &["Unknown"], ..PLAIN },
        Record { title: "Fall", genres: &["Hard Rock"], ..PLAIN },
        Record { title: "Gate", genres: &["Alternative Rock"], ..PLAIN },
        Record { title: "Hive", genres: &["Dancehall"], ..PLAIN },
        Record { title: "Iris", genres: &["Trip-Hop"], ..PLAIN },
        Record { title: "Jude", genres: &["Hip-Hop/Rap"], ..PLAIN },
    ]);
    let names: Vec<String> = groups(Filing::Genre, &s).into_iter().map(|g| g.0).collect();
    assert_eq!(names, ["Alternative", "Electronic", "Hip-Hop", "Jazz", "Reggae", "Rock", "Other", "No genre"]);
    assert_eq!(titles(Filing::Genre, &s), ["Cave", "Gate", "Iris", "Jude", "Bell", "Hive", "Fall", "Anna", "Dawn", "Easy"]);
    assert_eq!(words(&facts(&s.albums[1], &s, Filing::Title)), ["A–Z", "Jazz"]);
    assert_eq!(words(&facts(&s.albums[2], &s, Filing::Title)), ["A–Z", "Alternative Rock"]);
}

#[test]
fn lengths_stand_in_groups_that_agree_with_the_minutes_shown() {
    let of = |title, minutes| Record { title, minutes, ..PLAIN };
    let s = library(vec![of("Ash", 61), of("Birch", 0), of("Cedar", 9), of("Dogwood", 45), of("Elm", 44)]);
    assert_eq!(titles(Filing::Length, &s), ["Cedar", "Elm", "Dogwood", "Ash", "Birch"]);
    let names: Vec<String> = groups(Filing::Length, &s).into_iter().map(|g| g.0).collect();
    assert_eq!(names, ["Under 15 min", "30 min", "45 min", "1 hour", "No length"]);
}

/// What is not known is left out, but never the way back.
#[test]
fn unknown_facts_show_only_while_they_are_the_order() {
    let s = library(vec![Record { title: "Bare", ..PLAIN }]);
    let of = |by| facts(&s.albums[0], &s, by);
    assert_eq!(words(&of(Filing::Title)), ["A–Z"]);
    assert_eq!(words(&of(Filing::Year)), ["A–Z", "No year"]);
    assert_eq!(words(&of(Filing::Colour)), ["A–Z", "No cover"]);
    assert_eq!(of(Filing::Colour)[1].swatch, None);
}

/// A real cover's palette, whose thumbhash is read here without its own crate.
fn cover(paint: impl Fn(u32, u32) -> [u8; 3]) -> CoverPalette {
    let image = RgbaImage::from_fn(96, 96, |x, y| {
        let [r, g, b] = paint(x, y);
        image::Rgba([r, g, b, 255])
    });
    pick_palette(&image)
}

#[test]
fn a_cover_is_named_by_the_colour_one_would_say() {
    let named = |rgb: [u8; 3]| lead(&cover(|_, _| rgb));
    for (rgb, hue) in [
        ([12, 12, 14], Hue::Black),
        ([128, 128, 128], Hue::Grey),
        ([245, 245, 245], Hue::White),
        ([200, 30, 35], Hue::Red),
        ([110, 70, 40], Hue::Brown),
        ([240, 140, 30], Hue::Orange),
        ([245, 220, 60], Hue::Yellow),
        ([50, 150, 60], Hue::Green),
        ([40, 90, 200], Hue::Blue),
        ([120, 60, 180], Hue::Purple),
        ([240, 130, 180], Hue::Pink),
    ] {
        let lead = named(rgb);
        assert_eq!(lead.hue, hue, "{rgb:?} came out as {:?}", lead.rgb);
        // Thumbhash rounds, and strengthens colour a little.
        assert!(lead.rgb.iter().zip(rgb).all(|(a, b)| a.abs_diff(b) < 24), "{rgb:?} came out as {:?}", lead.rgb);
    }
    // A dark sky over a blue sea: the edges are black, and it is a blue cover.
    let sea = cover(|_, y| if y < 52 { [10, 10, 14] } else { [30, 90, 200] });
    assert_eq!(lead(&sea).hue, Hue::Blue);
    // Upside down it is the same, so rows and columns are read the right way.
    let turned = cover(|x, _| if x > 44 { [10, 10, 14] } else { [30, 90, 200] });
    assert_eq!(lead(&turned).hue, Hue::Blue);
    // Nothing but a background.
    assert_eq!(lead(&palette_with_bg([200, 30, 35])).rgb, [200, 30, 35]);
    // A hash that ends too soon.
    let short = CoverPalette { thumbhash: vec![1, 2, 3, 4, 5, 6], ..palette_with_bg([200, 30, 35]) };
    assert_eq!(lead(&short).hue, Hue::Red);
}

#[test]
fn covers_make_a_spectrum_and_the_ruler_shows_what_they_were_filed_by() {
    let s = catalogue();
    let filed = Filed::new(Filing::Colour, &s).unwrap();
    let hues: Vec<Option<Hue>> =
        filed.order.rows().iter().map(|&a| s.albums[a as usize].palette.as_ref().map(|p| lead(p).hue)).collect();
    let known: Vec<Hue> = hues.iter().flatten().copied().collect();
    assert!(known.is_sorted() && !known.is_empty(), "{hues:?}");
    assert!(hues[known.len()..].iter().all(Option::is_none), "those without a cover come last");
    assert_eq!(filed.colour(1), Some([20, 40, 120]));
    assert_eq!(filed.colour(0), None);
    assert_eq!(&*filed.groups.last().unwrap().name, "No cover");
}

/// A cover that was looked at once is known in the next state of the library.
#[test]
fn covers_are_not_looked_at_again_when_the_library_changes() {
    let library = |background, generation| {
        let mut s = catalogue();
        s.generation = generation;
        (s.albums[1].cover, s.albums[1].palette) = (Some(CoverKey(7)), Some(palette_with_bg(background)));
        s
    };
    // The colour of the second is what it would be filed by if it were looked at.
    let (s, next) = (library([20, 40, 120], 1), library([200, 30, 35], 2));
    let filed = Filed::new(Filing::Colour, &s).unwrap().renew(&next).unwrap();
    assert_eq!((filed.by, filed.generation), (Filing::Colour, 2));
    assert_eq!(filed.colour(1), Some([20, 40, 120]));
    let years = Filed::new(Filing::Year, &s).unwrap().renew(&next).unwrap();
    assert_eq!(years.order.rows(), Filed::new(Filing::Year, &next).unwrap().order.rows());
}

/// Every order has every record once, and groups that cover all of it.
#[test]
fn no_record_is_lost_in_a_large_library() {
    let s = synthetic(5_000, 1);
    for by in Filing::ALL.into_iter().skip(1) {
        let filed = Filed::new(by, &s).unwrap();
        let mut rows = filed.order.rows().to_vec();
        rows.sort_unstable();
        assert!(rows.iter().copied().eq(0..s.albums.len() as u32), "{by:?}");
        let mut next = 0;
        for g in filed.groups.iter() {
            assert!(g.first == next && g.len > 0, "{by:?}");
            next += g.len;
        }
        assert_eq!(next, s.albums.len(), "{by:?}");
    }
}

// ---------------------------------------------------------------- browsing

#[test]
fn filing_keeps_the_record_and_changes_its_neighbours() {
    let s = catalogue();
    let mut b = Browse::new(&s);
    b.set_front(5, &s);
    b.album_target = 5;
    let (id, rev) = (b.album_id, b.order_rev);
    b.file(Filing::Colour, &s);
    assert_eq!((b.album_id, b.front(&s)), (id, Some(5)));
    assert!(b.order_rev > rev);
    let order = b.order(&s);
    assert_eq!(order.album(b.album_target as usize), Some(5));
    // The arrows go through the new neighbours.
    let next = order.album(b.album_target as usize + 1).unwrap();
    assert_eq!(b.key(Key::Right, &s), Action::ShowAlbum(next));
    // Twice is once.
    let rev = b.order_rev;
    b.file(Filing::Colour, &s);
    assert_eq!(b.order_rev, rev);
}

#[test]
fn escape_goes_back_to_the_titles_at_the_same_record() {
    let s = catalogue();
    let mut b = Browse::new(&s);
    b.file(Filing::Length, &s);
    b.set_front(3, &s);
    let id = b.album_id;
    assert_eq!(b.key(Key::Esc, &s), Action::SetView(View::Albums { scope: None }));
    assert_eq!((b.filing(), b.album_id), (Filing::Title, id));
    assert_eq!(b.album_target, b.front(&s).unwrap());
    assert_eq!(b.key(Key::Esc, &s), Action::None);
}

#[test]
fn an_artist_and_other_views_leave_the_order_as_it_was() {
    let s = catalogue();
    let mut b = Browse::new(&s);
    b.file(Filing::Year, &s);
    b.set_front(6, &s);
    let id = b.album_id;
    b.open_artist(s.artists[s.albums[b.front(&s).unwrap() as usize].artist_idx as usize].id, ScopeOrigin::Albums, &s);
    assert!(b.filed().is_none(), "their records have an order of their own");
    // First out of the artist, and only then out of the order.
    b.key(Key::Esc, &s);
    assert_eq!((b.filed().map(|f| f.by), b.album_id), (Some(Filing::Year), id));
    b.key(Key::Digit(3), &s);
    b.key(Key::Digit(1), &s);
    assert_eq!((b.filing(), b.album_id), (Filing::Year, id));
}

#[test]
fn a_new_library_is_filed_the_same_way_around_the_same_record() {
    let old = catalogue();
    let new = snapshot_with_prepended_album(&old, 2);
    let mut b = Browse::new(&old);
    b.file(Filing::Year, &old);
    b.set_front(4, &old);
    b.album_target = 4;
    let id = b.album_id.unwrap();
    b.rebase(&old, &new);
    assert_eq!((b.filing(), b.album_id), (Filing::Year, Some(id)));
    let order = b.order(&new);
    assert_eq!(order.album(b.album_target as usize), new.album_by_id(id));
    // The new record is from 1999, before all others.
    assert_eq!(&*new.albums[order.album(0).unwrap() as usize].title, "Aardvark");
    assert_eq!(b.filed().unwrap().generation, 2);
}

/// Somebody files the records while a place from before is remembered.
#[test]
fn going_back_to_a_place_from_another_order_finds_its_record() {
    let s = catalogue();
    let mut b = Browse::new(&s);
    b.set_front(6, &s);
    b.album_target = 6;
    let (place, id) = (b.place(), b.album_id);
    b.file(Filing::Colour, &s);
    b.set_front(0, &s);
    b.go_back(&place, &s);
    assert_eq!((b.album_id, b.filing()), (id, Filing::Colour));
    assert_eq!(b.order(&s).album(b.album_target as usize), b.front(&s));
}

// ---------------------------------------------------------------- places

#[test]
fn the_facts_leave_room_for_two_songs_where_there_is_any() {
    for (w, h) in [(840.0, 1400.0), (420.0, 880.0), (1280.0, 800.0), (1600.0, 1000.0), (1000.0, 700.0), (360.0, 740.0)] {
        let was = frame(w, h);
        let f = with_facts(was).unwrap_or_else(|| panic!("{w} x {h}"));
        assert!(f.song_h >= 2.0 * f.row, "{w} x {h}: {} for songs", f.song_h);
        assert!(f.song_top + f.song_h + f.index_gap_above() <= f.index_top + 0.01, "{w} x {h}");
        assert_eq!(f.song_top - f.cap_top - f.cap_h, 8.0 + facts_height(f.class).1);
        assert_eq!(f.cap_top - f.cover, was.cap_top - was.cover);
        assert!(f.cover <= was.cover);
    }
    assert_eq!(with_facts(frame(1000.0, 420.0)), None, "nothing left for the songs");
    // Only where the window is dragged by its top may the cover go below 84 for them.
    for (h, foot) in [(560.0, 18.0), (540.0, 0.0)] {
        let least = with_facts(frame_over(672.0, h, foot)).map(|f| f.cover);
        if cfg!(target_os = "macos") {
            assert!(least.is_none_or(|c| c >= 64.0), "{h}: {least:?}");
        } else {
            assert_eq!(least, None, "{h}");
        }
    }
}

#[test]
fn facts_stand_in_the_middle_and_only_the_genre_gives() {
    let widths = [26.0, 32.0, 140.0, 50.0, 44.0];
    let wide = place_facts(&widths, Some(2), 100.0, 700.0, SizeClass::Wide);
    let (first, last) = (wide[0], wide[4]);
    assert!((first.0 - 100.0 - (800.0 - last.0 - last.1)).abs() < 0.01);
    for room in [328.0, 288.0] {
        let tight = place_facts(&widths, Some(2), 16.0, room, SizeClass::Compact);
        assert!(tight[0].0 >= 15.9 && tight[4].0 + tight[4].1 <= 16.1 + room, "{tight:?}");
        assert!(tight.windows(2).all(|p| p[0].0 + p[0].1 <= p[1].0));
        assert_eq!(tight[1].1, 44.0, "a year is never cut");
    }
}

#[test]
fn marks_never_overlap_and_the_one_in_front_always_shows() {
    let sizes = [1, 2, 40, 3, 54];
    let mut first = 0;
    let groups: Vec<Group> = sizes
        .iter()
        .map(|&len| {
            let g = Group { name: "x".into(), first, len };
            first += len;
            g
        })
        .collect();
    let starts: Vec<f32> = groups.iter().map(|g| 3.0 * g.first as f32).collect();
    for current in 0..5 {
        let placed = place_marks(&[50.0; 5], &starts, &groups, &[current], (0.0, 300.0));
        assert!(placed.windows(2).all(|p| p[0].1 + 50.0 <= p[1].1), "{placed:?}");
        assert!(placed.iter().any(|p| p.0 == current), "{current}: {placed:?}");
        assert!(placed.iter().all(|&(i, x)| x == starts[i].min(250.0)), "each stands at its records: {placed:?}");
    }
}
