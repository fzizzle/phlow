use crate::common;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, TryRecvError};
use phlow_library::engine::{EngineHooks, TestGate, spawn_with_hooks};
use phlow_library::{
    ArtStore, CoverKey, CoverRequest, Db, LibraryCmd, LibraryConfig, LibraryEvent, LibraryHandle,
    SearchStamp, Snapshot, VariantSize, scan, spawn,
};

fn copy_dir_recursive(src: &Path, dst: &Path) {
    std::fs::create_dir_all(dst).unwrap();
    for entry in std::fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        let target = dst.join(entry.file_name());
        if path.is_dir() {
            copy_dir_recursive(&path, &target);
        } else {
            std::fs::copy(&path, &target).unwrap();
        }
    }
}

fn scanned_once() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let lib = dir.path().join("lib");
    copy_dir_recursive(&common::fixture_root(), &lib);
    let mut db = Db::open(&data).unwrap();
    let art = ArtStore::open(&data).unwrap();
    scan(
        &mut db,
        &art,
        std::slice::from_ref(&lib),
        &AtomicBool::new(false),
        &mut |_| {},
    )
    .unwrap();
    (dir, data, lib)
}

fn wait_for(
    rx: &Receiver<LibraryEvent>,
    timeout: Duration,
    mut pred: impl FnMut(&LibraryEvent) -> bool,
) -> Option<LibraryEvent> {
    let deadline = Instant::now() + timeout;
    loop {
        let rem = deadline.checked_duration_since(Instant::now())?;
        match rx.recv_timeout(rem) {
            Ok(ev) => {
                if pred(&ev) {
                    return Some(ev);
                }
            }
            Err(_) => return None,
        }
    }
}

fn running_engine_with_hooks(
    hooks: EngineHooks,
) -> (
    tempfile::TempDir,
    LibraryHandle,
    Receiver<LibraryEvent>,
    PathBuf,
    Arc<Snapshot>,
) {
    let (dir, data, lib) = scanned_once();
    let (h, rx) = spawn_with_hooks(
        LibraryConfig {
            data_dir: data,
            roots: vec![lib.clone()],
        },
        hooks,
    );
    let mut snap: Option<Arc<Snapshot>> = None;
    let finished = wait_for(&rx, Duration::from_secs(3), |e| {
        if let LibraryEvent::Snapshot(s) = e {
            snap = Some(s.clone());
        }
        matches!(e, LibraryEvent::ScanFinished(_))
    });
    assert!(finished.is_some(), "initial reconcile scan did not finish");
    (dir, h, rx, lib, snap.expect("initial snapshot missing"))
}

fn running_engine() -> (
    tempfile::TempDir,
    LibraryHandle,
    Receiver<LibraryEvent>,
    PathBuf,
    Arc<Snapshot>,
) {
    running_engine_with_hooks(EngineHooks::default())
}

#[test]
fn publishes_stored_snapshot_before_scanning() {
    let (_dir, data, lib) = scanned_once();
    let (_h, rx) = spawn(LibraryConfig {
        data_dir: data,
        roots: vec![lib],
    });
    match rx.recv_timeout(Duration::from_millis(300)).unwrap() {
        LibraryEvent::Snapshot(s) => {
            assert_eq!(s.albums.len(), 5);
            assert_eq!(s.tracks.len(), 9);
        }
        e => panic!("first event was {e:?}"),
    }
}

#[test]
fn publishes_empty_snapshot_immediately_on_fresh_db() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let lib = dir.path().join("lib");
    copy_dir_recursive(&common::fixture_root(), &lib);

    let (h, rx) = spawn(LibraryConfig {
        data_dir: data,
        roots: vec![lib],
    });
    match rx.recv_timeout(Duration::from_millis(300)).unwrap() {
        LibraryEvent::Snapshot(s) => {
            assert!(s.tracks.is_empty());
            assert!(s.albums.is_empty());
        }
        e => panic!("first event was {e:?}"),
    }
    let updated = wait_for(&rx, Duration::from_secs(3), |e| {
        matches!(e, LibraryEvent::Snapshot(s) if s.tracks.len() == 9)
    });
    assert!(updated.is_some(), "expected scanned snapshot with 9 tracks");
    h.send(LibraryCmd::Shutdown);
}

#[test]
fn watcher_picks_up_a_new_file() {
    let (_dir, h, rx, lib, initial) = running_engine();
    let orig_cafe = initial
        .albums
        .iter()
        .find(|a| &*a.title == "Café")
        .unwrap()
        .id;

    std::fs::copy(
        common::fixture_path("Élan/Café/01.mp3"),
        lib.join("Élan/Café/02.mp3"),
    )
    .unwrap();

    let ev = wait_for(&rx, Duration::from_secs(3), |e| {
        matches!(e, LibraryEvent::Snapshot(s) if s.tracks.len() == 10)
    });
    let Some(LibraryEvent::Snapshot(next)) = ev else {
        panic!("watcher did not publish updated snapshot with 10 tracks");
    };
    assert!(next.generation > initial.generation);
    assert!(next.album_by_id(orig_cafe).is_some());
    h.send(LibraryCmd::Shutdown);
}

#[test]
fn songs_show_even_if_their_covers_cannot_be_stored() {
    for (what, broken) in [
        ("cannot be written", "CREATE TRIGGER full BEFORE INSERT ON cover BEGIN SELECT RAISE(FAIL, 'the disk is full'); END"),
        ("cannot be read either", "DROP TABLE cover; CREATE TABLE cover(damaged)"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let (data, lib) = (dir.path().join("data"), dir.path().join("lib"));
        copy_dir_recursive(&common::fixture_root(), &lib);
        let gate = TestGate::new();
        let (h, rx) = spawn_with_hooks(
            LibraryConfig { data_dir: data.clone(), roots: vec![lib.clone()] },
            EngineHooks { scan_gate: Some(gate.clone()), ..EngineHooks::default() },
        );
        assert!(gate.wait_entered(1, Duration::from_secs(3)));
        rusqlite::Connection::open(data.join("art.db")).unwrap().execute_batch(broken).unwrap();
        gate.release();

        let mut heard = Vec::new();
        let done = wait_for(&rx, Duration::from_secs(5), |e| {
            match e {
                LibraryEvent::Snapshot(s) => heard.push(format!("{} songs", s.tracks.len())),
                LibraryEvent::Error(words) => heard.push(words.clone()),
                _ => {}
            }
            matches!(e, LibraryEvent::ScanFinished(_))
        });
        assert!(done.is_some(), "{what}: the scan did not end: {heard:?}");
        assert_eq!(heard.len(), 3, "{what}: {heard:?}");
        assert_eq!(heard[..2], ["0 songs", "9 songs"], "{what}");
        assert!(heard[2].starts_with("Covers could not be stored: "), "{what}: {}", heard[2]);
        assert!(phlow_library::is_warning(&heard[2]), "{what}: the library was read");

        // Songs that come later show as well.
        std::fs::copy(common::fixture_path("Élan/Café/01.mp3"), lib.join("Élan/Café/02.mp3")).unwrap();
        let later = wait_for(&rx, Duration::from_secs(5), |e| matches!(e, LibraryEvent::Snapshot(s) if s.tracks.len() == 10));
        assert!(later.is_some(), "{what}: the tenth song");
        h.send(LibraryCmd::Shutdown);
    }
}

/// What arrives within `time`.
fn heard_in(rx: &Receiver<LibraryEvent>, time: Duration) -> Vec<LibraryEvent> {
    let mut heard = Vec::new();
    wait_for(rx, time, |e| {
        heard.push(e.clone());
        false
    });
    heard
}

#[test]
fn irrelevant_files_are_quiet_but_sidecars_still_trigger_a_scan() {
    let (_dir, h, rx, lib, _) = running_engine();
    let album = lib.join("Élan/Café");
    std::fs::write(album.join("notes.txt"), "metadata").unwrap();
    std::fs::write(album.join("download.part"), "temporary").unwrap();
    let heard = heard_in(&rx, Duration::from_millis(1500));
    assert!(heard.is_empty(), "{heard:?}");
    std::fs::write(album.join("cover.png"), cover_png(64, 15)).unwrap();
    assert!(wait_for(&rx, Duration::from_secs(3), |e| matches!(e, LibraryEvent::ScanFinished(_))).is_some());
    h.send(LibraryCmd::Shutdown);
}

#[test]
fn changes_in_hidden_folders_start_no_scan() {
    let (_dir, h, rx, lib, _) = running_engine();
    let song = common::fixture_path("Élan/Café/01.mp3");
    let versions = lib.join("Élan/.stversions");
    std::fs::create_dir(&versions).unwrap();
    std::fs::copy(&song, versions.join("01~old.mp3")).unwrap();
    std::fs::copy(&song, lib.join("Élan/Café/._01.mp3")).unwrap();
    std::fs::remove_file(versions.join("01~old.mp3")).unwrap();
    let heard = heard_in(&rx, Duration::from_millis(1_500));
    assert!(heard.is_empty(), "{heard:?}");

    // A song that goes there is gone from the library, and one that comes from there is new.
    let (seen, hidden) = (lib.join("Élan/Café/01.mp3"), versions.join("01.mp3"));
    for (from, to, songs) in [(&seen, &hidden, 8), (&hidden, &seen, 9)] {
        std::fs::rename(from, to).unwrap();
        let ev = wait_for(&rx, Duration::from_secs(3), |e| matches!(e, LibraryEvent::Snapshot(s) if s.tracks.len() == songs));
        assert!(ev.is_some(), "no library of {songs}");
        assert!(wait_for(&rx, Duration::from_secs(3), |e| matches!(e, LibraryEvent::ScanFinished(_))).is_some());
    }
    h.send(LibraryCmd::Shutdown);
}

/// An engine that looks for its offline folders twenty times a second.
fn patient_engine(data: &Path, roots: &[&Path]) -> (LibraryHandle, Receiver<LibraryEvent>) {
    let cfg = LibraryConfig { data_dir: data.into(), roots: roots.iter().map(PathBuf::from).collect() };
    let hooks = EngineHooks { offline_check: Some(Duration::from_millis(50)), ..EngineHooks::default() };
    spawn_with_hooks(cfg, hooks)
}

/// Waits for a scan that finds exactly `offline` gone, and returns how many songs the library
/// has if that scan changed it.
fn scan_without(rx: &Receiver<LibraryEvent>, offline: &[&Path], what: &str) -> Option<usize> {
    let mut songs = None;
    let end = wait_for(rx, Duration::from_secs(4), |e| {
        match e {
            LibraryEvent::Snapshot(s) => songs = Some(s.tracks.len()),
            LibraryEvent::Error(words) => panic!("{what}: {words}"),
            _ => {}
        }
        matches!(e, LibraryEvent::ScanFinished(r) if r.offline_roots == offline)
    });
    assert!(end.is_some(), "{what}: no such scan");
    songs
}

/// Nothing is said for a while, in which the folders are looked for a dozen times.
fn silent(rx: &Receiver<LibraryEvent>, what: &str) {
    // A change can still be on its way: the watcher gathers them for 400 ms.
    while !heard_in(rx, Duration::from_millis(700)).is_empty() {}
    let heard = heard_in(rx, Duration::from_millis(600));
    assert!(heard.is_empty(), "{what}: {heard:?}");
}

#[test]
fn a_music_folder_that_comes_back_is_scanned_and_watched() {
    let dir = tempfile::tempdir().unwrap();
    let [data, lib, away, other] = ["data", "lib", "away", "other"].map(|n| dir.path().join(n));
    copy_dir_recursive(&common::fixture_root(), &away);
    copy_dir_recursive(&common::fixture_path("Élan"), &other);
    let song = common::fixture_path("Élan/Café/01.mp3");

    let (h, rx) = patient_engine(&data, &[&lib, &other]);
    assert_eq!(scan_without(&rx, &[&lib], "start"), Some(1));
    silent(&rx, "away");
    for (round, songs) in [("comes", 10), ("comes again", 12)] {
        std::fs::rename(&away, &lib).unwrap();
        let shown = scan_without(&rx, &[], round);
        assert!(shown.is_none_or(|n| n == songs), "{round}: {shown:?}");
        silent(&rx, round);
        // Both folders are watched.
        for (at, songs) in [(&lib, songs + 1), (&other, songs + 2)] {
            std::fs::copy(&song, at.join(format!("{round}.mp3"))).unwrap();
            assert_eq!(scan_without(&rx, &[], "a new song"), Some(songs), "{round}");
        }
        std::fs::rename(&lib, &away).unwrap();
        assert_eq!(scan_without(&rx, &[&lib], "gone"), None, "{round}: its songs stay");
        silent(&rx, "gone");
    }
    h.send(LibraryCmd::Shutdown);
}

/// With a drive that is really mounted, which takes a namespace of its own:
/// `unshare -Urm cargo test -p phlow-library --test all mounted -- --ignored`
#[test]
#[ignore = "mounts a drive: run it in unshare -Urm"]
fn a_music_drive_that_is_mounted_again_is_scanned_and_watched() {
    let dir = tempfile::tempdir().unwrap();
    let [data, drive] = ["data", "drive"].map(|n| dir.path().join(n));
    std::fs::create_dir(&drive).unwrap();
    let run = |cmd: &str, args: &[&str]| {
        assert!(std::process::Command::new(cmd).args(args).arg(&drive).status().unwrap().success(), "{cmd}");
    };
    let mount = || {
        run("mount", &["-t", "tmpfs", "tmpfs"]);
        copy_dir_recursive(&common::fixture_root(), &drive);
    };
    mount();
    let (h, rx) = patient_engine(&data, &[&drive]);
    assert_eq!(scan_without(&rx, &[], "start"), Some(9));
    for round in 1..=2 {
        silent(&rx, "mounted");
        // What it adds tells that the drive is watched, and goes with it: each is a new one.
        std::fs::copy(common::fixture_path("Élan/Café/01.mp3"), drive.join("new.mp3")).unwrap();
        assert_eq!(scan_without(&rx, &[], "a new song"), Some(10), "round {round}");
        run("umount", &[]);
        assert_eq!(scan_without(&rx, &[&drive], "unmounted"), None, "its songs stay");
        silent(&rx, "unmounted");
        mount();
        scan_without(&rx, &[], "mounted again");
    }
    h.send(LibraryCmd::Shutdown);
}

#[test]
fn stale_search_is_dropped() {
    let gate = TestGate::new();
    let (_dir, h, rx, _lib, snap) = running_engine_with_hooks(EngineHooks {
        search_gate: Some(gate.clone()),
        ..EngineHooks::default()
    });

    h.send(LibraryCmd::Search {
        stamp: SearchStamp {
            query: 1,
            snapshot: snap.generation,
        },
        query: "fix".into(),
    });
    assert!(
        gate.wait_entered(1, Duration::from_secs(2)),
        "search worker did not enter query 1"
    );

    h.send(LibraryCmd::Search {
        stamp: SearchStamp {
            query: 2,
            snapshot: snap.generation,
        },
        query: "fixture one".into(),
    });
    gate.release();

    let mut seen_queries = Vec::new();
    let ev = wait_for(&rx, Duration::from_secs(2), |e| {
        if let LibraryEvent::SearchResults { stamp, .. } = e {
            seen_queries.push(stamp.query);
            return stamp.query == 2;
        }
        false
    });
    let Some(LibraryEvent::SearchResults { stamp, hits, order }) = ev else {
        panic!("did not receive search results for query 2");
    };
    assert_eq!(seen_queries, vec![2], "stale query 1 must never be published");
    assert_eq!(
        stamp,
        SearchStamp {
            query: 2,
            snapshot: snap.generation
        }
    );
    assert_eq!(hits.albums.len(), 1);
    assert_eq!(order.len(), 1);
    assert_eq!(&*snap.albums[order.album(0).unwrap() as usize].title, "Fixture One");
    h.send(LibraryCmd::Shutdown);
}

#[test]
fn search_during_long_scan() {
    let (_dir, data, lib) = scanned_once();
    let scan_gate = TestGate::new();
    let (h, rx) = spawn_with_hooks(
        LibraryConfig {
            data_dir: data,
            roots: vec![lib],
        },
        EngineHooks {
            scan_gate: Some(scan_gate.clone()),
            ..EngineHooks::default()
        },
    );

    let snap = match rx.recv_timeout(Duration::from_millis(300)).unwrap() {
        LibraryEvent::Snapshot(s) => s,
        e => panic!("first event was {e:?}"),
    };
    assert_eq!(snap.albums.len(), 5);
    assert!(
        scan_gate.wait_entered(1, Duration::from_secs(2)),
        "scan coordinator did not enter scan gate"
    );

    // Search must complete while scan_gate is still held.
    h.send(LibraryCmd::Search {
        stamp: SearchStamp {
            query: 1,
            snapshot: snap.generation,
        },
        query: "fixture".into(),
    });

    let mut scan_finished_early = false;
    let ev = wait_for(&rx, Duration::from_secs(1), |e| {
        if matches!(e, LibraryEvent::ScanFinished(_)) {
            scan_finished_early = true;
        }
        matches!(e, LibraryEvent::SearchResults { .. })
    });
    assert!(!scan_finished_early, "scan finished while gate was held");
    let Some(LibraryEvent::SearchResults { stamp, hits, order }) = ev else {
        panic!("search did not complete while scan was held");
    };
    assert_eq!(
        stamp,
        SearchStamp {
            query: 1,
            snapshot: snap.generation
        }
    );
    assert_eq!(hits.albums.len(), 2);
    assert_eq!(order.len(), 2);

    scan_gate.release();
    assert!(
        wait_for(&rx, Duration::from_secs(2), |e| matches!(
            e,
            LibraryEvent::ScanFinished(_)
        ))
        .is_some(),
        "scan did not finish after gate release"
    );
    h.send(LibraryCmd::Shutdown);
}

#[test]
fn search_uses_current_snapshot_when_requested_generation_is_stale() {
    let (_dir, h, rx, _lib, snap) = running_engine();
    let stale_gen = snap.generation + 99;
    h.send(LibraryCmd::Search {
        stamp: SearchStamp {
            query: 7,
            snapshot: stale_gen,
        },
        query: "alpha".into(),
    });
    let ev = wait_for(&rx, Duration::from_secs(1), |e| {
        matches!(e, LibraryEvent::SearchResults { .. })
    });
    let Some(LibraryEvent::SearchResults { stamp, order, .. }) = ev else {
        panic!("search did not return");
    };
    assert_eq!(
        stamp,
        SearchStamp {
            query: 7,
            snapshot: snap.generation
        }
    );
    assert_eq!(order.len(), 1);
    h.send(LibraryCmd::Shutdown);
}

#[test]
fn covers_arrive_fail_for_unknown_and_drop_replaced_queue() {
    // 1. Real key -> Cover, unknown key -> CoverFailed.
    let (_dir, h, rx, _lib, snap) = running_engine();
    let real_key = snap.albums.iter().find_map(|a| a.cover).expect("fixture has covers");
    let unknown_key = CoverKey(0xDEAD_BEEF_CAFE_BABE_1234_5678_9ABC_DEF0);

    h.send(LibraryCmd::LoadCovers(vec![
        CoverRequest {
            key: real_key,
            size: VariantSize::S256,
        },
        CoverRequest {
            key: real_key,
            size: VariantSize::S256,
        },
        CoverRequest {
            key: unknown_key,
            size: VariantSize::S256,
        },
    ]));

    let mut got_real = false;
    let mut got_failed = false;
    let ok = wait_for(&rx, Duration::from_secs(2), |e| {
        match e {
            LibraryEvent::Cover { key, size, image }
                if *key == real_key && *size == VariantSize::S256 =>
            {
                assert!(image.width() > 0 && image.height() > 0);
                got_real = true;
            }
            LibraryEvent::CoverFailed { key, size }
                if *key == unknown_key && *size == VariantSize::S256 =>
            {
                got_failed = true;
            }
            _ => {}
        }
        got_real && got_failed
    });
    assert!(ok.is_some(), "expected both Cover and CoverFailed");
    h.send(LibraryCmd::Shutdown);

    // 2. LoadCovers replacing a queue drops unstarted requests while in-flight finish.
    let cover_gate = TestGate::new();
    let (_dir2, h2, rx2, _lib2, snap2) = running_engine_with_hooks(EngineHooks {
        cover_gate: Some(cover_gate.clone()),
        ..EngineHooks::default()
    });
    let real_key2 = snap2.albums.iter().find_map(|a| a.cover).unwrap();

    let in_flight_a = CoverKey(1001);
    let in_flight_b = CoverKey(1002);
    let dropped = [
        CoverKey(2001),
        CoverKey(2002),
        CoverKey(2003),
        CoverKey(2004),
    ];
    let mut initial_batch = vec![
        CoverRequest {
            key: in_flight_a,
            size: VariantSize::S64,
        },
        CoverRequest {
            key: in_flight_b,
            size: VariantSize::S64,
        },
    ];
    for &k in &dropped {
        initial_batch.push(CoverRequest {
            key: k,
            size: VariantSize::S64,
        });
    }

    h2.send(LibraryCmd::LoadCovers(initial_batch));
    assert!(
        cover_gate.wait_entered(2, Duration::from_secs(2)),
        "both art workers did not enter cover gate"
    );

    // Replace queue while both workers hold in_flight_a and in_flight_b.
    h2.send(LibraryCmd::LoadCovers(vec![CoverRequest {
        key: real_key2,
        size: VariantSize::S128,
    }]));
    cover_gate.release();

    let mut seen: HashSet<CoverKey> = HashSet::new();
    let mut replacement_arrived = false;
    let done = wait_for(&rx2, Duration::from_secs(2), |e| {
        match e {
            LibraryEvent::Cover { key, .. } => {
                seen.insert(*key);
                if *key == real_key2 {
                    replacement_arrived = true;
                }
            }
            LibraryEvent::CoverFailed { key, .. } => {
                seen.insert(*key);
            }
            _ => {}
        }
        seen.contains(&in_flight_a) && seen.contains(&in_flight_b) && replacement_arrived
    });
    assert!(
        done.is_some(),
        "expected in-flight covers and replacement cover to finish; seen={seen:?}"
    );
    for k in &dropped {
        assert!(
            !seen.contains(k),
            "dropped cover key {k:?} should never have been started"
        );
    }
    h2.send(LibraryCmd::Shutdown);
}

#[test]
fn shutdown_and_drop_complete_promptly() {
    // Explicit Shutdown command.
    let (_dir, h, rx, _lib, _snap) = running_engine();
    let t0 = Instant::now();
    h.send(LibraryCmd::Shutdown);
    while rx.recv_timeout(Duration::from_secs(1)).is_ok() {}
    assert!(
        t0.elapsed() < Duration::from_secs(1),
        "explicit shutdown took {:?}",
        t0.elapsed()
    );
    assert!(matches!(rx.try_recv(), Err(TryRecvError::Disconnected)));

    // Dropping the handle also shuts down promptly.
    let (_dir2, h2, rx2, _lib2, _snap2) = running_engine();
    let t1 = Instant::now();
    drop(h2);
    while rx2.recv_timeout(Duration::from_secs(1)).is_ok() {}
    assert!(
        t1.elapsed() < Duration::from_secs(1),
        "drop shutdown took {:?}",
        t1.elapsed()
    );
    assert!(matches!(rx2.try_recv(), Err(TryRecvError::Disconnected)));
}

#[test]
fn missing_root_is_tolerated_and_noop_rescan_does_not_republish_snapshot() {
    let (dir, data, lib) = scanned_once();
    let missing = dir.path().join("does-not-exist");
    let (h, rx) = spawn(LibraryConfig {
        data_dir: data,
        roots: vec![lib, missing],
    });

    let mut snapshots = 0usize;
    let mut errors = Vec::new();
    let first_done = wait_for(&rx, Duration::from_secs(3), |e| {
        match e {
            LibraryEvent::Snapshot(_) => snapshots += 1,
            LibraryEvent::Error(msg) => errors.push(msg.clone()),
            _ => {}
        }
        matches!(e, LibraryEvent::ScanFinished(_))
    });
    assert!(first_done.is_some());
    assert!(errors.is_empty(), "missing root should not emit watcher error: {errors:?}");
    assert_eq!(snapshots, 1, "reconcile with no changes must not republish");

    h.send(LibraryCmd::Rescan);
    let second_done = wait_for(&rx, Duration::from_secs(3), |e| {
        match e {
            LibraryEvent::Snapshot(_) => snapshots += 1,
            LibraryEvent::Error(msg) => errors.push(msg.clone()),
            _ => {}
        }
        matches!(e, LibraryEvent::ScanFinished(_))
    });
    assert!(second_done.is_some());
    assert!(errors.is_empty(), "unexpected errors on rescan: {errors:?}");
    assert_eq!(snapshots, 1, "no-op Rescan must not publish duplicate snapshot");
    h.send(LibraryCmd::Shutdown);
}

/// A cover of `side` pixels as a PNG, unlike others of another `tint`.
fn cover_png(side: u32, tint: u8) -> Vec<u8> {
    picture(side, side, tint)
}

/// The same in any shape.
fn picture(w: u32, h: u32, tint: u8) -> Vec<u8> {
    let img = image::RgbaImage::from_fn(w, h, |x, y| image::Rgba([(x % 251) as u8, (y % 241) as u8, tint, 255]));
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
    out
}

/// The songs of three albums, each in a folder of its own.
fn three_albums(lib: &Path) {
    for (from, to) in [("Alpha/Fixture One", "In"), ("Beta/Two CD1", "Beside"), ("Élan/Café", "Gone")] {
        copy_dir_recursive(&common::fixture_root().join(from), &lib.join(to));
    }
    let _ = std::fs::remove_file(lib.join("Beside/folder.jpg"));
}

/// Puts the picture `bytes` into a song, in place of its own.
fn embed(path: &Path, bytes: Vec<u8>) {
    use lofty::config::WriteOptions;
    use lofty::picture::{MimeType, Picture, PictureType};
    use lofty::prelude::*;
    let mut song = lofty::probe::Probe::open(path).unwrap().read().unwrap();
    let tag = song.primary_tag_mut().unwrap();
    tag.remove_picture_type(PictureType::CoverFront);
    tag.push_picture(Picture::unchecked(bytes).pic_type(PictureType::CoverFront).mime_type(MimeType::Png).build());
    song.save_to_path(path, WriteOptions::default()).unwrap();
}

/// A cover that is not square can be had whole, and its square stays what the others see.
#[test]
fn a_whole_cover_is_read_from_the_music() {
    let dir = tempfile::tempdir().unwrap();
    let (data, lib) = (dir.path().join("data"), dir.path().join("lib"));
    three_albums(&lib);
    std::fs::write(lib.join("Beside/cover.png"), picture(700, 1309, 20)).unwrap();
    for song in std::fs::read_dir(lib.join("In")).unwrap() {
        embed(&song.unwrap().path(), picture(500, 447, 90));
    }
    let gone = lib.join("Gone/01.mp3");
    embed(&gone, picture(600, 400, 160));

    let (h, rx) = spawn(LibraryConfig { data_dir: data.clone(), roots: vec![lib.clone()] });
    let mut snap = None;
    let done = wait_for(&rx, Duration::from_secs(10), |e| {
        if let LibraryEvent::Snapshot(s) = e {
            snap = Some(s.clone());
        }
        matches!(e, LibraryEvent::ScanFinished(_))
    });
    assert!(done.is_some());
    let snap = snap.unwrap();
    let cover_in = |part: &str| {
        let t = snap.tracks.iter().find(|t| t.path.starts_with(lib.join(part))).unwrap();
        snap.albums[t.album as usize].cover.unwrap()
    };
    let whole = |key: CoverKey| {
        h.send(LibraryCmd::LoadWhole(vec![key]));
        match wait_for(&rx, Duration::from_secs(10), |e| matches!(e, LibraryEvent::Whole { .. })) {
            Some(LibraryEvent::Whole { key: k, image }) if k == key => image.map(|image| image.dimensions()),
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(whole(cover_in("In")), Some((500, 447)), "from the songs");
    assert_eq!(whole(cover_in("Beside")), Some((548, 1024)), "from the folder");
    let key = cover_in("Gone");
    assert_eq!(whole(CoverKey(1)), None);
    let art = ArtStore::open(&data).unwrap();
    for (key, side) in [(cover_in("In"), 447), (cover_in("Beside"), 512), (key, 400)] {
        assert_eq!(art.variant(key, VariantSize::S1024).unwrap().unwrap().dimensions(), (side, side), "nothing was stored");
    }
    // Gone since, and another picture since. Nothing is said about it.
    let beside = cover_in("Beside");
    std::fs::remove_file(&gone).unwrap();
    std::fs::write(lib.join("Beside/cover.png"), picture(300, 200, 5)).unwrap();
    assert_eq!((whole(key), whole(beside)), (None, None));
    h.send(LibraryCmd::Shutdown);
}

/// Covers over 512 pixels get a sharper variant the first time one is asked
/// for, from the picture in a song or beside it, and without it stay as they are.
#[test]
fn a_large_cover_is_made_from_its_original_on_demand() {
    let dir = tempfile::tempdir().unwrap();
    let (data, lib) = (dir.path().join("data"), dir.path().join("lib"));
    three_albums(&lib);
    std::fs::write(lib.join("Beside/cover.png"), cover_png(1200, 20)).unwrap();
    for song in std::fs::read_dir(lib.join("In")).unwrap() {
        embed(&song.unwrap().path(), cover_png(1100, 90));
    }
    embed(&lib.join("Gone/01.mp3"), cover_png(900, 160));

    let start = || {
        let (h, rx) = spawn(LibraryConfig { data_dir: data.clone(), roots: vec![lib.clone()] });
        let mut snap = None;
        let done = wait_for(&rx, Duration::from_secs(10), |e| {
            if let LibraryEvent::Snapshot(s) = e {
                snap = Some(s.clone());
            }
            matches!(e, LibraryEvent::ScanFinished(_))
        });
        assert!(done.is_some());
        (h, rx, snap.unwrap())
    };
    let side = |h: &LibraryHandle, rx: &Receiver<LibraryEvent>, key: CoverKey, size: VariantSize| {
        h.send(LibraryCmd::LoadCovers(vec![CoverRequest { key, size }]));
        match wait_for(rx, Duration::from_secs(10), |e| matches!(e, LibraryEvent::Cover { .. } | LibraryEvent::CoverFailed { .. })) {
            Some(LibraryEvent::Cover { key: k, size: s, image }) if (k, s) == (key, size) => image.width(),
            other => panic!("{other:?}"),
        }
    };
    let (h, rx, snap) = start();
    let cover_in = |part: &str| {
        let t = snap.tracks.iter().find(|t| t.path.starts_with(lib.join(part))).unwrap();
        snap.albums[t.album as usize].cover.unwrap()
    };
    let (inside, beside, gone) = (cover_in("In"), cover_in("Beside"), cover_in("Gone"));
    // The picture is gone since, and the library does not know yet.
    std::fs::remove_file(lib.join("Gone/01.mp3")).unwrap();
    assert_eq!(side(&h, &rx, inside, VariantSize::S512), 512);
    assert_eq!(side(&h, &rx, inside, VariantSize::S1024), 1024, "from the songs");
    assert_eq!(side(&h, &rx, beside, VariantSize::S1024), 1024, "from the folder");
    assert_eq!(side(&h, &rx, gone, VariantSize::S1024), 512, "as sharp as there is, and no word about it");
    h.send(LibraryCmd::Shutdown);
    drop(h);

    // They are kept: without any music the store still has them.
    let art = ArtStore::open(&data).unwrap();
    for (key, width) in [(inside, 1024), (beside, 1024), (gone, 512)] {
        assert_eq!(art.variant(key, VariantSize::S1024).unwrap().unwrap().width(), width);
    }
}

#[test]
fn a_transparent_large_cover_is_opaque_on_its_first_and_later_showings() {
    let dir = tempfile::tempdir().unwrap();
    let (data, lib) = (dir.path().join("data"), dir.path().join("lib"));
    copy_dir_recursive(&common::fixture_root().join("Beta/Two CD1"), &lib.join("Album"));
    let _ = std::fs::remove_file(lib.join("Album/folder.jpg"));

    let img = image::RgbaImage::from_fn(1200, 1200, |_, y| {
        if y < 600 {
            image::Rgba([180, 90, 40, 100])
        } else {
            image::Rgba([40, 90, 180, 0])
        }
    });
    let mut png_bytes = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut png_bytes), image::ImageFormat::Png).unwrap();
    std::fs::write(lib.join("Album/cover.png"), &png_bytes).unwrap();

    let (h, rx) = spawn(LibraryConfig { data_dir: data, roots: vec![lib] });
    let mut snap = None;
    assert!(
        wait_for(&rx, Duration::from_secs(10), |e| {
            if let LibraryEvent::Snapshot(s) = e {
                snap = Some(s.clone());
            }
            matches!(e, LibraryEvent::ScanFinished(_))
        })
        .is_some()
    );
    let key = snap.unwrap().albums.iter().find_map(|a| a.cover).unwrap();

    let fetch = || {
        h.send(LibraryCmd::LoadCovers(vec![CoverRequest { key, size: VariantSize::S1024 }]));
        match wait_for(&rx, Duration::from_secs(10), |e| {
            matches!(e, LibraryEvent::Cover { .. } | LibraryEvent::CoverFailed { .. })
        }) {
            Some(LibraryEvent::Cover { image, .. }) => image,
            other => panic!("{other:?}"),
        }
    };

    let first = fetch();
    let second = fetch();
    assert_eq!(first.dimensions(), (1024, 1024));
    assert_eq!(second.dimensions(), (1024, 1024));
    assert!(first.pixels().all(|p| p[3] == 255), "first showing kept alpha < 255");
    assert!(second.pixels().all(|p| p[3] == 255), "stored showing was not opaque");
    for y in [256u32, 768] {
        let a = first.get_pixel(512, y).0;
        let b = second.get_pixel(512, y).0;
        for c in 0..4 {
            assert!(a[c].abs_diff(b[c]) <= 4, "y={y} ch={c}: first={a:?} second={b:?}");
        }
    }
    h.send(LibraryCmd::Shutdown);
}

#[test]
fn a_blocked_large_cover_still_lets_thumbnails_arrive() {
    let dir = tempfile::tempdir().unwrap();
    let (data, lib) = (dir.path().join("data"), dir.path().join("lib"));
    for (from, to, tint) in [
        ("Beta/Two CD1", "A", 10u8),
        ("Élan/Café", "B", 80),
        ("Alpha/Fixture One", "C", 160),
    ] {
        copy_dir_recursive(&common::fixture_root().join(from), &lib.join(to));
        let _ = std::fs::remove_file(lib.join(to).join("folder.jpg"));
        std::fs::write(lib.join(to).join("cover.png"), cover_png(1200, tint)).unwrap();
    }

    let large_gate = TestGate::for_size(VariantSize::S1024);
    let (h, rx) = spawn_with_hooks(
        LibraryConfig { data_dir: data, roots: vec![lib.clone()] },
        EngineHooks { cover_gate: Some(large_gate.clone()), ..EngineHooks::default() },
    );
    let mut snap = None;
    assert!(
        wait_for(&rx, Duration::from_secs(10), |e| {
            if let LibraryEvent::Snapshot(s) = e {
                snap = Some(s.clone());
            }
            matches!(e, LibraryEvent::ScanFinished(_))
        })
        .is_some()
    );
    let snap = snap.unwrap();
    let cover_in = |part: &str| {
        let t = snap.tracks.iter().find(|t| t.path.starts_with(lib.join(part))).unwrap();
        snap.albums[t.album as usize].cover.unwrap()
    };
    let (k1, k2, k3) = (cover_in("A"), cover_in("B"), cover_in("C"));

    // Request two 1024 px covers followed by a thumbnail. Only one 1024 px job may run at once,
    // so the second worker must still serve the thumbnail while the first 1024 px job is blocked.
    h.send(LibraryCmd::LoadCovers(vec![
        CoverRequest { key: k1, size: VariantSize::S1024 },
        CoverRequest { key: k2, size: VariantSize::S1024 },
        CoverRequest { key: k3, size: VariantSize::S128 },
    ]));
    assert!(
        large_gate.wait_entered(1, Duration::from_secs(10)),
        "first 1024 px job did not enter gate"
    );
    let thumb = wait_for(&rx, Duration::from_secs(10), |e| {
        matches!(e, LibraryEvent::Cover { key, size: VariantSize::S128, .. } if *key == k3)
    });
    assert!(thumb.is_some(), "thumbnail was starved while a 1024 px job was blocked");

    // Once released, both 1024 px jobs finish.
    large_gate.release();
    let mut got_large = HashSet::new();
    let both = wait_for(&rx, Duration::from_secs(10), |e| {
        if let LibraryEvent::Cover { key, size: VariantSize::S1024, image } = e {
            assert_eq!(image.width(), 1024);
            got_large.insert(*key);
        }
        got_large.contains(&k1) && got_large.contains(&k2)
    });
    assert!(both.is_some(), "both 1024 px covers should arrive after release; got={got_large:?}");
    h.send(LibraryCmd::Shutdown);
}

#[test]
fn shutdown_stops_in_flight_large_cover_and_does_not_wait_for_queue() {
    let dir = tempfile::tempdir().unwrap();
    let (data, lib) = (dir.path().join("data"), dir.path().join("lib"));
    copy_dir_recursive(&common::fixture_root().join("Beta/Two CD1"), &lib.join("Album"));
    let _ = std::fs::remove_file(lib.join("Album/folder.jpg"));
    std::fs::write(lib.join("Album/cover.png"), cover_png(1200, 42)).unwrap();

    let large_gate = TestGate::for_size(VariantSize::S1024);
    let (h, rx) = spawn_with_hooks(
        LibraryConfig { data_dir: data.clone(), roots: vec![lib] },
        EngineHooks { cover_gate: Some(large_gate.clone()), ..EngineHooks::default() },
    );
    let mut snap = None;
    assert!(
        wait_for(&rx, Duration::from_secs(10), |e| {
            if let LibraryEvent::Snapshot(s) = e {
                snap = Some(s.clone());
            }
            matches!(e, LibraryEvent::ScanFinished(_))
        })
        .is_some()
    );
    let key = snap.unwrap().albums.iter().find_map(|a| a.cover).unwrap();

    let mut reqs = vec![CoverRequest { key, size: VariantSize::S1024 }];
    for i in 0..32u128 {
        reqs.push(CoverRequest { key: CoverKey(90_000 + i), size: VariantSize::S1024 });
    }
    h.send(LibraryCmd::LoadCovers(reqs));
    assert!(
        large_gate.wait_entered(1, Duration::from_secs(10)),
        "1024 px job did not enter gate"
    );

    let t0 = Instant::now();
    h.send(LibraryCmd::Shutdown);
    let mut cover_events = 0usize;
    while let Ok(ev) = rx.recv_timeout(Duration::from_secs(10)) {
        if matches!(ev, LibraryEvent::Cover { .. } | LibraryEvent::CoverFailed { .. }) {
            cover_events += 1;
        }
    }
    assert!(
        t0.elapsed() < Duration::from_secs(10),
        "shutdown took {:?} waiting on cover queue",
        t0.elapsed()
    );
    assert!(matches!(rx.try_recv(), Err(TryRecvError::Disconnected)));
    assert_eq!(
        cover_events, 0,
        "shutdown must stop between steps instead of decoding and emitting queued covers"
    );
    // And keep_large did not run after shutdown was signalled.
    let art = ArtStore::open(&data).unwrap();
    assert_eq!(art.variant(key, VariantSize::S1024).unwrap().unwrap().width(), 512);
}

#[test]
fn a_missing_original_is_remembered_until_the_next_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let (data, lib) = (dir.path().join("data"), dir.path().join("lib"));
    copy_dir_recursive(&common::fixture_root().join("Beta/Two CD1"), &lib.join("Album"));
    let _ = std::fs::remove_file(lib.join("Album/folder.jpg"));
    let cover_bytes = cover_png(1200, 77);
    let cover_path = lib.join("Album/cover.png");
    std::fs::write(&cover_path, &cover_bytes).unwrap();

    // Initial scan records the 1200 px cover in art.db (stored at 512 px).
    let mut db = Db::open(&data).unwrap();
    let art = ArtStore::open(&data).unwrap();
    scan(&mut db, &art, std::slice::from_ref(&lib), &AtomicBool::new(false), &mut |_| {}).unwrap();
    drop(db);
    drop(art);

    // Remove the original before starting the engine, with scan paused on the initial snapshot.
    std::fs::remove_file(&cover_path).unwrap();
    let scan_gate = TestGate::new();
    let (h, rx) = spawn_with_hooks(
        LibraryConfig { data_dir: data, roots: vec![lib.clone()] },
        EngineHooks { scan_gate: Some(scan_gate.clone()), ..EngineHooks::default() },
    );
    let snap1 = match rx.recv_timeout(Duration::from_secs(2)).unwrap() {
        LibraryEvent::Snapshot(s) => s,
        other => panic!("expected initial snapshot, got {other:?}"),
    };
    assert!(scan_gate.wait_entered(1, Duration::from_secs(2)), "scan did not pause");
    let key = snap1.albums.iter().find_map(|a| a.cover).unwrap();

    let fetch_width = || {
        h.send(LibraryCmd::LoadCovers(vec![CoverRequest { key, size: VariantSize::S1024 }]));
        match wait_for(&rx, Duration::from_secs(5), |e| {
            matches!(e, LibraryEvent::Cover { .. } | LibraryEvent::CoverFailed { .. })
        }) {
            Some(LibraryEvent::Cover { image, .. }) => image.width(),
            other => panic!("{other:?}"),
        }
    };

    // First request misses the deleted cover and falls back to 512 px.
    assert_eq!(fetch_width(), 512);

    // Put the original back on disk while still on snap1: the miss must be remembered.
    std::fs::write(&cover_path, &cover_bytes).unwrap();
    assert_eq!(
        fetch_width(),
        512,
        "missing original must not be searched again before the next snapshot"
    );

    // Trigger a real library change so a new snapshot is published.
    std::fs::copy(
        common::fixture_path("Élan/Café/01.mp3"),
        lib.join("Album/extra.mp3"),
    )
    .unwrap();
    scan_gate.release();
    let snap2 = wait_for(&rx, Duration::from_secs(5), |e| {
        matches!(e, LibraryEvent::Snapshot(s) if s.generation > snap1.generation)
    });
    assert!(snap2.is_some(), "expected a newer snapshot after releasing scan");

    // On the new snapshot the miss is forgotten and the restored 1200 px original is found.
    assert_eq!(fetch_width(), 1024);
    h.send(LibraryCmd::Shutdown);
}

#[test]
fn an_unreadable_song_is_not_remembered_as_a_miss() {
    use lofty::config::WriteOptions;
    use lofty::picture::{MimeType, Picture, PictureType};
    use lofty::prelude::*;
    use lofty::probe::Probe;

    let dir = tempfile::tempdir().unwrap();
    let (data, lib) = (dir.path().join("data"), dir.path().join("lib"));
    copy_dir_recursive(&common::fixture_root().join("Élan/Café"), &lib.join("Album"));
    let song_path = lib.join("Album/01.mp3");
    let mut song = Probe::open(&song_path).unwrap().read().unwrap();
    let tag = song.primary_tag_mut().unwrap();
    tag.remove_picture_type(PictureType::CoverFront);
    tag.push_picture(
        Picture::unchecked(cover_png(1200, 99))
            .pic_type(PictureType::CoverFront)
            .mime_type(MimeType::Png)
            .build(),
    );
    song.save_to_path(&song_path, WriteOptions::default()).unwrap();

    // Scan once so art.db has the 512 px variant and knows the source is 1200 px.
    let mut db = Db::open(&data).unwrap();
    let art = ArtStore::open(&data).unwrap();
    scan(&mut db, &art, std::slice::from_ref(&lib), &AtomicBool::new(false), &mut |_| {}).unwrap();
    drop(db);
    drop(art);

    // Move the song aside (unreadable) before starting with scan paused on snap1.
    let aside = dir.path().join("01.mp3.aside");
    std::fs::rename(&song_path, &aside).unwrap();

    let scan_gate = TestGate::new();
    let (h, rx) = spawn_with_hooks(
        LibraryConfig { data_dir: data, roots: vec![lib] },
        EngineHooks { scan_gate: Some(scan_gate.clone()), ..EngineHooks::default() },
    );
    let snap1 = match rx.recv_timeout(Duration::from_secs(10)).unwrap() {
        LibraryEvent::Snapshot(s) => s,
        other => panic!("expected initial snapshot, got {other:?}"),
    };
    assert!(scan_gate.wait_entered(1, Duration::from_secs(10)), "scan did not pause");
    let key = snap1.albums.iter().find_map(|a| a.cover).unwrap();

    let fetch_width = || {
        h.send(LibraryCmd::LoadCovers(vec![CoverRequest { key, size: VariantSize::S1024 }]));
        match wait_for(&rx, Duration::from_secs(10), |e| {
            matches!(e, LibraryEvent::Cover { .. } | LibraryEvent::CoverFailed { .. })
        }) {
            Some(LibraryEvent::Cover { image, .. }) => image.width(),
            other => panic!("{other:?}"),
        }
    };

    // Unreadable song falls back to 512 px, but must NOT be cached as a miss.
    assert_eq!(fetch_width(), 512);

    // Song becomes readable again within the SAME snapshot (scan still paused).
    std::fs::rename(&aside, &song_path).unwrap();
    assert_eq!(
        fetch_width(),
        1024,
        "an unreadable song must not be remembered as a miss once it becomes readable again"
    );
    h.send(LibraryCmd::Shutdown);
}

#[test]
fn cover_queue_overflow_emits_cover_failed() {
    let cover_gate = TestGate::new();
    let (_dir, h, rx, _lib, _snap) = running_engine_with_hooks(EngineHooks {
        cover_gate: Some(cover_gate.clone()),
        ..EngineHooks::default()
    });

    // Queue 300 unique requests (cap is 256 -> 44 must emit CoverFailed immediately).
    let reqs: Vec<CoverRequest> = (0..300u128)
        .map(|i| CoverRequest {
            key: CoverKey(10_000 + i),
            size: VariantSize::S64,
        })
        .collect();
    h.send(LibraryCmd::LoadCovers(reqs));

    let expected_overflow: HashSet<CoverKey> = (256..300u128).map(|i| CoverKey(10_000 + i)).collect();
    let mut failed_keys: HashSet<CoverKey> = HashSet::new();
    let ok = wait_for(&rx, Duration::from_secs(2), |e| {
        if let LibraryEvent::CoverFailed { key, size } = e {
            assert_eq!(*size, VariantSize::S64);
            failed_keys.insert(*key);
        }
        failed_keys.len() >= expected_overflow.len()
    });
    assert!(
        ok.is_some(),
        "expected {} overflow CoverFailed events, got {}",
        expected_overflow.len(),
        failed_keys.len()
    );
    assert_eq!(
        failed_keys, expected_overflow,
        "exact overflowed keys must emit CoverFailed while queued items remain held"
    );

    // Clear remaining queued items and release gate for clean shutdown.
    h.send(LibraryCmd::LoadCovers(Vec::new()));
    cover_gate.release();
    h.send(LibraryCmd::Shutdown);
}

#[test]
fn shutdown_and_drop_cancel_active_large_scan_and_reconcile() {
    let dir = tempfile::tempdir().unwrap();
    let lib = dir.path().join("lib");
    let src = common::fixture_root();
    // 350 copies of the fixture tree = 3,150 playable tracks (4 named albums + 350 Loose folder albums).
    for i in 0..350 {
        copy_dir_recursive(&src, &lib.join(format!("copy_{i:03}")));
    }

    // 1. Explicit Shutdown cancels an active scan within 1 s.
    let data_shutdown = dir.path().join("data_shutdown");
    let (h, rx) = spawn(LibraryConfig {
        data_dir: data_shutdown.clone(),
        roots: vec![lib.clone()],
    });
    assert!(
        wait_for(&rx, Duration::from_secs(5), |e| matches!(
            e,
            LibraryEvent::ScanProgress(p) if p.total == 0 || p.done < p.total
        ))
        .is_some(),
        "expected scan to start and emit in-flight progress"
    );
    let t0 = Instant::now();
    h.send(LibraryCmd::Shutdown);
    let mut saw_cancelled = false;
    while let Ok(ev) = rx.recv_timeout(Duration::from_secs(1)) {
        if let LibraryEvent::ScanFinished(r) = ev {
            saw_cancelled = r.cancelled;
        }
    }
    assert!(
        t0.elapsed() < Duration::from_secs(1),
        "Shutdown during large scan took {:?}",
        t0.elapsed()
    );
    assert!(saw_cancelled, "expected running scan to report cancelled=true");
    assert!(matches!(rx.try_recv(), Err(TryRecvError::Disconnected)));

    // 2. Dropping LibraryHandle cancels an active scan within 1 s.
    let data_drop = dir.path().join("data_drop");
    let (h2, rx2) = spawn(LibraryConfig {
        data_dir: data_drop.clone(),
        roots: vec![lib.clone()],
    });
    assert!(
        wait_for(&rx2, Duration::from_secs(5), |e| matches!(
            e,
            LibraryEvent::ScanProgress(p) if p.total == 0 || p.done < p.total
        ))
        .is_some(),
        "expected second scan to start and emit in-flight progress"
    );
    let t1 = Instant::now();
    drop(h2);
    assert!(
        t1.elapsed() < Duration::from_secs(1),
        "Drop during large scan took {:?}",
        t1.elapsed()
    );
    while rx2.recv_timeout(Duration::from_secs(1)).is_ok() {}
    assert!(matches!(rx2.try_recv(), Err(TryRecvError::Disconnected)));

    // 3. Subsequent engines over BOTH interrupted data dirs (Shutdown and Drop)
    // reconcile to exact full counts.
    for (label, data_dir) in [("shutdown", data_shutdown), ("drop", data_drop)] {
        let (h3, rx3) = spawn(LibraryConfig {
            data_dir,
            roots: vec![lib.clone()],
        });
        let mut latest_snap: Option<Arc<Snapshot>> = None;
        let finished = wait_for(&rx3, Duration::from_secs(20), |e| {
            if let LibraryEvent::Snapshot(s) = e {
                latest_snap = Some(s.clone());
            }
            matches!(e, LibraryEvent::ScanFinished(_))
        });
        let Some(LibraryEvent::ScanFinished(report)) = finished else {
            panic!("reconcile scan ({label}) did not finish");
        };
        assert!(!report.cancelled, "reconcile scan ({label}) was cancelled");
        let snap = latest_snap.expect("reconcile scan must publish snapshot");
        assert_eq!(snap.tracks.len(), 350 * 9, "track count mismatch ({label})");
        assert_eq!(snap.albums.len(), 4 + 350, "album count mismatch ({label})");
        assert_eq!(
            snap.albums.iter().filter(|a| a.cover.is_some()).count(),
            2,
            "covered album count mismatch ({label})"
        );
        h3.send(LibraryCmd::Shutdown);
    }
}

/// Imports a library of 72 songs. Returns how many songs each snapshot had, what
/// is in the last one, and whether progress went on after the first with songs.
fn import(early: bool, toggle_after_spawn: bool) -> (Vec<usize>, Vec<String>, bool) {
    let dir = tempfile::tempdir().unwrap();
    let lib = dir.path().join("lib");
    for n in 0..8 {
        copy_dir_recursive(&common::fixture_root(), &lib.join(format!("Shelf {n}")));
    }
    let cfg = LibraryConfig { data_dir: dir.path().join("data"), roots: vec![lib.clone()] };
    let (_handle, rx) = if toggle_after_spawn {
        let gate = TestGate::new();
        let hooks = EngineHooks { scan_gate: Some(gate.clone()), ..Default::default() };
        let (h, rx) = spawn_with_hooks(cfg, hooks);
        assert!(gate.wait_entered(1, Duration::from_secs(5)));
        h.show_early(early);
        gate.release();
        (h, rx)
    } else {
        phlow_library::spawn_with_early_import(cfg, early)
    };
    let (mut sizes, mut last, mut generation, mut went_on) = (Vec::new(), None, 0, false);
    let finished = wait_for(&rx, Duration::from_secs(30), |e| {
        match e {
            LibraryEvent::Snapshot(s) => {
                assert!(s.generation > generation);
                generation = s.generation;
                // Whatever is shown can be played.
                assert!(s.tracks.iter().all(|t| t.path.is_file()));
                sizes.push(s.tracks.len());
                last = Some(s.clone());
            }
            LibraryEvent::ScanProgress(_) => went_on |= sizes.last().is_some_and(|n| *n > 0),
            LibraryEvent::Error(words) => panic!("{words}"),
            _ => {}
        }
        matches!(e, LibraryEvent::ScanFinished(_))
    });
    let Some(LibraryEvent::ScanFinished(report)) = finished else { panic!("the scan never ended") };
    assert_eq!((report.added, report.failed.len(), report.cancelled), (72, 8, false));
    let s = last.unwrap();
    let mut songs: Vec<String> = s
        .tracks
        .iter()
        .map(|t| {
            let a = &s.albums[t.album as usize];
            let path = t.path.strip_prefix(&lib).unwrap().display();
            format!("{path} | {} | {} | {} | {:?} | {:?}", t.title, a.title, a.artist, a.year, a.cover)
        })
        .collect();
    songs.sort();
    (sizes, songs, went_on)
}

#[test]
fn a_first_import_shows_its_first_songs_before_it_is_done() {
    let (sizes, early, went_on) = import(true, true);
    assert_eq!((sizes[0], *sizes.last().unwrap()), (0, 72));
    assert!(sizes.len() > 2 && sizes[1] >= 20 && sizes[1] < 72, "{sizes:?}");
    assert!(sizes.windows(2).all(|w| w[0] <= w[1]), "{sizes:?}");
    assert!(went_on);

    let (sizes, whole, _) = import(false, false);
    assert_eq!(sizes, [0, 72], "unless it is asked for, nothing is shown early");
    assert_eq!(early, whole, "and in the end both are the same library");
}

#[test]
fn import_can_publish_before_the_first_window_opens() {
    let (sizes, _, went_on) = import(true, false);
    assert!(sizes.iter().any(|n| (1..72).contains(n)), "{sizes:?}");
    assert!(went_on);
    assert_eq!(sizes.last(), Some(&72));
}
