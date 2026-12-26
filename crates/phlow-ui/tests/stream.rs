//! One owner asks for covers, keeps them within byte
//! limits and lets them into the texture atlas a few at a time.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use phlow_library::{CoverKey, CoverRequest, VariantSize};
use phlow_ui::light::{Art, RoomLight};
use phlow_ui::art::{bake_dim, bake_reflection};
use phlow_ui::glass::pad_edges;
use phlow_ui::stack::{Baked, CoverStream, Job, Limits, Plan, Reach, SIDE_BYTES, Sprite, SpriteKind, UploadBudget};

use VariantSize::{S128, S256, S512, S1024};

#[test]
fn a_shared_texture_uploads_once_and_the_ninth_waits() {
    let mib = 1 << 20;
    let mut u = UploadBudget::new(8 * mib);
    for i in 0..8 {
        assert!(u.admit(CoverKey(i), VariantSize::S512, mib));
    }
    assert!(u.admit(CoverKey(0), VariantSize::S512, mib));
    assert!(!u.admit(CoverKey(8), VariantSize::S512, mib));
}

#[test]
fn derived_sprites_and_variants_have_distinct_identities() {
    let mib = 1 << 20;
    let mut u = UploadBudget::new(2 * mib);

    // Color and Dim for the same CoverKey + VariantSize are charged separately.
    assert!(u.admit_sprite(CoverKey(1), VariantSize::S512, SpriteKind::Color, mib));
    assert!(u.admit_sprite(CoverKey(1), VariantSize::S512, SpriteKind::Dim, mib));
    // Re-admitting already resident derived sprite is free.
    assert!(u.admit_sprite(CoverKey(1), VariantSize::S512, SpriteKind::Dim, mib));
    // Reflection or a different variant exceeds the 2 MiB frame budget.
    assert!(!u.admit_sprite(CoverKey(1), VariantSize::S512, SpriteKind::Reflection, mib));
    assert!(!u.admit_sprite(CoverKey(1), VariantSize::S256, SpriteKind::Color, mib));

    // Next frame resets per-frame bytes while preserving already-uploaded textures.
    u.next_frame();
    assert_eq!(u.used(), 0);
    assert!(u.admit_sprite(CoverKey(1), VariantSize::S512, SpriteKind::Color, mib));
    assert_eq!(u.used(), 0);
    assert!(u.admit_sprite(CoverKey(1), VariantSize::S512, SpriteKind::Reflection, mib));
    assert_eq!(u.used(), mib);

    // Evicting a sprite makes its next upload count as a first paint again.
    u.evict(CoverKey(1), VariantSize::S512, SpriteKind::Color);
    assert!(u.admit_sprite(CoverKey(1), VariantSize::S512, SpriteKind::Color, mib));
    assert_eq!(u.used(), 2 * mib);
}

// ------------------------------------------------------------------ streaming

const MIB: usize = 1 << 20;

/// A sprite that is only a name and a size.
#[derive(Clone, Debug, PartialEq)]
struct Fake(&'static str, usize);

impl Sprite for Fake {
    fn bytes(&self) -> usize {
        self.1
    }
}

type Stream = CoverStream<Fake>;

fn key(n: usize) -> CoverKey {
    CoverKey(n as u128)
}

fn req(n: usize, size: VariantSize) -> CoverRequest {
    CoverRequest { key: key(n), size }
}

/// `count` records with their own covers, compact reach, 630 device pixels.
fn reach(front: usize, count: usize) -> Reach {
    Reach { front, count, span: 4, travel: 1, face_px: 630.0, rev: 1, hidden: false }
}

fn plan(front: usize, count: usize) -> Plan {
    Plan::new(&reach(front, count), |slot| Some(key(slot)), None, &[])
}

fn bytes(size: VariantSize) -> usize {
    (size.px() * size.px() * 4) as usize
}

/// Bytes of the baked reflection; the rest of [`SIDE_BYTES`] is the side face.
const MIRROR: usize = 13_520;

/// What a worker bakes for `job`, as many bytes as the real thing.
fn bake(job: Job) -> Baked<Fake> {
    let side = |name, bytes| job.derive.then_some(Fake(name, bytes));
    Baked {
        face: Fake("face", bytes(job.size)),
        dim: side("dim", SIDE_BYTES - MIRROR),
        mirror: side("mirror", MIRROR),
    }
}

/// Delivers one cover and its bake. Returns whether the stream kept it.
fn deliver(s: &mut Stream, n: usize, size: VariantSize) -> bool {
    let Some(job) = s.arrived(key(n), size, bytes(size)) else { return false };
    s.baked(job, bake(job))
}

/// Paints records `from..=to` in one frame. Returns what leaves the atlas.
fn paint(s: &mut Stream, from: usize, to: usize) -> Vec<Fake> {
    s.begin_frame();
    for n in from..=to {
        let _ = s.paint(key(n), true);
    }
    s.end_frame()
}

/// The library as the stack sees it: a new batch replaces the queue, and what
/// it replaces is dropped without an answer.
#[derive(Default)]
struct Library(VecDeque<CoverRequest>);

impl Library {
    fn load(&mut self, batch: Option<Vec<CoverRequest>>) {
        if let Some(batch) = batch {
            self.0 = batch.into();
        }
    }
}

#[test]
fn the_front_and_its_room_come_first_and_the_rest_by_distance() {
    let p = Plan::new(&reach(50, 200), |slot| Some(key(slot)), Some(key(7)), &[key(99)]);
    let wants = p.requests();
    assert_eq!(&wants[..4], &[req(50, S256), req(7, S256), req(51, S256), req(49, S256)]);
    let at = |r: CoverRequest| wants.iter().position(|w| *w == r).unwrap_or_else(|| panic!("{r:?} missing"));
    // Every mounted face is readable before the front ones sharpen.
    assert!(at(req(46, S256)) < at(req(50, S512)));
    for n in 47..=53 {
        assert!(at(req(n, S512)) < at(req(99, S128)), "front and three each way get 512");
    }
    assert!(!wants.contains(&req(54, S512)));
    // Five neighbours each way, then 32 ahead in the direction of travel.
    assert!(at(req(45, S256)) < at(req(60, S256)));
    assert!(wants.contains(&req(82, S256)) && !wants.contains(&req(83, S256)));
    assert!(!wants.contains(&req(44, S256)), "nothing is fetched behind");
}

#[test]
fn small_faces_and_shared_art_are_asked_for_once() {
    // A face of 240 device pixels needs no 512.
    let small = Reach { face_px: 240.0, ..reach(5, 10) };
    let p = Plan::new(&small, |slot| Some(key(slot)), None, &[key(5)]);
    assert!(p.requests().iter().all(|r| r.size == S256), "a 256 also serves the thumbnail: {:?}", p.requests());

    // Ten records with two covers between them.
    let p = Plan::new(&reach(5, 10), |slot| Some(key(slot % 2)), Some(key(1)), &[]);
    let mut wants = p.requests();
    wants.sort_by_key(|r| (r.key, r.size.px()));
    assert_eq!(wants, [req(0, S256), req(0, S512), req(1, S256), req(1, S512)]);
}

#[test]
fn a_featured_cover_comes_before_everything_else() {
    // The record that plays is far from the front, and shows large.
    let first = |px: f32, n: usize| plan(50, 200).feature(Some(key(120)), None, px).requests()[..n].to_vec();
    assert_eq!(first(1020.0, 4), [req(120, S256), req(120, S512), req(120, S1024), req(50, S256)]);
    assert_eq!(first(570.0, 3)[2], req(120, S1024));
    // The large cover of an 840 pixel window, at a scale of 1.5.
    assert_eq!(first(540.0, 3), [req(120, S256), req(120, S512), req(50, S256)], "512 is as good there");
    assert_eq!(first(240.0, 2), [req(120, S256), req(50, S256)]);
    // One of the stack's own is still asked for once.
    let wants = plan(5, 10).feature(Some(key(6)), Some(key(6)), 1020.0).requests();
    assert_eq!(&wants[..3], &[req(6, S256), req(6, S512), req(6, S1024)]);
    assert_eq!(wants.iter().filter(|r| r.key == key(6)).count(), 3);
}

#[test]
fn covers_side_by_side_are_there_small_before_they_are_sharp() {
    let view = || plan(5, 10);
    let wants = view().spread(&[key(120), key(6)], &[key(6), key(130)], 340.0).requests();
    assert_eq!(wants[..4], [req(120, S256), req(6, S256), req(120, S512), req(6, S512)]);
    assert_eq!(wants[4], req(130, S256), "what may open next comes after them");
    assert_eq!(wants.iter().filter(|r| **r == req(6, S256)).count(), 1);
    assert!(view().requests().iter().all(|r| wants.contains(r)), "the others are still wanted");
    let small = view().spread(&[key(120)], &[], 230.0).requests();
    assert!(!small.contains(&req(120, S512)));
}

#[test]
fn the_large_face_of_the_next_record_waits_for_all_that_shows() {
    let view = Plan::new(&reach(50, 200), |slot| Some(key(slot)), None, &[key(99)]);
    let wants = view.feature(Some(key(120)), Some(key(130)), 1020.0).requests();
    let now = [S256, S512, S1024].map(|size| req(120, size));
    assert_eq!(wants[..5], [&now[..], &[req(130, S256), req(130, S512)]].concat());
    let at = |r: CoverRequest| wants.iter().position(|w| *w == r).unwrap();
    // It may have to be made first, and that keeps a worker busy.
    assert!(at(req(130, S1024)) > at(req(99, S128)));
    assert!(at(req(130, S1024)) < at(req(45, S256)), "and it is sooner needed than records out of view");
}

#[test]
fn thumbnails_come_in_the_order_of_their_rows() {
    let rows = [key(97), key(51), key(99), key(98)];
    let wants = |hidden| Plan::new(&Reach { hidden, ..reach(50, 200) }, |slot| Some(key(slot)), None, &rows).requests();
    let beside = wants(false);
    let at = |r: CoverRequest| beside.iter().position(|w| *w == r).unwrap_or_else(|| panic!("{r:?} missing"));
    assert!(at(req(50, S512)) < at(req(97, S128)), "the stack is on show");
    assert!(at(req(97, S128)) < at(req(99, S128)) && at(req(99, S128)) < at(req(98, S128)));
    assert!(at(req(98, S128)) < at(req(45, S256)));
    // Over a stack that is not on show they come first, also one that it has.
    assert_eq!(wants(true)[..5], [req(97, S128), req(51, S128), req(99, S128), req(98, S128), req(50, S256)]);
}

#[test]
fn a_large_face_takes_the_place_of_the_smaller_one_once_it_is_there() {
    let mut s = Stream::default();
    let view = || plan(5, 10).feature(Some(key(5)), None, 1020.0);
    let _ = s.demand(view());
    deliver(&mut s, 5, S256);
    deliver(&mut s, 5, S512);
    let shown = |s: &mut Stream| {
        s.begin_frame();
        let face = s.paint(key(5), false).face.unwrap().1;
        (face, s.end_frame().len())
    };
    assert_eq!(shown(&mut s).0, bytes(S512));
    let job = s.arrived(key(5), S1024, bytes(S1024)).unwrap();
    assert_eq!(shown(&mut s).0, bytes(S512), "until it is baked");
    assert!(s.baked(job, bake(job)));
    assert_eq!(shown(&mut s), (bytes(S1024), 1), "and the smaller one leaves the atlas");
    // There is none: what shows stays, and it is not asked for over and over.
    let mut s = Stream::default();
    let _ = s.demand(view());
    deliver(&mut s, 5, S512);
    s.failed(key(5), S1024);
    assert_eq!(shown(&mut s).0, bytes(S512));
    assert!(!s.is_missing(key(5)));
    assert!(s.demand(view()).is_none_or(|batch| !batch.contains(&req(5, S1024))));
}

#[test]
fn a_cover_is_missing_whatever_size_it_was_asked_for_in() {
    for size in [S128, S256, S512] {
        let mut s = Stream::default();
        s.failed(key(1), size);
        assert!(s.is_missing(key(1)), "{size:?}");
        assert!(!s.is_missing(key(2)));
        s.allow_retries();
        assert!(!s.is_missing(key(1)), "it may be there now");
    }
}

#[test]
fn records_without_art_leave_nothing_pending() {
    let mut s = Stream::default();
    let p = Plan::new(&reach(3, 10), |_| None, None, &[]);
    assert_eq!(s.demand(p), None);
    assert!(s.settled());
    assert_eq!((s.cpu_bytes(), s.texture_bytes()), (0, 0));
    let p = Plan::new(&Reach { count: 0, ..reach(0, 0) }, |_| None, None, &[]);
    assert_eq!(s.demand(p), None, "an empty library asks for nothing");
}

#[test]
fn a_batch_is_sent_only_when_the_demand_changes() {
    let mut s = Stream::default();
    let first = s.demand(plan(5, 10)).expect("covers to load");
    assert_eq!(first[0], req(5, S256));
    assert_eq!(s.demand(plan(5, 10)), None, "already queued");
    assert!(deliver(&mut s, 5, S256));
    assert_eq!(s.demand(plan(5, 10)), None, "one answer does not resend the rest");
    // A resize at the same index changes the sizes wanted.
    let small = Plan::new(&Reach { face_px: 200.0, ..reach(5, 10) }, |slot| Some(key(slot)), None, &[]);
    let batch = s.demand(small).expect("the 512s are cancelled");
    assert!(batch.iter().all(|r| r.size == S256) && !batch.contains(&req(5, S256)));
    let batch = s.demand(plan(5, 10)).expect("and asked for again when it grows back");
    assert!(batch.contains(&req(5, S512)));
}

#[test]
fn rapid_a_b_a_ends_with_a_and_nothing_left_marked_loading() {
    let one = |n: usize| Plan::new(&Reach { count: 1, ..reach(0, 1) }, move |_| Some(key(n)), None, &[]);
    let mut s = Stream::default();
    let mut library = Library::default();
    library.load(s.demand(one(1)));
    library.load(s.demand(one(2)));
    // B's answer is on its way when the owner turns back to A.
    let late = library.0.pop_front().unwrap();
    library.load(s.demand(one(1)));
    assert_eq!(library.0, [req(1, S256), req(1, S512)], "A is asked for again");
    assert_eq!(s.arrived(late.key, late.size, bytes(S256)), None, "B is dropped before baking");
    while let Some(r) = library.0.pop_front() {
        let n = r.key.0 as usize;
        assert!(deliver(&mut s, n, r.size));
        library.load(s.demand(one(1)));
    }
    s.begin_frame();
    assert_eq!(s.paint(key(1), false).face.unwrap().1, bytes(S512));
    let _ = s.end_frame();
    assert!(s.settled());
}

#[test]
fn work_that_became_obsolete_while_baking_is_dropped() {
    let mut s = Stream::default();
    let _ = s.demand(plan(0, 200));
    let job = s.arrived(key(0), S256, bytes(S256)).unwrap();
    assert!(s.cpu_bytes() >= bytes(S256), "the pending buffer counts");
    let _ = s.demand(plan(150, 200));
    assert!(!s.baked(job, Baked { face: Fake("face", bytes(S256)), dim: None, mirror: None }));
    assert_eq!(s.cpu_bytes(), 0);
}

#[test]
fn a_late_small_cover_never_replaces_a_better_one() {
    let mut s = Stream::default();
    let _ = s.demand(plan(5, 10));
    let small = s.arrived(key(5), S256, bytes(S256)).unwrap();
    assert!(deliver(&mut s, 5, S512));
    let late = Baked { face: Fake("late", bytes(S256)), dim: Some(Fake("dim", 100)), mirror: None };
    assert!(!s.baked(small, late), "the small face is dropped");
    assert_eq!(s.arrived(key(5), S256, bytes(S256)), None);
    s.begin_frame();
    let shown = s.paint(key(5), true);
    assert_eq!(shown.face.unwrap().1, bytes(S512));
    assert!(shown.dim.is_some(), "but the side face baked with it is kept");
    // And the pair of side sprites is never baked twice for one cover.
    let _ = s.demand(plan(4, 10));
    let a = s.arrived(key(4), S256, bytes(S256)).unwrap();
    let b = s.arrived(key(4), S512, bytes(S512)).unwrap();
    assert_eq!((a.derive, b.derive), (true, false));
}

#[test]
fn a_small_source_answers_for_its_rung() {
    // 300 px art has no 512: the library answers the 512 request with less.
    let mut s = Stream::default();
    let _ = s.demand(plan(5, 6));
    let job = s.arrived(key(5), S512, bytes(S256)).unwrap();
    assert!(s.baked(job, Baked { face: Fake("face", bytes(S256)), dim: None, mirror: None }));
    if let Some(batch) = s.demand(plan(5, 6)) {
        assert!(batch.iter().all(|r| r.key != key(5)), "it is not asked for again: {batch:?}");
    }
}

#[test]
fn the_old_face_stays_until_the_better_one_is_uploaded() {
    let mut s = Stream::default();
    let _ = s.demand(plan(5, 10));
    let _ = deliver(&mut s, 5, S256);
    s.begin_frame();
    assert_eq!(s.paint(key(5), true).face.unwrap().1, bytes(S256));
    assert!(s.end_frame().is_empty());
    // Seven and a half faces' worth of other uploads leave no room for a 512.
    for n in 0..9 {
        let _ = s.demand(plan(n.min(8), 10));
    }
    let _ = s.demand(plan(5, 10));
    let _ = deliver(&mut s, 5, S512);
    s.begin_frame();
    s.reserve(8 * MIB - bytes(S256));
    assert_eq!(s.paint(key(5), true).face.unwrap().1, bytes(S256), "still the old one");
    assert!(s.deferred(), "and a frame is owed");
    let _ = s.end_frame();
    s.begin_frame();
    assert_eq!(s.paint(key(5), true).face.unwrap().1, bytes(S512));
    assert_eq!(s.end_frame(), [Fake("face", bytes(S256))], "the old one leaves the atlas");
    assert!(!s.deferred());
}

#[test]
fn first_paints_stop_at_8_mib_a_frame() {
    let mut s = Stream::default();
    let _ = s.demand(plan(5, 11));
    for n in 0..11 {
        // Every face the library had answered as a full megabyte.
        if let Some(job) = s.arrived(key(n), S512, bytes(S512)) {
            let _ = s.baked(job, Baked { face: Fake("face", MIB), dim: None, mirror: None });
        } else if let Some(job) = s.arrived(key(n), S256, bytes(S512)) {
            let _ = s.baked(job, Baked { face: Fake("face", MIB), dim: None, mirror: None });
        }
    }
    let painted = |s: &mut Stream| {
        s.begin_frame();
        let shown = (0..11).filter(|n| s.paint(key(*n), false).face.is_some()).count();
        let _ = s.end_frame();
        shown
    };
    let first = painted(&mut s);
    assert_eq!(first, 8);
    assert!(s.deferred());
    assert_eq!(painted(&mut s), 11, "what is uploaded costs nothing the next frame");
    assert!(!s.deferred());
    assert_eq!(s.texture_bytes(), 11 * MIB);
}

#[test]
fn the_farthest_unpinned_covers_leave_first_and_pins_never_do() {
    let mut s = Stream::with_limits(Limits { cpu: 6 * MIB, ..Limits::default() });
    let _ = s.demand(plan(100, 200));
    let far = [105, 106, 107, 110, 120];
    for n in far {
        assert!(deliver(&mut s, n, S256));
    }
    for n in 97..=103 {
        assert!(deliver(&mut s, n, S512), "the mounted 512s fit only if others go");
    }
    assert!(s.has(key(100), S512) && s.has(key(97), S512) && s.has(key(103), S512), "pinned");
    assert!(!s.has(key(120), S256), "the farthest went first");
    assert!(s.cpu_bytes() >= 7 * MIB, "pins may exceed the limit; nothing else is left");
    assert!(far.iter().all(|n| !s.has(key(*n), S256)));
    // Over the limit, nothing more is fetched ahead.
    let batch = s.demand(plan(100, 200)).unwrap_or_default();
    assert!(batch.iter().all(|r| (96..=104).contains(&(r.key.0 as usize))), "{batch:?}");
}

#[test]
fn idle_sprites_leave_the_atlas_before_gpui_takes_them() {
    // Room for four idle faces and their reflections.
    let mut s = Stream::with_limits(Limits { idle: 4 * (bytes(S256) + MIRROR), ..Limits::default() });
    let _ = s.demand(plan(3, 60));
    for n in 0..8 {
        let _ = deliver(&mut s, n, S256);
    }
    s.begin_frame();
    for n in 0..8 {
        let _ = s.paint(key(n), false);
    }
    assert!(s.end_frame().is_empty());
    // Only the record at 7 is painted now: seven quarter megabytes are idle.
    s.begin_frame();
    let _ = s.paint(key(7), false);
    let gone = s.end_frame();
    assert_eq!(gone.iter().filter(|f| f.0 == "face").count(), 3, "down to four idle");
    assert_eq!(s.texture_bytes() / bytes(S256), 5);
    assert!(s.has(key(0), S256), "the pixels stay: coming back is one upload");
}

#[test]
fn the_atlas_keeps_to_its_budget_and_pins_stay() {
    let one = bytes(S256) + SIDE_BYTES;
    let mut s = Stream::with_limits(Limits { textures: 11 * one, ..Limits::default() });
    // Records 0 to 7 are mounted, 8 to 13 are fetched ahead. All get painted.
    let _ = s.demand(plan(3, 60));
    for n in 0..14 {
        assert!(deliver(&mut s, n, S256));
    }
    assert!(paint(&mut s, 0, 13).is_empty(), "what is on screen stays, whatever the budget");
    assert_eq!(s.texture_bytes(), 14 * one);
    let gone = paint(&mut s, 0, 3);
    assert_eq!(gone.len(), 9, "face, side face and reflection of the three farthest: {gone:?}");
    assert_eq!(s.texture_bytes(), 11 * one);
    assert!((0..14).all(|n| s.has(key(n), S256)), "their pixels stay in memory");
    let before = s.texture_bytes();
    let _ = paint(&mut s, 10, 10);
    assert_eq!(s.texture_bytes(), before, "the next nearest never left");

    // With room for less than the pins, only the pins are left.
    let mut s = Stream::with_limits(Limits { textures: 2 * one, ..Limits::default() });
    let _ = s.demand(plan(3, 60));
    for n in 0..14 {
        assert!(deliver(&mut s, n, S256));
    }
    let _ = paint(&mut s, 0, 13);
    let _ = paint(&mut s, 0, 0);
    assert_eq!(s.texture_bytes(), 8 * one);
    assert!(paint(&mut s, 0, 0).is_empty(), "and nothing more is dropped");
}

#[test]
fn side_sprites_count_while_they_are_baked_and_planned() {
    let cover = image::RgbaImage::from_pixel(256, 256, image::Rgba([1, 2, 3, 255]));
    let real = |img: &image::RgbaImage| pad_edges(img).as_raw().len();
    assert_eq!(real(&bake_reflection(&cover)), MIRROR);
    assert_eq!(real(&bake_dim(&cover)) + MIRROR, SIDE_BYTES);

    let mut s = Stream::default();
    let _ = s.demand(plan(5, 10));
    let small = s.arrived(key(5), S256, bytes(S256)).unwrap();
    assert_eq!(s.cpu_bytes(), bytes(S256) + SIDE_BYTES);
    let _ = s.arrived(key(5), S512, bytes(S512)).unwrap();
    assert_eq!(s.cpu_bytes(), bytes(S256) + SIDE_BYTES + bytes(S512), "baked once, counted once");
    assert!(s.baked(small, bake(small)));
    assert_eq!(s.cpu_bytes(), bytes(S256) + SIDE_BYTES + bytes(S512));

    // The plan asks for no more than would fit once it is all baked.
    let cpu = 16 * MIB;
    let mut s = Stream::with_limits(Limits { cpu, ..Limits::default() });
    let batch = s.demand(plan(100, 200)).unwrap();
    let cost = |r: &CoverRequest| bytes(r.size) + if r.size == S256 { SIDE_BYTES } else { 0 };
    let total: usize = batch.iter().map(cost).sum();
    assert!(total <= cpu, "{total} of {cpu}");
    assert!(total + bytes(S256) + SIDE_BYTES > cpu, "and fills what there is");
}

#[test]
fn a_long_browse_keeps_only_what_is_near() {
    let mut s = Stream::default();
    let mut library = Library::default();
    let mut gone = 0;
    for front in (10..190).step_by(6) {
        loop {
            let view = Plan::new(&Reach { travel: 1, ..reach(front, 200) }, |slot| Some(key(slot)), None, &[]);
            library.load(s.demand(view));
            gone += paint(&mut s, front - 4, front + 4).len();
            let Some(r) = library.0.pop_front() else { break };
            let _ = deliver(&mut s, r.key.0 as usize, r.size);
        }
        assert!(s.settled(), "at {front}");
        assert!(s.cpu_bytes() <= 24 * MIB, "{} at {front}", s.cpu_bytes());
        assert!(s.texture_bytes() <= 24 * MIB, "{} at {front}", s.texture_bytes());
        assert!((front - 3..=front + 16).filter(|n| *n < 200).all(|n| s.has(key(n), S256)), "at {front}");
    }
    assert!(gone > 0, "what was passed leaves the atlas too");
}

#[test]
fn a_settled_view_reaches_zero_pending_work_with_little_memory() {
    let mut s = Stream::with_limits(Limits { cpu: 14 * MIB, ..Limits::default() });
    let mut library = Library::default();
    // Browsing on leaves covers behind that are nearer than those fetched ahead.
    for front in [20, 30, 31, 90, 80] {
        let mut answers = 0;
        loop {
            let view = Plan::new(&Reach { travel: 1, ..reach(front, 200) }, |slot| Some(key(slot)), None, &[]);
            library.load(s.demand(view));
            let _ = paint(&mut s, front - 4, front + 4);
            let Some(r) = library.0.pop_front() else { break };
            let _ = deliver(&mut s, r.key.0 as usize, r.size);
            answers += 1;
            assert!(answers < 100, "still loading {r:?} at {front}");
        }
        assert!(s.settled(), "at {front}");
        assert!(s.cpu_bytes() <= 14 * MIB, "{} at {front}", s.cpu_bytes());
        assert!(s.has(key(front + 6), S256), "some are fetched ahead");
    }
}

#[test]
fn a_cover_whose_small_bake_was_discarded_still_gets_its_side_sprites() {
    let mut s = Stream::default();
    let _ = s.demand(plan(5, 10));
    let small = s.arrived(key(5), S256, bytes(S256)).unwrap();
    let large = s.arrived(key(5), S512, bytes(S512)).unwrap();
    assert!(small.derive && !large.derive);
    // The stack leaves while both bake, and is back before the second is done.
    let _ = s.demand(plan(150, 200));
    assert!(!s.baked(small, bake(small)));
    let _ = s.demand(plan(5, 10));
    assert!(s.baked(large, bake(large)));

    let batch = s.demand(plan(5, 10)).expect("the small one again");
    assert_eq!(batch.iter().filter(|r| r.key == key(5)).collect::<Vec<_>>(), [&req(5, S256)]);
    let _ = deliver(&mut s, 5, S256);
    s.begin_frame();
    let shown = s.paint(key(5), true);
    assert_eq!(shown.face.unwrap().1, bytes(S512));
    assert!(shown.dim.is_some() && shown.mirror.is_some());
    let _ = s.end_frame();
    let left = s.demand(plan(5, 10)).unwrap_or_default();
    assert!(left.iter().all(|r| r.key != key(5)), "{left:?}");
}

#[test]
fn a_failed_cover_is_not_asked_for_again_until_the_library_changes() {
    let mut s = Stream::default();
    let _ = s.demand(plan(0, 1));
    s.failed(key(0), S256);
    s.failed(key(0), S512);
    assert!(s.is_missing(key(0)));
    assert_eq!(s.demand(plan(0, 1)), None);
    assert!(s.settled());
    s.allow_retries();
    assert!(!s.is_missing(key(0)));
    assert_eq!(s.demand(plan(0, 1)), Some(vec![req(0, S256), req(0, S512)]));
}

/// The re-review's case: the room asks for A, a stack batch replaces that
/// request before A is answered, and A's field must still arrive.
#[test]
fn the_rooms_request_survives_a_stack_batch() {
    let t = Instant::now();
    let a = Art { key: key(1), bg: [1, 2, 3], light: false, tinge: None };
    let mut room: RoomLight<&str> = RoomLight::new(false);
    let mut s = Stream::default();
    let mut library = Library::default();

    // Alone in the stack's demand, the room's cover is asked for.
    assert_eq!(room.select(Some(a), "flat", t), Some(key(1)));
    let none = Reach { count: 0, ..reach(0, 0) };
    library.load(s.demand(Plan::new(&none, |_| None, room.waiting(), &[])));
    assert_eq!(library.0, [req(1, S256)]);

    // The stack moves somewhere else entirely and replaces the batch.
    let far = Plan::new(&reach(150, 200), |slot| Some(key(slot)), room.waiting(), &[]);
    library.load(s.demand(far));
    assert!(library.0.contains(&req(1, S256)), "the room's request is in every batch");
    assert_eq!(room.select(Some(a), "flat", t), None, "still in flight");

    // So A is answered, and its field shows.
    while let Some(r) = library.0.pop_front() {
        if let Some(bake) = room.cover(r.key) {
            assert!(room.baked(bake, "a", t));
        }
    }
    let t = t + Duration::from_secs(1);
    assert_eq!(room.sample(t).unwrap().to, "a");
    assert_eq!(room.waiting(), None);

    // The room moves on: its old cover is no longer anybody's demand.
    let b = Art { key: key(2), ..a };
    let _ = room.select(Some(b), "flat", t);
    let _ = room.select(None, "flat", t);
    assert_eq!(room.waiting(), None);
    assert_eq!(room.select(Some(b), "flat", t), None);
    assert_eq!(room.waiting(), Some(key(2)), "wanted again: asked for again");
}
