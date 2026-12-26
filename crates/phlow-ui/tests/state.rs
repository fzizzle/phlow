use crate::common;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use phlow_audio::AudioCmd;
use phlow_library::{
    AlbumId, ArtistId, AudioFormat, Column, CoverKey, RawAlbum, RawArtist, RawTrack, Snapshot, TrackId,
    choose_opening, synthetic,
};
use phlow_ui::{
    Action, Browse, Focus, Key, KeyPress, Order, SavedBrowse, SavedView, ScopeOrigin, View, queue_for_album,
};

use common::{built, catalogue, palette_with_bg, snapshot_with_prepended_album};

#[test]
fn destination_is_local_and_enter_uses_what_is_visible() {
    let s = catalogue();
    let mut b = Browse::new(&s);
    b.open_artist(
        s.artists[s.albums[1].artist_idx as usize].id,
        ScopeOrigin::Albums,
        &s,
    );
    b.set_front(0, &s);
    b.album_target = 0;
    assert!(matches!(b.key(Key::Right, &s), Action::ShowAlbum(6)));
    assert_eq!(b.front(&s), Some(1));
    assert!(matches!(
        b.key(Key::Enter, &s),
        Action::PlayAlbum {
            album: 1,
            from_track: 0
        }
    ));
    b.set_front(1, &s);
    b.key(Key::Esc, &s);
    assert_eq!(b.front(&s), Some(6));
    assert!(matches!(b.view(), View::Albums { scope: None }));
}

#[test]
fn opening_cues_second_song_once_without_playing() {
    let s = catalogue();
    let mut b = Browse::new(&s);
    let mut key = 0;
    let Some(AudioCmd::Replace { items, start, play }) = b.initial_queue(&s, &mut key) else {
        panic!("no opening cue");
    };
    assert_eq!((start, play), (1, false));
    let a = &s.albums[b.front(&s).unwrap() as usize];
    assert_eq!(items[1].track, s.tracks[a.tracks[1] as usize].id);
    // Second call never re-cues.
    assert!(b.initial_queue(&s, &mut key).is_none());
}

#[test]
fn empty_scope_has_no_fake_first_record() {
    let s = synthetic(0, 1);
    let mut b = Browse::new(&s);
    assert_eq!(b.front(&s), None);
    assert!(matches!(b.key(Key::End, &s), Action::None));
    assert!(b.initial_queue(&s, &mut 0).is_none());
    assert!(matches!(b.key(Key::Enter, &s), Action::None));
    assert!(b.order(&s).is_empty());
    assert!(b.album_ids_in_scope(&s).is_empty());
}

#[test]
fn built_fixture_and_catalogue_helpers_work() {
    let f = built();
    assert_eq!(f.albums.len(), 5);
    assert!(f.opening.is_some());

    let c = catalogue();
    assert_eq!(c.albums.len(), 8);
    let artist_a = c.albums[1].artist_idx;
    assert_eq!(c.albums[6].artist_idx, artist_a);
    assert_eq!(c.artists[artist_a as usize].albums, [1, 6]);
    assert!(c.albums[1].year < c.albums[6].year);
    assert!(c.albums.iter().all(|a| a.tracks.len() >= 2));
}

#[test]
fn choose_opening_prefers_deep_cool_over_bright_and_warm() {
    // 10 albums so central 40% is floor(3.0)..ceil(7.0) = 3..7 (indices 3, 4, 5, 6).
    let artists = vec![RawArtist {
        id: ArtistId(1),
        name: Arc::from("Solo"),
        sort_name: Arc::from("Solo"),
    }];
    let make_album = |i: i64, title: &str, bg: Option<[u8; 3]>, tracks: usize| {
        let album = RawAlbum {
            id: AlbumId(i),
            title: Arc::from(title),
            artist: ArtistId(1),
            year: Some(2000 + i as i32),
            cover: bg.map(|_| CoverKey(i as u128)),
            palette: bg.map(palette_with_bg),
        };
        let ts: Vec<RawTrack> = (0..tracks)
            .map(|t| RawTrack {
                id: TrackId(i * 100 + t as i64),
                path: Arc::from(PathBuf::from(format!("/{title}/{t}.flac"))),
                title: Arc::from(format!("{title} {t}")),
                artist: Arc::from("Solo"),
                album: AlbumId(i),
                track_no: Some(t as u32 + 1),
                disc_no: None,
                year: Some(2000 + i as i32),
                original_year: None,
                genre: None,
                duration_ms: 120_000,
                format: AudioFormat::Flac,
            })
            .collect();
        (album, ts)
    };

    // Index 0..3 outside central 40%: even a super-saturated cool blue at index 1 must NOT win.
    // Index 3: warm red/orange [200, 40, 20] (high chroma ~0.71, hue ~7 deg -> warm, rejected by cool filter)
    // Index 4: very bright cyan [120, 240, 255] (hue ~187 deg, lightness ~0.735 > 0.45 -> too bright)
    // Index 5: deep cool blue [15, 60, 145] (hue ~219 deg, lightness ~0.314, chroma ~0.510 -> WINS!)
    // Index 6: muted cool blue [30, 50, 90] (hue ~220 deg, lightness ~0.235, chroma ~0.235 -> lower chroma)
    let specs = [
        (1, "A0", Some([0, 0, 200]), 6),
        (2, "A1", Some([0, 0, 200]), 6),
        (3, "A2", Some([0, 0, 200]), 6),
        (4, "A3", Some([200, 40, 20]), 6),
        (5, "A4", Some([120, 240, 255]), 6),
        (6, "A5", Some([15, 60, 145]), 6),
        (7, "A6", Some([30, 50, 90]), 6),
        (8, "A7", Some([0, 0, 200]), 6),
        (9, "A8", Some([0, 0, 200]), 6),
        (10, "A9", Some([0, 0, 200]), 6),
    ];

    let mut albums = Vec::new();
    let mut tracks = Vec::new();
    for (id, title, bg, n) in specs {
        let (a, ts) = make_album(id, title, bg, n);
        albums.push(a);
        tracks.extend(ts);
    }

    let s = Snapshot::from_parts(tracks, albums, artists.clone(), 1);
    assert_eq!(choose_opening(&s), Some(5));
    assert_eq!(s.opening, Some(5));

    // When no deep cool candidate exists in 3..7, fall back to largest RGB spread, tie closest to (n-1)/2 = 4.5.
    // Put identical spread on index 3 (dist 1.5) and index 5 (dist 0.5): index 5 must win.
    let specs_fallback = [
        (1, "A0", None, 6),
        (2, "A1", None, 6),
        (3, "A2", None, 6),
        (4, "A3", Some([200, 40, 40]), 6),   // spread 160, dist 1.5
        (5, "A4", Some([120, 100, 100]), 6), // spread 20, dist 0.5
        (6, "A5", Some([200, 40, 40]), 6),   // spread 160, dist 0.5 -> WINS
        (7, "A6", Some([180, 60, 60]), 6),   // spread 120, dist 1.5
        (8, "A7", None, 6),
        (9, "A8", None, 6),
        (10, "A9", None, 6),
    ];
    let mut albums2 = Vec::new();
    let mut tracks2 = Vec::new();
    for (id, title, bg, n) in specs_fallback {
        let (a, ts) = make_album(id, title, bg, n);
        albums2.push(a);
        tracks2.extend(ts);
    }
    let s2 = Snapshot::from_parts(tracks2, albums2, artists, 2);
    assert_eq!(choose_opening(&s2), Some(5));
}

/// What is remembered of `view`, with a record and an artist.
fn remembered(view: SavedView, album: Option<AlbumId>, artist: Option<ArtistId>) -> Option<SavedBrowse> {
    Some(SavedBrowse { view, album_id: album, artist_id: artist })
}

#[test]
fn a_remembered_record_wins_over_the_opening_one() {
    let s = catalogue();
    let b = Browse::restored(&s, remembered(SavedView::Albums, Some(s.albums[7].id), None));
    assert_eq!((b.front(&s), b.album_target), (Some(7), 7));
    // One that is gone does not, and neither does nothing.
    for saved in [remembered(SavedView::Albums, Some(AlbumId(999_999)), None), None] {
        assert_eq!(Browse::restored(&s, saved).front(&s), s.opening);
    }
}

/// In the next run the same records are in other places.
#[test]
fn every_view_opens_again_where_it_was() {
    let s = catalogue();
    let next = snapshot_with_prepended_album(&s, 2);
    let artist = s.albums[1].artist_idx;
    let id = s.artists[artist as usize].id;
    let reopened = |b: &Browse| {
        let n = Browse::restored(&next, Some(b.to_save()));
        assert_eq!(n.to_save(), b.to_save());
        assert_eq!(n.album_id, b.album_id);
        assert_eq!(n.order(&next).album(n.album_target as usize), n.front(&next), "the covers start there");
        n
    };
    let mut b = Browse::new(&s);
    b.set_front(7, &s);
    assert_eq!(*reopened(&b).view(), View::Albums { scope: None });

    b.open_artist(id, ScopeOrigin::Directory, &s);
    b.set_front(1, &s);
    assert_eq!(b.to_save(), SavedBrowse { view: SavedView::Albums, album_id: b.album_id, artist_id: Some(id) });
    let mut n = reopened(&b);
    assert_eq!(*n.view(), View::Albums { scope: Some(id) });
    // Back goes to all the records, on this one.
    n.key(Key::Esc, &next);
    assert_eq!((n.view(), n.album_id), (&View::Albums { scope: None }, b.album_id));

    b.key(Key::Digit(2), &s);
    b.key(Key::Down, &s);
    assert_ne!(b.artist_focus_id, Some(id));
    let n = reopened(&b);
    assert_eq!((n.view(), n.artist_focus_id), (&View::Artists, b.artist_focus_id));
    assert_eq!(Some(next.artists[n.artist_focus as usize].id), b.artist_focus_id);

    b.key(Key::Digit(3), &s);
    assert_eq!(*reopened(&b).view(), View::Songs);
}

#[test]
fn what_is_gone_is_left_out_without_a_word() {
    let s = catalogue();
    let (gone, nobody) = (Some(AlbumId(999_999)), Some(ArtistId(999_999)));
    let (front, artist) = (Some(s.albums[7].id), s.albums[1].artist_idx);
    let id = Some(s.artists[artist as usize].id);
    // An artist without records any more: all the records, on the one in front.
    let b = Browse::restored(&s, remembered(SavedView::Albums, front, nobody));
    assert_eq!((b.view(), b.front(&s)), (&View::Albums { scope: None }, Some(7)));
    // A record that is gone: the first of its artist.
    let b = Browse::restored(&s, remembered(SavedView::Albums, gone, id));
    assert_eq!(*b.view(), View::Albums { scope: id });
    assert_eq!(b.front(&s), b.order(&s).album(0));
    // A name that is gone: the first one.
    let b = Browse::restored(&s, remembered(SavedView::Artists, front, nobody));
    assert_eq!((b.view(), b.artist_focus, b.artist_focus_id), (&View::Artists, 0, Some(s.artists[0].id)));
}

#[test]
fn only_the_place_is_remembered() {
    let s = catalogue();
    let mut b = Browse::new(&s);
    b.key(Key::Digit(2), &s);
    let was = b.to_save();
    b.key(Key::Char('f'), &s);
    assert!(matches!(b.view(), View::Listening { .. }));
    assert_eq!(b.to_save(), was, "the view under the one for listening");
    b.key(Key::Char('f'), &s);
    b.key(Key::Char('q'), &s);
    b.mark_explicit_playback();
    let mut n = Browse::restored(&s, Some(b.to_save()));
    assert!(!n.queue_open && !n.explicit_playback());
    // The record in front is cued, and waits.
    let Some(AudioCmd::Replace { play, .. }) = n.initial_queue(&s, &mut 0) else { panic!("no opening cue") };
    assert!(!play);
}

/// The window is there before the library is.
#[test]
fn a_place_waits_for_the_library_and_the_user_goes_first() {
    let (empty, s) = (Snapshot::from_parts(vec![], vec![], vec![], 0), catalogue());
    let artist = s.artists[2].id;
    let saved = remembered(SavedView::Artists, Some(s.albums[7].id), Some(artist));
    let start = Browse::restored(&empty, saved);
    assert_eq!(*start.view(), View::Artists, "no other view shows before it");
    let mut b = start.clone();
    b.adopt(&empty, &empty);
    b.adopt(&empty, &s);
    assert_eq!((b.view(), b.artist_focus_id, b.front(&s)), (&View::Artists, Some(artist), Some(7)));
    // It is for the first library only.
    b.set_view(View::Albums { scope: None }, &s);
    b.set_front(3, &s);
    b.adopt(&s, &empty);
    b.adopt(&empty, &s);
    assert_eq!(*b.view(), View::Albums { scope: None });
    assert_ne!(b.front(&s), Some(7));

    // Somebody who already went elsewhere stays there.
    for (key, view) in [(1, View::Albums { scope: None }), (3, View::Songs)] {
        let mut b = start.clone();
        b.key(Key::Digit(key), &empty);
        b.adopt(&empty, &s);
        assert_eq!((b.view(), b.front(&s)), (&view, Some(7)));
    }
    // Behind a search, too.
    let mut place = start.place();
    place.rebase(&empty, &s);
    assert_eq!(Some(place.to_save()), saved);
}

#[test]
fn esc_goes_to_search_and_then_closes_one_layer_at_a_time() {
    let s = catalogue();
    let mut b = Browse::new(&s);
    // Enter artist scope, then Listening, then open queue, help, and search with text.
    let artist_a = s.artists[s.albums[1].artist_idx as usize].id;
    b.open_artist(artist_a, ScopeOrigin::Albums, &s);
    b.set_front(1, &s); // album 6
    b.key(Key::Char('f'), &s);
    assert!(matches!(b.view(), View::Listening { .. }));
    // While search is open every key is its field's.
    b.search_open = true;
    b.focus = Focus::Input;
    for key in [Key::Char('f'), Key::Space, Key::Slash, Key::Digit(2), Key::Right, Key::Enter] {
        assert_eq!(b.key(key, &s), Action::None);
    }
    assert!(matches!(b.view(), View::Listening { .. }));

    // Set help and queue overlays too to test full dismissal order.
    b.help_open = true;
    b.queue_open = true;

    // 1. Esc is for the search session, which clears its text first and then closes.
    assert_eq!(b.key(Key::Esc, &s), Action::CloseSearch);
    assert!(b.search_open && b.help_open && b.queue_open);
    b.search_open = false;
    // 2. Esc closes help.
    assert_eq!(b.key(Key::Esc, &s), Action::ToggleHelp);
    assert!(!b.help_open);
    assert!(b.queue_open);
    // 3. Esc closes queue.
    assert_eq!(b.key(Key::Esc, &s), Action::ToggleQueue);
    assert!(!b.queue_open);
    assert!(matches!(b.view(), View::Listening { .. }));
    // 4. Esc leaves listening, preserving artist scope.
    assert_eq!(b.key(Key::Esc, &s), Action::ToggleListening);
    assert_eq!(
        *b.view(),
        View::Albums {
            scope: Some(artist_a)
        }
    );
    // 6. Esc leaves artist scope back to Albums at the visible album (6).
    assert_eq!(
        b.key(Key::Esc, &s),
        Action::SetView(View::Albums { scope: None })
    );
    assert_eq!(b.front(&s), Some(6));
}

#[test]
fn directory_scope_back_restores_artist_row() {
    let s = catalogue();
    let mut b = Browse::new(&s);
    assert_eq!(b.key(Key::Digit(2), &s), Action::SetView(View::Artists));
    // Artist A is index 0; move down to Artist D (index 3) and press Enter.
    b.key(Key::Home, &s);
    b.key(Key::Down, &s);
    b.key(Key::Down, &s);
    b.key(Key::Down, &s);
    assert_eq!(b.artist_focus, 3);
    let expected_artist = s.artists[3].id;
    assert_eq!(b.artist_focus_id, Some(expected_artist));
    b.key(Key::Enter, &s);
    assert_eq!(
        *b.view(),
        View::Albums {
            scope: Some(expected_artist)
        }
    );
    assert_eq!(b.scope_origin, ScopeOrigin::Directory);

    // Esc returns to Artists focused on that artist row.
    assert_eq!(b.key(Key::Esc, &s), Action::SetView(View::Artists));
    assert_eq!(b.artist_focus, 3);
    assert_eq!(b.artist_focus_id, Some(expected_artist));
}

#[test]
fn digit_in_listening_leaves_it_first() {
    let s = catalogue();
    let mut b = Browse::new(&s);
    b.key(Key::Char('f'), &s);
    assert!(matches!(b.view(), View::Listening { .. }));
    assert_eq!(b.key(Key::Digit(2), &s), Action::SetView(View::Artists));
    assert_eq!(*b.view(), View::Artists);

    b.key(Key::Char('f'), &s);
    assert!(matches!(b.view(), View::Listening { .. }));
    assert_eq!(b.key(Key::Digit(3), &s), Action::SetView(View::Songs));
    assert_eq!(*b.view(), View::Songs);
}

#[test]
fn listening_preserves_order_focus_and_scope_origin() {
    let s = catalogue();
    let mut b = Browse::new(&s);
    let artist_a = s.artists[s.albums[1].artist_idx as usize].id;
    b.open_artist(artist_a, ScopeOrigin::Directory, &s);
    b.key(Key::Down, &s); // focus song 0
    assert_eq!(b.song_focus, Some(0));
    let tracked = b.track_focus_id;
    let rev_before = b.order_rev;

    // Enter Listening and leave with F.
    assert_eq!(b.key(Key::Char('f'), &s), Action::ToggleListening);
    assert!(matches!(b.view(), View::Listening { .. }));
    assert_eq!(b.key(Key::Char('f'), &s), Action::ToggleListening);

    assert_eq!(
        *b.view(),
        View::Albums {
            scope: Some(artist_a)
        }
    );
    assert_eq!(b.scope_origin, ScopeOrigin::Directory);
    assert_eq!(b.song_focus, Some(0));
    assert_eq!(b.track_focus_id, tracked);
    assert_eq!(b.order_rev, rev_before);
    assert_eq!(b.order(&s).rows(), &[1, 6]);
}

#[test]
fn arrows_clamp_page_by_ten_and_never_touch_queue() {
    let s = synthetic(300, 9);
    assert!(s.albums.len() > 12);
    let mut b = Browse::new(&s);
    b.set_front(0, &s);
    b.album_target = 0;

    let left = b.key(Key::Left, &s);
    assert_eq!(b.album_target, 0);
    assert!(matches!(left, Action::ShowAlbum(0)));

    let pg = b.key(Key::PageDown, &s);
    let expected = 10.min(s.albums.len() - 1);
    assert_eq!(b.album_target, expected as u32);
    assert!(matches!(pg, Action::ShowAlbum(a) if a == expected as u32));

    let end = b.key(Key::End, &s);
    let last = s.albums.len() - 1;
    assert_eq!(b.album_target, last as u32);
    assert!(matches!(end, Action::ShowAlbum(a) if a == last as u32));

    let right = b.key(Key::Right, &s);
    assert_eq!(b.album_target, last as u32);
    assert!(matches!(right, Action::ShowAlbum(a) if a == last as u32));
}

#[test]
fn type_jump_reserved_letters_shift_and_timeout() {
    let s = catalogue();
    let mut b = Browse::new(&s);
    let t0 = Instant::now();

    // Bare 'm', 'q', 'f' are shortcuts when no prefix is active.
    assert_eq!(b.key_at(Key::Char('m'), &s, t0), Action::ToggleMute);
    assert_eq!(b.key_at(Key::Char('q'), &s, t0), Action::ToggleQueue);
    b.key_at(Key::Esc, &s, t0);
    assert_eq!(b.key_at(Key::Char('f'), &s, t0), Action::ToggleListening);
    b.key_at(Key::Esc, &s, t0);

    // Shift+F starts a type-jump prefix with 'f' -> matches "Fjord" (slot 5).
    let a = b.handle_key_at(KeyPress::shifted(Key::Char('f')), &s, t0);
    assert_eq!(a, Action::TypeJump('f'));
    assert_eq!(b.type_prefix(), "f");
    assert_eq!(b.album_target, 5);

    // Within 1s, bare 'j' extends to "fj" -> still "Fjord" (slot 5).
    let a2 = b.key_at(Key::Char('j'), &s, t0 + Duration::from_millis(400));
    assert_eq!(a2, Action::TypeJump('j'));
    assert_eq!(b.type_prefix(), "fj");
    assert_eq!(b.album_target, 5);

    // After > 1s, prefix resets: 'a' starts fresh -> "Amber" (slot 0), then bare 'm' extends "am"!
    let t1 = t0 + Duration::from_millis(1500);
    assert_eq!(b.key_at(Key::Char('a'), &s, t1), Action::TypeJump('a'));
    assert_eq!(b.type_prefix(), "a");
    assert_eq!(b.album_target, 0);
    // Bare 'm' inside active prefix extends to "am", NOT ToggleMute!
    assert_eq!(
        b.key_at(Key::Char('m'), &s, t1 + Duration::from_millis(300)),
        Action::TypeJump('m')
    );
    assert_eq!(b.type_prefix(), "am");
    assert_eq!(b.album_target, 0);

    // After timeout, bare 'm' is ToggleMute again.
    assert_eq!(
        b.key_at(Key::Char('m'), &s, t1 + Duration::from_millis(1500)),
        Action::ToggleMute
    );
}

#[test]
fn focused_controls_and_repeats_route_before_globals() {
    let s = catalogue();
    let mut b = Browse::new(&s);

    // Focused button swallows Space and Enter, allows M.
    b.focus = Focus::Button;
    assert_eq!(b.key(Key::Space, &s), Action::None);
    assert_eq!(b.key(Key::Enter, &s), Action::None);
    assert_eq!(b.key(Key::Char('m'), &s), Action::ToggleMute);

    // Focused slider swallows navigation arrows/Home/End/Page, allows Space.
    b.focus = Focus::Slider;
    let before = b.album_target;
    assert_eq!(b.key(Key::Right, &s), Action::None);
    assert_eq!(b.key(Key::End, &s), Action::None);
    assert_eq!(b.album_target, before);
    assert_eq!(b.key(Key::Space, &s), Action::TogglePlay);
    // With Shift the arrows are no slider's: they skip, as everywhere.
    assert_eq!(b.key(Key::ShiftRight, &s), Action::NextSong);
    assert_eq!(b.key(Key::ShiftLeft, &s), Action::PreviousSong);

    // Focused modal blocks global shortcuts except its own close/Esc.
    b.focus = Focus::Surface;
    assert_eq!(b.key(Key::Question, &s), Action::ToggleHelp);
    assert!(b.help_open);
    assert_eq!(b.key(Key::Space, &s), Action::None);
    assert_eq!(b.key(Key::Digit(2), &s), Action::None);
    assert_eq!(b.key(Key::Question, &s), Action::ToggleHelp);
    assert!(!b.help_open);

    // Repeats are kept for movement only.
    let before = b.album_target;
    assert!(matches!(
        b.handle_key(KeyPress::repeated(Key::Right), &s),
        Action::ShowAlbum(_)
    ));
    assert_eq!(b.album_target, before + 1);
    assert_eq!(
        b.handle_key(KeyPress::repeated(Key::Space), &s),
        Action::None
    );
    assert_eq!(
        b.handle_key(KeyPress::repeated(Key::Char('m')), &s),
        Action::None
    );
    assert_eq!(
        b.handle_key(KeyPress::repeated(Key::Digit(2)), &s),
        Action::None
    );
}

#[test]
fn rebase_keeps_front_target_and_focus_on_insertion_before_front_while_scoped() {
    // Build old snapshot with Artist A owning albums 2001 ("Blue") and 2008 ("Glass").
    let old = catalogue();
    let artist_a = old.artists[old.albums[1].artist_idx as usize].id;
    let mut b = Browse::new(&old);
    b.open_artist(artist_a, ScopeOrigin::Albums, &old);
    b.set_front(0, &old); // "Blue" (id 11)
    b.album_target = 1; // "Glass" (id 16)
    b.key(Key::Down, &old); // focus track 0 of "Blue"
    let front_id = old.albums[b.front(&old).unwrap() as usize].id;
    let focused_track = b.track_focus_id.unwrap();
    let rev_before = b.order_rev;

    // Build new snapshot inserting an earlier (1995) album for Artist A ("Aardvark")
    // AND a new track 0 before the focused track in "Blue".
    let mut artists: Vec<RawArtist> = old
        .artists
        .iter()
        .map(|a| RawArtist {
            id: a.id,
            name: a.name.clone(),
            sort_name: a.name.clone(),
        })
        .collect();
    // Also insert a new artist before Artist A.
    artists.push(RawArtist {
        id: ArtistId(99),
        name: Arc::from("000 First"),
        sort_name: Arc::from("000 First"),
    });

    let mut albums: Vec<RawAlbum> = old
        .albums
        .iter()
        .map(|a| RawAlbum {
            id: a.id,
            title: a.title.clone(),
            artist: old.artists[a.artist_idx as usize].id,
            year: a.year,
            cover: a.cover,
            palette: a.palette.clone(),
        })
        .collect();
    albums.push(RawAlbum {
        id: AlbumId(99),
        title: Arc::from("Aardvark"),
        artist: artist_a,
        year: Some(1995),
        cover: None,
        palette: None,
    });
    albums.push(RawAlbum {
        id: AlbumId(98),
        title: Arc::from("000 Debut"),
        artist: ArtistId(99),
        year: Some(1990),
        cover: None,
        palette: None,
    });

    let mut tracks: Vec<RawTrack> = old
        .tracks
        .iter()
        .map(|t| RawTrack {
            id: t.id,
            path: t.path.clone(),
            title: t.title.clone(),
            artist: t.artist.clone(),
            album: old.albums[t.album as usize].id,
            track_no: t.track_no,
            disc_no: t.disc_no,
            year: t.year,
            original_year: t.year,
            genre: t.genre.clone(),
            duration_ms: t.duration_ms,
            format: t.format,
        })
        .collect();
    // Insert track_no 0 into "Blue" (id 11) so old track 0 shifts to index 1.
    tracks.push(RawTrack {
        id: TrackId(900),
        path: Arc::from(PathBuf::from("/catalogue/Blue/00.flac")),
        title: Arc::from("Blue Intro"),
        artist: Arc::from("Artist A"),
        album: front_id,
        track_no: Some(0),
        disc_no: None,
        year: Some(2001),
        original_year: Some(2001),
        genre: None,
        duration_ms: 60_000,
        format: AudioFormat::Flac,
    });
    // Tracks for new albums.
    tracks.push(RawTrack {
        id: TrackId(901),
        path: Arc::from(PathBuf::from("/catalogue/Aardvark/01.flac")),
        title: Arc::from("Aardvark 1"),
        artist: Arc::from("Artist A"),
        album: AlbumId(99),
        track_no: Some(1),
        disc_no: None,
        year: Some(1995),
        original_year: Some(1995),
        genre: None,
        duration_ms: 120_000,
        format: AudioFormat::Flac,
    });
    tracks.push(RawTrack {
        id: TrackId(902),
        path: Arc::from(PathBuf::from("/catalogue/000/01.flac")),
        title: Arc::from("000 1"),
        artist: Arc::from("000 First"),
        album: AlbumId(98),
        track_no: Some(1),
        disc_no: None,
        year: Some(1990),
        original_year: Some(1990),
        genre: None,
        duration_ms: 120_000,
        format: AudioFormat::Flac,
    });

    let new = Snapshot::from_parts(tracks, albums, artists, 2);
    b.rebase(&old, &new);

    // Order revised because an earlier album was inserted in Artist A's scope.
    assert!(b.order_rev > rev_before);
    // Front stayed on "Blue" (now slot 1 of [Aardvark, Blue, Glass]).
    assert_eq!(b.album_id, Some(front_id));
    let new_front = b.front(&new).unwrap();
    assert_eq!(new.albums[new_front as usize].id, front_id);
    assert_eq!(b.order(&new).slot(new_front), Some(1));
    // Target stayed on "Glass" (now slot 2 of [Aardvark, Blue, Glass]).
    assert_eq!(b.album_target, 2);
    // Track focus shifted from row 0 to row 1 (same TrackId).
    assert_eq!(b.track_focus_id, Some(focused_track));
    assert_eq!(b.song_focus, Some(1));
    // Artist focus stayed on Artist A (shifted from 0 to 1 because "000 First" sorted first).
    assert_eq!(b.artist_focus_id, Some(artist_a));
    assert_eq!(b.artist_focus, 1);
}

#[test]
fn rebase_handles_removal_of_final_item_and_vanished_scope() {
    // 1. Removal of final item in a 2-album scope -> falls back to slot 0.
    let old = catalogue();
    let artist_a = old.artists[old.albums[1].artist_idx as usize].id;
    let glass_id = old.albums[6].id;
    let mut b = Browse::new(&old);
    b.open_artist(artist_a, ScopeOrigin::Albums, &old);
    b.set_front(1, &old); // "Glass" (final item in Artist A's scope)
    b.album_target = 1;

    // Remove "Glass" (id 16).
    let remaining_albums: Vec<RawAlbum> = old
        .albums
        .iter()
        .filter(|a| a.id != glass_id)
        .map(|a| RawAlbum {
            id: a.id,
            title: a.title.clone(),
            artist: old.artists[a.artist_idx as usize].id,
            year: a.year,
            cover: a.cover,
            palette: a.palette.clone(),
        })
        .collect();
    let remaining_tracks: Vec<RawTrack> = old
        .tracks
        .iter()
        .filter(|t| old.albums[t.album as usize].id != glass_id)
        .map(|t| RawTrack {
            id: t.id,
            path: t.path.clone(),
            title: t.title.clone(),
            artist: t.artist.clone(),
            album: old.albums[t.album as usize].id,
            track_no: t.track_no,
            disc_no: t.disc_no,
            year: t.year,
            original_year: t.year,
            genre: t.genre.clone(),
            duration_ms: t.duration_ms,
            format: t.format,
        })
        .collect();
    let artists: Vec<RawArtist> = old
        .artists
        .iter()
        .map(|a| RawArtist {
            id: a.id,
            name: a.name.clone(),
            sort_name: a.name.clone(),
        })
        .collect();

    let mid = Snapshot::from_parts(remaining_tracks, remaining_albums, artists.clone(), 2);
    b.rebase(&old, &mid);
    assert_eq!(
        *b.view(),
        View::Albums {
            scope: Some(artist_a)
        }
    );
    assert_eq!(b.front(&mid), mid.album_by_id(old.albums[1].id));
    assert_eq!(b.album_target, 0);

    // 2. Now remove Artist A's last remaining album ("Blue") while inside Listening over Artist A's scope!
    b.key(Key::Char('f'), &mid);
    assert!(matches!(b.view(), View::Listening { .. }));
    let blue_id = old.albums[1].id;
    let no_a_albums: Vec<RawAlbum> = mid
        .albums
        .iter()
        .filter(|a| a.id != blue_id)
        .map(|a| RawAlbum {
            id: a.id,
            title: a.title.clone(),
            artist: mid.artists[a.artist_idx as usize].id,
            year: a.year,
            cover: a.cover,
            palette: a.palette.clone(),
        })
        .collect();
    let no_a_tracks: Vec<RawTrack> = mid
        .tracks
        .iter()
        .filter(|t| mid.albums[t.album as usize].id != blue_id)
        .map(|t| RawTrack {
            id: t.id,
            path: t.path.clone(),
            title: t.title.clone(),
            artist: t.artist.clone(),
            album: mid.albums[t.album as usize].id,
            track_no: t.track_no,
            disc_no: t.disc_no,
            year: t.year,
            original_year: t.year,
            genre: t.genre.clone(),
            duration_ms: t.duration_ms,
            format: t.format,
        })
        .collect();
    let no_a = Snapshot::from_parts(no_a_tracks, no_a_albums, artists, 3);
    b.rebase(&mid, &no_a);

    // Listening origin left the vanished artist scope!
    assert_eq!(
        *b.view(),
        View::Listening {
            origin: Box::new(View::Albums { scope: None })
        }
    );
    assert!(b.front(&no_a).is_some());
    assert_eq!(b.artist_focus_id, None); // vanished artist focus cleared

    // 3. Removal of the final remaining item in the whole library -> empty, no fake first record.
    let empty = synthetic(0, 4);
    b.rebase(&no_a, &empty);
    assert_eq!(b.front(&empty), None);
    assert_eq!(b.album_id, None);
    assert_eq!(b.album_target, 0);
}

#[test]
fn temporary_search_order_and_rebase() {
    let s = catalogue();
    let mut b = Browse::new(&s);
    let rev0 = b.order_rev;
    b.song_focus = Some(1);
    b.track_focus_id = Some(s.tracks[0].id);
    let found = Arc::new(Order::from_rows(vec![2, 5], &s));
    b.set_search_order(found.clone(), &s);
    assert!(b.order_rev > rev0);
    assert!(Arc::ptr_eq(&b.order(&s), &found), "the worker's own, not a copy");
    assert_eq!((b.song_focus, b.track_focus_id), (None, None), "they were of another record");
    assert_eq!(b.order(&s).rows(), &[2, 5]);
    assert_eq!(b.album_ids_in_scope(&s).as_ref(), &[2, 5]);
    assert_eq!(b.front(&s), Some(2));
    assert!(matches!(b.key(Key::Right, &s), Action::ShowAlbum(5)));
    b.set_front(1, &s);
    assert_eq!(b.front(&s), Some(5));
    b.album_target = 1;

    // The same records again leave the covers alone, and the record in front stays there.
    let rev = b.order_rev;
    b.set_search_order(Arc::new(Order::from_rows(vec![2, 5], &s)), &s);
    assert_eq!((b.order_rev, b.front(&s), b.album_target), (rev, Some(5), 1));
    b.set_search_order(Arc::new(Order::from_rows(vec![1, 2, 5], &s)), &s);
    assert_eq!((b.order_rev, b.front(&s), b.album_target), (rev + 1, Some(5), 2));

    // Nothing found is no record at all, until something is.
    b.set_search_order(Arc::new(Order::from_rows(vec![], &s)), &s);
    assert!(b.order(&s).is_empty());
    assert_eq!(b.front(&s), None);
    b.set_search_order(Arc::new(Order::from_rows(vec![2, 5], &s)), &s);
    assert_eq!(b.front(&s), Some(2));
    b.set_front(1, &s);

    // Esc clears temporary search order and restores full Albums at album 5.
    b.key(Key::Esc, &s);
    assert!(!b.has_search_order());
    assert_eq!(b.front(&s), Some(5));
    assert_eq!(b.album_target, 5);

    // Order is re-exported from phlow_ui.
    let ord = Order::from_rows(vec![1, 6], &s);
    assert_eq!(ord.album(1), Some(6));
}

#[test]
fn song_row_focus_navigation_and_playback() {
    let s = catalogue();
    let mut b = Browse::new(&s);
    b.set_front(1, &s); // "Blue" has 6 tracks
    b.album_target = 1;

    // Down from cover enters songs at index 0.
    assert_eq!(b.key(Key::Down, &s), Action::None);
    assert_eq!(b.focus, Focus::Row);
    assert_eq!(b.song_focus, Some(0));
    assert_eq!(
        b.track_focus_id,
        Some(s.tracks[s.albums[1].tracks[0] as usize].id)
    );

    // While focused on a song row, Left/Right do not browse albums.
    assert_eq!(b.key(Key::Right, &s), Action::None);
    assert_eq!(b.album_target, 1);

    // Down advances within tracks; End jumps to last track; Home jumps to first.
    b.key(Key::Down, &s);
    assert_eq!(b.song_focus, Some(1));
    assert_eq!(
        b.key(Key::Enter, &s),
        Action::PlayAlbum {
            album: 1,
            from_track: 1
        }
    );
    b.key(Key::End, &s);
    assert_eq!(b.song_focus, Some(5));
    b.key(Key::Home, &s);
    assert_eq!(b.song_focus, Some(0));

    // Up from song 0 returns focus to cover surface.
    b.key(Key::Up, &s);
    assert_eq!(b.song_focus, None);
    assert_eq!(b.track_focus_id, None);
    assert_eq!(b.focus, Focus::Surface);
}

#[test]
fn shift_arrows_and_songs_view_rebase_by_id() {
    let old = Arc::new(catalogue());
    let mut b = Browse::new(&old);

    // ShiftLeft / ShiftRight control previous/next song and ignore repeats.
    assert_eq!(b.key(Key::ShiftLeft, &old), Action::PreviousSong);
    assert_eq!(b.key(Key::ShiftRight, &old), Action::NextSong);
    assert_eq!(
        b.handle_key(KeyPress::repeated(Key::ShiftRight), &old),
        Action::None
    );

    // Switch to Songs view (key 3), select a track, and verify rebase tracks its TrackId.
    assert_eq!(b.key(Key::Digit(3), &old), Action::SetView(View::Songs));
    sort_songs(&mut b, &old);
    b.key(Key::Down, &old);
    b.key(Key::Down, &old);
    let selected_tid = b.songs.selected.unwrap();
    let old_pos = b.songs.selected_row().unwrap();

    // Insert a new artist "000 AAA" with one track that sorts before everything in DEFAULT_SONGS_ORDER.
    let mut artists: Vec<RawArtist> = old
        .artists
        .iter()
        .map(|a| RawArtist {
            id: a.id,
            name: a.name.clone(),
            sort_name: a.name.clone(),
        })
        .collect();
    artists.push(RawArtist {
        id: ArtistId(500),
        name: Arc::from("000 AAA"),
        sort_name: Arc::from("000 AAA"),
    });
    let mut albums: Vec<RawAlbum> = old
        .albums
        .iter()
        .map(|a| RawAlbum {
            id: a.id,
            title: a.title.clone(),
            artist: old.artists[a.artist_idx as usize].id,
            year: a.year,
            cover: a.cover,
            palette: a.palette.clone(),
        })
        .collect();
    albums.push(RawAlbum {
        id: AlbumId(500),
        title: Arc::from("000 Album"),
        artist: ArtistId(500),
        year: Some(1980),
        cover: None,
        palette: None,
    });
    let mut tracks: Vec<RawTrack> = old
        .tracks
        .iter()
        .map(|t| RawTrack {
            id: t.id,
            path: t.path.clone(),
            title: t.title.clone(),
            artist: t.artist.clone(),
            album: old.albums[t.album as usize].id,
            track_no: t.track_no,
            disc_no: t.disc_no,
            year: t.year,
            original_year: t.year,
            genre: t.genre.clone(),
            duration_ms: t.duration_ms,
            format: t.format,
        })
        .collect();
    tracks.push(RawTrack {
        id: TrackId(5000),
        path: Arc::from(PathBuf::from("/000/01.flac")),
        title: Arc::from("000 Song"),
        artist: Arc::from("000 AAA"),
        album: AlbumId(500),
        track_no: Some(1),
        disc_no: None,
        year: Some(1980),
        original_year: Some(1980),
        genre: None,
        duration_ms: 100_000,
        format: AudioFormat::Flac,
    });
    let new = Arc::new(Snapshot::from_parts(tracks.clone(), albums.clone(), artists.clone(), 2));
    b.rebase(&old, &new);
    assert_eq!(b.songs.selected_row(), Some(old_pos), "the table changes once it is sorted");
    sort_songs(&mut b, &new);
    assert_eq!(b.songs.selected, Some(selected_tid));
    assert_eq!(b.songs.selected_row(), Some(old_pos + 1));

    // Remove the selected track -> Songs selection clears cleanly.
    tracks.retain(|t| t.id != selected_tid);
    let removed = Arc::new(Snapshot::from_parts(tracks, albums, artists, 3));
    b.rebase(&new, &removed);
    sort_songs(&mut b, &removed);
    assert_eq!(b.songs.selected, None);
    assert_eq!(b.songs.selected_row(), None);
}

#[test]
fn initial_queue_cues_on_first_usable_selection_never_on_refresh_or_after_explicit_play() {
    // 1. Starts empty -> does not cue; first usable snapshot via rebase -> cues once; later refresh -> none.
    let empty = synthetic(0, 1);
    let cat = catalogue();
    let mut b = Browse::new(&empty);
    let mut key = 1;
    assert!(b.initial_queue(&empty, &mut key).is_none());

    b.rebase(&empty, &cat);
    assert!(b.front(&cat).is_some());
    let first_cue = b.initial_queue(&cat, &mut key);
    assert!(matches!(
        first_cue,
        Some(AudioCmd::Replace {
            start: 1,
            play: false,
            ..
        })
    ));
    // Rebase to another snapshot -> never cues again.
    let cat2 = catalogue();
    b.rebase(&cat, &cat2);
    assert!(b.initial_queue(&cat2, &mut key).is_none());

    // 2. Explicit playback before initial_queue suppresses opening cue.
    let mut b2 = Browse::new(&cat);
    assert!(matches!(b2.key(Key::Enter, &cat), Action::PlayAlbum { .. }));
    assert!(b2.initial_queue(&cat, &mut key).is_none());
}

#[test]
fn queue_for_album_mints_distinct_occurrence_keys_for_repeated_tracks() {
    let s = catalogue();
    let mut key = 10;
    let first = queue_for_album(&s, 1, &mut key);
    let second = queue_for_album(&s, 1, &mut key);
    assert_eq!(first.len(), s.albums[1].tracks.len());
    assert_eq!(second.len(), first.len());
    assert_eq!(key, 10 + (first.len() * 2) as u64);
    for (a, b) in first.iter().zip(second.iter()) {
        assert_eq!(a.track, b.track);
        assert_eq!(a.path, b.path);
        assert_ne!(a.key, b.key);
    }
    // Single-track album cues start=0, play=false.
    let artists = vec![RawArtist {
        id: ArtistId(1),
        name: Arc::from("Solo"),
        sort_name: Arc::from("Solo"),
    }];
    let albums = vec![RawAlbum {
        id: AlbumId(1),
        title: Arc::from("Single"),
        artist: ArtistId(1),
        year: Some(2024),
        cover: None,
        palette: None,
    }];
    let tracks = vec![RawTrack {
        id: TrackId(1),
        path: Arc::from(PathBuf::from("/single/01.flac")),
        title: Arc::from("Only Song"),
        artist: Arc::from("Solo"),
        album: AlbumId(1),
        track_no: Some(1),
        disc_no: None,
        year: Some(2024),
        original_year: None,
        genre: None,
        duration_ms: 180_000,
        format: AudioFormat::Flac,
    }];
    let single = Snapshot::from_parts(tracks, albums, artists, 1);
    let mut bs = Browse::new(&single);
    let Some(AudioCmd::Replace { items, start, play }) = bs.initial_queue(&single, &mut key) else {
        panic!("expected single-track cue");
    };
    assert_eq!(items.len(), 1);
    assert_eq!((start, play), (0, false));
}

// ---- Fix round 1 ----

#[test]
fn album_browsing_survives_picking_a_song_in_listening() {
    // Albums -> F -> Down -> F -> Right must still browse albums.
    let s = catalogue();
    let mut b = Browse::new(&s);
    let start = b.album_target;
    assert_eq!(b.key(Key::Char('f'), &s), Action::ToggleListening);
    b.key(Key::Down, &s);
    assert_eq!(b.key(Key::Char('f'), &s), Action::ToggleListening);
    assert_eq!(b.focus, Focus::Surface);
    let expected = (start as usize + 1).min(s.albums.len() - 1) as u32;
    assert!(
        matches!(b.key(Key::Right, &s), Action::ShowAlbum(a) if a == b.order(&s).album(expected as usize).unwrap())
    );
    assert_eq!(b.album_target, expected);
}

#[test]
fn shift_with_arrows_means_previous_and_next_song() {
    let s = catalogue();
    let mut b = Browse::new(&s);
    let target = b.album_target;
    assert_eq!(
        b.handle_key(KeyPress::shifted(Key::Left), &s),
        Action::PreviousSong
    );
    assert_eq!(
        b.handle_key(KeyPress::shifted(Key::Right), &s),
        Action::NextSong
    );
    assert_eq!(b.album_target, target);
}

#[test]
fn esc_in_artists_returns_to_albums_at_selected_record() {
    let s = catalogue();
    let mut b = Browse::new(&s);
    b.set_front(3, &s);
    b.album_target = 3;
    assert_eq!(b.key(Key::Digit(2), &s), Action::SetView(View::Artists));
    assert_eq!(
        b.key(Key::Esc, &s),
        Action::SetView(View::Albums { scope: None })
    );
    assert_eq!(b.front(&s), Some(3));
    assert_eq!(b.album_target, 3);
}

#[test]
fn slash_asks_for_search_and_changes_nothing() {
    let s = catalogue();
    let mut b = Browse::new(&s);
    let artist_a = s.artists[s.albums[1].artist_idx as usize].id;
    b.open_artist(artist_a, ScopeOrigin::Albums, &s);
    b.key(Key::Char('f'), &s);
    let before = (b.view().clone(), b.focus, b.order_rev);
    assert!(matches!(before.0, View::Listening { .. }));
    assert_eq!(b.key(Key::Slash, &s), Action::OpenSearch);
    // So that the search can go back to all of this.
    assert!(!b.search_open);
    assert_eq!((b.view().clone(), b.focus, b.order_rev), before);
}

#[test]
fn going_back_to_a_place_leaves_everything_else() {
    let s = catalogue();
    let mut b = Browse::new(&s);
    let artist = s.artists[0].id;
    b.open_artist(artist, ScopeOrigin::Directory, &s);
    b.set_front(1, &s);
    b.album_target = 1;
    b.key(Key::Down, &s);
    b.key(Key::Down, &s);
    let seen = |b: &Browse| {
        let focus = (b.focus, b.song_focus, b.track_focus_id, b.artist_focus, b.artist_focus_id);
        (b.view().clone(), b.scope_origin, b.album_id, b.album_target, focus)
    };
    let was = seen(&b);
    assert_eq!((b.focus, b.song_focus), (Focus::Row, Some(1)));
    let place = b.place();

    // Elsewhere: the cue is out, music plays, and another record is in front.
    assert!(b.initial_queue(&s, &mut 1).is_some());
    b.mark_explicit_playback();
    b.set_search_order(Arc::new(Order::from_rows(vec![2, 5], &s)), &s);
    b.set_front(1, &s);
    let rev = b.order_rev;
    b.go_back(&place, &s);
    assert_eq!(seen(&b), was);
    assert!(!b.has_search_order());
    assert_eq!(b.order(&s).rows(), s.artist_order(0).rows());
    assert!(b.order_rev > rev, "the covers are others again");
    assert!(b.explicit_playback());
    assert!(b.initial_queue(&s, &mut 1).is_none());

    // With the same covers, they need not be set again.
    let rev = b.order_rev;
    b.key(Key::Esc, &s);
    b.go_back(&place, &s);
    let twice = b.order_rev;
    assert!(twice > rev);
    b.go_back(&place, &s);
    assert_eq!(b.order_rev, twice);
}

#[test]
fn a_place_follows_the_library() {
    let s = catalogue();
    let mut b = Browse::new(&s);
    b.open_artist(s.artists[0].id, ScopeOrigin::Directory, &s);
    b.set_front(1, &s);
    b.album_target = 1;
    let (was, mut place) = (b.album_id, b.place());
    let new = snapshot_with_prepended_album(&s, 2);
    place.rebase(&s, &new);
    b.adopt(&s, &new);
    b.key(Key::Digit(1), &new);
    b.set_front(0, &new);
    b.go_back(&place, &new);
    assert_eq!(b.album_id, was);
    assert_eq!(b.order(&new).album(b.album_target as usize), b.front(&new));

    // From before there was any music, it is wherever the music opens.
    let empty = Snapshot::from_parts(vec![], vec![], vec![], 0);
    let mut b = Browse::new(&empty);
    let mut place = b.place();
    place.rebase(&empty, &s);
    b.adopt(&empty, &s);
    b.go_back(&place, &s);
    assert_eq!(b.front(&s), s.opening);
}

#[test]
fn opening_cue_needs_unique_access_and_a_clone_cannot_cue_twice() {
    // `initial_queue` and `mark_explicit_playback` take `&mut self`: no hidden interior mutability.
    let _: fn(&mut Browse, &Snapshot, &mut u64) -> Option<AudioCmd> = Browse::initial_queue;
    let _: fn(&mut Browse) = Browse::mark_explicit_playback;
    let s = catalogue();
    let mut b = Browse::new(&s);
    let mut key = 0;
    assert!(b.initial_queue(&s, &mut key).is_some());
    let mut c = b.clone();
    assert!(c.initial_queue(&s, &mut key).is_none());
    assert!(b.initial_queue(&s, &mut key).is_none());
}

/// What a worker does for the window: sorts `s` as the headers ask.
fn sort_songs(b: &mut Browse, s: &Arc<Snapshot>) {
    let done = b.songs.sort(s).run();
    assert!(b.songs.finish(done).0);
}

#[test]
fn enter_plays_the_songs_in_the_order_on_screen() {
    let s = Arc::new(catalogue());
    let mut b = Browse::new(&s);
    b.key(Key::Digit(3), &s);
    // Before the first order is there the keys do nothing.
    assert_eq!((b.key(Key::Down, &s), b.songs.selected), (Action::None, None));
    assert_eq!(b.key(Key::Enter, &s), Action::None);
    sort_songs(&mut b, &s);
    assert_eq!(b.key(Key::Enter, &s), Action::None, "nothing is selected");
    assert!(!b.explicit_playback());
    b.key(Key::Down, &s);
    b.key(Key::Down, &s);
    assert_eq!(b.songs.selected_row(), Some(1));
    // Another order was asked for, but this one is still what shows.
    b.songs.click(Column::Title, false);
    b.songs.click(Column::Title, false);
    let job = b.songs.sort(&s);
    assert_eq!(b.key(Key::Enter, &s), Action::PlaySongs { start: 1 });
    assert!(b.explicit_playback());
    let id = b.songs.selected;
    b.songs.finish(job.run());
    let row = b.songs.selected_row().unwrap();
    assert_ne!(row, 1);
    assert_eq!((b.key(Key::Enter, &s), b.songs.selected), (Action::PlaySongs { start: row }, id));
    assert_eq!(b.handle_key(KeyPress::repeated(Key::Enter), &s), Action::None);
}

#[test]
fn esc_leaves_the_songs_for_the_albums() {
    let s = catalogue();
    let mut b = Browse::new(&s);
    let front = b.front(&s);
    b.key(Key::Digit(3), &s);
    assert_eq!(b.key(Key::Esc, &s), Action::SetView(View::Albums { scope: None }));
    assert_eq!(b.front(&s), front);
}

/// The first library with music starts the browsing afresh, but not the sorts:
/// the empty one's may still be out, and must not pass for a new one.
#[test]
fn a_sort_of_the_library_before_never_shows() {
    let (empty, full) = (Arc::new(synthetic(0, 1)), Arc::new(synthetic(40, 7)));
    let mut b = Browse::new(&empty);
    let old = b.songs.sort(&empty);
    b.adopt(&empty, &full);
    let new = b.songs.sort(&full);
    assert!(b.songs.finish(new.run()).0);
    assert!(!b.songs.finish(old.run()).0);
    assert_eq!(b.songs.table().unwrap().len(), 40);
}

#[test]
fn scoped_order_is_built_once_not_per_front_call() {
    let s = catalogue();
    let mut b = Browse::new(&s);
    let artist_a = s.artists[s.albums[1].artist_idx as usize].id;
    b.set_view(
        View::Albums {
            scope: Some(artist_a),
        },
        &s,
    );
    assert_eq!(
        b.view(),
        &View::Albums {
            scope: Some(artist_a)
        }
    );
    let first = b.order(&s);
    b.front(&s);
    b.key(Key::Right, &s);
    assert!(Arc::ptr_eq(&first, &b.order(&s)));
    assert_eq!(first.rows(), &[1, 6]);
}

#[test]
fn only_the_first_library_with_music_opens_afresh() {
    let empty = synthetic(0, 1);
    let full = synthetic(40, 7);
    let mut key = 0;
    let mut b = Browse::new(&empty);

    // The first snapshots may be empty; the first with music opens on its opening album.
    b.adopt(&empty, &empty);
    b.adopt(&empty, &full);
    assert_eq!(b.album_id, full.opening.map(|a| full.albums[a as usize].id));
    assert!(b.initial_queue(&full, &mut key).is_some());

    // The library goes away (an unplugged drive) and comes back: the view stays and
    // the queue is not cued again.
    b.set_view(View::Songs, &full);
    b.adopt(&full, &empty);
    b.adopt(&empty, &full);
    assert_eq!(*b.view(), View::Songs);
    assert!(b.album_id.is_some());
    assert!(b.initial_queue(&full, &mut key).is_none(), "cued a second time");
}

#[test]
fn q_in_listening_goes_to_the_queue_beside_the_record() {
    let s = catalogue();
    let mut b = Browse::new(&s);
    b.key(Key::Char('f'), &s);
    assert_eq!(b.key(Key::Char('q'), &s), Action::FocusQueue);
    assert!(!b.queue_open, "it is there already");
    assert_eq!(b.focus, Focus::Surface);
    assert!(matches!(b.view(), View::Listening { .. }));
    // Nothing has to be closed before the view is left.
    assert_eq!(b.key(Key::Esc, &s), Action::ToggleListening);
}

#[test]
fn keys_in_listening_walk_the_queue_and_leave_the_album_alone() {
    let s = catalogue();
    let mut b = Browse::new(&s);
    let (target, front) = (b.album_target, b.album_id);
    b.key(Key::Char('f'), &s);
    for key in [Key::Up, Key::Down, Key::Home, Key::End, Key::PageUp, Key::PageDown, Key::Enter] {
        assert_eq!(b.key(key, &s), Action::WalkQueue(key));
    }
    assert_eq!(b.handle_key(KeyPress::repeated(Key::Down), &s), Action::WalkQueue(Key::Down));
    assert_eq!(b.handle_key(KeyPress::repeated(Key::Enter), &s), Action::None, "a held Enter picks once");
    for key in [Key::Left, Key::Right, Key::Char('a')] {
        assert_eq!(b.key(key, &s), Action::None, "{key:?}");
    }
    assert_eq!((b.song_focus, b.track_focus_id), (None, None));
    assert_eq!((b.album_target, b.album_id), (target, front));
    assert!(!b.explicit_playback(), "the queue says whether something plays");
}

#[test]
fn an_open_queue_takes_the_walking_keys_and_lets_the_deck_have_its_own() {
    let s = catalogue();
    let mut b = Browse::new(&s);
    let target = b.album_target;
    assert_eq!(b.key(Key::Char('q'), &s), Action::ToggleQueue);
    for key in [Key::Up, Key::Down, Key::Home, Key::End, Key::PageUp, Key::PageDown, Key::Enter] {
        assert_eq!(b.key(key, &s), Action::WalkQueue(key));
    }
    assert_eq!(b.key(Key::Space, &s), Action::TogglePlay);
    assert_eq!(b.key(Key::ShiftRight, &s), Action::NextSong);
    assert_eq!(b.key(Key::ShiftLeft, &s), Action::PreviousSong);
    assert_eq!(b.key(Key::Char('m'), &s), Action::ToggleMute);
    // Everything else waits until it is closed.
    for key in [Key::Left, Key::Right, Key::Digit(2), Key::Slash, Key::Char('f'), Key::Char('a')] {
        assert_eq!(b.key(key, &s), Action::None, "{key:?}");
    }
    // Only the shortcuts open over it, and it is there again after them.
    for close in [Key::Question, Key::Esc] {
        assert_eq!(b.key(Key::Question, &s), Action::ToggleHelp);
        assert_eq!(b.key(Key::Down, &s), Action::None);
        assert!(b.queue_open && b.help_open);
        assert_eq!(b.key(close, &s), Action::ToggleHelp);
        assert!(b.queue_open && !b.help_open);
        assert_eq!(b.key(Key::Down, &s), Action::WalkQueue(Key::Down));
    }
    assert!(b.queue_open && *b.view() == View::Albums { scope: None } && b.album_target == target);
    assert_eq!(b.key(Key::Char('q'), &s), Action::ToggleQueue);
    assert!(!b.queue_open);
    assert_eq!(b.focus, Focus::Surface);
}

/// One of the artist's records has got a MusicBrainz ID, and the artist another row with it.
#[test]
fn an_artist_who_is_joined_with_another_row_keeps_the_place() {
    let dir = tempfile::tempdir().unwrap();
    let db = phlow_library::Db::open(dir.path()).unwrap();
    let art = phlow_library::ArtStore::open(dir.path()).unwrap();
    db.conn()
        .execute_batch(
            "INSERT INTO artist (id, key, name, sort_name) VALUES
                 (1, 'name:ann', 'Ann', 'Ann'), (2, 'mbid:x', 'Ann', 'Ann'), (3, 'name:bo', 'Bo', 'Bo');
             INSERT INTO album (id, key, title, artist_id) VALUES (1, 'a', 'One', 1), (2, 'b', 'Two', 1), (3, 'c', 'Else', 3);
             INSERT INTO file (id, path, size, mtime_ns, status) VALUES
                 (1, '/1', 1, 1, 'present'), (2, '/2', 1, 1, 'present'), (3, '/3', 1, 1, 'present');
             INSERT INTO track (id, file_id, title, artist, album_id, added_ns) VALUES
                 (1, 1, 'x', 'x', 1, 1), (2, 2, 'y', 'y', 2, 1), (3, 3, 'z', 'z', 3, 1);",
        )
        .unwrap();
    let old = Snapshot::build(&db, &art, 1).unwrap();
    db.conn().execute("UPDATE album SET artist_id = 2 WHERE id = 2", []).unwrap();
    let new = Snapshot::build(&db, &art, 2).unwrap();
    let place = SavedBrowse { view: SavedView::Albums, album_id: Some(AlbumId(2)), artist_id: Some(ArtistId(1)) };
    let mut b = Browse::restored(&old, Some(place));
    assert_eq!(b.view(), &View::Albums { scope: Some(ArtistId(1)) });
    b.rebase(&old, &new);
    assert_eq!(b.view(), &View::Albums { scope: Some(ArtistId(2)) });
    assert_eq!(b.order(&new).len(), 2);
    // The same at the next start.
    let b = Browse::restored(&new, Some(place));
    assert_eq!(b.view(), &View::Albums { scope: Some(ArtistId(2)) });
}
