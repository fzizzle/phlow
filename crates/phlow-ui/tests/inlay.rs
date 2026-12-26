//! The album inlay without a window: columns, rows, disc gaps, which album's
//! songs show while the covers travel, scrolling, and the fade at its edges.

use crate::common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::catalogue;
use phlow_library::{AlbumId, ArtistId, AudioFormat, RawAlbum, RawArtist, RawTrack, Snapshot, TrackId};
use phlow_ui::inlay::{
    Band, InlayKey, ListScroll, QUIET, RowKey, Rows, Turn, fade_bands, faded, has_disc_break, inlay_columns, row_action,
};
use phlow_ui::{Action, SizeClass};

#[test]
fn tracks_never_disappear_below_the_fold() {
    assert_eq!(inlay_columns(15, SizeClass::Compact), vec![0..15]);
    assert_eq!(inlay_columns(5, SizeClass::Wide), vec![0..5]);
    assert_eq!(inlay_columns(15, SizeClass::Wide), vec![0..8, 8..15]);
    assert!(inlay_columns(0, SizeClass::Wide).is_empty());
}

#[test]
fn inlay_columns_splits_even_and_odd_counts() {
    assert!(inlay_columns(0, SizeClass::Compact).is_empty());
    assert_eq!(inlay_columns(1, SizeClass::Compact), vec![0..1]);
    assert_eq!(inlay_columns(6, SizeClass::Compact), vec![0..6]);
    assert_eq!(inlay_columns(1, SizeClass::Wide), vec![0..1]);
    assert_eq!(inlay_columns(6, SizeClass::Wide), vec![0..3, 3..6]);
    assert_eq!(inlay_columns(7, SizeClass::Wide), vec![0..4, 4..7]);
}

#[test]
fn a_delayed_row_cannot_play_the_new_album() {
    let s = catalogue();
    let a = &s.albums[0];
    let track = s.tracks[a.tracks[1] as usize].id;
    let row = || RowKey {
        generation: s.generation,
        album: a.id,
        track,
    };
    assert!(matches!(
        row_action(row(), &s, s.albums[1].id, None),
        Action::None
    ));
    assert!(matches!(
        row_action(row(), &s, a.id, Some(track)),
        Action::TogglePlay
    ));
    assert!(matches!(
        row_action(row(), &s, a.id, None),
        Action::PlayAlbum {
            album: 0,
            from_track: 1
        }
    ));
}

/// One album whose songs sit on the given discs.
fn on_discs(discs: &[Option<u32>]) -> Snapshot {
    let artist = RawArtist { id: ArtistId(1), name: "A".into(), sort_name: "a".into() };
    let album = RawAlbum {
        id: AlbumId(1),
        title: "Box".into(),
        artist: ArtistId(1),
        year: None,
        cover: None,
        palette: None,
    };
    let tracks = discs.iter().enumerate().map(|(i, &disc_no)| RawTrack {
        id: TrackId(i as i64 + 1),
        path: Arc::from(std::path::PathBuf::from(format!("/box/{i:02}.flac"))),
        title: format!("Song {i}").into(),
        artist: "A".into(),
        album: AlbumId(1),
        track_no: Some(i as u32 + 1),
        disc_no,
        year: None,
        original_year: None,
        genre: None,
        duration_ms: 1000,
        format: AudioFormat::Flac,
    });
    Snapshot::from_parts(tracks.collect(), vec![album], vec![artist], 1)
}

fn breaks(discs: &[Option<u32>], column_start: usize) -> Vec<usize> {
    let s = on_discs(discs);
    let tracks = &s.albums[0].tracks;
    (0..tracks.len()).filter(|&i| has_disc_break(&s, tracks, i, column_start)).collect()
}

#[test]
fn a_new_disc_opens_a_gap_except_at_the_top_of_a_column() {
    let d = Some;
    assert_eq!(breaks(&[d(1), d(1), d(2), d(2), d(3)], 0), [2, 4]);
    // The second column starts with the second disc: no gap to misalign it.
    assert_eq!(breaks(&[d(1), d(1), d(1), d(2), d(2), d(2)], 3), Vec::<usize>::new());
    assert_eq!(breaks(&[d(1), d(1)], 0), Vec::<usize>::new());
}

#[test]
fn songs_without_a_disc_number_open_no_gap() {
    assert_eq!(breaks(&[None, None, None], 0), Vec::<usize>::new());
    // Half-tagged albums: an untagged song, which the library puts last, says
    // nothing about a new disc.
    assert_eq!(breaks(&[Some(1), Some(1), None], 0), Vec::<usize>::new());
    assert_eq!(breaks(&[Some(1), Some(2), None], 0), [1]);
}

#[test]
fn out_of_range_songs_have_no_gap() {
    let s = on_discs(&[Some(1), Some(2)]);
    assert!(!has_disc_break(&s, &s.albums[0].tracks, 2, 0));
    assert!(!has_disc_break(&s, &s.albums[0].tracks, 99, 0));
}

#[test]
fn rows_sit_in_one_centred_column_or_two_across_the_reading_width() {
    let none = |_: usize, _: usize| false;
    let one = Rows::new(15, 560., 48., SizeClass::Compact, none);
    let r = one.rect(14).unwrap();
    assert_eq!((r.x, r.y, r.w, r.h), (28., 14. * 48., 504., 48.));
    assert_eq!(one.height(), 15. * 48.);
    // A narrow window gives the column all it has.
    assert_eq!(Rows::new(3, 388., 48., SizeClass::Compact, none).rect(0).unwrap().w, 388.);

    let two = Rows::new(15, 880., 40., SizeClass::Wide, none);
    let (last_left, first_right) = (two.rect(7).unwrap(), two.rect(8).unwrap());
    assert_eq!((last_left.x, last_left.y, last_left.w), (0., 280., 416.));
    assert_eq!((first_right.x, first_right.y), (464., 0.));
    assert_eq!(two.height(), 320.);
    assert!(two.rect(15).is_none());

    let few = Rows::new(5, 880., 40., SizeClass::Wide, none);
    assert_eq!((few.rect(4).unwrap().x, few.rect(4).unwrap().w), (188., 504.));
    assert_eq!(Rows::new(0, 880., 40., SizeClass::Wide, none).height(), 0.);
}

#[test]
fn a_disc_gap_moves_the_songs_after_it_in_its_own_column() {
    // Songs 2 and 9 of fifteen start a disc.
    let rows = Rows::new(15, 880., 40., SizeClass::Wide, |i, _| i == 2 || i == 9);
    assert_eq!(rows.rect(1).unwrap().y, 40.);
    assert_eq!(rows.rect(2).unwrap().y, 88.);
    assert_eq!(rows.rect(8).unwrap().y, 0.);
    assert_eq!(rows.rect(9).unwrap().y, 48.);
    assert_eq!(rows.height(), 328.);
}

#[test]
fn only_songs_in_sight_are_visited_and_each_keeps_its_place_in_the_album() {
    let rows = Rows::new(3000, 880., 40., SizeClass::Wide, |_, _| false);
    let seen: Vec<usize> = rows.visible(400., 500.).map(|(i, _)| i).collect();
    assert_eq!(seen, [10, 11, 12, 1510, 1511, 1512]);
    assert_eq!(rows.visible(-50., 0.).count(), 0);
    let all: Vec<usize> = Rows::new(7, 880., 40., SizeClass::Wide, |_, _| false).visible(0., 999.).map(|(i, _)| i).collect();
    assert_eq!(all, [0, 1, 2, 3, 4, 5, 6]);
}

fn key(album: i64) -> Option<InlayKey> {
    Some(InlayKey { generation: 1, album: AlbumId(album), order_rev: 0 })
}

#[test]
fn songs_follow_the_covers_once_they_pause() {
    let t0 = Instant::now();
    let at = |ms: u64| t0 + Duration::from_millis(ms);
    let mut turn = Turn::default();
    assert!(turn.want(key(1), true, at(0)), "the first album shows at once, moving or not");
    assert!(turn.live());
    assert!(!turn.want(key(1), true, at(1)), "once");

    // Passing records restart the quiet time; the rows they leave are dead at once.
    assert!(!turn.want(key(2), true, at(10)));
    assert!(!turn.live());
    assert!(!turn.want(key(3), true, at(60)));
    assert_eq!(turn.next_wake(), Some(at(60) + QUIET));
    assert!(!turn.want(key(3), true, at(129)));
    assert!(turn.want(key(3), true, at(130)), "still for 70 ms, though the covers move on");
    assert!(turn.live());
    assert_eq!(turn.next_wake(), None);

    // A landing does not wait, nor does a jump.
    assert!(!turn.want(key(4), true, at(200)));
    assert!(turn.want(key(4), false, at(205)));
    assert!(turn.want(key(5), false, at(206)));

    // Coming back to what is already shown needs nothing.
    assert!(!turn.want(key(6), true, at(300)));
    assert!(!turn.want(key(5), true, at(310)));
    assert!(turn.live());
    assert_eq!(turn.next_wake(), None);
    // The library ran empty.
    assert!(turn.want(None, false, at(400)));
}

const DT: Duration = Duration::from_micros(6250);

/// Runs the list until it rests and returns every position it passed.
fn run(list: &mut ListScroll, from: Instant) -> Vec<f32> {
    let mut seen = vec![list.pos()];
    for i in 1..2000 {
        let more = list.step(from + DT * i);
        seen.push(list.pos());
        if !more {
            return seen;
        }
    }
    panic!("the list never rested");
}

#[test]
fn a_notch_glides_and_the_ends_hold() {
    let t = Instant::now();
    let mut list = ListScroll::default();
    list.extent(1000., 400.);
    assert!(list.by(84., true, t));
    let path = run(&mut list, t);
    assert_eq!(list.pos(), 84.);
    assert!(path.len() > 8, "it travels");
    assert!(path.windows(2).all(|p| p[1] >= p[0] && p[1] <= 84.), "one way, without passing the end");
    // Notches add up while it moves.
    list.by(84., true, t);
    list.by(84., true, t);
    run(&mut list, t);
    assert_eq!(list.pos(), 252.);
    list.by(9000., true, t);
    run(&mut list, t);
    assert_eq!(list.pos(), 600.);
    assert!(!list.by(84., true, t), "nothing below the last song");
    list.by(-9000., true, t);
    run(&mut list, t);
    assert_eq!(list.pos(), 0.);
}

#[test]
fn a_short_list_does_not_scroll() {
    let mut list = ListScroll::default();
    list.extent(300., 400.);
    assert!(!list.by(84., true, Instant::now()));
    assert_eq!((list.pos(), list.below()), (0., 0.));
}

#[test]
fn the_touchpad_moves_the_list_directly_and_a_flick_runs_on() {
    let t = Instant::now();
    let mut list = ListScroll::default();
    list.extent(3000., 400.);
    for i in 0..10 {
        list.drag(12., t + DT * i);
        assert_eq!(list.pos(), 12. * (i + 1) as f32, "under the finger");
    }
    list.let_go(true, t + DT * 10);
    run(&mut list, t + DT * 10);
    assert!(list.pos() > 220. && list.pos() < 900., "{}", list.pos());
    // A finger that stopped first leaves the list where it is.
    let rest = list.pos();
    list.drag(12., t);
    list.let_go(true, t + Duration::from_millis(200));
    assert_eq!(run(&mut list, t + Duration::from_millis(200)).last(), Some(&(rest + 12.)));
}

#[test]
fn a_focused_song_is_brought_fully_into_view_clear_of_the_fades() {
    let t = Instant::now();
    let mut list = ListScroll::default();
    list.extent(1000., 400.);
    list.reveal(48., 96., false, t);
    assert_eq!(list.pos(), 0., "already in sight");
    list.reveal(384., 432., false, t);
    assert_eq!(list.pos(), 432. + 28. - 400.);
    list.reveal(952., 1000., false, t);
    assert_eq!(list.pos(), 600.);
    assert_eq!(list.below(), 0.);
    list.reveal(0., 48., true, t);
    run(&mut list, t);
    assert_eq!(list.pos(), 0.);
}

#[test]
fn a_shorter_album_keeps_the_list_inside_it() {
    let mut list = ListScroll::default();
    list.extent(1000., 400.);
    list.reveal(952., 1000., false, Instant::now());
    list.extent(500., 400.);
    assert_eq!(list.pos(), 100.);
    list.extent(200., 400.);
    assert_eq!(list.pos(), 0.);
}

#[test]
fn a_view_that_grows_at_its_end_glides_there() {
    let t = Instant::now();
    let mut list = ListScroll::default();
    list.extent(1000., 400.);
    list.place(600.);
    list.settle(1000., 442., t);
    assert_eq!((list.pos(), list.below()), (600., 0.), "nothing jumps");
    // Every frame says how large it is.
    list.extent(1000., 442.);
    assert_eq!(list.pos(), 600.);
    let path = run(&mut list, t);
    assert!(path.len() > 8 && path.windows(2).all(|p| p[1] <= p[0] && p[0] - p[1] < 12.), "{path:?}");
    assert_eq!(list.pos(), 558.);
    // Fingers that come down on the way go on from there.
    list.settle(1000., 500., t);
    list.drag(-3., t);
    assert_eq!(list.pos(), 555.);
    list.let_go(false, t);
    run(&mut list, t);
    assert_eq!(list.pos(), 500.);
    // Away from the end there is nothing to do.
    list.place(100.);
    list.settle(1000., 520., t);
    assert!(!list.is_moving() && list.pos() == 100.);
}

#[test]
fn a_glide_goes_on_in_another_measure() {
    let t = Instant::now();
    let mut list = ListScroll::default();
    list.extent(6000., 400.);
    list.by(840., true, t);
    list.step(t + DT);
    let pos = list.exact();
    assert!(pos > 0. && pos < 840.);
    list.extent(3000., 400.);
    list.carry(pos / 2., 420.);
    assert_eq!((list.exact(), list.target()), (pos / 2., 420.));
    run(&mut list, t + DT);
    assert_eq!(list.pos(), 420.);
    list.carry(-4., 9000.);
    assert_eq!((list.exact(), list.target()), (0., 2600.));
}

#[test]
fn the_fade_covers_a_row_once_and_falls_to_nothing_at_the_edge() {
    // A list from 100 to 500 that fades over its last 28, two pixels at a time.
    let bands = |top: f32, bottom: f32| fade_bands((top, bottom), (100., 500.), (0., 28.), 1.0);
    assert_eq!(bands(200., 240.), [Band { top: 200, bottom: 240, alpha: 1.0 }]);
    let row = bands(460., 508.);
    assert_eq!(row[0], Band { top: 460, bottom: 472, alpha: 1.0 });
    assert_eq!(row.len(), 15);
    assert!(row.windows(2).all(|b| b[0].bottom == b[1].top && b[0].alpha > b[1].alpha), "{row:?}");
    let last = row[row.len() - 1];
    assert_eq!(last.bottom, 500);
    assert!(last.alpha < 0.05);
    // At the end of the list nothing fades, and the top fades the same way.
    let still = fade_bands((460., 500.), (100., 500.), (0., 0.), 1.0);
    assert_eq!(still, [Band { top: 460, bottom: 500, alpha: 1.0 }]);
    let top = fade_bands((90., 130.), (100., 500.), (12., 0.), 1.0);
    assert_eq!((top[0].top, top.len()), (100, 7));
    assert!(top[0].alpha < top[1].alpha);
    assert!(bands(500., 540.).is_empty());
}

/// GPUI rounds a mask outward to device pixels. Two bands that share an edge
/// must still not paint the same pixels, wherever the list has scrolled to.
#[test]
fn no_pixel_of_a_fading_row_is_painted_twice() {
    for scale in [1.0_f32, 1.25, 1.5, 1.75, 2.0] {
        for i in 0..400 {
            let top = 440.0 + i as f32 * 0.17;
            let bands = fade_bands((top, top + 48.0), (97.3, 501.7), (12., 28.), scale);
            let covered: Vec<(i32, i32)> = bands
                .iter()
                .map(|b| b.mask(scale))
                .map(|(from, to)| ((from * scale).floor() as i32, (to * scale).ceil() as i32))
                .collect();
            for (band, rows) in bands.iter().zip(&covered) {
                assert_eq!(*rows, (band.top, band.bottom), "{top} at {scale}");
            }
            assert!(covered.windows(2).all(|c| c[0].1 == c[1].0), "{covered:?} at {scale}");
        }
    }
}

/// A long list is crossed in a moment, and not by drawing all of it on the way.
#[test]
fn a_long_way_is_jumped_until_the_last_stretch() {
    let t = Instant::now();
    let mut s = ListScroll::default();
    s.extent(100_000.0, 800.0);
    assert!(s.go(90_000.0, true, t));
    assert_eq!(s.pos(), 90_000.0 - 1600.0, "two views short of it");
    assert!(s.is_moving());
    assert!(s.go(0.0, true, t));
    assert_eq!(s.pos(), 1600.0);
    // A short way is glided as it is.
    s.place(5000.0);
    assert!(!s.is_moving());
    assert!(s.go(5600.0, true, t));
    assert_eq!(s.pos(), 5000.0);
    // Without motion it is there at once, and never outside the list.
    assert!(s.go(200_000.0, false, t));
    assert_eq!((s.pos(), s.is_moving()), (99_200.0, false));
    s.place(-50.0);
    assert_eq!(s.pos(), 0.0);
}

/// Rows that come or go above keep the rest where they are, also on the way.
#[test]
fn rows_added_above_shift_the_list_along() {
    let t = Instant::now();
    let mut s = ListScroll::default();
    s.extent(10_000.0, 800.0);
    s.place(2000.0);
    s.go(2400.0, true, t);
    s.extent(10_064.0, 800.0);
    s.shift(64.0);
    assert_eq!(s.pos(), 2064.0);
    for i in 1..400 {
        s.step(t + Duration::from_millis(6 * i));
    }
    assert_eq!((s.pos(), s.is_moving()), (2464.0, false));
}

/// 100,000 songs are three million pixels: a glide there moves as evenly as at
/// the top, and ends.
#[test]
fn a_glide_three_million_pixels_down_is_exact() {
    let far = 3_000_000.0;
    let path = |from: f64| {
        let t = Instant::now();
        let mut s = ListScroll::default();
        s.extent(3_200_000.0, 800.0);
        s.place(from);
        s.by(84.0, true, t);
        let mut steps = Vec::new();
        for i in 1..400u64 {
            let before = s.exact();
            let more = s.step(t + Duration::from_micros(6250 * i));
            steps.push(s.exact() - before);
            if !more {
                break;
            }
        }
        assert_eq!((s.exact(), s.is_moving()), (from + 84.0, false));
        steps
    };
    let (near, deep) = (path(0.0), path(far));
    assert_eq!(near.len(), deep.len());
    assert!(near.iter().zip(&deep).all(|(a, b)| (a - b).abs() < 1e-3), "{near:?} {deep:?}");
}

/// Rows come and go above those in view, and the first one that is still there
/// stays where it is.
#[test]
fn other_rows_leave_the_first_one_in_view_in_its_place() {
    let mut s = ListScroll::default();
    s.extent(1000.0, 100.0);
    s.place(405.0);
    // Row 40 went away, and three came in above row 41.
    s.swap_rows(40..51, |i| (i != 40).then_some(i + 2), 10.0, 1020.0);
    assert_eq!((s.exact(), s.below()), (425.0, 495.0));
    // None of them is left: the place stays, inside of what there is.
    s.swap_rows(42..53, |_| None, 10.0, 300.0);
    assert_eq!((s.exact(), s.below()), (200.0, 0.0));
    // Many come in above a short list: there is room for them on the way.
    s.swap_rows(20..30, |i| Some(i + 70), 10.0, 1000.0);
    assert_eq!(s.exact(), 900.0);
    s.reset();
    s.swap_rows(0..10, |i| Some(i + 5), 10.0, 1050.0);
    assert_eq!(s.exact(), 0.0, "at its top it stays at its top");
}

/// A sign is painted whole, at the alpha that the fades leave its middle.
#[test]
fn a_sign_fades_at_both_ends() {
    let (view, fades) = ((100.0, 200.0), (12.0, 20.0));
    let at = |y: f32| faded(y, view, fades);
    assert_eq!([at(99.0), at(100.0), at(106.0), at(112.0), at(150.0)], [0.0, 0.0, 0.5, 1.0, 1.0]);
    assert_eq!([at(180.0), at(190.0), at(200.0), at(201.0)], [1.0, 0.5, 0.0, 0.0]);
    assert_eq!(faded(101.0, view, (0.0, 0.0)), 1.0, "no fade at rest");
}
