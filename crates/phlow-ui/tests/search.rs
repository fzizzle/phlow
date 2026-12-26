use crate::common;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use phlow_library::engine::{EngineHooks, TestGate, spawn_with_hooks};
use phlow_library::{
    AlbumId, ArtistId, AudioFormat, LibraryCmd, LibraryConfig, LibraryEvent, Order, RawAlbum,
    RawArtist, RawTrack, SearchHits, SearchStamp, Snapshot, TrackId, matching_album_order,
    search as library_search,
};
use phlow_ui::search::{
    EscapeOutcome, Hit, MAX_TRACK_HITS, NO_MATCH_ROW_HEIGHT, RESULTS_MAX_HEIGHT, RESULTS_PADDING,
    RESULTS_PLAYER_CLEARANCE, RESULTS_TOP_OFFSET, SearchMotion, SearchSession, accept, activate,
    field_between, field_bounds, field_parts, field_rect, flatten, highlight_range, is_outside_click,
    results_bounds, results_drop, results_list,
};
use phlow_ui::{Action, Browse, Focus, Key, ScopeOrigin, View, frame};

use common::{snapshot_with_generation, snapshot_with_prepended_album};

fn query_snapshot(s: &Snapshot, query: &str) -> (SearchHits, Arc<Order>) {
    let hits = library_search(s, query, MAX_TRACK_HITS);
    let order = Arc::new(Order::from_rows(matching_album_order(s, query), s));
    (hits, order)
}

#[test]
fn stale_rows_are_never_actionable() {
    let a = SearchStamp {
        query: 3,
        snapshot: 9,
    };
    assert!(accept(true, a, a));
    assert!(!accept(false, a, a));
    assert!(!accept(true, a, SearchStamp { query: 2, ..a }));
    assert!(!accept(true, a, SearchStamp { snapshot: 8, ..a }));
}

#[test]
fn the_field_grows_left_and_the_panel_shares_its_edges() {
    for (w, left, width) in [(420., 16., 294.), (840., 16., 714.), (1600., 1088., 380.)] {
        let f = frame(w, 1000.);
        let (x, closed) = field_bounds(&f, false);
        assert_eq!(field_bounds(&f, true), (left, width));
        assert_eq!(x + closed, left + width);
    }
}

#[test]
fn popup_limits_are_independent_of_the_filtered_order() {
    let h = SearchHits {
        albums: (0..20).collect(),
        artists: (0..8).collect(),
        tracks: (0..9).collect(),
        best: None,
    };
    let v = flatten(&h);
    assert_eq!(v.len(), 16);
    assert!(matches!(v[5], Hit::Artist(0)));
    assert!(matches!(v[8], Hit::Track(0)));
}

#[test]
fn album_hit_brings_album_to_front_unscoped() {
    let s = common::built();
    let mut b = Browse::new(&s);
    b.set_view(
        View::Albums {
            scope: Some(s.artists[0].id),
        },
        &s,
    );
    assert!(matches!(
        activate(Hit::Album(2), &s, &mut b),
        Action::ShowAlbum(2)
    ));
    assert!(matches!(b.view(), View::Albums { scope: None }));
    assert_eq!(b.front(&s), Some(2));
    assert!(!b.has_search_order());
}

#[test]
fn artist_hit_opens_artists_scoped_order() {
    let s = common::catalogue();
    let mut b = Browse::new(&s);
    let artist_idx = 0u32;
    let artist_id = s.artists[artist_idx as usize].id;
    let act = activate(Hit::Artist(artist_idx), &s, &mut b);
    assert_eq!(
        act,
        Action::SetView(View::Albums {
            scope: Some(artist_id)
        })
    );
    assert_eq!(
        b.view(),
        &View::Albums {
            scope: Some(artist_id)
        }
    );
    assert_eq!(b.scope_origin, ScopeOrigin::Albums);
    assert!(!b.has_search_order());
}

#[test]
fn song_hit_plays_its_album_from_it() {
    let s = common::built();
    let t = s.albums[1].tracks[1];
    let mut b = Browse::new(&s);
    assert!(matches!(
        activate(Hit::Track(t), &s, &mut b),
        Action::PlayAlbum {
            album: 1,
            from_track: 1
        }
    ));
    assert_eq!(b.view(), &View::Albums { scope: None });
    assert_eq!(b.front(&s), Some(1));
}

#[test]
fn results_panel_bounds_and_outside_click_geometry() {
    for (w, h) in [(420.0, 880.0), (840.0, 1400.0), (1600.0, 1000.0)] {
        let f = frame(w, h);
        let (left, width) = field_bounds(&f, true);
        let field = field_rect(&f, true);
        assert_eq!((field.x, field.w, field.y), (left, width, f.header_top()));

        let panel_full = results_bounds(&f, 16);
        assert_eq!(panel_full.x, left);
        assert_eq!(panel_full.w, width);
        assert_eq!(panel_full.y, f.header_top() + RESULTS_TOP_OFFSET);
        let max_h = RESULTS_MAX_HEIGHT.min((f.player_top - RESULTS_PLAYER_CLEARANCE).max(0.0));
        assert!(panel_full.h <= max_h + 0.01);

        let panel_none = results_bounds(&f, 0);
        assert_eq!(
            panel_none.h,
            (NO_MATCH_ROW_HEIGHT + 2.0 * RESULTS_PADDING).min(max_h)
        );

        // Inside field or results panel is not an outside click.
        assert!(!is_outside_click(
            &f,
            true,
            true,
            5,
            field.x + 10.0,
            field.y + 10.0
        ));
        assert!(!is_outside_click(
            &f,
            true,
            true,
            5,
            panel_full.x + 10.0,
            panel_full.y + 10.0
        ));
        // Over a covered sleeve outside both is an outside click.
        assert!(is_outside_click(&f, true, true, 5, 4.0, f.art_top + 40.0));
        // Closed search never reports outside click.
        assert!(!is_outside_click(
            &f,
            false,
            false,
            0,
            4.0,
            f.art_top + 40.0
        ));
    }
}

#[test]
fn search_motion_follows_opus_choreography_and_reduced_motion() {
    let t0 = Instant::now();

    let mut anim = SearchMotion::closed(t0);
    anim.set_open(true, t0, false);

    let s0 = anim.sample(t0);
    assert_eq!(s0.width_t, 0.0);
    assert_eq!(s0.input_opacity, 0.0);
    assert_eq!(s0.close_opacity, 0.0);
    assert!(s0.active);

    let s150 = anim.sample(t0 + Duration::from_millis(150));
    assert!(
        s150.width_t > 0.65 && s150.width_t < 1.0,
        "fast-out width: {}",
        s150.width_t
    );
    assert_eq!(s150.input_opacity, 0.0);
    assert_eq!(s150.close_opacity, 0.0);
    // What the field grows over is gone by then, and comes back as fast.
    assert_eq!(s0.group_opacity, 1.0);
    assert!((s150.group_opacity - 0.25).abs() < 0.01);

    let s270 = anim.sample(t0 + Duration::from_millis(270));
    assert!(s270.input_opacity > 0.45 && s270.input_opacity < 0.55);
    assert!(s270.close_opacity > 0.3 && s270.close_opacity < 0.4);
    assert!(s270.close_scale > 0.8 && s270.close_scale < 1.0);

    let s500 = anim.sample(t0 + Duration::from_millis(500));
    assert_eq!(s500.width_t, 1.0);
    assert_eq!(s500.input_opacity, 1.0);
    assert_eq!(s500.close_opacity, 1.0);
    assert_eq!(s500.close_scale, 1.0);
    assert!(!s500.active);

    let t1 = t0 + Duration::from_secs(1);
    anim.set_open(false, t1, false);
    let e30 = anim.sample(t1 + Duration::from_millis(30));
    assert_eq!(e30.width_t, 1.0);
    assert!(e30.input_opacity < 0.8 && e30.input_opacity > 0.7);
    let e120 = anim.sample(t1 + Duration::from_millis(120));
    assert_eq!(e120.input_opacity, 0.0);
    assert_eq!(e120.close_opacity, 0.0);
    assert!(e120.width_t < 1.0 && e120.width_t > 0.0);
    let e480 = anim.sample(t1 + Duration::from_millis(480));
    assert_eq!(e480.width_t, 0.0);
    assert!(!e480.active);
    assert!((e30.group_opacity - 0.15).abs() < 0.001);
    assert_eq!(e480.group_opacity, 1.0);

    anim.set_open(true, t1, true);
    let rm = anim.sample(t1);
    assert_eq!(rm.width_t, 1.0);
    assert_eq!(rm.input_opacity, 1.0);
    assert_eq!(rm.close_opacity, 1.0);
    assert_eq!(rm.close_scale, 1.0);
    assert!(!rm.active);
}

#[test]
fn the_field_holds_its_parts_at_every_width() {
    for (w, h) in [(420.0, 880.0), (840.0, 1400.0), (1600.0, 1000.0)] {
        let f = frame(w, h);
        assert_eq!(field_between(&f, 0.0), field_rect(&f, false));
        assert_eq!(field_between(&f, 1.0), field_rect(&f, true));
        // Closed, the sign is where the button has it; it goes left with the edge.
        let button = phlow_ui::header::header_layout(&f, false).controls.iter().find(|c| c.0.id() == "header-search").unwrap().1;
        assert_eq!(field_parts(&f, field_rect(&f, false)).glyph, button);
        for t in [0.0, 0.1, 0.7, 1.0] {
            let rect = field_between(&f, t);
            assert_eq!(rect.x + rect.w, field_rect(&f, true).x + field_rect(&f, true).w);
            let p = field_parts(&f, rect);
            assert_eq!((p.glyph.x, p.close.x + p.close.w), (rect.x + 3.0, rect.x + rect.w - 3.0));
            assert!(p.text.w >= 0.0);
        }
        let p = field_parts(&f, field_rect(&f, true));
        assert_eq!((p.text.x, p.text.x + p.text.w), (p.glyph.x + p.glyph.w + 4.0, p.close.x - 2.0));
        assert!(p.text.w > 190.0);

        let panel = results_bounds(&f, 4);
        let list = results_list(panel);
        assert_eq!((list.x, list.y, list.w, list.h), (panel.x + 6.0, panel.y + 6.0, panel.w - 12.0, 4.0 * 48.0));
    }
}

#[test]
fn the_results_drop_into_place() {
    assert_eq!(results_drop(Duration::ZERO), (0.0, -6.0));
    let (alpha, dy) = results_drop(Duration::from_millis(80));
    assert!(alpha > 0.5 && alpha < 1.0 && dy > -3.0 && dy < 0.0);
    assert_eq!(results_drop(Duration::from_millis(260)), (1.0, 0.0));
}

#[test]
fn session_rejects_stale_results_and_keeps_pending_panel_visible_but_inert() {
    let s1 = common::catalogue();
    let f = frame(1600.0, 1000.0);
    let mut b = Browse::new(&s1);
    let mut session = SearchSession::new(s1.generation);

    assert!(session.open(&mut b, &s1));
    assert_eq!(b.focus, Focus::Input);
    assert!(!session.show_results_panel());
    assert!(!session.is_no_match());

    // Query 1: "blue" — before first delivery, panel is not prematurely "No matches".
    let cmd1 = session
        .set_query("blue".into(), &mut b, &s1)
        .expect("non-empty query emits LibraryCmd::Search");
    let stamp1 = match cmd1 {
        LibraryCmd::Search { stamp, query } => {
            assert_eq!(query, "blue");
            assert_eq!(stamp.snapshot, s1.generation);
            stamp
        }
        other => panic!("unexpected cmd: {other:?}"),
    };
    assert!(!session.is_no_match());
    let (hits1, order1) = query_snapshot(&s1, "blue");

    // Query 2 arrives before Query 1 finishes.
    let cmd2 = session
        .set_query("coral".into(), &mut b, &s1)
        .expect("second query emits LibraryCmd::Search");
    let stamp2 = match cmd2 {
        LibraryCmd::Search { stamp, .. } => stamp,
        other => panic!("unexpected cmd: {other:?}"),
    };
    assert!(stamp2.query > stamp1.query);
    assert_eq!(session.active_hit(), None);

    // Query 2 delivers first; the covers are in the worker's own Arc<Order>, not a copy.
    let (hits2, order2) = query_snapshot(&s1, "coral");
    assert!(session.apply_results(stamp2, &hits2, Arc::clone(&order2), &mut b, &s1));
    assert!(b.has_search_order());
    assert!(Arc::ptr_eq(&b.order(&s1), &order2));
    let expected_hit = session.active_hit().expect("coral hit active");
    assert!(matches!(expected_hit, Hit::Album(2)));
    assert!(session.show_results_panel());
    assert_eq!(b.focus, Focus::Input);

    // Old worker (Query 1) released AFTER Query 2 was delivered: rejected, cannot retract Query 2!
    assert!(!session.apply_results(stamp1, &hits1, Arc::clone(&order1), &mut b, &s1));
    assert_eq!(session.active_hit(), Some(expected_hit));

    // Edit to new query -> panel and last rows stay visible but INERT while query is pending!
    let prev_hits = session.hits().to_vec();
    let cmd3 = session.set_query("amber".into(), &mut b, &s1).unwrap();
    let stamp3 = match cmd3 {
        LibraryCmd::Search { stamp, .. } => stamp,
        _ => unreachable!(),
    };
    assert!(!session.has_results());
    assert!(session.show_results_panel());
    assert_eq!(session.hits(), prev_hits.as_slice());
    assert!(!session.is_no_match());
    assert_eq!(session.active_hit(), None);
    assert_eq!(session.step_selection(1), None);
    assert_eq!(session.activate_selected(&mut b, &s1), Action::None);
    assert_eq!(session.activate_index(0, &mut b, &s1), Action::None);
    // Click inside the pending panel is NOT an outside click.
    let pending_panel = results_bounds(&f, session.hits().len());
    assert!(!is_outside_click(
        &f,
        session.is_open(),
        session.show_results_panel(),
        session.hits().len(),
        pending_panel.x + 12.0,
        pending_panel.y + 12.0,
    ));

    // Fresh empty results show "No matches". An edit or a rescan then keeps the panel,
    // blank and inert, until its own results arrive.
    let cmd_nomatch = session.set_query("zzzzzz".into(), &mut b, &s1).unwrap();
    let stamp_nomatch = match cmd_nomatch {
        LibraryCmd::Search { stamp, .. } => stamp,
        _ => unreachable!(),
    };
    let (hits_nm, order_nm) = query_snapshot(&s1, "zzzzzz");
    assert!(session.apply_results(stamp_nomatch, &hits_nm, order_nm, &mut b, &s1));
    assert!(session.is_no_match());
    assert!(session.show_results_panel());
    for query in ["zzzzzzy", "zzzzzzyx"] {
        let _ = session.set_query(query.into(), &mut b, &s1).unwrap();
        assert_blank_panel(&mut session, &mut b, &s1, &f);
    }
    let rescan = snapshot_with_generation(&s1, 7);
    let cmd = session.on_snapshot(&s1, &rescan, &mut b).unwrap();
    assert_blank_panel(&mut session, &mut b, &rescan, &f);
    let LibraryCmd::Search { stamp, .. } = cmd else {
        unreachable!()
    };
    let (hits_nm, order_nm) = query_snapshot(&rescan, "zzzzzzyx");
    assert!(session.apply_results(stamp, &hits_nm, order_nm, &mut b, &rescan));
    assert!(session.is_no_match() && session.show_results_panel());

    // Clear query -> clears hits, hides panel, bumps stamp, rejects Query 3 arriving after clear.
    assert!(session.set_query(String::new(), &mut b, &s1).is_none());
    assert!(!session.show_results_panel());
    assert!(session.hits().is_empty());
    // The first query after a blank one has no panel to keep.
    let _ = session.set_query("z".into(), &mut b, &s1).unwrap();
    assert!(!session.show_results_panel());
    assert!(session.set_query(String::new(), &mut b, &s1).is_none());
    let (hits3, order3) = query_snapshot(&s1, "amber");
    assert!(!session.apply_results(stamp3, &hits3, order3, &mut b, &s1));
    assert!(session.hits().is_empty());

    // Issue Query 4 then close search -> rejects Query 4 arriving after close.
    let cmd4 = session.set_query("echo".into(), &mut b, &s1).unwrap();
    let stamp4 = match cmd4 {
        LibraryCmd::Search { stamp, .. } => stamp,
        _ => unreachable!(),
    };
    assert!(session.cancel(&mut b, &s1));
    let (hits4, order4) = query_snapshot(&s1, "echo");
    assert!(!session.apply_results(stamp4, &hits4, order4, &mut b, &s1));
    assert!(!session.is_open());

    // Snapshot change reissues open query and rejects old snapshot's results.
    assert!(session.open(&mut b, &s1));
    let cmd5 = session.set_query("fjord".into(), &mut b, &s1).unwrap();
    let stamp5 = match cmd5 {
        LibraryCmd::Search { stamp, .. } => stamp,
        _ => unreachable!(),
    };
    let s2 = snapshot_with_generation(&s1, 2);
    let reissue = session
        .on_snapshot(&s1, &s2, &mut b)
        .expect("open non-empty query reissues on new snapshot");
    let stamp6 = match reissue {
        LibraryCmd::Search { stamp, query } => {
            assert_eq!(query, "fjord");
            assert_eq!(stamp.snapshot, 2);
            stamp
        }
        _ => unreachable!(),
    };
    let (hits5, order5) = query_snapshot(&s1, "fjord");
    assert!(!session.apply_results(stamp5, &hits5, order5, &mut b, &s2));
    let (hits6, order6) = query_snapshot(&s2, "fjord");
    assert!(session.apply_results(stamp6, &hits6, order6, &mut b, &s2));
    assert!(session.active_hit().is_some());
}

/// The panel of a pending query that has no rows to keep.
fn assert_blank_panel(session: &mut SearchSession, b: &mut Browse, s: &Snapshot, f: &phlow_ui::Frame) {
    assert!(session.show_results_panel());
    assert!(!session.is_no_match());
    assert!(session.hits().is_empty());
    assert_eq!(session.activate_index(0, b, s), Action::None);
    let panel = results_bounds(f, 0);
    assert!(!is_outside_click(f, session.is_open(), session.show_results_panel(), 0, panel.x + 12.0, panel.y + 12.0));
}

/// The selected item goes while rows arrive above it: the selection moves to the
/// item that was next to it, not to whatever now has its row.
#[test]
fn a_removed_selection_moves_to_its_nearest_surviving_neighbour() {
    let library = |titles: &[(i64, &str)], generation| {
        let albums = titles.iter().map(|&(id, title)| RawAlbum {
            id: AlbumId(id),
            title: Arc::from(title),
            artist: ArtistId(1),
            year: None,
            cover: None,
            palette: None,
        });
        let tracks = titles.iter().map(|&(id, _)| RawTrack {
            id: TrackId(id),
            path: Arc::from(PathBuf::from(format!("/n/{id}.flac"))),
            title: Arc::from("Song"),
            artist: Arc::from("Someone"),
            album: AlbumId(id),
            track_no: Some(1),
            disc_no: None,
            year: None,
            original_year: None,
            genre: None,
            duration_ms: 120_000,
            format: AudioFormat::Flac,
        });
        let artist = RawArtist { id: ArtistId(1), name: Arc::from("Someone"), sort_name: Arc::from("Someone") };
        Snapshot::from_parts(tracks.collect(), albums.collect(), vec![artist], generation)
    };
    let old = library(&[(1, "Nova D"), (2, "Nova E"), (3, "Nova F"), (4, "Nova G")], 1);
    let new = [(10, "Nova A"), (11, "Nova B")];
    for (left, want) in [
        (vec![(1, "Nova D"), (2, "Nova E"), (4, "Nova G")], Some(4)), // the one below first
        (vec![(1, "Nova D"), (2, "Nova E")], Some(2)),
        (vec![], None),
    ] {
        let mut b = Browse::new(&old);
        let mut session = SearchSession::new(old.generation);
        session.open(&mut b, &old);
        let deliver = |session: &mut SearchSession, cmd, b: &mut Browse, s: &Snapshot| {
            let LibraryCmd::Search { stamp, query } = cmd else {
                unreachable!()
            };
            let (hits, order) = query_snapshot(s, &query);
            assert!(session.apply_results(stamp, &hits, order, b, s));
        };
        let cmd = session.set_query("nova".into(), &mut b, &old).unwrap();
        deliver(&mut session, cmd, &mut b, &old);
        assert_eq!(session.step_selection(2), Some(2));
        assert!(matches!(session.active_hit(), Some(Hit::Album(a)) if old.albums[a as usize].id == AlbumId(3)));

        // Two rescans in a row: the second comes before the first has results.
        let rows: Vec<_> = new.iter().copied().chain(left).collect();
        let (s2, s3) = (library(&rows, 2), library(&rows, 3));
        let _ = session.on_snapshot(&old, &s2, &mut b).unwrap();
        let cmd = session.on_snapshot(&s2, &s3, &mut b).unwrap();
        deliver(&mut session, cmd, &mut b, &s3);
        let Some(Hit::Album(album)) = session.active_hit() else {
            panic!("an album is selected")
        };
        match want {
            Some(id) => assert_eq!(s3.albums[album as usize].id, AlbumId(id)),
            None => assert_eq!(session.selected(), Some(0), "no neighbour is left"),
        }
    }
}

#[test]
fn rescan_preserves_selected_album_artist_and_track_id_and_falls_back_when_removed() {
    // Build a snapshot where query "nova" matches 2 albums, 2 artists, and 2 tracks.
    let base_artists = vec![
        RawArtist {
            id: ArtistId(10),
            name: Arc::from("Nova One"),
            sort_name: Arc::from("Nova One"),
        },
        RawArtist {
            id: ArtistId(20),
            name: Arc::from("Nova Two"),
            sort_name: Arc::from("Nova Two"),
        },
    ];
    let base_albums = vec![
        RawAlbum {
            id: AlbumId(100),
            title: Arc::from("Nova Dawn"),
            artist: ArtistId(10),
            year: Some(2020),
            cover: None,
            palette: None,
        },
        RawAlbum {
            id: AlbumId(200),
            title: Arc::from("Nova Dusk"),
            artist: ArtistId(20),
            year: Some(2021),
            cover: None,
            palette: None,
        },
    ];
    let base_tracks = vec![
        RawTrack {
            id: TrackId(1000),
            path: Arc::from(PathBuf::from("/n/1.flac")),
            title: Arc::from("Nova Alpha"),
            artist: Arc::from("Nova One"),
            album: AlbumId(100),
            track_no: Some(1),
            disc_no: None,
            year: Some(2020),
            original_year: Some(2020),
            genre: None,
            duration_ms: 120_000,
            format: AudioFormat::Flac,
        },
        RawTrack {
            id: TrackId(2000),
            path: Arc::from(PathBuf::from("/n/2.flac")),
            title: Arc::from("Nova Beta"),
            artist: Arc::from("Nova Two"),
            album: AlbumId(200),
            track_no: Some(1),
            disc_no: None,
            year: Some(2021),
            original_year: Some(2021),
            genre: None,
            duration_ms: 120_000,
            format: AudioFormat::Flac,
        },
    ];
    let s1 = Snapshot::from_parts(
        base_tracks.clone(),
        base_albums.clone(),
        base_artists.clone(),
        1,
    );

    // Rescan s2 prepends a new matching artist, album, and track, shifting every row down.
    let mut artists2 = base_artists.clone();
    artists2.push(RawArtist {
        id: ArtistId(5),
        name: Arc::from("Nova Aardvark"),
        sort_name: Arc::from("Nova Aardvark"),
    });
    let mut albums2 = base_albums.clone();
    albums2.push(RawAlbum {
        id: AlbumId(50),
        title: Arc::from("Nova Aardvark"),
        artist: ArtistId(5),
        year: Some(2019),
        cover: None,
        palette: None,
    });
    let mut tracks2 = base_tracks.clone();
    tracks2.push(RawTrack {
        id: TrackId(500),
        path: Arc::from(PathBuf::from("/n/0.flac")),
        title: Arc::from("Nova Aardvark Song"),
        artist: Arc::from("Nova Aardvark"),
        album: AlbumId(50),
        track_no: Some(1),
        disc_no: None,
        year: Some(2019),
        original_year: Some(2019),
        genre: None,
        duration_ms: 120_000,
        format: AudioFormat::Flac,
    });
    let s2 = Snapshot::from_parts(tracks2, albums2, artists2, 2);

    let mut b = Browse::new(&s1);
    let mut session = SearchSession::new(s1.generation);
    assert!(session.open(&mut b, &s1));

    let apply = |session: &mut SearchSession, cmd: LibraryCmd, b: &mut Browse, s: &Snapshot| {
        let (stamp, query) = match cmd {
            LibraryCmd::Search { stamp, query } => (stamp, query),
            _ => unreachable!(),
        };
        let (hits, order) = query_snapshot(s, &query);
        assert!(session.apply_results(stamp, &hits, order, b, s));
    };

    // Helper: select a specific row on s1, rescan to s2, and check active_hit.
    let cmd = session.set_query("nova".into(), &mut b, &s1).unwrap();
    apply(&mut session, cmd, &mut b, &s1);
    // s1 flattened hits: [Album(Nova Dawn), Album(Nova Dusk), Artist(Nova One), Artist(Nova Two), Track(Nova Alpha), Track(Nova Beta)]
    assert_eq!(session.hits().len(), 6);

    // 1. Album kind: select row 1 (AlbumId(200) "Nova Dusk"), rescan s1 -> s2 -> stays on AlbumId(200) at new row 2!
    assert_eq!(session.step_selection(1), Some(1));
    assert!(matches!(
        session.active_hit(),
        Some(Hit::Album(a)) if s1.albums[a as usize].id == AlbumId(200)
    ));
    let reissue = session.on_snapshot(&s1, &s2, &mut b).unwrap();
    apply(&mut session, reissue, &mut b, &s2);
    assert_eq!(session.selected(), Some(2));
    assert!(matches!(
        session.active_hit(),
        Some(Hit::Album(a)) if s2.albums[a as usize].id == AlbumId(200)
    ));

    // Rescan back s2 -> s1 while Artist(Nova Two) (row 5 in s2) is selected -> stays on ArtistId(20) at row 3 in s1!
    assert_eq!(session.step_selection(3), Some(5));
    assert!(matches!(
        session.active_hit(),
        Some(Hit::Artist(ar)) if s2.artists[ar as usize].id == ArtistId(20)
    ));
    let s3 = snapshot_with_generation(&s1, 3);
    let reissue = session.on_snapshot(&s2, &s3, &mut b).unwrap();
    apply(&mut session, reissue, &mut b, &s3);
    assert_eq!(session.selected(), Some(3));
    assert!(matches!(
        session.active_hit(),
        Some(Hit::Artist(ar)) if s3.artists[ar as usize].id == ArtistId(20)
    ));

    // 3. Track kind: select Track(Nova Beta) (row 5 in s3), rescan s3 -> s4 (like s2) -> stays on TrackId(2000) at row 8!
    assert_eq!(session.step_selection(2), Some(5));
    assert!(matches!(
        session.active_hit(),
        Some(Hit::Track(t)) if s3.tracks[t as usize].id == TrackId(2000)
    ));
    let s4 = snapshot_with_generation(&s2, 4);
    let reissue = session.on_snapshot(&s3, &s4, &mut b).unwrap();
    apply(&mut session, reissue, &mut b, &s4);
    assert_eq!(session.selected(), Some(8));
    assert!(matches!(
        session.active_hit(),
        Some(Hit::Track(t)) if s4.tracks[t as usize].id == TrackId(2000)
    ));

    // 4. Item gone on rescan: remove ArtistId(20) / AlbumId(200) / TrackId(2000) so only 3 hits remain.
    // The song above it, TrackId(1000), is the nearest one left.
    let s5 = Snapshot::from_parts(
        vec![base_tracks[0].clone()],
        vec![base_albums[0].clone()],
        vec![base_artists[0].clone()],
        5,
    );
    let reissue = session.on_snapshot(&s4, &s5, &mut b).unwrap();
    apply(&mut session, reissue, &mut b, &s5);
    assert_eq!(session.hits().len(), 3);
    assert_eq!(session.selected(), Some(2));

    // 5. Only an edit resets selection back to 0.
    let edit_cmd = session.set_query("nov".into(), &mut b, &s5).unwrap();
    apply(&mut session, edit_cmd, &mut b, &s5);
    assert_eq!(session.selected(), Some(0));
}

#[test]
fn cancellation_from_scoped_album_restores_scope_and_rebases_origin_by_id() {
    let s1 = common::catalogue();
    let artist_a = s1.artists[0].id; // Artist A owns Blue (11) and Glass (16)
    let mut b = Browse::new(&s1);
    b.open_artist(artist_a, ScopeOrigin::Directory, &s1);
    b.key(Key::Right, &s1); // focus Glass (slot 1 in Artist A's order)
    b.set_front(1, &s1);
    assert_eq!(b.album_id, Some(AlbumId(16)));
    assert_eq!(
        b.view(),
        &View::Albums {
            scope: Some(artist_a)
        }
    );

    let mut session = SearchSession::new(s1.generation);
    assert!(session.open(&mut b, &s1));

    // Typing filters Albums (temporary search order replaces scoped view while searching).
    let cmd = session.set_query("coral".into(), &mut b, &s1).unwrap();
    let stamp = match cmd {
        LibraryCmd::Search { stamp, .. } => stamp,
        _ => unreachable!(),
    };
    let (hits, order) = query_snapshot(&s1, "coral");
    assert!(session.apply_results(stamp, &hits, Arc::clone(&order), &mut b, &s1));
    assert!(Arc::ptr_eq(&b.order(&s1), &order));
    assert_eq!(b.view(), &View::Albums { scope: None });
    assert_eq!(b.focus, Focus::Input);
    // What the covers go to is a record of that order.
    let found = b.order(&s1).album(b.album_target as usize);
    assert!(found.is_some() && found == b.front(&s1));

    // First Escape clears query and restores original Artist A scope & Glass album, keeping search open.
    let rev_before = b.order_rev;
    assert_eq!(session.escape(&mut b, &s1), EscapeOutcome::Cleared);
    assert!(session.is_open());
    assert!(session.query().is_empty());
    assert!(!b.has_search_order());
    assert_eq!(
        b.view(),
        &View::Albums {
            scope: Some(artist_a)
        }
    );
    assert_eq!(b.album_id, Some(AlbumId(16)));
    assert_eq!(b.album_target, 1);
    assert_eq!(b.scope_origin, ScopeOrigin::Directory);
    assert_eq!(b.focus, Focus::Input);
    assert!(b.order_rev > rev_before);

    // Second Escape closes search and restores focus.
    assert_eq!(session.escape(&mut b, &s1), EscapeOutcome::Closed);
    assert!(!session.is_open());
    assert!(!b.search_open);
    assert_eq!(
        b.view(),
        &View::Albums {
            scope: Some(artist_a)
        }
    );
    assert_eq!(b.album_id, Some(AlbumId(16)));

    // Rebase saved origin by ID across a snapshot change before cancelling.
    assert!(session.open(&mut b, &s1));
    let _cmd = session.set_query("echo".into(), &mut b, &s1).unwrap();
    let s2 = snapshot_with_prepended_album(&s1, 2);
    let _reissue = session.on_snapshot(&s1, &s2, &mut b);
    assert!(session.cancel(&mut b, &s2));
    assert_eq!(
        b.view(),
        &View::Albums {
            scope: Some(artist_a)
        }
    );
    assert_eq!(b.album_id, Some(AlbumId(16)));
    assert_eq!(
        b.front(&s2).map(|i| s2.albums[i as usize].id),
        Some(AlbumId(16))
    );

    // Opening search from Artists does NOT apply live album filtering to browse.view.
    b.set_view(View::Artists, &s2);
    assert!(session.open(&mut b, &s2));
    let cmd = session.set_query("coral".into(), &mut b, &s2).unwrap();
    let stamp = match cmd {
        LibraryCmd::Search { stamp, .. } => stamp,
        _ => unreachable!(),
    };
    let (hits, order) = query_snapshot(&s2, "coral");
    assert!(session.apply_results(stamp, &hits, order, &mut b, &s2));
    assert_eq!(b.view(), &View::Artists);
    assert!(!b.has_search_order());
    assert!(session.cancel(&mut b, &s2));
    assert_eq!(b.view(), &View::Artists);
}

#[test]
fn song_only_match_and_zero_playback_until_explicit_song_activation() {
    let s = snapshot_with_unique_song_title();
    let mut b = Browse::new(&s);
    let mut session = SearchSession::new(s.generation);

    assert!(session.open(&mut b, &s));
    let cmd = session.set_query("quasar".into(), &mut b, &s).unwrap();
    let stamp = match cmd {
        LibraryCmd::Search { stamp, .. } => stamp,
        _ => unreachable!(),
    };

    let (hits, order) = query_snapshot(&s, "quasar");
    assert!(hits.albums.is_empty());
    assert!(hits.artists.is_empty());
    assert_eq!(hits.tracks.len(), 1);
    assert!(order.is_empty());

    assert!(session.apply_results(stamp, &hits, Arc::clone(&order), &mut b, &s));
    assert!(!session.is_no_match());
    assert_eq!(session.hits().len(), 1);
    assert!(b.has_search_order());
    assert!(b.order(&s).is_empty());
    assert_eq!(b.front(&s), None);

    // Walking selection produces zero playback, and so does pointing at a row.
    session.select(0);
    session.select(7);
    assert_eq!(session.selected(), Some(0), "there is no such row");
    assert_eq!(session.step_selection(1), Some(0));
    assert_eq!(session.step_selection(-1), Some(0));
    assert!(!b.explicit_playback());
    assert!(matches!(
        session.hits()[0],
        Hit::Track(ti) if s.tracks[ti as usize].title.as_ref() == "Quasar Drift"
    ));

    // Only explicit activation of the song hit triggers playback and centres the album unscoped.
    let track_idx = hits.tracks[0];
    let expected_album = s.tracks[track_idx as usize].album;
    let expected_offset = s.albums[expected_album as usize]
        .tracks
        .iter()
        .position(|&ti| ti == track_idx)
        .unwrap();
    let action = session.activate_selected(&mut b, &s);
    assert_eq!(
        action,
        Action::PlayAlbum {
            album: expected_album,
            from_track: expected_offset,
        }
    );
    assert!(b.explicit_playback());
    assert!(!session.is_open());
    assert!(!b.has_search_order());
    assert_eq!(b.view(), &View::Albums { scope: None });
    assert_eq!(b.front(&s), Some(expected_album));
}

#[test]
fn highlight_range_handles_diacritics_case_and_multibyte_utf8() {
    let cafe = "Café Del Mar";
    let r = highlight_range(cafe, "cafe").expect("diacritic match");
    assert_eq!(&cafe[r], "Café");

    let bjork = "Björk";
    let r = highlight_range(bjork, "BJORK").expect("case + diacritic match");
    assert_eq!(&bjork[r], "Björk");

    let band = "Radiohead";
    let r = highlight_range(band, "head").expect("substring match");
    assert_eq!(&band[r], "head");

    // Korean (Hangul NFD Jamo decomposition must stay on grapheme syllable boundaries).
    let korean = "서울의 밤";
    let r = highlight_range(korean, "서울").expect("Korean match");
    assert_eq!(&korean[r], "서울");
    let r = highlight_range("사랑해", "랑").expect("Korean mid-word match");
    assert_eq!(&"사랑해"[r], "랑");

    // German ß folds to "ss" (2 bytes from 1 grapheme).
    let street = "Straße";
    let r = highlight_range(street, "strasse").expect("eszett full match");
    assert_eq!(&street[r], "Straße");
    let r = highlight_range(street, "ss").expect("eszett folded pair");
    assert_eq!(&street[r], "ß");
    let r = highlight_range("Groß", "s").expect("eszett partial byte stays whole grapheme");
    assert_eq!(&"Groß"[r], "ß");

    // Turkish dotted capital İ (U+0130) decomposes and drops combining dot to "i".
    let city = "İstanbul";
    let r = highlight_range(city, "istanbul").expect("Turkish dotted I full match");
    assert_eq!(&city[r], "İstanbul");
    let r = highlight_range(city, "is").expect("Turkish dotted I prefix");
    assert_eq!(&city[r], "İs");
    let r = highlight_range(city, "İST").expect("Turkish dotted I query");
    assert_eq!(&city[r], "İst");

    assert_eq!(highlight_range("Radiohead", "   "), None);
    assert_eq!(highlight_range("Radiohead", "xyz"), None);
}

#[test]
fn live_engine_old_worker_released_after_new_result_clear_and_close() {
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../phlow-library/tests/fixtures/lib");

    let spawn_gated = || {
        let dir = tempfile::tempdir().unwrap();
        let lib_dir = dir.path().join("lib");
        let data_dir = dir.path().join("data");
        copy_dir(&fixture, &lib_dir);
        let gate = TestGate::new();
        let (handle, rx) = spawn_with_hooks(
            LibraryConfig {
                data_dir,
                roots: vec![lib_dir],
            },
            EngineHooks {
                search_gate: Some(gate.clone()),
                ..EngineHooks::default()
            },
        );
        let snap = loop {
            match rx.recv_timeout(Duration::from_secs(10)).unwrap() {
                LibraryEvent::Snapshot(s) if !s.albums.is_empty() => break s,
                _ => continue,
            }
        };
        (dir, gate, handle, rx, snap)
    };

    let recv_results = |rx: &crossbeam_channel::Receiver<LibraryEvent>| loop {
        match rx.recv_timeout(Duration::from_secs(5)).unwrap() {
            LibraryEvent::SearchResults { stamp, hits, order } => break (stamp, hits, order),
            _ => continue,
        }
    };

    // 1. Old worker superseded by newer query; older result cannot retract delivered result.
    {
        let (_dir, gate, handle, rx, snap) = spawn_gated();
        let mut b = Browse::new(&snap);
        let mut session = SearchSession::new(snap.generation);
        assert!(session.open(&mut b, &snap));

        let cmd1 = session
            .set_query(snap.albums[0].title.to_string(), &mut b, &snap)
            .unwrap();
        handle.send(cmd1);
        assert!(gate.wait_entered(1, Duration::from_secs(5)));

        let cmd2 = session
            .set_query(snap.albums[1].title.to_string(), &mut b, &snap)
            .unwrap();
        let stamp2 = match &cmd2 {
            LibraryCmd::Search { stamp, .. } => *stamp,
            _ => unreachable!(),
        };
        handle.send(cmd2);
        gate.release();

        let (stamp, hits, order) = recv_results(&rx);
        assert_eq!(stamp, stamp2);
        assert!(session.apply_results(stamp, &hits, order, &mut b, &snap));
        let delivered = session.active_hit().expect("query 2 active");

        // A late result for query 1 cannot retract query 2.
        let stale_stamp = SearchStamp {
            query: stamp2.query - 1,
            snapshot: snap.generation,
        };
        assert!(!session.apply_results(
            stale_stamp,
            &SearchHits::default(),
            Arc::new(Order::from_rows(vec![], &snap)),
            &mut b,
            &snap,
        ));
        assert_eq!(session.active_hit(), Some(delivered));
        handle.send(LibraryCmd::Shutdown);
    }

    // 2. Real in-flight engine result delivered AFTER clearing the query is rejected.
    {
        let (_dir, gate, handle, rx, snap) = spawn_gated();
        let mut b = Browse::new(&snap);
        let mut session = SearchSession::new(snap.generation);
        assert!(session.open(&mut b, &snap));

        let cmd = session
            .set_query(snap.albums[0].title.to_string(), &mut b, &snap)
            .unwrap();
        let in_flight_stamp = match &cmd {
            LibraryCmd::Search { stamp, .. } => *stamp,
            _ => unreachable!(),
        };
        handle.send(cmd);
        assert!(gate.wait_entered(1, Duration::from_secs(5)));

        // Clear the query while worker is paused; release worker so its real result arrives.
        assert!(session.set_query(String::new(), &mut b, &snap).is_none());
        gate.release();

        let (stamp, hits, order) = recv_results(&rx);
        assert_eq!(stamp, in_flight_stamp);
        assert!(!session.apply_results(stamp, &hits, order, &mut b, &snap));
        assert!(session.hits().is_empty());
        assert!(!session.show_results_panel());
        handle.send(LibraryCmd::Shutdown);
    }

    // 3. Real in-flight engine result delivered AFTER closing search is rejected.
    {
        let (_dir, gate, handle, rx, snap) = spawn_gated();
        let mut b = Browse::new(&snap);
        let mut session = SearchSession::new(snap.generation);
        assert!(session.open(&mut b, &snap));

        let cmd = session
            .set_query(snap.albums[0].title.to_string(), &mut b, &snap)
            .unwrap();
        let in_flight_stamp = match &cmd {
            LibraryCmd::Search { stamp, .. } => *stamp,
            _ => unreachable!(),
        };
        handle.send(cmd);
        assert!(gate.wait_entered(1, Duration::from_secs(5)));

        // Close search while worker is paused; release worker so its real result arrives.
        assert!(session.cancel(&mut b, &snap));
        gate.release();

        let (stamp, hits, order) = recv_results(&rx);
        assert_eq!(stamp, in_flight_stamp);
        assert!(!session.apply_results(stamp, &hits, order, &mut b, &snap));
        assert!(!session.is_open());
        assert!(session.hits().is_empty());
        handle.send(LibraryCmd::Shutdown);
    }
}

#[test]
fn opening_from_listening_filters_underlying_albums_and_restores_on_cancel() {
    let s = common::catalogue();
    let artist_a = s.artists[0].id;
    let mut b = Browse::new(&s);
    b.open_artist(artist_a, ScopeOrigin::Directory, &s);
    b.key(Key::Char('f'), &s);
    assert!(matches!(b.view(), View::Listening { .. }));

    let mut session = SearchSession::new(s.generation);
    assert!(session.open(&mut b, &s));
    assert_eq!(
        b.view(),
        &View::Albums {
            scope: Some(artist_a)
        }
    );
    assert_eq!(b.focus, Focus::Input);

    let cmd = session.set_query("coral".into(), &mut b, &s).unwrap();
    let stamp = match cmd {
        LibraryCmd::Search { stamp, .. } => stamp,
        _ => unreachable!(),
    };
    let (hits, order) = query_snapshot(&s, "coral");
    assert!(session.apply_results(stamp, &hits, Arc::clone(&order), &mut b, &s));
    assert!(Arc::ptr_eq(&b.order(&s), &order));

    // First Escape clears query and restores underlying scoped view while search stays open.
    assert_eq!(session.escape(&mut b, &s), EscapeOutcome::Cleared);
    assert_eq!(
        b.view(),
        &View::Albums {
            scope: Some(artist_a)
        }
    );
    assert!(!b.has_search_order());

    // Second Escape closes search and restores Listening with its preserved origin.
    assert_eq!(session.escape(&mut b, &s), EscapeOutcome::Closed);
    assert_eq!(
        b.view(),
        &View::Listening {
            origin: Box::new(View::Albums {
                scope: Some(artist_a)
            })
        }
    );
}

/// The whole of a first import with search open: what the search goes back to
/// must not bring back the time before there was music.
#[test]
fn a_search_from_before_the_first_import_ends_without_stopping_the_music() {
    let empty = Snapshot::from_parts(vec![], vec![], vec![], 0);
    let s1 = common::catalogue();
    let mut b = Browse::new(&empty);
    let mut session = SearchSession::new(empty.generation);
    assert!(session.open(&mut b, &empty));
    let cmd = session.set_query("coral".into(), &mut b, &empty).unwrap();
    let LibraryCmd::Search { stamp, .. } = cmd else { unreachable!() };
    let (hits, order) = query_snapshot(&empty, "coral");
    assert!(session.apply_results(stamp, &hits, order, &mut b, &empty));
    assert!(session.is_no_match());

    // The import finishes.
    b.adopt(&empty, &s1);
    assert!(session.on_snapshot(&empty, &s1, &mut b).is_some(), "asked again of the new library");
    assert!(session.is_open() && b.search_open);
    assert_eq!(b.focus, Focus::Input);
    assert!(b.initial_queue(&s1, &mut 1).is_some(), "the opening record is cued");

    assert_eq!(session.escape(&mut b, &s1), EscapeOutcome::Cleared);
    assert_eq!(session.escape(&mut b, &s1), EscapeOutcome::Closed);
    assert_eq!(b.front(&s1), s1.opening);
    assert_eq!(b.focus, Focus::Surface);

    // The user browses and plays; a file changes.
    b.key(Key::Right, &s1);
    b.set_front(b.album_target as usize, &s1);
    assert!(matches!(b.key(Key::Enter, &s1), Action::PlayAlbum { .. }));
    let (front, target) = (b.album_id, b.album_target);
    let s2 = snapshot_with_prepended_album(&s1, 2);
    b.adopt(&s1, &s2);
    assert!(session.on_snapshot(&s1, &s2, &mut b).is_none());
    assert!(b.initial_queue(&s2, &mut 1).is_none(), "nothing replaces what plays");
    assert!(b.explicit_playback());
    assert_eq!((b.album_id, b.album_target), (front, target + 1));
}

#[test]
fn the_covers_keep_to_the_results_through_a_rescan() {
    let s1 = common::catalogue();
    let mut b = Browse::new(&s1);
    let mut session = SearchSession::new(s1.generation);
    session.open(&mut b, &s1);
    let cmd = session.set_query("o".into(), &mut b, &s1).unwrap();
    let LibraryCmd::Search { stamp, query } = cmd else { unreachable!() };
    let (hits, order) = query_snapshot(&s1, &query);
    assert!(session.apply_results(stamp, &hits, order, &mut b, &s1));
    let ids = |b: &Browse, s: &Snapshot| -> Vec<AlbumId> {
        b.order(s).rows().iter().map(|a| s.albums[*a as usize].id).collect()
    };
    let found = ids(&b, &s1);
    assert!(found.len() > 1 && found.len() < s1.albums.len(), "{found:?}");
    b.set_front(1, &s1);
    b.album_target = 1;

    let s2 = snapshot_with_prepended_album(&s1, 2);
    b.adopt(&s1, &s2);
    assert!(session.on_snapshot(&s1, &s2, &mut b).is_some());
    assert!(b.has_search_order());
    assert_eq!(ids(&b, &s2), found, "the same records, where they are now");
    assert_eq!((b.album_id, b.album_target), (Some(found[1]), 1));
    assert!(!session.has_results() && session.active_hit().is_none());
}

#[test]
fn a_hit_is_reached_at_once_from_wherever_the_covers_were() {
    let s = common::catalogue();
    for hit in [Hit::Album(5), Hit::Artist(1), Hit::Track(s.albums[5].tracks[0])] {
        let mut b = Browse::new(&s);
        b.set_view(View::Artists, &s);
        let rev = b.order_rev;
        assert_ne!(activate(hit, &s, &mut b), Action::None);
        assert!(b.order_rev > rev, "{hit:?}: the covers do not travel there");
        assert_eq!((b.song_focus, b.track_focus_id, b.focus), (None, None, Focus::Surface));
        assert_eq!(b.order(&s).album(b.album_target as usize), b.front(&s));
    }
}

#[test]
fn query_snapshot_ranks_prefix_first_and_deduplicates_artist_albums() {
    let artists = vec![
        RawArtist {
            id: ArtistId(1),
            name: Arc::from("Zebra"),
            sort_name: Arc::from("Zebra"),
        },
        RawArtist {
            id: ArtistId(2),
            name: Arc::from("Other Band"),
            sort_name: Arc::from("Other Band"),
        },
    ];
    let albums = vec![
        RawAlbum {
            id: AlbumId(1),
            title: Arc::from("Alpha Zebra"),
            artist: ArtistId(2),
            year: Some(2001),
            cover: None,
            palette: None,
        },
        RawAlbum {
            id: AlbumId(2),
            title: Arc::from("Moonlight"),
            artist: ArtistId(1),
            year: Some(2002),
            cover: None,
            palette: None,
        },
        RawAlbum {
            id: AlbumId(3),
            title: Arc::from("Zebra Dawn"),
            artist: ArtistId(1),
            year: Some(2003),
            cover: None,
            palette: None,
        },
    ];
    let tracks = vec![
        RawTrack {
            id: TrackId(1),
            path: Arc::from(PathBuf::from("/z/1.flac")),
            title: Arc::from("Opening"),
            artist: Arc::from("Other Band"),
            album: AlbumId(1),
            track_no: Some(1),
            disc_no: None,
            year: Some(2001),
            original_year: Some(2001),
            genre: None,
            duration_ms: 120_000,
            format: AudioFormat::Flac,
        },
        RawTrack {
            id: TrackId(2),
            path: Arc::from(PathBuf::from("/z/2.flac")),
            title: Arc::from("Night"),
            artist: Arc::from("Zebra"),
            album: AlbumId(2),
            track_no: Some(1),
            disc_no: None,
            year: Some(2002),
            original_year: Some(2002),
            genre: None,
            duration_ms: 120_000,
            format: AudioFormat::Flac,
        },
        RawTrack {
            id: TrackId(3),
            path: Arc::from(PathBuf::from("/z/3.flac")),
            title: Arc::from("Sunrise"),
            artist: Arc::from("Zebra"),
            album: AlbumId(3),
            track_no: Some(1),
            disc_no: None,
            year: Some(2003),
            original_year: Some(2003),
            genre: None,
            duration_ms: 120_000,
            format: AudioFormat::Flac,
        },
    ];
    let s = Snapshot::from_parts(tracks, albums, artists, 1);

    let (hits, order) = query_snapshot(&s, "zebra");
    assert_eq!(hits.albums, vec![2, 0, 1]);
    assert_eq!(hits.artists.len(), 1);
    assert_eq!(order.rows(), &[0, 1, 2]);
    let flat = flatten(&hits);
    assert_eq!(flat[0], Hit::Album(2));
    assert_eq!(flat[3], Hit::Artist(hits.artists[0]));
}

fn copy_dir(src: &std::path::Path, dst: &std::path::Path) {
    std::fs::create_dir_all(dst).unwrap();
    for entry in std::fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        let target = dst.join(entry.file_name());
        if path.is_dir() {
            copy_dir(&path, &target);
        } else {
            std::fs::copy(&path, &target).unwrap();
        }
    }
}

fn snapshot_with_unique_song_title() -> Snapshot {
    let base = common::catalogue();
    let artists: Vec<RawArtist> = base
        .artists
        .iter()
        .map(|a| RawArtist {
            id: a.id,
            name: Arc::clone(&a.name),
            sort_name: Arc::clone(&a.name),
        })
        .collect();
    let albums: Vec<RawAlbum> = base
        .albums
        .iter()
        .map(|a| RawAlbum {
            id: a.id,
            title: Arc::clone(&a.title),
            artist: base.artists[a.artist_idx as usize].id,
            year: a.year,
            cover: a.cover,
            palette: a.palette.clone(),
        })
        .collect();
    let mut tracks: Vec<RawTrack> = base
        .tracks
        .iter()
        .map(|t| RawTrack {
            id: t.id,
            path: Arc::clone(&t.path),
            title: Arc::clone(&t.title),
            artist: Arc::clone(&t.artist),
            album: base.albums[t.album as usize].id,
            track_no: t.track_no,
            disc_no: t.disc_no,
            year: t.year,
            original_year: t.year,
            genre: t.genre.clone(),
            duration_ms: t.duration_ms,
            format: t.format,
        })
        .collect();
    let target_album_id = base.albums[3].id;
    for t in &mut tracks {
        if t.album == target_album_id && t.track_no == Some(2) {
            t.title = Arc::from("Quasar Drift");
            break;
        }
    }
    Snapshot::from_parts(tracks, albums, artists, 1)
}
