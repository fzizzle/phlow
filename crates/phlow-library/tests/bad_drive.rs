//! Music on a drive that is pulled at the wrong moment, and on a server that does
//! not answer. The calls into the system are caught on their way: the standard
//! library is linked into this program and finds those of the same name in here.
#![cfg(any(all(target_os = "linux", target_env = "gnu"), all(target_os = "macos", target_arch = "aarch64")))]

mod common;

use std::ffi::{CStr, c_char, c_int, c_uint, c_void};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crossbeam_channel::Receiver;
use lofty::config::WriteOptions;
use lofty::tag::{Accessor, Tag, TagExt, TagType};
use phlow_library::engine::{EngineHooks, spawn_with_hooks};
use phlow_library::scan::scan_with_batch_hook;
use phlow_library::{ArtStore, Db, LibraryCmd, LibraryConfig, LibraryEvent, LibraryHandle, ScanReport, scan};

/// While it is set, no list of a folder called `failing` can be read to its end.
static FAILS: AtomicBool = AtomicBool::new(false);

/// What does not answer.
struct Hung {
    /// All paths that this is in.
    at: &'static str,
    /// It can still be asked what is there, and nothing can be opened.
    lists: bool,
    /// How many have asked.
    asked: usize,
}

static HUNG: Mutex<Vec<Hung>> = Mutex::new(Vec::new());

fn no_answer(at: &'static str, lists: bool) {
    HUNG.lock().unwrap().push(Hung { at, lists, asked: 0 });
}

fn answers_again(at: &str) {
    HUNG.lock().unwrap().retain(|h| h.at != at);
}

fn asked(at: &str) -> usize {
    HUNG.lock().unwrap().iter().find(|h| h.at == at).unwrap().asked
}

unsafe extern "C" {
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dirfd(dir: *mut c_void) -> c_int;
    #[cfg_attr(target_os = "macos", link_name = "__error")]
    fn __errno_location() -> *mut c_int;
}

fn next(name: &CStr) -> *mut c_void {
    let next = unsafe { dlsym(-1isize as *mut c_void, name.as_ptr()) };
    assert!(!next.is_null());
    next
}

/// Which folder is being read.
#[cfg(target_os = "linux")]
fn folder_of(dir: *mut c_void) -> PathBuf {
    std::fs::read_link(format!("/proc/self/fd/{}", unsafe { dirfd(dir) })).unwrap_or_default()
}

#[cfg(target_os = "macos")]
fn folder_of(dir: *mut c_void) -> PathBuf {
    unsafe extern "C" {
        fn fcntl(fd: c_int, what: c_int, ...) -> c_int;
    }
    const F_GETPATH: c_int = 50;
    // As long as a path can be.
    let mut path: [c_char; 1024] = [0; 1024];
    match unsafe { fcntl(dirfd(dir), F_GETPATH, path.as_mut_ptr()) } {
        0 => unsafe { CStr::from_ptr(path.as_ptr()) }.to_string_lossy().into_owned().into(),
        _ => PathBuf::new(),
    }
}

/// Under this name the standard library reads a folder. One called `slowly` takes longer than
/// Phlow waits for a sign of life.
#[cfg_attr(target_os = "linux", unsafe(export_name = "readdir64"))]
#[cfg_attr(target_os = "macos", unsafe(export_name = "readdir"))]
unsafe extern "C" fn read_folder(dir: *mut c_void) -> *mut c_void {
    let at = folder_of(dir);
    if at.ends_with("failing") && FAILS.load(Ordering::SeqCst) {
        unsafe { *__errno_location() = 5 };
        return std::ptr::null_mut();
    }
    let name = if cfg!(target_os = "macos") { c"readdir" } else { c"readdir64" };
    let real: unsafe extern "C" fn(*mut c_void) -> *mut c_void = unsafe { std::mem::transmute(next(name)) };
    let entry = unsafe { real(dir) };
    if entry.is_null() && at.ends_with("slowly") {
        std::thread::sleep(Duration::from_secs(11));
        unsafe { *__errno_location() = 0 };
    }
    entry
}

fn hang(path: *const c_char, opens: bool) {
    let path = if path.is_null() { "".into() } else { unsafe { CStr::from_ptr(path) }.to_string_lossy() };
    let mut first = 1;
    let mut hangs = || {
        let mut all = HUNG.lock().unwrap();
        let of = all.iter_mut().find(|h| path.contains(h.at) && (opens || !h.lists));
        of.map(|h| h.asked += std::mem::take(&mut first)).is_some()
    };
    while hangs() {
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Before a file is opened. A disk tries one called `damaged.mp3` again and again, for longer
/// than Phlow waits for a sign of life, before it says that it cannot be read: then this is
/// true.
fn cannot_open(path: *const c_char) -> bool {
    hang(path, true);
    let damaged = !path.is_null() && unsafe { CStr::from_ptr(path) }.to_bytes().ends_with(b"/damaged.mp3");
    if damaged {
        std::thread::sleep(Duration::from_secs(12));
        unsafe { *__errno_location() = 5 };
    }
    damaged
}

type Open = unsafe extern "C" fn(*const c_char, c_int, ...) -> c_int;

/// Under this name the standard library opens a file.
#[cfg(target_os = "linux")]
#[unsafe(no_mangle)]
unsafe extern "C" fn open64(path: *const c_char, flags: c_int, mode: c_uint) -> c_int {
    if cannot_open(path) {
        return -1;
    }
    let real: Open = unsafe { std::mem::transmute(next(c"open64")) };
    unsafe { real(path, flags, mode) }
}

/// The same on a Mac. What takes the place of the dots is on the stack there, as the ninth of
/// these is.
#[cfg(target_os = "macos")]
#[unsafe(no_mangle)]
// Rust has no way yet to write the dots in a function of its own.
#[allow(clippy::too_many_arguments, invalid_runtime_symbol_definitions)]
unsafe extern "C" fn open(
    path: *const c_char, flags: c_int, _: usize, _: usize, _: usize, _: usize, _: usize, _: usize, mode: c_uint,
) -> c_int {
    if cannot_open(path) {
        return -1;
    }
    let real: Open = unsafe { std::mem::transmute(next(c"open")) };
    unsafe { real(path, flags, mode) }
}

/// Under this name it asks what a file is.
#[cfg(target_os = "linux")]
#[unsafe(no_mangle)]
unsafe extern "C" fn statx(fd: c_int, path: *const c_char, flags: c_int, mask: c_uint, out: *mut c_void) -> c_int {
    hang(path, false);
    type Statx = unsafe extern "C" fn(c_int, *const c_char, c_int, c_uint, *mut c_void) -> c_int;
    let real: Statx = unsafe { std::mem::transmute(next(c"statx")) };
    unsafe { real(fd, path, flags, mask, out) }
}

/// Under these two on a Mac.
#[cfg(target_os = "macos")]
mod stats {
    use super::*;

    type Stat = unsafe extern "C" fn(*const c_char, *mut c_void) -> c_int;

    #[unsafe(no_mangle)]
    unsafe extern "C" fn stat(path: *const c_char, out: *mut c_void) -> c_int {
        hang(path, false);
        let real: Stat = unsafe { std::mem::transmute(next(c"stat")) };
        unsafe { real(path, out) }
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn lstat(path: *const c_char, out: *mut c_void) -> c_int {
        hang(path, false);
        let real: Stat = unsafe { std::mem::transmute(next(c"lstat")) };
        unsafe { real(path, out) }
    }
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let (from, to) = (e.as_ref().unwrap().path(), to.join(e.unwrap().file_name()));
        if from.is_dir() { copy(&from, &to) } else { std::fs::copy(from, to).map(|_| ()).unwrap() }
    }
}

fn count(db: &Db, what: &str) -> i64 {
    db.conn().query_row(&format!("SELECT count(*) FROM {what}"), [], |r| r.get(0)).unwrap()
}

fn all(db: &mut Db, art: &ArtStore, root: &Path) -> ScanReport {
    scan(db, art, &[root.to_path_buf()], &AtomicBool::new(false), &mut |_| {}).unwrap()
}

const PRESENT: &str = "file WHERE status = 'present'";
const COVERS: &str = "album WHERE cover_key IS NOT NULL";

#[test]
fn covers_of_a_drive_that_went_are_read_when_it_is_back() {
    let dir = tempfile::tempdir().unwrap();
    let (lib, away) = (dir.path().join("lib"), dir.path().join("away"));
    copy(&common::fixture_root(), &lib);
    let mut db = Db::open(&dir.path().join("data")).unwrap();
    let art = ArtStore::open(&dir.path().join("data")).unwrap();
    // It goes when the songs are written and no cover is read.
    let pull = |db: &mut Db| {
        let mut pull = || drop(std::fs::rename(&lib, &away));
        scan_with_batch_hook(db, &art, std::slice::from_ref(&lib), &AtomicBool::new(false), &mut |_| {}, &mut pull).unwrap();
        assert!(away.exists());
        std::fs::rename(&away, &lib).unwrap();
    };
    pull(&mut db);
    assert_eq!(count(&db, COVERS), 0);
    all(&mut db, &art, &lib);
    let covers = count(&db, COVERS);
    assert!(covers > 0, "nobody looks again");
    // An album that had one keeps it.
    for e in walkdir::WalkDir::new(&lib).into_iter().map(Result::unwrap).filter(|e| e.file_type().is_file()) {
        std::fs::File::open(e.path()).unwrap().set_modified(std::time::SystemTime::now()).unwrap();
    }
    pull(&mut db);
    assert_eq!(count(&db, COVERS), covers);
    // One where nobody finds anything is not read again each time.
    all(&mut db, &art, &lib);
    let read = count(&db, "meta WHERE key LIKE 'album_art:%'");
    assert_eq!(read, count(&db, "album"));
}

#[test]
fn a_library_that_took_a_pulled_drive_for_no_covers_looks_once_more() {
    let dir = tempfile::tempdir().unwrap();
    let lib = dir.path().join("lib");
    copy(&common::fixture_root(), &lib);
    let mut db = Db::open(&dir.path().join("data")).unwrap();
    let art = ArtStore::open(&dir.path().join("data")).unwrap();
    all(&mut db, &art, &lib);
    let covers = count(&db, COVERS);
    // As an earlier version has left it.
    db.conn()
        .execute_batch(
            "UPDATE album SET cover_key = NULL;
             UPDATE meta SET value = '0' || substr(value, 2) WHERE key LIKE 'album_art:%';
             DELETE FROM meta WHERE key = 'covers_looked_again';",
        )
        .unwrap();
    all(&mut db, &art, &lib);
    assert_eq!(count(&db, COVERS), covers);
}

#[test]
fn a_list_that_breaks_off_counts_for_its_folder_only() {
    let dir = tempfile::tempdir().unwrap();
    let (lib, failing) = (dir.path().join("lib"), dir.path().join("lib/failing"));
    copy(&common::fixture_root(), &lib);
    copy(&common::fixture_root().join("Loose"), &failing);
    let art = ArtStore::open(&dir.path().join("data")).unwrap();
    let mut db = Db::open(&dir.path().join("data")).unwrap();
    all(&mut db, &art, &lib);
    let (songs, covers) = (count(&db, PRESENT), count(&db, COVERS));
    FAILS.store(true, Ordering::SeqCst);
    let report = all(&mut db, &art, &lib);
    assert_eq!((report.missing, count(&db, PRESENT)), (0, songs), "{report:?}");
    assert!(report.failed.iter().any(|(path, _)| *path == failing), "it is said: {report:?}");
    // What is really deleted elsewhere goes.
    std::fs::remove_file(lib.join("Various/Mix/01.mp3")).unwrap();
    assert_eq!(all(&mut db, &art, &lib).missing, 1);
    // A first import has the covers of all the others.
    let mut new = Db::open(&dir.path().join("new")).unwrap();
    all(&mut new, &ArtStore::open(&dir.path().join("new")).unwrap(), &lib);
    assert_eq!(count(&new, COVERS), covers);
    FAILS.store(false, Ordering::SeqCst);
    assert_eq!(all(&mut db, &art, &lib).unchanged as i64, songs - 1);
}

fn finished(heard: &Receiver<LibraryEvent>, within: Duration) -> Option<ScanReport> {
    let end = Instant::now() + within;
    loop {
        match heard.recv_deadline(end) {
            Ok(LibraryEvent::ScanFinished(report)) => return Some(report),
            Ok(_) => {}
            Err(_) => return None,
        }
    }
}

#[test]
fn a_server_that_does_not_answer_holds_up_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (nas, a, b) = (dir.path().join("nas"), dir.path().join("a"), dir.path().join("b"));
    for folder in [&nas, &a, &b] {
        copy(&common::fixture_root().join("Alpha"), folder);
    }
    let start = |roots: &[&PathBuf]| {
        let roots = roots.iter().map(|r| (*r).clone()).collect();
        spawn_with_hooks(LibraryConfig { data_dir: dir.path().join("data"), roots }, EngineHooks::default())
    };
    let long = Duration::from_secs(60);
    let (engine, heard) = start(&[&nas, &a]);
    let songs = finished(&heard, long).unwrap().added;

    no_answer("/nas", false);
    engine.send(LibraryCmd::Rescan);
    std::thread::sleep(Duration::from_millis(300));
    // Taken off, it is gone, and the others are scanned.
    let t = Instant::now();
    engine.send(LibraryCmd::SetRoots(vec![a.clone(), b.clone()]));
    let report = finished(&heard, long).expect("the scan waits for the server");
    assert!(t.elapsed() < Duration::from_secs(8), "{:?}", t.elapsed());
    assert_eq!((report.added, report.missing, report.unchanged), (songs / 2, songs / 2, songs / 2));

    // Listed, it is a folder that is not there: its songs would stay.
    engine.send(LibraryCmd::SetRoots(vec![nas.clone(), a.clone()]));
    let report = finished(&heard, long).expect("the scan waits for the server");
    assert_eq!((report.offline_roots.as_slice(), report.unchanged), (std::slice::from_ref(&nas), songs / 2));

    // It does not keep Phlow from ending either.
    engine.send(LibraryCmd::SetRoots(vec![nas.clone(), b.clone()]));
    std::thread::sleep(Duration::from_millis(300));
    let t = Instant::now();
    drop(engine);
    assert!(t.elapsed() < Duration::from_secs(6), "{:?}", t.elapsed());

    // Once it answers it is there again.
    let (_engine, heard) = start(&[&nas, &a]);
    let report = finished(&heard, long).expect("the scan waits for the server");
    assert_eq!(report.offline_roots.as_slice(), std::slice::from_ref(&nas));
    answers_again("/nas");
    let report = finished(&heard, long).expect("nobody looks whether it is back");
    assert!(report.offline_roots.is_empty() && report.updated + report.added == songs / 2, "{report:?}");
}

const LONG: Duration = Duration::from_secs(60);

/// An engine that looks all the time whether a folder is back.
fn engine(dir: &Path, roots: &[&PathBuf]) -> (LibraryHandle, Receiver<LibraryEvent>) {
    let roots = roots.iter().map(|r| (*r).clone()).collect();
    let hooks = EngineHooks { offline_check: Some(Duration::from_millis(200)), ..EngineHooks::default() };
    spawn_with_hooks(LibraryConfig { data_dir: dir.join("data"), roots }, hooks)
}

/// How many songs come until all folders are there.
fn added(heard: &Receiver<LibraryEvent>) -> usize {
    let mut added = 0;
    loop {
        let report = finished(heard, LONG).expect("nobody looks whether it is back");
        added += report.added;
        if report.offline_roots.is_empty() {
            return added;
        }
    }
}

#[test]
fn albums_on_a_dead_server_do_not_keep_a_new_song_out() {
    let dir = tempfile::tempdir().unwrap();
    let (server, a) = (dir.path().join("dead"), dir.path().join("a"));
    copy(&common::fixture_root().join("Alpha"), &a);
    std::fs::create_dir(&server).unwrap();
    // Nobody can tell whether these are one album without reading them.
    for (artist, number) in [("Ada", 1), ("Bo", 1)] {
        let song = server.join(format!("{artist}.mp3"));
        std::fs::copy(common::fixture_path("Loose/untagged.mp3"), &song).unwrap();
        let mut tag = Tag::new(TagType::Id3v2);
        tag.set_artist(artist.into());
        tag.set_album("Greatest Hits".into());
        tag.set_track(number);
        tag.save_to_path(&song, WriteOptions::default()).unwrap();
    }
    let (handle, heard) = engine(dir.path(), &[&server, &a]);
    assert_eq!(added(&heard), 5);
    no_answer("/dead", false);
    copy(&common::fixture_root().join("Loose"), &a.join("Loose"));
    let report = finished(&heard, LONG).expect("the scan waits for the server");
    assert_eq!((report.added, report.offline_roots.as_slice()), (1, std::slice::from_ref(&server)));
    let t = Instant::now();
    drop(handle);
    assert!(t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
    answers_again("/dead");
}

#[test]
fn a_server_that_falls_silent_while_songs_are_read_holds_up_only_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let (server, a) = (dir.path().join("mute"), dir.path().join("a"));
    for i in 0..20 {
        copy(&common::fixture_root().join("Alpha"), &server.join(i.to_string()));
    }
    copy(&common::fixture_root().join("Alpha"), &a);
    no_answer("/mute", true);
    let (_handle, heard) = engine(dir.path(), &[&server, &a]);
    let report = finished(&heard, LONG).expect("the scan waits for the server");
    assert_eq!((report.added, report.offline_roots.as_slice()), (3, std::slice::from_ref(&server)));
    assert!(report.failed.is_empty(), "{report:?}");
    // It is not asked again before those who asked have their answer.
    let before = asked("/mute");
    assert!(finished(&heard, Duration::from_secs(12)).is_none());
    assert_eq!(asked("/mute"), before);
    answers_again("/mute");
    assert_eq!(added(&heard), 60);
}

#[test]
fn a_server_that_falls_silent_while_covers_are_read_leaves_them_for_later() {
    let dir = tempfile::tempdir().unwrap();
    let roots = [dir.path().join("hush"), dir.path().join("a")];
    copy(&common::fixture_root().join("Alpha"), &roots[0]);
    copy(&common::fixture_root().join("Beta"), &roots[1]);
    let mut db = Db::open(&dir.path().join("data")).unwrap();
    let art = ArtStore::open(&dir.path().join("data")).unwrap();
    let mut goes = || no_answer("/hush", true);
    let report =
        scan_with_batch_hook(&mut db, &art, &roots, &AtomicBool::new(false), &mut |_| {}, &mut goes).unwrap();
    answers_again("/hush");
    assert_eq!((report.added, report.unanswered.as_slice()), (5, &roots[..1]));
    assert_eq!(count(&db, COVERS), 1);
    scan(&mut db, &art, &roots, &AtomicBool::new(false), &mut |_| {}).unwrap();
    assert_eq!(count(&db, COVERS), 2);
}

#[test]
fn a_dead_server_inside_a_music_folder_is_asked_once() {
    let dir = tempfile::tempdir().unwrap();
    let (music, b) = (dir.path().join("music"), dir.path().join("b"));
    copy(&common::fixture_root().join("Alpha"), &music.join("inner"));
    copy(&common::fixture_root().join("Beta"), &b);
    no_answer("/inner", false);
    let (handle, heard) = engine(dir.path(), &[&music]);
    let report = finished(&heard, LONG).expect("the start waits for the server");
    assert_eq!(report.offline_roots.as_slice(), std::slice::from_ref(&music));
    let before = asked("/inner");
    std::thread::sleep(Duration::from_secs(12));
    assert_eq!(asked("/inner"), before, "more and more threads wait");
    answers_again("/inner");
    assert_eq!(added(&heard), 3);
    drop(handle);

    no_answer("/inner", false);
    let (handle, heard) = engine(dir.path(), &[&music]);
    std::thread::sleep(Duration::from_millis(500));
    let t = Instant::now();
    handle.send(LibraryCmd::SetRoots(vec![b.clone()]));
    assert_eq!(finished(&heard, LONG).expect("the other folder waits for the server").added, 2);
    assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());
    let t = Instant::now();
    drop(handle);
    assert!(t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
    answers_again("/inner");
}

#[test]
fn a_folder_that_is_slow_to_list_gets_in_all_the_same() {
    let dir = tempfile::tempdir().unwrap();
    let (cloud, a) = (dir.path().join("cloud"), dir.path().join("a"));
    copy(&common::fixture_root().join("Alpha"), &cloud.join("slowly"));
    copy(&common::fixture_root().join("Beta"), &a);
    let (_handle, heard) = engine(dir.path(), &[&cloud, &a]);
    let report = finished(&heard, LONG).unwrap();
    assert_eq!((report.added, report.offline_roots.as_slice()), (2, std::slice::from_ref(&cloud)));
    assert_eq!(added(&heard), 3);
}

#[test]
fn a_damaged_file_costs_the_others_their_covers_once_at_most() {
    let dir = tempfile::tempdir().unwrap();
    let music = dir.path().join("music");
    copy(&common::fixture_root().join("Alpha"), &music.join("Alpha"));
    let (whole, damaged) = (music.join("whole.mp3"), music.join("damaged.mp3"));
    std::fs::copy(common::fixture_path("Loose/untagged.mp3"), &whole).unwrap();
    std::fs::rename(&whole, &damaged).unwrap();
    let (handle, heard) = engine(dir.path(), &[&music]);
    let is_named = |report: &ScanReport| report.failed.iter().map(|(path, _)| path).eq([&damaged]);
    let first = finished(&heard, LONG).unwrap();
    assert_eq!((first.added, first.offline_roots.as_slice()), (3, std::slice::from_ref(&music)));
    let second = finished(&heard, LONG).expect("nobody looks whether it is back");
    assert!(second.offline_roots.is_empty() && is_named(&second), "{second:?}");
    assert!(finished(&heard, Duration::from_secs(14)).is_none(), "it is scanned for ever");
    // Nor does it keep out what comes later.
    copy(&common::fixture_root().join("Beta"), &dir.path().join("Beta"));
    std::fs::rename(dir.path().join("Beta"), music.join("Beta")).unwrap();
    let mut later = finished(&heard, LONG).unwrap();
    assert!(later.offline_roots.is_empty() && is_named(&later), "{later:?}");
    while let Some(report) = finished(&heard, Duration::from_secs(14)) {
        later.added += report.added;
        assert!(report.offline_roots.is_empty(), "{report:?}");
    }
    assert_eq!(later.added, 2);
    drop(handle);
    assert_eq!(count(&Db::open(&dir.path().join("data")).unwrap(), COVERS), 2);
}
