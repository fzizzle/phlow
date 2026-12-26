use crate::common;

use std::path::Path;
use std::sync::Arc;

use phlow_audio::{AudioCmd, QueueItem, QueueKey};
use phlow_library::TrackId;
use phlow_ui::listening::{
    LANE_HEADER_HEIGHT, QUEUE_END_HEIGHT, QUEUE_ROW_HEIGHT, QUEUE_SEP_HEIGHT,
    QueueFocus, current, focus_after_remove, pick_action, pick_tooltip, popover_layout,
    popover_close, queue_body_layout, remove_tooltip, shade_rise, show_queue_volume, stage_layout, stage_shade,
    upcoming, visible_upcoming_range, volume_parts,
};
use phlow_ui::header::Rect;
use phlow_ui::player::deck;
use phlow_ui::{Browse, Key, ScopeOrigin, View, frame};

fn items(n: usize) -> Vec<QueueItem> {
    (0..n)
        .map(|i| QueueItem {
            key: QueueKey((i + 1) as u64),
            track: TrackId((i + 100) as i64),
            path: Arc::from(Path::new("/test/song.flac")),
        })
        .collect()
}

fn repeated_items() -> Vec<QueueItem> {
    let same = TrackId(777);
    (1..=5)
        .map(|k| QueueItem {
            key: QueueKey(k),
            track: same,
            path: Arc::from(Path::new("/test/repeat.flac")),
        })
        .collect()
}

#[test]
fn upcoming_excludes_current_and_past() {
    assert_eq!(upcoming(&items(5), Some(1)).len(), 3);
    assert_eq!(upcoming(&items(5), None).len(), 5);
    assert_eq!(upcoming(&items(5), Some(4)).len(), 0);
    assert_eq!(upcoming(&items(5), Some(99)).len(), 0);
    assert_eq!(upcoming(&[], None).len(), 0);
}

#[test]
fn out_of_range_cursor_shows_nothing() {
    let it = items(5);
    for bad in [Some(5), Some(99), Some(usize::MAX)] {
        assert!(current(&it, bad).is_none());
        assert!(upcoming(&it, bad).is_empty());
        assert!(pick_action(&it, bad, it[0].key).is_none());
        assert_eq!(focus_after_remove(&it, bad, it[0].key), None);

        let mut focus = QueueFocus::default();
        assert!(!focus.set(it[0].key, &it, bad));
        assert_eq!(focus.focus_current(&it, bad), None);
        assert_eq!(focus.visible_index(&it, bad), None);
        assert_eq!(focus.step(&it, bad, 1), None);

        // Existing focus clears instead of landing on past rows when cursor goes out of range.
        assert!(focus.set(it[2].key, &it, Some(1)));
        assert_eq!(focus.reconcile(&it, bad), None);
        assert_eq!(focus.key, None);
    }
}

#[test]
fn focus_moves_to_next_valid_row() {
    let it = items(5);
    assert_eq!(focus_after_remove(&it, Some(1), it[3].key), Some(it[4].key));
    assert_eq!(focus_after_remove(&it, Some(1), it[4].key), Some(it[3].key));
    // Removing the only upcoming row falls back to the current row.
    let short = items(3);
    assert_eq!(
        focus_after_remove(&short, Some(1), short[2].key),
        Some(short[1].key)
    );
    // Removing the sole item when no cursor is active leaves no focus target.
    let one = items(1);
    assert_eq!(focus_after_remove(&one, None, one[0].key), None);
}

#[test]
fn leaving_listening_restores_origin() {
    let s = common::catalogue();
    let artist_a = s.artists[0].id;
    let mut b = Browse::new(&s);
    b.open_artist(artist_a, ScopeOrigin::Directory, &s);
    b.key(Key::Right, &s);
    let target_before = b.album_target;
    let front_before = b.album_id;
    let scope_origin_before = b.scope_origin;
    assert_eq!(
        b.view(),
        &View::Albums {
            scope: Some(artist_a)
        }
    );
    assert_eq!(target_before, 1);

    // F opens listening mode and preserves origin.
    b.key(Key::Char('f'), &s);
    assert!(matches!(b.view(), View::Listening { .. }));
    assert_eq!(b.active_scope(), Some(artist_a));

    // F again restores exact scoped view, target, front album, and scope origin.
    b.key(Key::Char('f'), &s);
    assert_eq!(
        b.view(),
        &View::Albums {
            scope: Some(artist_a)
        }
    );
    assert_eq!(b.album_target, target_before);
    assert_eq!(b.album_id, front_before);
    assert_eq!(b.scope_origin, scope_origin_before);

    // Esc also restores the exact origin.
    b.key(Key::Char('f'), &s);
    assert!(matches!(b.view(), View::Listening { .. }));
    b.key(Key::Esc, &s);
    assert_eq!(
        b.view(),
        &View::Albums {
            scope: Some(artist_a)
        }
    );
    assert_eq!(b.album_target, target_before);
    assert_eq!(b.album_id, front_before);
}

#[test]
fn repeated_tracks_are_keyed_by_occurrence() {
    let it = repeated_items();
    assert!(it.iter().all(|o| o.track == TrackId(777)));

    // Cursor on occurrence 2 (index 1): picking occurrence 2 toggles play,
    // picking occurrence 4 jumps specifically to key 4, picking past occurrence 1 does nothing.
    assert!(matches!(
        pick_action(&it, Some(1), QueueKey(2)),
        Some(AudioCmd::Toggle)
    ));
    assert!(matches!(
        pick_action(&it, Some(1), QueueKey(4)),
        Some(AudioCmd::Jump(QueueKey(4)))
    ));
    assert!(pick_action(&it, Some(1), QueueKey(1)).is_none());

    // Focus stays pinned to occurrence 4 (not occurrence 3 or 5) even when occurrence 3 is removed.
    let mut focus = QueueFocus::default();
    focus.set(QueueKey(4), &it, Some(1));
    assert_eq!(focus.key, Some(QueueKey(4)));
    let mut after_remove_3 = it.clone();
    after_remove_3.remove(2); // removes QueueKey(3), same TrackId(777)
    assert_eq!(focus.reconcile(&after_remove_3, Some(1)), Some(QueueKey(4)));
    assert_eq!(focus.visible_index(&after_remove_3, Some(1)), Some(1));

    // focus_after_remove distinguishes occurrences of the same TrackId.
    assert_eq!(
        focus_after_remove(&it, Some(1), QueueKey(4)),
        Some(QueueKey(5))
    );
    assert_eq!(
        focus_after_remove(&it, Some(1), QueueKey(5)),
        Some(QueueKey(4))
    );
}

#[test]
fn disappearing_focus_target_falls_back_to_nearest_valid_row() {
    let it = items(5);
    let mut focus = QueueFocus::default();

    // Focus the middle future row (key 4, visible row 2 = current + key 3 + key 4).
    focus.set(it[3].key, &it, Some(1));
    assert_eq!(focus.visible_index(&it, Some(1)), Some(2));

    // Case 1: target disappears in place -> lands on key 5 which slid into slot 2.
    let mut without_4 = it.clone();
    without_4.remove(3);
    assert_eq!(focus.reconcile(&without_4, Some(1)), Some(it[4].key));
    assert_eq!(focus.visible_index(&without_4, Some(1)), Some(2));

    // Case 2: now focused on last row (key 5) and it also disappears -> clamps to key 3 (slot 1).
    let mut without_4_5 = without_4.clone();
    without_4_5.remove(3);
    assert_eq!(focus.reconcile(&without_4_5, Some(1)), Some(it[2].key));
    assert_eq!(focus.visible_index(&without_4_5, Some(1)), Some(1));

    // Case 3: cursor advances so key 3 is now current (slot 0).
    assert_eq!(focus.reconcile(&without_4_5, Some(2)), Some(it[2].key));
    assert_eq!(focus.visible_index(&without_4_5, Some(2)), Some(0));

    // Case 4: focused key passes into history (cursor jumps to index 3 of full `it`).
    focus.set(it[2].key, &it, Some(1));
    assert_eq!(focus.reconcile(&it, Some(3)), Some(it[4].key));

    // Case 5: queue empties completely -> focus clears to None.
    assert_eq!(focus.reconcile(&[], None), None);
    assert_eq!(focus.key, None);
}

#[test]
fn queue_volume_control_follows_980_breakpoint() {
    for w in [
        360.0, 420.0, 840.0, 899.0, 900.0, 979.0, 980.0, 1280.0, 1600.0,
    ] {
        let f = frame(w, 1000.0);
        let expected = w < 980.0;
        assert_eq!(show_queue_volume(&f), expected, "width {w}");
        assert_eq!(show_queue_volume(&f), !deck(&f).volume, "width {w}");
        assert_eq!(stage_layout(&f, true).show_volume, expected, "stage {w}");
        assert_eq!(
            popover_layout(&f, true, 4).show_volume,
            expected,
            "popover {w}"
        );
    }
}

#[test]
fn listening_stage_matches_opus_geometry() {
    // Wide: 1600 x 1000
    let fw = frame(1600.0, 1000.0);
    let sw = stage_layout(&fw, true);
    assert_eq!(sw.stage.w, 1320.0);
    assert_eq!(sw.stage.x, 140.0);
    assert_eq!(sw.stage.y, 80.0);
    assert_eq!(sw.stage.h, fw.player_top - 104.0);
    assert_eq!(sw.art.w, 680.0);
    assert_eq!(sw.art.h, 680.0);
    assert_eq!(sw.lane.h, 680.0 + 98.0);
    assert_eq!(sw.lane_header.h, LANE_HEADER_HEIGHT);
    assert!(sw.lane.x > sw.art.x + sw.art.w);
    assert!(sw.lane.x > sw.title.x + sw.title.w);
    assert!(sw.lane.y + sw.lane.h <= fw.player_top);
    // Stage queue shares the same body split as the popover.
    assert_eq!(sw.queue, queue_body_layout(sw.queue.body, true));
    assert!(sw.queue.current_row.is_some());
    assert!(sw.queue.separator.is_some());
    assert!(sw.queue.list.h > 0.0);
    let sw_no_cur = stage_layout(&fw, false);
    assert_eq!(sw_no_cur.queue.current_row, None);
    assert_eq!(sw_no_cur.queue.separator, None);
    assert_eq!(sw_no_cur.queue.list, sw_no_cur.queue.body);

    // Compact: 840 x 1400
    let fc = frame(840.0, 1400.0);
    let sc = stage_layout(&fc, true);
    assert_eq!(sc.stage.x, 16.0);
    assert_eq!(sc.stage.y, 64.0);
    assert_eq!(sc.stage.w, 808.0);
    assert_eq!(sc.stage.h, fc.player_top - 76.0);
    assert_eq!(sc.art.w, 360.0);
    assert_eq!(sc.art.h, 360.0);
    assert!(sc.lane.y > sc.album.y + sc.album.h);
    assert!(sc.lane.y + sc.lane.h <= fc.player_top);
    assert_eq!(sc.queue, queue_body_layout(sc.queue.body, true));

    // Compact: 420 x 880
    let fnarrow = frame(420.0, 880.0);
    let sn = stage_layout(&fnarrow, true);
    assert_eq!(sn.art.w, 278.0);
    assert!(sn.lane.y > sn.album.y + sn.album.h);
    assert!(sn.queue.body.h > 200.0);

    // Short compact window shrinks big art down to 128 px floor.
    let fshort = frame(420.0, 560.0);
    let ss = stage_layout(&fshort, true);
    assert_eq!(ss.art.w, 128.0);
}

#[test]
fn queue_popover_matches_opus_sheet_geometry() {
    for (w, h, expected_w) in [
        (1600.0, 1000.0, 416.0),
        (840.0, 1400.0, 416.0),
        (420.0, 880.0, 396.0),
    ] {
        let f = frame(w, h);
        let p = popover_layout(&f, true, 12);
        let deck_right = (f.w + f.player_w) / 2.0;
        assert_eq!(p.panel.w, expected_w, "{w}x{h}");
        assert_eq!(p.panel.x + p.panel.w, deck_right, "right edge {w}x{h}");
        assert_eq!(p.panel.y + p.panel.h, f.player_top - 12.0, "bottom {w}x{h}");
        assert!(p.panel.h <= 520.0_f32.min(f.player_top - 36.0) + 0.01);
        assert_eq!(p.queue, queue_body_layout(p.queue.body, true));
        assert!(p.queue.current_row.is_some());
        assert!(p.queue.separator.is_some());
        assert!(p.queue.list.h > 0.0);
        assert_eq!(p.header.h, 56.0);
    }

    // Short queue shrinks panel height to fit content instead of forcing 520 px.
    let f = frame(1600.0, 1000.0);
    let p_one = popover_layout(&f, true, 1);
    let expected_h = 56.0 + QUEUE_ROW_HEIGHT + QUEUE_SEP_HEIGHT + QUEUE_ROW_HEIGHT + 12.0;
    assert_eq!(p_one.panel.h, expected_h);

    // Empty upcoming uses end-of-queue row height.
    let p_end = popover_layout(&f, true, 0);
    let expected_end_h = 56.0 + QUEUE_ROW_HEIGHT + QUEUE_SEP_HEIGHT + QUEUE_END_HEIGHT + 12.0;
    assert_eq!(p_end.panel.h, expected_end_h);

    // Without a current track, the body contains only the upcoming list.
    let p_no_cur = popover_layout(&f, false, 3);
    assert_eq!(p_no_cur.queue, queue_body_layout(p_no_cur.queue.body, false));
    assert_eq!(p_no_cur.queue.current_row, None);
    assert_eq!(p_no_cur.queue.separator, None);
}

#[test]
fn upcoming_virtualisation_handles_large_queues_without_cap() {
    assert_eq!(visible_upcoming_range(0, 0.0, 400.0, 2), 0..0);
    assert_eq!(visible_upcoming_range(5, 0.0, 400.0, 2), 0..5);

    // 200,000 upcoming items: virtualisation reaches the tail without any 400-row cap.
    let count = 200_000usize;
    let near_end_y = 199_990.0 * QUEUE_ROW_HEIGHT;
    let range = visible_upcoming_range(count, near_end_y, 336.0, 2);
    assert_eq!(range, 199_988..199_998);
}

#[test]
fn queue_focus_steps_through_queue_and_formats_tooltips() {
    let it = items(5);
    assert_eq!(current(&it, Some(1)).map(|o| o.key), Some(it[1].key));

    let mut focus = QueueFocus::default();
    assert_eq!(focus.focus_current(&it, Some(1)), Some(it[1].key));
    assert_eq!(focus.step(&it, Some(1), 1), Some(it[2].key));
    assert_eq!(focus.step(&it, Some(1), 10), Some(it[4].key));
    assert_eq!(focus.step(&it, Some(1), -1), Some(it[3].key));
    assert_eq!(focus.step(&it, Some(1), -100), Some(it[1].key));

    // after_remove moves focus to next valid row and updates remembered slot.
    assert_eq!(focus.after_remove(&it, Some(1), it[3].key), Some(it[4].key));
    assert_eq!(focus.after_remove(&it, Some(1), it[4].key), Some(it[3].key));

    assert_eq!(
        remove_tooltip("Blue Song 1"),
        "Remove Blue Song 1 from queue"
    );
    assert_eq!(pick_tooltip(true, true, "Blue Song 1"), "Pause");
    assert_eq!(pick_tooltip(true, false, "Blue Song 1"), "Play");
    assert_eq!(pick_tooltip(false, true, "Blue Song 2"), "Play Blue Song 2");
}

#[test]
fn the_volume_stands_at_the_end_of_the_queues_header() {
    // Compact: the speaker and the longer rail, 4 px apart.
    let f = frame(840.0, 1400.0);
    let (speaker, rail) = volume_parts(&f, 800.0, 100.0).unwrap();
    assert_eq!(rail, Rect { x: 688.0, y: 88.0, w: 112.0, h: 24.0 });
    assert_eq!(speaker, Some(Rect { x: 640.0, y: 78.0, w: 44.0, h: 44.0 }));
    // Between the two sizes the deck has a speaker and only the rail is missing.
    let f = frame(940.0, 900.0);
    assert!(deck(&f).speaker && !deck(&f).volume);
    assert_eq!(volume_parts(&f, 800.0, 100.0).unwrap().0, None);
    assert_eq!(volume_parts(&frame(980.0, 900.0), 800.0, 100.0), None);

    let panel = Rect { x: 1000.0, y: 200.0, w: 416.0, h: 400.0 };
    assert_eq!(popover_close(panel), Rect { x: 1364.0, y: 209.0, w: 44.0, h: 44.0 });
}

#[test]
fn the_shade_under_the_queue_has_one_soft_edge_and_ends_with_the_window() {
    let f = frame(1600.0, 1000.0);
    let lane = stage_layout(&f, true).lane;
    let s = stage_shade(&f);
    assert!(s.across, "from the side of the record");
    assert_eq!((s.soft.y, s.soft.h, s.full.x + s.full.w, s.full.h), (0.0, f.h, f.w, f.h));
    assert_eq!((s.soft.x + s.soft.w, s.full.x), (lane.x, lane.x), "full under all of the lane");
    let art = stage_layout(&f, true).art;
    assert_eq!(s.soft.x, art.x + art.w / 2.0, "rising from behind the record, too slowly to be seen");

    let f = frame(840.0, 1400.0);
    let lane = stage_layout(&f, true).lane;
    let s = stage_shade(&f);
    assert!(!s.across, "from above when the queue is below");
    assert_eq!((s.soft.x, s.soft.w, s.full.y + s.full.h), (0.0, f.w, f.h));
    assert_eq!((s.soft.y + s.soft.h, s.full.y), (lane.y, lane.y));
    assert!(s.soft.h > 200.0);

    // It neither starts nor stops at an edge of its own.
    assert_eq!((shade_rise(0.0), shade_rise(0.5), shade_rise(1.0)), (0.0, 0.5, 1.0));
    assert!(shade_rise(0.05) < 0.01 && shade_rise(0.95) > 0.99);
}
