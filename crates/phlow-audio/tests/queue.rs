use phlow_audio::{KeySeq, PrevAction, Queue, QueueItem, Ramp, cube_gain};
use phlow_library::TrackId;
use std::path::Path;
use std::sync::{Arc, LazyLock};

static KEYS: LazyLock<KeySeq> = LazyLock::new(KeySeq::new);

fn item(track: i64) -> QueueItem {
    KEYS.item(TrackId(track), Arc::from(Path::new(&format!("/music/{track}.mp3"))))
}

fn q3() -> Queue {
    let mut q = Queue::default();
    q.replace(vec![item(1), item(2), item(3)], 0);
    q
}

/// The same song as the first entry, queued again as a new occurrence.
fn dup_of_first() -> Vec<QueueItem> {
    vec![item(1)]
}

#[test]
fn previous_restarts_after_three_seconds() {
    let mut q = q3();
    q.next();
    assert_eq!(q.previous(3_500), PrevAction::Restart);
    assert_eq!(q.cursor(), Some(1));
    assert_eq!(q.previous(1_000), PrevAction::Previous);
    assert_eq!(q.cursor(), Some(0));
}

#[test]
fn previous_at_the_first_entry_restarts() {
    let mut q = q3();
    assert_eq!(q.previous(0), PrevAction::Restart);
    assert_eq!(q.cursor(), Some(0));
}

#[test]
fn next_is_none_at_last() {
    let mut q = q3();
    q.next();
    q.next();
    assert!(q.next().is_none());
    assert_eq!(q.cursor(), Some(2));
}

#[test]
fn append_keeps_cursor_and_keys_unique() {
    let mut q = q3();
    q.append(dup_of_first());
    assert_eq!(q.cursor(), Some(0));
    assert_eq!(q.items()[0].track, q.items()[3].track);
    assert_ne!(q.items()[0].key, q.items()[3].key);
}

#[test]
fn append_to_an_empty_queue_leaves_no_cursor() {
    let mut q = Queue::default();
    q.append(vec![item(9)]);
    assert_eq!(q.cursor(), None);
    assert!(q.current().is_none());
}

#[test]
fn remove_only_future() {
    let mut q = q3();
    q.next();
    let cur = q.current().unwrap().key;
    assert!(!q.remove(cur));
    let past = q.items()[0].key;
    assert!(!q.remove(past));
    let fut = q.items()[2].key;
    assert!(q.remove(fut));
    assert_eq!(q.items().len(), 2);
    assert_eq!(q.cursor(), Some(1));
}

#[test]
fn jump_and_peek_follow_keys() {
    let mut q = q3();
    let third = q.items()[2].key;
    assert_eq!(q.peek_next().unwrap().key, q.items()[1].key);
    assert!(q.jump(third));
    assert_eq!(q.cursor(), Some(2));
    assert!(q.peek_next().is_none());
    assert!(!q.jump(KEYS.next()));
}

#[test]
fn replace_clamps_the_start_and_snapshots_share_storage() {
    let mut q = Queue::default();
    q.replace(vec![item(1), item(2)], 7);
    assert_eq!(q.cursor(), Some(1));
    let a = q.snapshot();
    let b = q.snapshot();
    assert!(Arc::ptr_eq(&a, &b));
    q.replace(Vec::new(), 0);
    assert_eq!(q.cursor(), None);
}

#[test]
fn keys_come_from_one_monotonic_sequence() {
    let seq = KeySeq::new();
    let a = seq.next();
    let b = seq.clone().next();
    assert!(b.0 > a.0);
}

/// Keys of a queue that is built elsewhere come before those asked for later.
#[test]
fn a_block_of_keys_is_reserved_at_once() {
    let seq = KeySeq::new();
    let before = seq.next();
    let block = seq.reserve(3);
    let after = seq.next();
    let keys: Vec<u64> = block.map(|k| k.0).collect();
    assert_eq!(keys, [before.0 + 1, before.0 + 2, before.0 + 3]);
    assert_eq!(after.0, before.0 + 4);
    assert_eq!(seq.reserve(0).count(), 0);
}

#[test]
fn cube_law() {
    assert_eq!(cube_gain(0.5), 0.125);
    assert_eq!(cube_gain(1.0), 1.0);
    assert_eq!(cube_gain(0.0), 0.0);
    assert_eq!(cube_gain(2.0), 1.0);
}

#[test]
fn ramp_is_linear_per_frame_and_shared_across_channels() {
    // 15 ms at 1 kHz is 15 frames.
    let mut r = Ramp::new(1_000);
    assert_eq!(r.current(), 1.0);
    r.set_target(0.0);
    let mut buf = vec![1.0f32; 2 * 20];
    r.apply(&mut buf, 2);
    for f in buf.as_chunks::<2>().0 {
        assert_eq!(f[0], f[1], "channels of one frame share a gain");
    }
    assert_eq!(buf[0], 1.0);
    assert!((buf[2] - (1.0 - 1.0 / 15.0)).abs() < 1e-6, "second frame {}", buf[2]);
    assert!(buf[2 * 14] > 0.0);
    assert!(buf[2 * 15..].iter().all(|v| *v == 0.0));
    assert_eq!(r.current(), 0.0);
}

#[test]
fn ramp_at_rest_is_exact() {
    let mut r = Ramp::new(44_100);
    let mut buf = vec![0.25f32, -0.5, 0.75];
    r.apply(&mut buf, 1);
    assert_eq!(buf, vec![0.25, -0.5, 0.75]);
}

fn tracks(q: &Queue) -> Vec<i64> {
    q.items().iter().map(|i| i.track.0).collect()
}

#[test]
fn insert_goes_after_its_anchor_and_never_before_what_plays() {
    let mut q = q3();
    q.next();
    let keys: Vec<_> = q.items().iter().map(|i| i.key).collect();
    assert!(q.insert(vec![item(4)], None));
    assert_eq!((tracks(&q), q.cursor()), (vec![1, 2, 4, 3], Some(1)));
    assert!(q.insert(vec![item(5), item(6)], Some(keys[2])));
    assert_eq!(tracks(&q), [1, 2, 4, 3, 5, 6]);
    // An anchor that has passed, or is gone, means next.
    assert!(q.insert(vec![item(7)], Some(keys[0])));
    assert!(q.insert(vec![item(8)], Some(item(9).key)));
    assert_eq!((tracks(&q), q.cursor()), (vec![1, 2, 8, 7, 4, 3, 5, 6], Some(1)));
    assert!(!q.insert(vec![], None));
}

#[test]
fn only_what_is_to_come_moves() {
    let mut q = Queue::default();
    q.replace((1..=5).map(item).collect(), 1);
    let keys: Vec<_> = q.items().iter().map(|i| i.key).collect();
    assert!(!q.move_after(keys[0], None) && !q.move_after(keys[1], Some(keys[4])), "past and present stay");
    assert!(!q.move_after(keys[2], None) && !q.move_after(keys[3], Some(keys[2])) && !q.move_after(keys[3], Some(keys[3])));
    assert!(q.move_after(keys[4], None));
    assert_eq!(tracks(&q), [1, 2, 5, 3, 4]);
    assert!(q.move_after(keys[4], Some(keys[3])));
    assert_eq!((tracks(&q), q.cursor()), (vec![1, 2, 3, 4, 5], Some(1)));
}

#[test]
fn what_was_to_come_can_be_put_back_without_what_has_played_since() {
    let mut q = Queue::default();
    q.replace((1..=4).map(item).collect(), 0);
    let before = q.items()[1..].to_vec();
    q.remove(before[1].key);
    q.next();
    assert!(q.set_upcoming(before.clone()));
    assert_eq!((tracks(&q), q.cursor()), (vec![1, 2, 3, 4], Some(1)));
    assert!(!q.set_upcoming(before), "it is so already");
    assert!(q.set_upcoming(vec![]));
    assert_eq!(tracks(&q), [1, 2]);
}
