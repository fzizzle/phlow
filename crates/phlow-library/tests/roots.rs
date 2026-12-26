//! Other music folders while the engine runs. What is in none of them leaves
//! the library, and nothing else does.

use crate::common;

use std::collections::BTreeSet;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crossbeam_channel::Receiver;
use phlow_library::engine::{EngineHooks, TestGate, spawn_with_hooks};
use phlow_library::{
    LibraryCmd, LibraryConfig, LibraryEvent, LibraryHandle, ScanReport, Snapshot, known_folders, spawn_for_one_run,
    spawn_waiting,
};

const WAIT: Duration = Duration::from_secs(10);

struct Run {
    dir: tempfile::TempDir,
    engine: LibraryHandle,
    heard: Receiver<LibraryEvent>,
    songs: BTreeSet<String>,
}

/// One of the songs of the fixtures.
fn song() -> PathBuf {
    fn first(dir: &Path) -> Option<PathBuf> {
        let mut all: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
        all.sort();
        all.iter().find_map(|p| match p.is_dir() {
            true => first(p),
            false => p.extension().is_some_and(|e| e == "mp3" || e == "flac").then(|| p.clone()),
        })
    }
    first(&common::fixture_root()).expect("a song in the fixtures")
}

impl Run {
    /// Folders `a`, `b` and `c` with one song each, of which `roots` are scanned.
    fn new(roots: &[&str], hooks: EngineHooks) -> Run {
        let dir = tempfile::tempdir().unwrap();
        for name in ["a", "b", "c"] {
            std::fs::create_dir(dir.path().join(name)).unwrap();
            std::fs::copy(song(), dir.path().join(name).join(format!("{name}.{}", song().extension().unwrap().display()))).unwrap();
        }
        let roots = roots.iter().map(|r| dir.path().join(r)).collect();
        let (engine, heard) = spawn_with_hooks(LibraryConfig { data_dir: dir.path().join("data"), roots }, hooks);
        Run { dir, engine, heard, songs: BTreeSet::new() }
    }

    fn set(&self, roots: &[&str]) {
        self.engine.send(LibraryCmd::SetRoots(roots.iter().map(|r| self.dir.path().join(r)).collect()));
    }

    fn take(&mut self, snap: &Snapshot) {
        self.songs = snap.tracks.iter().map(|t| t.path.file_stem().unwrap().to_str().unwrap().to_owned()).collect();
    }

    /// Follows the engine until a scan is over.
    fn scanned(&mut self) -> ScanReport {
        let end = Instant::now() + WAIT;
        loop {
            match self.heard.recv_deadline(end).expect("the scan never ended") {
                LibraryEvent::Snapshot(s) => self.take(&s),
                LibraryEvent::ScanFinished(report) => return report,
                LibraryEvent::Error(e) if !phlow_library::engine::is_warning(&e) => panic!("{e}"),
                _ => {}
            }
        }
    }

    /// Follows it until these are the songs.
    fn until(&mut self, songs: &str) {
        let end = Instant::now() + WAIT;
        while self.said() != songs {
            match self.heard.recv_deadline(end) {
                Ok(LibraryEvent::Snapshot(s)) => self.take(&s),
                Ok(_) => {}
                Err(_) => panic!("there are {:?}, not {songs:?}", self.said()),
            }
        }
    }

    fn quiet(&self) {
        let heard = self.heard.recv_timeout(Duration::from_millis(300));
        assert!(heard.is_err(), "{heard:?}");
    }

    fn said(&self) -> String {
        self.songs.iter().cloned().collect()
    }
}

#[test]
fn folders_come_and_go_with_their_songs() {
    let mut run = Run::new(&["a"], EngineHooks::default());
    run.scanned();
    assert_eq!(run.said(), "a");
    run.set(&["a", "b"]);
    let report = run.scanned();
    assert_eq!((report.added, report.unchanged, run.said().as_str()), (1, 1, "ab"));
    run.set(&["b"]);
    assert_eq!((run.scanned().missing, run.said().as_str()), (1, "b"));
    // It comes back as it was: the same song, not a new one.
    run.set(&["b", "a"]);
    let report = run.scanned();
    assert_eq!((report.added, report.updated, run.said().as_str()), (0, 1, "ab"));
    run.set(&[]);
    assert_eq!((run.scanned().missing, run.said().as_str()), (2, ""));
}

#[test]
fn the_same_folders_again_are_not_scanned_again() {
    let mut run = Run::new(&["a"], EngineHooks::default());
    run.scanned();
    run.set(&["a"]);
    run.quiet();
    run.set(&["a", "b"]);
    run.set(&["a", "b"]);
    assert_eq!((run.scanned().added, run.said().as_str()), (1, "ab"));
    run.quiet();
    // Somebody may still ask for it.
    run.engine.send(LibraryCmd::Rescan);
    assert_eq!(run.scanned().unchanged, 2);
}

#[test]
fn a_new_folder_is_watched_and_one_that_went_is_not() {
    let mut run = Run::new(&["a"], EngineHooks::default());
    run.scanned();
    run.set(&["b"]);
    run.scanned();
    std::fs::copy(song(), run.dir.path().join("b/new.mp3")).unwrap();
    run.until("bnew");
    // The songs come before the scan says that it is over.
    run.scanned();
    std::fs::copy(song(), run.dir.path().join("a/other.mp3")).unwrap();
    let after = run.heard.recv_timeout(Duration::from_millis(2500));
    assert!(after.is_err(), "{after:?}");
}

#[test]
fn a_folder_that_is_not_there_or_not_readable_keeps_its_songs() {
    let mut run = Run::new(&["a", "b"], EngineHooks { offline_check: Some(Duration::from_millis(50)), ..Default::default() });
    run.scanned();
    // The drive is pulled, and then another folder is added.
    std::fs::rename(run.dir.path().join("a"), run.dir.path().join("pulled")).unwrap();
    run.set(&["a", "b", "c"]);
    let report = run.scanned();
    assert_eq!(report.offline_roots, [run.dir.path().join("a")]);
    assert_eq!((report.missing, run.said().as_str()), (0, "abc"));
    std::fs::rename(run.dir.path().join("pulled"), run.dir.path().join("a")).unwrap();
    while !run.scanned().offline_roots.is_empty() {}
    assert_eq!(run.said(), "abc");
    // One that is still listed and may not be read keeps its songs as well.
    let closed = run.dir.path().join("b");
    std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o000)).unwrap();
    run.set(&["a", "b"]);
    let report = run.scanned();
    std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!((report.missing, run.said().as_str()), (1, "ab"));
}

#[test]
fn one_folder_in_another_or_twice_has_each_song_once() {
    let mut run = Run::new(&["a"], EngineHooks::default());
    run.scanned();
    let inner = run.dir.path().join("a/inner");
    std::fs::create_dir(&inner).unwrap();
    std::fs::copy(song(), inner.join("d.mp3")).unwrap();
    run.set(&["a", "a/inner", "a"]);
    run.scanned();
    assert_eq!(run.said(), "ad");
    // The outer one goes, and what is in the inner one stays.
    run.set(&["a/inner"]);
    let report = run.scanned();
    assert_eq!((report.missing, report.added, run.said().as_str()), (1, 0, "d"));
    // An empty one is nothing to be told about.
    std::fs::create_dir(run.dir.path().join("empty")).unwrap();
    symlink(run.dir.path().join("nowhere"), run.dir.path().join("link")).unwrap();
    run.set(&["a/inner", "empty", "link"]);
    let report = run.scanned();
    assert_eq!((report.offline_roots.len(), run.said().as_str()), (1, "d"));
}

#[test]
fn the_newest_folders_count_when_they_change_during_a_scan() {
    let gate = TestGate::new();
    let mut run = Run::new(&["a"], EngineHooks { scan_gate: Some(gate.clone()), ..Default::default() });
    assert!(gate.wait_entered(1, WAIT));
    run.set(&["b"]);
    run.set(&["b", "c"]);
    gate.release();
    let report = run.scanned();
    assert!(!report.cancelled);
    assert_eq!(run.said(), "bc");
    // One end is said, that of the folders there are.
    std::thread::sleep(Duration::from_millis(200));
    assert!(run.heard.try_iter().all(|e| !matches!(e, LibraryEvent::ScanFinished(_))));
}

#[test]
fn what_a_stopped_scan_has_written_is_shown() {
    let gate = TestGate::new();
    let mut run = Run::new(&["a"], EngineHooks { batch_gate: Some(gate.clone()), ..Default::default() });
    // The song is written, and nothing after that is done yet.
    assert!(gate.wait_entered(1, WAIT));
    std::fs::create_dir(run.dir.path().join("empty")).unwrap();
    run.set(&["a", "empty"]);
    std::thread::sleep(Duration::from_millis(100));
    gate.release();
    let report = run.scanned();
    assert_eq!((report.added, report.unchanged, run.said().as_str()), (0, 1, "a"));
}

#[test]
fn a_stopped_scan_leaves_the_albums_to_the_next_one() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let run = Run::new(&[], EngineHooks::default());
    let data = run.dir.path().join("other");
    let mut db = phlow_library::Db::open(&data).unwrap();
    let art = phlow_library::ArtStore::open(&data).unwrap();
    let grouped = |db: &phlow_library::Db| -> bool {
        db.conn().query_row("SELECT count(*) FROM meta WHERE key = 'albums_parted'", [], |r| r.get(0)).unwrap()
    };
    phlow_library::scan(&mut db, &art, &[run.dir.path().join("a")], &AtomicBool::new(false), &mut |_| {}).unwrap();
    assert!(grouped(&db));
    let (roots, stop) = (["a", "b"].map(|r| run.dir.path().join(r)), AtomicBool::new(false));
    let mut written = || stop.store(true, Ordering::Relaxed);
    let report = phlow_library::scan::scan_with_batch_hook(&mut db, &art, &roots, &stop, &mut |_| {}, &mut written);
    assert!(report.unwrap().cancelled && !grouped(&db), "nobody would put its albums together");
    let report = phlow_library::scan(&mut db, &art, &roots, &AtomicBool::new(false), &mut |_| {}).unwrap();
    assert!(report.unchanged == 2 && grouped(&db));
}

#[test]
fn nothing_is_forgotten_while_the_folders_are_not_known() {
    let mut run = Run::new(&["a", "b"], EngineHooks::default());
    run.scanned();
    let data = run.dir.path().join("data");
    run.engine.send(LibraryCmd::Shutdown);
    while run.heard.recv_timeout(WAIT).is_ok() {}
    (run.engine, run.heard) = spawn_waiting(data, false);
    run.songs.clear();
    run.until("ab");
    run.engine.send(LibraryCmd::Rescan);
    run.quiet();
    run.set(&["a"]);
    assert_eq!((run.scanned().missing, run.said().as_str()), (1, "a"));
}

#[test]
fn the_library_knows_its_folders_from_the_last_time() {
    let mut run = Run::new(&["b", "a"], EngineHooks::default());
    run.scanned();
    let (data, usual) = (run.dir.path().join("data"), run.dir.path().join("usual"));
    let at = |run: &Run, names: &[&str]| Some(names.iter().map(|n| run.dir.path().join(n)).collect::<Vec<_>>());
    assert_eq!(known_folders(&data, &usual), at(&run, &["b", "a"]));
    run.set(&["a"]);
    run.scanned();
    assert_eq!(known_folders(&data, &usual), at(&run, &["a"]));
    // Those of one run are not its own.
    run.engine.send(LibraryCmd::Shutdown);
    while run.heard.recv_timeout(WAIT).is_ok() {}
    let roots = vec![run.dir.path().join("c")];
    (run.engine, run.heard) = spawn_for_one_run(LibraryConfig { data_dir: data.clone(), roots }, false);
    run.scanned();
    assert_eq!(run.said(), "c");
    assert_eq!(known_folders(&data, &usual), at(&run, &["a"]));
    // One from before they were remembered has songs, and nobody knows why.
    let db = phlow_library::Db::open(&data).unwrap();
    db.conn().execute("DELETE FROM meta WHERE key GLOB 'folder:*'", []).unwrap();
    assert_eq!(known_folders(&data, &usual), None);
    assert_eq!(known_folders(&data, &run.dir.path().join("c")), at(&run, &["c"]));
    db.conn().execute("UPDATE file SET status = 'missing'", []).unwrap();
    assert_eq!(known_folders(&data, &usual), Some(vec![usual.clone()]));
    // A new one has the usual folder, and is not made by asking.
    let none = run.dir.path().join("none");
    assert_eq!(known_folders(&none, &usual), Some(vec![usual]));
    assert!(!none.exists());
    std::fs::create_dir(&none).unwrap();
    std::fs::write(none.join("library.db"), "this is no library, whatever its name says").unwrap();
    assert_eq!(known_folders(&none, Path::new("/")), None);
}

/// How many songs each record has, by its name.
fn records(run: &mut Run) -> Vec<(String, usize)> {
    run.engine.send(LibraryCmd::Shutdown);
    while run.heard.recv_timeout(WAIT).is_ok() {}
    let db = phlow_library::Db::open(&run.dir.path().join("data")).unwrap();
    let art = phlow_library::ArtStore::open(&run.dir.path().join("data")).unwrap();
    let snap = Snapshot::build(&db, &art, 1).unwrap();
    let mut all: Vec<_> = snap.albums.iter().map(|a| (a.title.to_string(), a.tracks.len())).collect();
    all.sort();
    all
}

#[test]
fn loose_songs_of_two_folders_are_two_records() {
    let mut run = Run::new(&[], EngineHooks::default());
    let at = run.dir.path().to_owned();
    let loose = |to: &str| {
        std::fs::create_dir_all(at.join(to).parent().unwrap()).unwrap();
        std::fs::copy(common::fixture_path("Loose/untagged.mp3"), at.join(to)).unwrap();
    };
    for to in ["Tapes/1.mp3", "Tapes/2.mp3", "Tapes/Unsorted/1.mp3", "Books/1.mp3", "Books/2.mp3", "Books/Unsorted/1.mp3"] {
        loose(to);
    }
    let said = |v: &[(&str, usize)]| v.iter().map(|(t, n)| (t.to_string(), *n)).collect::<Vec<_>>();
    run.set(&["Tapes"]);
    run.scanned();
    run.set(&["Tapes", "Books"]);
    run.scanned();
    // One that comes later finds its own.
    loose("Books/3.mp3");
    run.engine.send(LibraryCmd::Rescan);
    while run.scanned().added == 0 {}
    assert_eq!(records(&mut run), said(&[("Books", 3), ("Tapes", 2), ("Unsorted", 1), ("Unsorted", 1)]));
    // Without the other folder it is still one record.
    let roots = vec![at.join("Books")];
    (run.engine, run.heard) = spawn_with_hooks(LibraryConfig { data_dir: at.join("data"), roots }, EngineHooks::default());
    run.scanned();
    loose("Books/4.mp3");
    run.engine.send(LibraryCmd::Rescan);
    while run.scanned().added == 0 {}
    assert_eq!(records(&mut run), said(&[("Books", 4), ("Unsorted", 1)]));
}

#[test]
fn a_folder_and_a_link_to_it_have_each_song_once() {
    let mut run = Run::new(&["a"], EngineHooks::default());
    run.scanned();
    let at = run.dir.path().to_owned();
    symlink(at.join("a"), at.join("link")).unwrap();
    run.set(&["a", "link"]);
    let report = run.scanned();
    assert_eq!((report.unchanged, report.added, run.said().as_str()), (1, 0, "a"));
    assert!(report.offline_roots.is_empty());
    // One that is in another only through a link counts there, and not in the other.
    std::fs::create_dir(at.join("a/inner")).unwrap();
    std::fs::copy(song(), at.join("a/inner/d.mp3")).unwrap();
    symlink(at.join("a/inner"), at.join("short")).unwrap();
    run.set(&["a", "short"]);
    let report = run.scanned();
    assert_eq!((report.unchanged, report.added), (1, 1));
    assert_eq!(records(&mut run).iter().map(|r| r.1).sum::<usize>(), 2);
}

#[test]
fn a_link_into_a_music_folder_changes_nothing_when_it_comes_and_goes() {
    let mut run = Run::new(&["a"], EngineHooks::default());
    let at = run.dir.path().to_owned();
    for (from, to) in [("a", "a/inner"), ("b", "a/.live")] {
        std::fs::create_dir(at.join(to)).unwrap();
        let song = std::fs::read_dir(at.join(from)).unwrap().map(|e| e.unwrap().path()).find(|p| p.is_file()).unwrap();
        std::fs::copy(&song, at.join(to).join(song.file_name().unwrap())).unwrap();
    }
    run.engine.send(LibraryCmd::Rescan);
    while run.scanned().unchanged < 2 {
        run.engine.send(LibraryCmd::Rescan);
    }
    while run.heard.recv_timeout(Duration::from_secs(1)).is_ok() {}
    symlink(at.join("a/inner"), at.join("link")).unwrap();
    run.set(&["link", "a"]);
    let report = run.scanned();
    assert_eq!((report.unchanged, report.added, report.missing), (2, 0, 0));
    std::fs::remove_file(at.join("link")).unwrap();
    run.engine.send(LibraryCmd::Rescan);
    let report = run.scanned();
    assert_eq!((report.unchanged, report.added, report.missing), (2, 0, 0));
    assert_eq!(report.offline_roots, [at.join("link")]);
    // One to a place that a scan passes over has its songs only there.
    symlink(at.join("a/.live"), at.join("live")).unwrap();
    run.set(&["live", "a"]);
    assert_eq!(run.scanned().added, 1);
}

#[test]
fn a_record_named_by_its_folder_keeps_its_row() {
    let dir = tempfile::tempdir().unwrap();
    let at = dir.path();
    let loose = |to: &str| {
        std::fs::create_dir_all(at.join(to).parent().unwrap()).unwrap();
        std::fs::copy(common::fixture_path("Loose/untagged.mp3"), at.join(to)).unwrap();
    };
    for to in ["A/U/1.mp3", "A/U/2.mp3", "B/U/1.mp3", "B/U/2.mp3"] {
        loose(to);
    }
    let mut db = phlow_library::Db::open(&at.join("data")).unwrap();
    let art = phlow_library::ArtStore::open(&at.join("data")).unwrap();
    let mut scan = |roots: &[&str]| -> Vec<(String, i64)> {
        let roots: Vec<_> = roots.iter().map(|r| at.join(r)).collect();
        phlow_library::scan(&mut db, &art, &roots, &Default::default(), &mut |_| {}).unwrap();
        let mut stmt = db
            .conn()
            .prepare("SELECT f.path, t.album_id FROM file f JOIN track t ON t.file_id = f.id WHERE f.status = 'present' ORDER BY f.path")
            .unwrap();
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get(1)?))).unwrap().map(Result::unwrap);
        rows.map(|(path, album)| (Path::new(&path).strip_prefix(at).unwrap().to_str().unwrap()[..3].to_owned(), album)).collect()
    };
    let edit = |song: &str| {
        let later = std::time::SystemTime::now() + Duration::from_secs(5);
        std::fs::File::options().write(true).open(at.join(song)).unwrap().set_modified(later).unwrap();
    };
    let first = scan(&["A", "B"]);
    assert_ne!(first[0].1, first[2].1);
    edit("B/U/1.mp3");
    assert_eq!(scan(&["B"]), first[2..]);
    assert_eq!(scan(&["A", "B"]), first);
    // Not even when all that was in the other one is new.
    for i in ["1", "2"] {
        std::fs::rename(at.join(format!("A/U/{i}.mp3")), at.join(format!("A/U/{i}x.mp3"))).unwrap();
    }
    edit("B/U/2.mp3");
    std::fs::File::options().write(true).open(at.join("B/U/1.mp3")).unwrap().set_modified(std::time::UNIX_EPOCH).unwrap();
    assert_eq!(scan(&["A", "B"]), first);
}
