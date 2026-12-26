#![cfg(target_os = "linux")]

//! Cover files on disk, and how often a song and its cover are told.
use crate::common;

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use common::*;
use crossbeam_channel::unbounded;
use image::RgbaImage;
use phlow_app::mpris::{DETAILS_LIMIT, MprisHandle, spawn_mpris_handle, spawn_mpris_with_covers};
use phlow_audio::AudioHandle;
use phlow_library::{ArtStore, CoverKey, TrackId};
use phlow_ui::SharedSnapshot;

const NAME: &str = "org.mpris.MediaPlayer2.phlow";
const QUIET: Duration = Duration::from_millis(900);
const RED: CoverKey = CoverKey(0xaa);
const BLUE: CoverKey = CoverKey(0xbb);

fn art() -> PathBuf {
    runtime_dir().join("phlow/art")
}

fn own_art() -> PathBuf {
    art().join(std::process::id().to_string())
}

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

/// Three songs; the first two share the red cover, the third has the blue one.
fn songs(wav: &Path) -> SharedSnapshot {
    build_snapshot(vec![
        (TrackId(1), wav, "One", "A", "A", 20_000, Some(RED)),
        (TrackId(2), wav, "Two", "A", "A", 20_000, Some(RED)),
        (TrackId(3), wav, "Three", "A", "B", 20_000, Some(BLUE)),
    ])
}

/// Longer than a busy machine takes for one cover.
const PATIENT: Duration = Duration::from_secs(30);

fn serve(load: impl FnMut(CoverKey) -> Option<RgbaImage> + Send + 'static, snap: SharedSnapshot) -> (AudioHandle, MprisHandle) {
    serve_waiting(DETAILS_LIMIT, load, snap)
}

/// With `limit` for the cover of a new song.
fn serve_waiting(
    limit: Duration,
    load: impl FnMut(CoverKey) -> Option<RgbaImage> + Send + 'static,
    snap: SharedSnapshot,
) -> (AudioHandle, MprisHandle) {
    let audio = spawn_null_audio();
    let mpris = spawn_mpris_with_covers(audio.clone(), snap, load, unbounded().0, limit).unwrap();
    assert_eq!(mpris.bus_name(Duration::from_secs(5)).as_deref(), Some(NAME));
    (audio, mpris)
}

fn picture() -> Option<RgbaImage> {
    Some(RgbaImage::from_pixel(8, 8, image::Rgba([200, 10, 10, 255])))
}

fn file_url(key: CoverKey) -> Option<String> {
    Some(format!("file://{}", own_art().join(format!("{:032x}.jpg", key.0)).display()))
}

#[test]
fn a_cached_cover_comes_with_the_one_signal_of_its_song() {
    isolated("a_cached_cover_comes_with_the_one_signal_of_its_song", Some("rt"), || {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("a.wav");
        write_silent_wav(&wav, 20_000);
        let loads = Arc::new(AtomicUsize::new(0));
        let counted = loads.clone();
        let (audio, _mpris) = serve_waiting(
            PATIENT,
            move |_| {
                counted.fetch_add(1, Ordering::SeqCst);
                picture()
            },
            songs(&wav),
        );
        let signals = signals();
        queue(&audio, &[(TrackId(1), &wav)], 0, false);
        assert_eq!(signals.songs_once_told(QUIET), [("One".into(), file_url(RED))]);
        queue(&audio, &[(TrackId(2), &wav)], 0, false);
        assert_eq!(signals.songs_once_told(QUIET), [("Two".into(), file_url(RED))]);
        assert_eq!(loads.load(Ordering::SeqCst), 1, "the second song uses the file of the first");
    });
}

#[test]
fn a_slow_cover_follows_in_a_second_signal() {
    isolated("a_slow_cover_follows_in_a_second_signal", Some("rt"), || {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("a.wav");
        write_silent_wav(&wav, 20_000);
        let (go, gate) = unbounded::<()>();
        let (audio, _mpris) = serve(
            move |_| {
                gate.recv().ok()?;
                picture()
            },
            songs(&wav),
        );
        let signals = signals();
        queue(&audio, &[(TrackId(1), &wav)], 0, true);
        assert_eq!(signals.songs(QUIET), [("One".into(), None)], "the song is told without its cover");
        go.send(()).unwrap();
        assert_eq!(signals.songs(QUIET), [("One".into(), file_url(RED))], "and once more with it");
    });
}

#[test]
fn a_failed_cover_costs_no_extra_signal() {
    isolated("a_failed_cover_costs_no_extra_signal", Some("rt"), || {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("a.wav");
        write_silent_wav(&wav, 20_000);
        let (go, gate) = unbounded::<()>();
        let (audio, _mpris) = serve(
            move |key| {
                if key == BLUE {
                    let _ = gate.recv();
                }
                None
            },
            songs(&wav),
        );
        let signals = signals();
        queue(&audio, &[(TrackId(1), &wav)], 0, true);
        assert_eq!(signals.songs(QUIET), [("One".into(), None)], "failed at once");
        queue(&audio, &[(TrackId(3), &wav)], 0, true);
        assert_eq!(signals.songs(QUIET), [("Three".into(), None)]);
        go.send(()).unwrap();
        assert_eq!(signals.songs(QUIET), [], "failed after the song was told");
    });
}

#[test]
fn a_song_changed_during_the_export_gets_only_its_own_cover() {
    isolated("a_song_changed_during_the_export_gets_only_its_own_cover", Some("rt"), || {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("a.wav");
        write_silent_wav(&wav, 20_000);
        let (go, gate) = unbounded::<()>();
        let (asked, loading) = unbounded();
        let (audio, _mpris) = serve_waiting(
            PATIENT,
            move |key| {
                let _ = asked.send(key);
                if key == RED {
                    let _ = gate.recv();
                }
                picture()
            },
            songs(&wav),
        );
        let signals = signals();
        queue(&audio, &[(TrackId(1), &wav)], 0, true);
        assert_eq!(loading.recv_timeout(Duration::from_secs(3)), Ok(RED));
        queue(&audio, &[(TrackId(3), &wav)], 0, true);
        go.send(()).unwrap();
        assert_eq!(signals.songs_once_told(QUIET), [("Three".into(), file_url(BLUE))]);
    });
}

#[test]
fn covers_that_cannot_be_written_leave_the_song_told_once() {
    isolated("covers_that_cannot_be_written_leave_the_song_told_once", Some("rt"), || {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("a.wav");
        write_silent_wav(&wav, 20_000);
        std::fs::write(runtime_dir().join("phlow"), b"a file in the way").unwrap();
        let (audio, _mpris) = serve(|_| picture(), songs(&wav));
        let signals = signals();
        queue(&audio, &[(TrackId(1), &wav)], 0, false);
        assert_eq!(signals.songs(QUIET), [("One".into(), None)]);
        assert_eq!(std::fs::read(runtime_dir().join("phlow")).unwrap(), b"a file in the way");
    });
}

#[test]
fn covers_are_private_and_go_when_the_service_stops() {
    isolated("covers_are_private_and_go_when_the_service_stops", Some("rt"), || {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("a.wav");
        write_silent_wav(&wav, 20_000);
        std::fs::create_dir_all(art()).unwrap();
        std::fs::set_permissions(art(), std::fs::Permissions::from_mode(0o755)).unwrap();
        let (audio, mpris) = serve(|_| picture(), songs(&wav));
        queue(&audio, &[(TrackId(1), &wav)], 0, false);
        let remote = Remote::new(NAME);
        eventually("the cover is told", || remote.art_url().is_some());
        assert_eq!(remote.art_url(), file_url(RED));
        assert_eq!((mode(&art()), mode(&own_art())), (0o700, 0o700));
        for file in std::fs::read_dir(own_art()).unwrap().chain(std::fs::read_dir(art()).unwrap()) {
            let path = file.unwrap().path();
            assert!(path.is_dir() || mode(&path) == 0o600, "{} is {:o}", path.display(), mode(&path));
        }
        mpris.stop();
        assert_eq!(std::fs::read_dir(art()).unwrap().count(), 0, "this run left files behind");
    });
}

#[test]
fn only_the_covers_of_dead_runs_are_swept() {
    isolated("only_the_covers_of_dead_runs_are_swept", Some("rt"), || {
        let cover = format!("{:032x}.jpg", 7);
        let fill = |name: &str, file: &str| {
            let dir = art().join(name);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(file), b"x").unwrap();
            dir.join(file)
        };
        // A dead run whose number now belongs to a live process that has nothing to do with Phlow,
        // with a half-written cover, and one that left its lock file.
        let reused = fill(&std::os::unix::process::parent_id().to_string(), &cover);
        let half = fill(&std::os::unix::process::parent_id().to_string(), &format!(".{:032x}.3.tmp", 7));
        let crashed = fill("4000001", &cover);
        std::fs::write(art().join("4000001.lock"), b"").unwrap();
        // A run in another container: its number is nobody's here, and its lock is held.
        let held = fill("4000002", &cover);
        let lock = std::fs::File::create(art().join("4000002.lock")).unwrap();
        lock.lock().unwrap();
        // Names this module never writes.
        let others = [
            fill("007", &cover),
            fill("12a", &cover),
            fill("+4000004", &cover),
            fill("99999999999", &cover),
            fill("4000003", "holiday.jpg"),
            fill("4000003", "7.jpg"),
            fill("4000003", &format!("{:032X}.jpg", 0xabc)),
        ];
        let elsewhere = runtime_dir().join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::fs::write(elsewhere.join(&cover), b"x").unwrap();
        std::os::unix::fs::symlink(&elsewhere, art().join("4000005")).unwrap();

        let (_audio, mpris) = serve(|_| picture(), phlow_ui::empty_shared_snapshot());
        eventually("dead runs are swept", || !crashed.exists() && !reused.exists());
        // Stopping waits for the sweep to be over.
        mpris.stop();
        assert!(!half.exists());
        assert!(!crashed.parent().unwrap().exists() && !reused.parent().unwrap().exists());
        assert!(!art().join("4000001.lock").exists());
        assert!(held.exists() && art().join("4000002.lock").exists(), "a live run lost its covers");
        for other in others {
            assert!(other.exists(), "{} is not this module's", other.display());
        }
        assert!(elsewhere.join(&cover).exists(), "a link was followed");
    });
}

/// Every file and folder under `dir`, with its mode.
fn all_in(dir: &Path) -> Vec<(PathBuf, u32)> {
    let mut all = vec![(dir.to_owned(), mode(dir))];
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() { all.extend(all_in(&path)) } else { all.push((path.clone(), mode(&path))) }
    }
    all.sort();
    all
}

/// Nothing is written, cleared or made private at the other end of a link.
#[test]
fn a_link_in_place_of_a_folder_is_refused() {
    isolated("a_link_in_place_of_a_folder_is_refused", Some("rt"), || {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("a.wav");
        write_silent_wav(&wav, 20_000);
        let cover = format!("{:032x}.jpg", 7);
        for (round, link) in [runtime_dir().join("phlow"), art(), own_art()].into_iter().enumerate() {
            let elsewhere = runtime_dir().join(format!("elsewhere{round}"));
            for run in ["4000001", "art/4000001"] {
                std::fs::create_dir_all(elsewhere.join(run)).unwrap();
                std::fs::write(elsewhere.join(run).join(&cover), b"x").unwrap();
            }
            std::fs::set_permissions(&elsewhere, std::fs::Permissions::from_mode(0o755)).unwrap();
            let before = all_in(&elsewhere);
            std::fs::create_dir_all(link.parent().unwrap()).unwrap();
            std::os::unix::fs::symlink(&elsewhere, &link).unwrap();

            let (audio, mpris) = serve(|_| picture(), songs(&wav));
            let signals = signals();
            queue(&audio, &[(TrackId(1), &wav)], 0, false);
            assert_eq!(signals.songs(QUIET), [("One".into(), None)], "{}", link.display());
            mpris.stop();
            assert_eq!(all_in(&elsewhere), before, "{}", link.display());
            assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
            std::fs::remove_file(&link).unwrap();
        }
    });
}

#[test]
fn a_link_in_place_of_a_lock_is_refused() {
    isolated("a_link_in_place_of_a_lock_is_refused", Some("rt"), || {
        let dead = art().join("4000001");
        std::fs::create_dir_all(&dead).unwrap();
        std::fs::write(dead.join(format!("{:032x}.jpg", 7)), b"x").unwrap();
        let made = runtime_dir().join("made");
        std::os::unix::fs::symlink(&made, art().join("4000001.lock")).unwrap();
        let (_audio, mpris) = serve(|_| picture(), phlow_ui::empty_shared_snapshot());
        mpris.stop();
        assert!(!made.exists(), "a file was made through a link");
        // Its own lock.
        let own = art().join(format!("{}.lock", std::process::id()));
        std::os::unix::fs::symlink(&made, &own).unwrap();
        let (_audio, mpris) = serve(|_| picture(), phlow_ui::empty_shared_snapshot());
        mpris.stop();
        assert!(!made.exists(), "a file was made through a link");
        assert!(!own_art().exists());
    });
}

/// A second Phlow, run by the test of the same name until its standard input closes.
struct Second {
    child: Child,
    /// Kept open: the child still writes to it when it quits.
    _output: BufReader<ChildStdout>,
    told: HashMap<String, String>,
}

impl Second {
    fn start(test: &str, data: &Path, wav: &Path) -> Self {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &full_name(test), "--nocapture"])
            .env("PHLOW_SECOND", "1")
            .env("PHLOW_DATA", data)
            .env("PHLOW_WAV", wav)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut told = HashMap::new();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        while !told.contains_key("ready") {
            let mut line = String::new();
            assert!(output.read_line(&mut line).unwrap() > 0, "the second Phlow is not ready");
            if let Some((k, v)) = line.trim_end().split_once('=') {
                told.insert(k.to_owned(), v.to_owned());
            }
        }
        Second { child, _output: output, told }
    }

    fn folder(&self) -> PathBuf {
        art().join(self.child.id().to_string())
    }

    fn quit(mut self) {
        drop(self.child.stdin.take());
        assert!(self.child.wait().unwrap().success());
    }

    fn crash(mut self) -> PathBuf {
        let folder = self.folder();
        self.child.kill().unwrap();
        self.child.wait().unwrap();
        folder
    }
}

impl Drop for Second {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn play_with_cover(data: &Path, wav: &Path, key: CoverKey, title: &str) -> (AudioHandle, MprisHandle, String) {
    let audio = spawn_null_audio();
    let snap = build_snapshot(vec![(TrackId(1), wav, title, "A", "A", 20_000, Some(key))]);
    let mpris = spawn_mpris_handle(audio.clone(), snap, data.to_path_buf(), unbounded().0).unwrap();
    let name = mpris.bus_name(Duration::from_secs(5)).expect("on the bus");
    queue(&audio, &[(TrackId(1), wav)], 0, false);
    let remote = Remote::new(&name);
    eventually("the cover is told", || remote.art_url().is_some());
    (audio, mpris, name)
}

#[test]
fn two_instances_keep_their_own_name_and_covers() {
    const TEST: &str = "two_instances_keep_their_own_name_and_covers";
    if is_child() && std::env::var_os("PHLOW_SECOND").is_some() {
        let (data, wav) =
            (PathBuf::from(std::env::var_os("PHLOW_DATA").unwrap()), PathBuf::from(std::env::var_os("PHLOW_WAV").unwrap()));
        let key = ArtStore::open(&data).unwrap().ingest(&make_cover_png([10, 120, 220])).unwrap();
        let (_audio, mpris, name) = play_with_cover(&data, &wav, key, "Second");
        println!("\nname={name}\nart={}\nready=1", Remote::new(&name).art_url().unwrap());
        std::io::stdout().flush().unwrap();
        let _ = std::io::stdin().lines().next();
        mpris.stop();
        return;
    }
    isolated(TEST, Some("rt"), || {
        let dir = tempfile::tempdir().unwrap();
        let (data, wav) = (dir.path().join("data"), dir.path().join("a.wav"));
        write_silent_wav(&wav, 20_000);
        let key = ArtStore::open(&data).unwrap().ingest(&make_cover_png([10, 120, 220])).unwrap();
        let (_audio, mpris, name) = play_with_cover(&data, &wav, key, "First");
        assert_eq!(name, NAME);
        let cover = own_art().join(format!("{:032x}.jpg", key.0));
        let first = |when: &str| {
            let remote = Remote::new(NAME);
            assert_eq!(remote.title().as_deref(), Some("First"), "{when}");
            assert_eq!(remote.art_url(), file_url(key), "{when}");
            assert!(cover.exists(), "the first one lost its cover {when}");
        };

        let second = Second::start(TEST, &data, &wav);
        let instance = format!("{NAME}.instance{}", second.child.id());
        assert_eq!(second.told["name"], instance);
        assert!(second.told["art"].contains(&format!("/art/{}/", second.child.id())));
        assert_eq!(Remote::new(&instance).title().as_deref(), Some("Second"));
        first("while the second runs");
        let folder = second.folder();
        assert!(folder.exists());
        second.quit();
        first("after the second quit");
        assert!(!folder.exists(), "the second left its covers");
        assert!(!Remote::new(NAME).owned(&instance));

        // One that dies leaves its files until the next start, which leaves the first one alone.
        let left = Second::start(TEST, &data, &wav).crash();
        assert!(left.exists());
        Second::start(TEST, &data, &wav).quit();
        assert!(!left.exists(), "the covers of a dead run piled up");
        first("after a sweep by another one");
        mpris.stop();
        assert_eq!(std::fs::read_dir(art()).unwrap().count(), 0);
    });
}
