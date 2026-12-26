//! The volume and the place in the library are remembered between runs in
//! `state.toml`, which has one owner.

use std::path::Path;
use std::sync::Barrier;
use std::time::{Duration, Instant};

use phlow_app::state::{Saver, load, state_file};
use phlow_library::{AlbumId, ArtistId};
use phlow_ui::{Experiment, Experiments, Finish, SavedBrowse, SavedView, SavedVolume};

const FIRST: SavedVolume = SavedVolume { level: 0.68, muted: false };

#[test]
fn a_first_run_and_a_broken_file_start_like_new() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("state.toml");
    assert_eq!(load(&file).volume, FIRST);
    for text in ["", "volume = \"loud\"", "volume = 1.5", "volume = -1", "volume = nan", "volume =", "\u{0}"] {
        std::fs::write(&file, text).unwrap();
        assert_eq!(load(&file).volume, FIRST, "{text:?}");
    }
    std::fs::write(&file, "volume = 1\nmuted = \"yes\"").unwrap();
    assert_eq!(load(&file).volume, SavedVolume { level: 1.0, muted: false }, "what can be read is");
    std::fs::write(&file, "volume = 9.0\nmuted = true").unwrap();
    assert_eq!(load(&file).volume, SavedVolume { level: 0.68, muted: true });
}

#[test]
fn the_last_volume_is_on_disk_when_the_saver_has_finished() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("not/there/yet/state.toml");
    let (saver, senders) = Saver::start(file.clone());
    for n in 0..=50 {
        senders.volume.send(SavedVolume { level: n as f32 / 100.0, muted: n == 50 }).unwrap();
    }
    // The window may still hold its end.
    saver.finish();
    assert_eq!(load(&file).volume, SavedVolume { level: 0.5, muted: true });
    let mut left: Vec<_> = std::fs::read_dir(file.parent().unwrap()).unwrap().map(|e| e.unwrap().file_name()).collect();
    left.sort();
    assert_eq!(left, ["state.toml", "state.toml.lock"], "no half-written one is left beside it");
    drop(senders);
}

#[test]
fn nothing_is_written_when_nothing_changed() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("phlow/state.toml");
    let (saver, _senders) = Saver::start(file.clone());
    saver.finish();
    assert!(!file.parent().unwrap().exists());
    // A place that cannot be written to ends nothing.
    std::fs::write(dir.path().join("phlow"), "a file").unwrap();
    let (saver, senders) = Saver::start(file);
    senders.volume.send(FIRST).unwrap();
    saver.finish();
}

#[test]
fn a_volume_that_could_not_be_written_is_tried_again_at_the_end() {
    let dir = tempfile::tempdir().unwrap();
    let place = dir.path().join("phlow");
    std::fs::write(&place, "a file where the folder should be").unwrap();
    let file = place.join("state.toml");
    let (saver, senders) = Saver::start(file.clone());
    let left = SavedVolume { level: 0.25, muted: true };
    senders.volume.send(left).unwrap();
    // Long enough for it to have failed.
    std::thread::sleep(std::time::Duration::from_millis(300));
    std::fs::remove_file(&place).unwrap();
    saver.finish();
    assert_eq!(load(&file).volume, left);
}

#[test]
fn another_data_folder_has_a_state_of_its_own() {
    let home = Path::new("/home/someone");
    assert_eq!(state_file(home, Some(Path::new("/tmp/qa")), None), Path::new("/tmp/qa/state.toml"));
    assert_eq!(state_file(home, Some(Path::new("/tmp/qa")), Some("/state".into())), Path::new("/tmp/qa/state.toml"));
    assert_eq!(state_file(home, None, Some("/state".into())), Path::new("/state/phlow/state.toml"));
    for unset in [None, Some("".into())] {
        assert_eq!(state_file(home, None, unset), Path::new("/home/someone/.local/state/phlow/state.toml"));
    }
}

const PLACE: SavedBrowse = SavedBrowse { view: SavedView::Artists, album_id: Some(AlbumId(7)), artist_id: Some(ArtistId(3)) };

/// One run of the app, in which the user changed these.
fn run(file: &Path, volume: Option<SavedVolume>, browse: Option<SavedBrowse>) {
    let (saver, senders) = Saver::start(file.to_path_buf());
    volume.into_iter().for_each(|v| senders.volume.send(v).unwrap());
    browse.into_iter().for_each(|b| senders.browse.send(b).unwrap());
    saver.finish();
}

#[test]
fn a_place_is_remembered_by_the_ids_of_its_records() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("state.toml");
    let songs = SavedBrowse { view: SavedView::Songs, album_id: None, artist_id: None };
    let albums = SavedBrowse { view: SavedView::Albums, artist_id: None, ..PLACE };
    for place in [PLACE, songs, albums, PLACE] {
        run(&file, None, Some(place));
        assert_eq!(load(&file).browse, Some(place), "nothing is left of the one before");
    }
}

#[test]
fn the_experiments_are_remembered_beside_everything_else() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("state.toml");
    let first = Experiments::recommended();
    assert_eq!(first.count(), 8);
    assert_eq!(load(&file).experiments, first);
    std::fs::write(&file, "volume = 0.6").unwrap();
    assert_eq!(load(&file).experiments, first);
    std::fs::write(&file, "[experiments]\non = false\n").unwrap();
    assert_eq!(load(&file).experiments, Experiments::none());
    std::fs::write(&file, "volume = 0.5\nlater = 7\n[experiments]\non = true\nhologram = true\n").unwrap();
    assert_eq!(load(&file).experiments, Experiments::default(), "none of these is known here");
    // One of two ways to draw it for a few days, and the one that was chosen.
    std::fs::write(&file, "[experiments]\non = true\nlistening = true\nlistening_style = \"line-by-line-ridges\"\n").unwrap();
    assert_eq!(load(&file).experiments, Experiments::parse("line-by-line").unwrap());
    std::fs::write(&file, "volume = 0.5\nlater = 7\n[experiments]\non = true\nhologram = true\n").unwrap();

    let on = Experiments::with([Experiment::Playbar, Experiment::Search]);
    let mut off = on;
    off.switch(false);
    let active = Experiments::parse("playbar,overtones").unwrap();
    let mut inactive = Experiments::parse("line-by-line").unwrap();
    inactive.switch(false);
    let [water, wall] = ["still-water", "painted-wall"].map(|key| Experiments::parse(key).unwrap());
    for tried in [on, off, Experiments::default(), Experiments::with(Experiment::ALL), active, inactive, water, wall] {
        let (saver, senders) = Saver::start(file.clone());
        senders.experiments.send(tried).unwrap();
        saver.finish();
        assert_eq!(load(&file).experiments, tried, "also which side of the switch it was");
        run(&file, None, Some(PLACE));
        let left = load(&file);
        assert_eq!((left.experiments, left.browse, left.volume.level), (tried, Some(PLACE), 0.5));
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("hologram = true") && text.contains("later = 7"), "a newer version's stay: {text}");
    }
}

#[test]
fn experiments_that_make_no_sense_are_off() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("state.toml");
    for text in ["experiments = 3", "[experiments]\non = \"yes\"\nplaybar = 1", "[experiments]\non = true"] {
        std::fs::write(&file, text).unwrap();
        assert_eq!(load(&file).experiments, Experiments::default(), "{text}");
        run(&file, Some(FIRST), None);
        assert_eq!(load(&file).experiments, Experiments::default(), "{text}");
    }
}

#[test]
fn a_place_that_is_missing_or_makes_no_sense_is_none() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("state.toml");
    assert_eq!(load(&file).browse, None);
    for text in ["", "view = 5", "album_id = 7", "view = \"albums\"\nalbum_id = \"seven\"", "view = \"playlists\"", "view ="] {
        std::fs::write(&file, text).unwrap();
        assert_eq!(load(&file).browse, None, "{text:?}");
    }
    // One of them says nothing about the other.
    std::fs::write(&file, "view = 5\nvolume = 0.5").unwrap();
    assert_eq!(load(&file).volume.level, 0.5);
    std::fs::write(&file, "view = \"songs\"\nvolume = \"loud\"").unwrap();
    assert_eq!(load(&file).browse.map(|b| b.view), Some(SavedView::Songs));
}

#[test]
fn saving_one_thing_never_loses_the_other() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("state.toml");
    let quiet = SavedVolume { level: 0.25, muted: true };
    // In runs of their own, either way round.
    run(&file, Some(quiet), None);
    run(&file, None, Some(PLACE));
    assert_eq!((load(&file).volume, load(&file).browse), (quiet, Some(PLACE)));
    run(&file, Some(FIRST), None);
    assert_eq!((load(&file).volume, load(&file).browse), (FIRST, Some(PLACE)));
    // And in one.
    let other = dir.path().join("other.toml");
    let (saver, senders) = Saver::start(other.clone());
    for n in 1..=40 {
        senders.volume.send(SavedVolume { level: n as f32 / 100.0, muted: false }).unwrap();
        senders.browse.send(SavedBrowse { album_id: Some(AlbumId(n)), ..PLACE }).unwrap();
    }
    saver.finish();
    assert_eq!(load(&other).volume, SavedVolume { level: 0.4, muted: false });
    assert_eq!(load(&other).browse, Some(SavedBrowse { album_id: Some(AlbumId(40)), ..PLACE }));
}

#[test]
fn what_a_newer_version_wrote_survives_this_one() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("state.toml");
    std::fs::write(&file, "theme = \"ditherdesk\"\nview = \"playlists\"\nalbum_id = 7\n\n[window]\nsize = [840, 1400]\n").unwrap();
    let table = || std::fs::read_to_string(&file).unwrap().parse::<toml::Table>().unwrap();
    let before = table();
    run(&file, Some(FIRST), None);
    for (key, value) in &before {
        assert_eq!(table().get(key), Some(value), "{key}");
    }
    // A view it does not know goes once there is another to remember.
    run(&file, None, Some(SavedBrowse { view: SavedView::Songs, album_id: None, artist_id: None }));
    assert_eq!(table()["view"].as_str(), Some("songs"));
    assert_eq!(table().get("album_id"), None);
    assert_eq!((table().get("theme"), table().get("window")), (before.get("theme"), before.get("window")));
    assert_eq!(table()["volume"].as_float(), Some(0.68), "as a person would write it");
}

#[test]
fn a_place_that_could_not_be_written_is_not_lost_to_a_volume() {
    let dir = tempfile::tempdir().unwrap();
    let place = dir.path().join("phlow");
    std::fs::write(&place, "a file where the folder should be").unwrap();
    let file = place.join("state.toml");
    let (saver, senders) = Saver::start(file.clone());
    senders.browse.send(PLACE).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(300));
    senders.volume.send(FIRST).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(300));
    std::fs::remove_file(&place).unwrap();
    saver.finish();
    assert_eq!((load(&file).volume, load(&file).browse), (FIRST, Some(PLACE)));
}

/// Two windows that are closed together: each has changed one thing.
#[test]
fn two_savers_on_one_file_lose_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("state.toml");
    std::fs::write(&file, "theme = \"ditherdesk\"\n").unwrap();
    for n in 1..=200 {
        let volume = SavedVolume { level: n as f32 / 200.0, muted: n % 2 == 0 };
        let place = SavedBrowse { album_id: Some(AlbumId(n)), ..PLACE };
        let both = Barrier::new(2);
        std::thread::scope(|s| {
            s.spawn(|| {
                both.wait();
                run(&file, Some(volume), None);
            });
            s.spawn(|| {
                both.wait();
                run(&file, None, Some(place));
            });
        });
        assert_eq!((load(&file).volume, load(&file).browse), (volume, Some(place)), "after {n} rounds");
    }
    assert!(std::fs::read_to_string(&file).unwrap().contains("theme = \"ditherdesk\""));
}

/// Another Phlow in the middle of a save.
fn another_saves(file: &Path) -> std::fs::File {
    let lock = std::fs::File::create(file.with_extension("toml.lock")).unwrap();
    lock.lock().unwrap();
    lock
}

#[test]
fn a_save_waits_for_the_one_under_way_and_adds_to_it() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("state.toml");
    let other = another_saves(&file);
    let (saver, senders) = Saver::start(file.clone());
    let quiet = SavedVolume { level: 0.25, muted: true };
    senders.volume.send(quiet).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    assert!(!file.exists(), "it did not wait");
    std::fs::write(&file, "view = \"artists\"\nalbum_id = 7\nartist_id = 3\n").unwrap();
    drop(other);
    saver.finish();
    assert_eq!((load(&file).volume, load(&file).browse), (quiet, Some(PLACE)));
}

#[test]
fn a_save_that_never_ends_does_not_hold_up_the_quit() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("state.toml");
    let other = another_saves(&file);
    let asked = Instant::now();
    run(&file, Some(FIRST), Some(PLACE));
    let took = asked.elapsed();
    assert!(took < Duration::from_millis(2500), "it took {took:?}");
    assert!(!file.exists(), "it went ahead without the lock");
    drop(other);
}

#[test]
fn the_finish_is_remembered_and_is_glass_until_then() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("state.toml");
    assert_eq!(load(&file).finish, Finish::Glass);
    for text in ["finish = 3", "finish = \"velvet\"", "[finish]\non = true"] {
        std::fs::write(&file, text).unwrap();
        assert_eq!(load(&file).finish, Finish::Glass, "{text}");
    }

    std::fs::write(&file, "volume = 0.5\nlater = 7\n").unwrap();
    let tried = Experiments::with([Experiment::Playbar]);
    let (saver, senders) = Saver::start(file.clone());
    senders.experiments.send(tried).unwrap();
    senders.finish.send(Finish::Flat).unwrap();
    saver.finish();
    run(&file, None, Some(PLACE));
    let left = load(&file);
    assert_eq!((left.finish, left.experiments, left.browse, left.volume.level), (Finish::Flat, tried, Some(PLACE), 0.5));
    assert!(std::fs::read_to_string(&file).unwrap().contains("later = 7"));
}
