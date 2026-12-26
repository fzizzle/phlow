//! Pictures of the artists, from the folders and from a web that is made up.

use crate::common;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError};
use lofty::config::WriteOptions;
use lofty::prelude::*;
use lofty::tag::{ItemKey, Tag, TagType};
use phlow_library::engine::{EngineHooks, Waits, spawn_with_hooks};
use phlow_library::photos::transport::{Answer, Transport};
use phlow_library::{
    ArtStore, ArtistPhotos, CoverRequest, Db, LibraryCmd, LibraryConfig, LibraryEvent, LibraryHandle, PhotoSearch,
    Snapshot, VariantSize,
};

const HALE: &str = "11111111-1111-4111-8111-111111111111";
const BELL: &str = "22222222-2222-4222-8222-222222222222";
const LONG: Duration = Duration::from_secs(20);

fn song(path: PathBuf, artist: &str, album: &str, id: Option<&str>) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::copy(common::fixture_root().join("Loose/untagged.mp3"), &path).unwrap();
    let mut tag = Tag::new(TagType::Id3v2);
    tag.set_artist(artist.into());
    tag.set_album(album.into());
    tag.insert_text(ItemKey::AlbumArtist, artist.into());
    if let Some(id) = id {
        tag.insert_text(ItemKey::MusicBrainzReleaseArtistId, id.into());
    }
    tag.save_to_path(&path, WriteOptions::default()).unwrap();
}

fn png(rgb: [u8; 3]) -> Vec<u8> {
    let img = image::RgbImage::from_pixel(60, 90, image::Rgb(rgb));
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
    out
}

/// How the made-up web behaves.
#[derive(Default)]
struct World {
    /// The file that an ID has. All files can be used and have a picture of their own.
    files: HashMap<String, String>,
    /// The ID for an artist's name and a record.
    records: HashMap<(String, String), String>,
    /// Old IDs, and what they were merged into.
    merged: HashMap<String, String>,
    /// Said in place of an answer, to those whose address has the first in it.
    instead: Vec<(&'static str, Answer)>,
    away: bool,
    /// Holds every request until it is false.
    held: bool,
    /// The same for those whose address has this in it.
    hold: Option<&'static str>,
    asked: Vec<(Instant, String)>,
}

#[derive(Default)]
struct Web {
    world: Mutex<World>,
    changed: Condvar,
}

impl Web {
    fn set(&self, f: impl FnOnce(&mut World)) {
        f(&mut self.world.lock().unwrap());
        self.changed.notify_all();
    }

    fn asked(&self, of: &str) -> usize {
        self.world.lock().unwrap().asked.iter().filter(|(_, url)| url.contains(of)).count()
    }

    fn wait_asked(&self, n: usize) {
        let w = self.world.lock().unwrap();
        let (_w, late) = self.changed.wait_timeout_while(w, LONG, |w| w.asked.len() < n).unwrap();
        assert!(!late.timed_out(), "never asked");
    }
}

fn ok(body: impl Into<Vec<u8>>) -> Answer {
    Answer { status: 200, body: body.into(), ..Default::default() }
}

fn status(status: u16) -> Answer {
    Answer { status, ..Default::default() }
}

fn portal() -> Answer {
    ok(include_bytes!("fixtures/photos/portal.html").as_slice())
}

impl Transport for Web {
    fn get(&self, url: &str) -> Result<Answer, String> {
        let url = percent_encoding::percent_decode_str(url).decode_utf8().unwrap().into_owned();
        let mut w = self.world.lock().unwrap();
        w.asked.push((Instant::now(), url.clone()));
        self.changed.notify_all();
        let w = self.changed.wait_while(w, |w| w.held || w.hold.is_some_and(|part| url.contains(part))).unwrap();
        if w.away {
            return Err("no way".into());
        }
        if let Some((_, answer)) = w.instead.iter().find(|(part, _)| url.contains(part)) {
            return Ok(answer.clone());
        }
        let items: Vec<String> = if url.starts_with("https://www.wikidata.org/w/api.php?") {
            assert!(url.contains("maxlag=5"));
            let id = url.split("P434=").nth(1).unwrap().split(' ').next().unwrap();
            return Ok(ok(match w.files.get(id) {
                Some(file) => {
                    let file = file.replace(' ', "_");
                    format!(r#"{{"batchcomplete":true,"query":{{"pages":[{{"title":"Q1","index":1,"pageimage":"{file}"}}]}}}}"#)
                }
                None => r#"{"batchcomplete":true}"#.into(),
            }));
        } else if let Some(id) = url.strip_prefix("https://musicbrainz.org/ws/2/artist/") {
            let id = id.trim_end_matches("?fmt=json");
            return Ok(ok(format!(r#"{{"id":"{}"}}"#, w.merged.get(id).map_or(id, |new| new))));
        } else if url.starts_with("https://musicbrainz.org/") {
            let row = |((artist, title), id): (&(String, String), &String)| {
                format!(r#"{{"title":"{title}","artist-credit":[{{"name":"{artist}","artist":{{"id":"{id}","name":"{artist}"}}}}]}}"#)
            };
            let hit = |k: &(String, String)| url.contains(&format!("artist:\"{}\" AND releasegroup:\"{}\"", k.0, k.1));
            let rows: Vec<String> = w.records.iter().filter(|(k, _)| hit(k)).map(row).collect();
            return Ok(ok(format!(r#"{{"release-groups":[{}]}}"#, rows.join(","))));
        } else if let Some((_, titles)) = url.split_once("&titles=") {
            titles.split('|').map(|t| t.replace("File:", "")).collect()
        } else {
            let shade = url.bytes().fold(7u8, |a, b| a.wrapping_mul(31).wrapping_add(b));
            return Ok(ok(png([shade, 90, 200])));
        };
        let page = |name: &String| {
            format!(
                r#"{{"title":"File:{name}","imageinfo":[{{"mime":"image/jpeg","thumburl":"https://upload.wikimedia.org/{name}",
                "descriptionurl":"https://commons.wikimedia.org/wiki/File:{name}","extmetadata":{{
                "Artist":{{"value":"<b>Maker</b> of {name}"}},"LicenseShortName":{{"value":"CC BY 4.0"}}}}}}]}}"#
            )
        };
        let pages: Vec<String> = items.iter().map(page).collect();
        Ok(ok(format!(r#"{{"query":{{"pages":[{}]}}}}"#, pages.join(","))))
    }
}

struct Stage {
    dir: tempfile::TempDir,
    web: Arc<Web>,
    waits: Waits,
}

impl Stage {
    fn new() -> Self {
        let waits = Waits {
            musicbrainz: Duration::from_millis(60),
            wikimedia: (100, Duration::from_millis(100)),
            apart: Duration::from_millis(1),
            busy: Duration::from_millis(50),
            search_busy: Duration::from_millis(50),
            again: [Duration::from_millis(150), Duration::from_millis(150)],
            message: Duration::from_millis(5),
        };
        Self { dir: tempfile::tempdir().unwrap(), web: Arc::default(), waits }
    }

    fn lib(&self) -> PathBuf {
        self.dir.path().join("lib")
    }

    fn data(&self) -> PathBuf {
        self.dir.path().join("data")
    }

    fn song(&self, path: &str, artist: &str, album: &str, id: Option<&str>) {
        song(self.lib().join(path), artist, album, id);
    }

    fn start(&self) -> Running {
        let hooks = EngineHooks {
            photo_transport: Some(self.web.clone()),
            photo_waits: Some(self.waits.clone()),
            ..Default::default()
        };
        let (engine, events) = spawn_with_hooks(LibraryConfig { data_dir: self.data(), roots: vec![self.lib()] }, hooks);
        Running { engine, events, scans: 0, snap: None, photos: Arc::default() }
    }
}

struct Running {
    engine: LibraryHandle,
    events: Receiver<LibraryEvent>,
    scans: usize,
    snap: Option<Arc<Snapshot>>,
    photos: Arc<ArtistPhotos>,
}

impl Running {
    fn next(&mut self, wait: Duration) -> Option<LibraryEvent> {
        let e = self.events.recv_timeout(wait).ok()?;
        match &e {
            LibraryEvent::Snapshot(s) => self.snap = Some(s.clone()),
            LibraryEvent::ArtistPhotos(p) => {
                assert_ne!(*p, self.photos, "the same twice");
                self.photos = p.clone();
            }
            LibraryEvent::ScanFinished(_) => self.scans += 1,
            LibraryEvent::Error(e) => panic!("{e}"),
            _ => {}
        }
        Some(e)
    }

    fn until(&mut self, what: &str, mut is: impl FnMut(&Self) -> bool) {
        let end = Instant::now() + LONG;
        while !is(self) {
            let left = end.saturating_duration_since(Instant::now());
            assert!(self.next(left).is_some(), "never: {what}; {:?}", self.photos);
        }
    }

    fn scanned(&mut self) {
        self.until("a scan", |r| r.scans > 0);
    }

    /// Everything that comes in this time.
    fn quiet_for(&mut self, time: Duration) {
        let end = Instant::now() + time;
        while let Some(left) = end.checked_duration_since(Instant::now()) {
            self.next(left);
        }
    }

    fn fetch(&self, on: bool) {
        self.engine.send(LibraryCmd::FetchArtistPhotos(on));
    }

    /// Who has a picture: the name, and the author if it is from the web.
    fn who(&self) -> Vec<(String, Option<String>)> {
        let Some(snap) = &self.snap else { return Vec::new() };
        let with = |a: &phlow_library::ArtistRow| {
            let photo = self.photos.of(a.id)?;
            Some((a.name.to_string(), photo.credit.as_ref().map(|c| c.author.to_string())))
        };
        snap.artists.iter().filter_map(with).collect()
    }

    fn names(&self) -> Vec<String> {
        self.who().into_iter().map(|(name, _)| name).collect()
    }
}

fn write(path: impl AsRef<Path>, bytes: &[u8]) {
    std::fs::write(path, bytes).unwrap();
}

#[test]
fn a_picture_in_a_folder_counts_where_all_records_are_of_one_artist() {
    let s = Stage::new();
    s.song("Hale/One/1.mp3", "Hale", "One", None);
    s.song("Hale/Two/CD1/1.mp3", "Hale", "Two", None);
    s.song("Mixed/Bell/1.mp3", "Bell", "Three", None);
    s.song("Mixed/Reed/1.mp3", "Reed", "Four", None);
    write(s.lib().join("Hale/Artist.PNG"), &png([200, 0, 0]));
    write(s.lib().join("Hale/One/artist.jpg"), b"not looked at: the folder above has one");
    write(s.lib().join("Mixed/artist.jpg"), &png([0, 200, 0]));
    write(s.lib().join("artist.jpg"), &png([0, 0, 200]));
    write(s.dir.path().join("artist.jpg"), &png([0, 0, 1]));
    let mut r = s.start();
    r.until("Hale", |r| !r.photos.photos.is_empty());
    r.scanned();
    assert_eq!(r.who(), [("Hale".into(), None)]);
    assert_eq!(r.photos.search, PhotoSearch::Off);
    assert_eq!(s.web.asked(""), 0);

    // It loads like any cover.
    let key = r.photos.photos.values().next().unwrap().cover;
    r.engine.send(LibraryCmd::LoadCovers(vec![CoverRequest { key, size: VariantSize::S1024 }]));
    loop {
        match r.next(LONG).unwrap() {
            LibraryEvent::Cover { key: k, image, .. } if k == key => {
                assert_eq!((image.dimensions(), image.get_pixel(5, 5).0), ((60, 60), [200, 0, 0, 255]));
                break;
            }
            LibraryEvent::CoverFailed { .. } => panic!("it is stored"),
            _ => {}
        }
    }

    // Another file, which the watcher sees by itself, then none.
    write(s.lib().join("Hale/Artist.PNG"), &png([1, 2, 3]));
    r.until("the new one", |r| r.photos.photos.values().any(|p| p.cover != key));
    std::fs::remove_file(s.lib().join("Hale/Artist.PNG")).unwrap();
    std::fs::remove_file(s.lib().join("Hale/One/artist.jpg")).unwrap();
    r.engine.send(LibraryCmd::Rescan);
    r.until("none", |r| r.photos.photos.is_empty());
}

#[test]
fn a_folder_that_is_away_keeps_its_picture() {
    let s = Stage::new();
    s.song("Hale/One/1.mp3", "Hale", "One", None);
    s.song("Bell/One/1.mp3", "Bell", "Other", None);
    write(s.lib().join("Hale/artist.jpg"), &png([200, 0, 0]));
    // Not a picture, whatever it is called.
    write(s.lib().join("Bell/artist.jpg"), b"<html>");
    let mut r = s.start();
    r.scanned();
    r.until("Hale", |r| r.names() == ["Hale"]);
    drop(r);
    std::fs::rename(s.lib(), s.dir.path().join("away")).unwrap();
    let mut r = s.start();
    // What is stored comes right after the first snapshot, and stays.
    r.until("stored", |r| r.names() == ["Hale"]);
    r.scanned();
    r.quiet_for(Duration::from_millis(200));
    assert_eq!(r.names(), ["Hale"]);
}

#[test]
fn off_asks_nothing_and_on_finds_by_id_and_by_name_with_a_record() {
    let s = Stage::new();
    s.song("a/1.mp3", "Mira Hale", "One", Some(HALE));
    s.song("b/1.mp3", "Bell", "Unheard", None);
    s.song("b2/1.mp3", "Bell", "Known", None);
    s.song("c/1.mp3", "Various Artists", "Hits", None);
    s.song("d/1.mp3", "Nobody", "Nothing", None);
    s.web.set(|w| {
        w.files.insert(HALE.into(), "Hale.jpg".into());
        w.files.insert(BELL.into(), "Bell.jpg".into());
        w.records.insert(("Bell".into(), "Known".into()), BELL.into());
        w.records.insert(("Various Artists".into(), "Hits".into()), HALE.into());
    });
    let mut r = s.start();
    r.scanned();
    r.quiet_for(Duration::from_millis(200));
    assert_eq!((s.web.asked(""), r.photos.search), (0, PhotoSearch::Off));

    r.fetch(true);
    r.until("done", |r| r.photos.search == PhotoSearch::Done);
    let of = |n: &str| Some(format!("Maker of {n}"));
    assert_eq!(r.who(), [("Bell".into(), of("Bell.jpg")), ("Mira Hale".into(), of("Hale.jpg"))]);
    let credit = r.photos.photos.values().find_map(|p| p.credit.clone()).unwrap();
    assert_eq!(&*credit.licence, "CC BY 4.0");
    assert!(credit.page.starts_with("https://commons.wikimedia.org/wiki/File:"));
    assert_eq!(s.web.asked("Various"), 0);
    {
        // Those with an ID first, and MusicBrainz not more often than it wants.
        let w = s.web.world.lock().unwrap();
        assert!(w.asked[0].1.contains("wikidata") && w.asked[0].1.contains(HALE) && !w.asked[0].1.contains(BELL));
        let times: Vec<Instant> = w.asked.iter().filter(|(_, u)| u.contains("musicbrainz.org/ws")).map(|(t, _)| *t).collect();
        assert!(times.len() >= 2 && times.windows(2).all(|t| t[1] - t[0] >= Duration::from_millis(59)), "{times:?}");
    }

    // Off: gone at once, but stored. On again: there without a request.
    let asked = s.web.asked("");
    r.fetch(false);
    r.until("off", |r| r.photos.search == PhotoSearch::Off);
    assert!(r.photos.photos.is_empty());
    r.fetch(true);
    r.until("on", |r| r.names() == ["Bell", "Mira Hale"]);
    drop(r);

    // Nor at the next start, also not for who has none.
    let mut r = s.start();
    r.fetch(true);
    r.until("stored", |r| r.names() == ["Bell", "Mira Hale"]);
    r.scanned();
    r.quiet_for(Duration::from_millis(200));
    assert_eq!((s.web.asked(""), r.photos.search), (asked, PhotoSearch::Done));

    // A new artist is looked for alone.
    s.song("e/1.mp3", "Reed", "New", None);
    r.engine.send(LibraryCmd::Rescan);
    r.until("Reed", |r| r.snap.as_ref().unwrap().artists.len() == 5);
    let end = Instant::now() + LONG;
    while s.web.asked("Reed") == 0 && Instant::now() < end {
        r.quiet_for(Duration::from_millis(20));
    }
    r.quiet_for(Duration::from_millis(100));
    assert_eq!((s.web.asked("Reed"), s.web.asked("")), (1, asked + 1));
    drop(r);

    // After a month "nothing" is asked again, and a picture is not.
    let art = rusqlite::Connection::open(s.data().join("art.db")).unwrap();
    art.execute("UPDATE artist_photo SET looked = looked - 31 * 24 * 3600", []).unwrap();
    let mut r = s.start();
    r.fetch(true);
    r.scanned();
    let end = Instant::now() + LONG;
    while (s.web.asked("Reed") < 2 || s.web.asked("Nobody") < 2) && Instant::now() < end {
        r.quiet_for(Duration::from_millis(20));
    }
    assert_eq!((s.web.asked("Reed"), s.web.asked("Nobody"), s.web.asked("Known")), (2, 2, 1));
}

#[test]
fn a_picture_in_the_folder_goes_before_the_web() {
    let s = Stage::new();
    s.song("Hale/One/1.mp3", "Mira Hale", "One", Some(HALE));
    s.web.set(|w| drop(w.files.insert(HALE.into(), "Hale.jpg".into())));
    write(s.lib().join("Hale/artist.png"), &png([200, 0, 0]));
    let mut r = s.start();
    r.fetch(true);
    r.scanned();
    r.until("the folder's", |r| r.who() == [("Mira Hale".to_string(), None)]);
    r.quiet_for(Duration::from_millis(100));
    assert_eq!((s.web.asked(""), r.photos.search), (0, PhotoSearch::Done));
}

#[test]
fn two_artists_of_one_name_get_no_picture_of_the_other() {
    let s = Stage::new();
    s.song("a/1.mp3", "Bell", "One", Some(HALE));
    s.song("b/1.mp3", "Bell", "Two", Some(BELL));
    s.song("c/1.mp3", "Bell", "Three", None);
    s.web.set(|w| {
        w.files.insert(BELL.into(), "Bell.jpg".into());
    });
    let mut r = s.start();
    r.fetch(true);
    r.scanned();
    r.until("one", |r| r.photos.search == PhotoSearch::Done && !r.photos.photos.is_empty());
    let snap = r.snap.clone().unwrap();
    assert_eq!(snap.artists.len(), 3, "nobody knows whose the third is");
    let two = snap.albums.iter().find(|a| &*a.title == "Two").unwrap();
    let ids: Vec<_> = r.photos.photos.keys().copied().collect();
    assert_eq!(ids, [snap.artists[two.artist_idx as usize].id]);
}

#[test]
fn an_artist_with_and_without_an_id_is_listed_once() {
    let s = Stage::new();
    s.song("a/1.mp3", "Mira Hale", "One", Some(HALE));
    s.song("b/1.mp3", "mira  hale", "Two", None);
    s.song("c/1.mp3", "Bell", "Three", None);
    let mut r = s.start();
    r.scanned();
    let snap = r.snap.clone().unwrap();
    let rows: Vec<_> = snap.artists.iter().map(|a| (&*a.name, a.albums.len())).collect();
    assert_eq!(rows, [("Bell", 1), ("Mira Hale", 2)]);
    assert!(snap.albums.iter().filter(|a| &*a.artist == "Mira Hale").count() == 2);
}

/// The artists with the number of their records.
fn listed(snap: &Snapshot) -> Vec<(&str, usize)> {
    snap.artists.iter().map(|a| (&*a.name, a.albums.len())).collect()
}

#[test]
fn marks_that_are_letters_tell_two_artists_apart() {
    let s = Stage::new();
    s.song("a/1.mp3", "カガ", "One", Some(HALE));
    s.song("b/1.mp3", "カカ", "Two", None);
    s.song("c/1.mp3", "राम", "Three", Some(BELL));
    s.song("d/1.mp3", "रमा", "Four", None);
    s.song("e/1.mp3", "Élan", "Five", Some("33333333-3333-4333-8333-333333333333"));
    s.song("f/1.mp3", "elan", "Six", None);
    let mut r = s.start();
    r.scanned();
    let snap = r.snap.clone().unwrap();
    let rows = listed(&snap);
    assert_eq!(rows.len(), 5, "{rows:?}");
    assert!(rows.contains(&("Élan", 2)) && rows.contains(&("カカ", 1)) && rows.contains(&("रमा", 1)));
}

#[test]
fn a_record_of_two_is_not_that_of_the_first() {
    let s = Stage::new();
    s.song("a/1.mp3", "Mira Hale", "One", Some(HALE));
    s.song("b/1.mp3", "Mira Hale", "Two", None);
    s.song("c/1.mp3", "Mira Hale & Bell", "Three", Some(&format!("{HALE}; {BELL}")));
    s.web.set(|w| drop(w.files.insert(HALE.into(), "Hale.jpg".into())));
    let mut r = s.start();
    r.fetch(true);
    r.scanned();
    r.until("done", |r| r.photos.search == PhotoSearch::Done && !r.photos.photos.is_empty());
    assert_eq!(listed(r.snap.as_ref().unwrap()), [("Mira Hale", 2), ("Mira Hale & Bell", 1)]);
    assert_eq!(r.names(), ["Mira Hale"]);
}

#[test]
fn an_artist_who_gets_an_id_is_still_found_by_the_old_one() {
    let s = Stage::new();
    s.song("a/1.mp3", "Mira Hale", "One", None);
    s.song("b/1.mp3", "Mira Hale", "Two", None);
    let mut r = s.start();
    r.scanned();
    let old = r.snap.as_ref().unwrap().artists[0].id;
    // One record gets the ID, then the other.
    for path in ["a/1.mp3", "b/1.mp3"] {
        s.song(path, "Mira Hale", if path == "a/1.mp3" { "One" } else { "Two" }, Some(HALE));
        r.scans = 0;
        r.engine.send(LibraryCmd::Rescan);
        r.scanned();
        let snap = r.snap.clone().unwrap();
        assert_eq!(listed(&snap), [("Mira Hale", 2)]);
        assert_ne!(snap.artists[0].id, old);
        assert_eq!(snap.artist_by_id(old), Some(0), "after {path}");
    }
}

#[test]
fn the_name_of_a_folder_is_never_asked_for() {
    let s = Stage::new();
    s.song("Downloads from Anna/1.mp3", "Mira Hale", "", None);
    s.song("Letters to Anna/1.mp3", "Mira Hale", "", None);
    s.song("Bell/1.mp3", "Mira Hale", "Known", None);
    // One that says which release it is, and not what it is called.
    let odd = s.lib().join("Notes on Anna/1.mp3");
    song(odd.clone(), "Mira Hale", "", None);
    let mut tag = Tag::new(TagType::Id3v2);
    tag.set_artist("Mira Hale".into());
    tag.insert_text(ItemKey::MusicBrainzReleaseId, "44444444-4444-4444-8444-444444444444".into());
    tag.save_to_path(&odd, WriteOptions::default()).unwrap();
    let mut r = s.start();
    r.scanned();
    let snap = r.snap.clone().unwrap();
    assert_eq!(listed(&snap), [("Mira Hale", 4)]);
    assert!(snap.albums.iter().any(|a| &*a.title == "Downloads from Anna"));
    r.fetch(true);
    s.web.wait_asked(1);
    r.quiet_for(Duration::from_millis(500));
    assert_eq!(r.photos.search, PhotoSearch::Done);
    assert_eq!((s.web.asked("Known"), s.web.asked("Anna"), s.web.asked("")), (1, 0, 1));
}

#[test]
fn who_is_refused_has_not_been_told_that_there_is_nothing() {
    for no in [401, 403, 408] {
        let s = Stage::new();
        s.song("a/1.mp3", "Bell", "Known", None);
        s.song("b/1.mp3", "Mira Hale", "One", Some("33333333-3333-4333-8333-333333333333"));
        s.web.set(|w| {
            w.files.insert(HALE.into(), "Hale.jpg".into());
            w.files.insert(BELL.into(), "Bell.jpg".into());
            w.records.insert(("Bell".into(), "Known".into()), BELL.into());
            w.merged.insert("33333333-3333-4333-8333-333333333333".into(), HALE.into());
            w.instead.push(("musicbrainz", status(no)));
        });
        let mut r = s.start();
        r.fetch(true);
        r.until("away", |r| r.photos.search == PhotoSearch::Unreachable);
        s.web.set(|w| w.instead.clear());
        r.until("both", |r| r.names().len() == 2 && r.photos.search == PhotoSearch::Done);
    }
}

#[test]
fn off_during_a_redirect_asks_nothing_more() {
    let s = Stage::new();
    s.song("a/1.mp3", "Mira Hale", "One", Some(HALE));
    let on = Answer { status: 302, location: Some("https://upload.wikimedia.org/next".into()), ..Default::default() };
    s.web.set(|w| {
        w.files.insert(HALE.into(), "Hale.jpg".into());
        w.instead.push(("upload.wikimedia.org/Hale", on));
        w.hold = Some("upload.wikimedia.org/Hale");
    });
    let mut r = s.start();
    r.scanned();
    r.fetch(true);
    s.web.wait_asked(3);
    // It is off at the start too, and that must not count for the end.
    r.until("on", |r| r.photos.search != PhotoSearch::Off);
    r.fetch(false);
    r.until("off", |r| r.photos.search == PhotoSearch::Off);
    s.web.set(|w| w.hold = None);
    r.quiet_for(Duration::from_millis(200));
    assert_eq!((s.web.asked("upload"), s.web.asked("")), (1, 3));
}

#[test]
fn no_way_to_the_web_is_tried_again_and_again_and_is_never_nothing() {
    for broken in [None, Some(portal()), Some(status(500))] {
        let s = Stage::new();
        s.song("a/1.mp3", "Mira Hale", "One", Some(HALE));
        s.web.set(|w| {
            w.files.insert(HALE.into(), "Hale.jpg".into());
            w.away = broken.is_none();
            w.instead.extend(broken.clone().map(|b| ("https://", b)));
        });
        let mut r = s.start();
        r.fetch(true);
        r.until("away", |r| r.photos.search == PhotoSearch::Unreachable);
        assert_eq!(s.web.asked(""), 1);
        let end = Instant::now() + LONG;
        while s.web.asked("") < 5 && Instant::now() < end {
            r.quiet_for(Duration::from_millis(20));
        }
        assert!(s.web.asked("") >= 5 && r.photos.search == PhotoSearch::Unreachable);
        {
            let w = s.web.world.lock().unwrap();
            assert!(w.asked.windows(2).all(|t| t[1].0 - t[0].0 >= Duration::from_millis(149)), "{:?}", w.asked);
        }
        s.web.set(|w| {
            w.away = false;
            w.instead.clear();
        });
        r.until("found", |r| r.names() == ["Mira Hale"]);
    }
}

#[test]
fn one_picture_that_fails_does_not_hold_up_the_others() {
    let s = Stage::new();
    s.song("a/1.mp3", "Bell", "One", Some(BELL));
    s.song("b/1.mp3", "Mira Hale", "One", Some(HALE));
    s.web.set(|w| {
        w.files.insert(HALE.into(), "Hale.jpg".into());
        w.files.insert(BELL.into(), "Bell.jpg".into());
        w.instead.push(("upload.wikimedia.org/Bell", status(500)));
    });
    let mut r = s.start();
    r.fetch(true);
    r.until("the other", |r| r.names() == ["Mira Hale"]);
    s.web.set(|w| w.instead.clear());
    r.until("both", |r| r.names().len() == 2 && r.photos.search == PhotoSearch::Done);
}

#[test]
fn an_id_that_was_merged_is_followed_once() {
    let s = Stage::new();
    s.song("a/1.mp3", "Mira Hale", "One", Some(HALE));
    s.song("b/1.mp3", "Reed", "One", Some("33333333-3333-4333-8333-333333333333"));
    s.web.set(|w| {
        w.merged.insert(HALE.into(), BELL.into());
        w.files.insert(BELL.into(), "Hale.jpg".into());
    });
    let mut r = s.start();
    r.fetch(true);
    r.until("done", |r| r.photos.search == PhotoSearch::Done && !r.photos.photos.is_empty());
    assert_eq!(r.names(), ["Mira Hale"]);
    assert_eq!((s.web.asked("ws/2/artist/"), s.web.asked("wikidata")), (2, 3), "who is not merged has none");
}

#[test]
fn pictures_come_before_all_artists_have_been_asked_about() {
    let mut s = Stage::new();
    s.waits.wikimedia = (5, Duration::from_millis(300));
    let id = |i: usize| format!("{i:08}-1111-4111-8111-111111111111");
    for i in 0..20 {
        s.song(&format!("{i}/1.mp3"), &format!("Artist {i:02}"), "One", Some(&id(i)));
        s.web.set(|w| drop(w.files.insert(id(i), format!("Face {i}.jpg"))));
    }
    // By name, while Wikidata has to be waited for.
    s.song("n/1.mp3", "Bell", "Known", None);
    s.web.set(|w| {
        w.records.insert(("Bell".into(), "Known".into()), BELL.into());
        w.files.insert(BELL.into(), "Bell.jpg".into());
    });
    let mut r = s.start();
    r.fetch(true);
    r.until("done", |r| r.photos.search == PhotoSearch::Done && r.photos.photos.len() == 21);
    let w = s.web.world.lock().unwrap();
    let urls: Vec<&str> = w.asked.iter().map(|(_, u)| u.as_str()).filter(|u| !u.contains("musicbrainz")).collect();
    let hosts: Vec<&str> = urls[..3].iter().map(|u| u.split('/').nth(2).unwrap()).collect();
    assert_eq!(hosts, ["www.wikidata.org", "commons.wikimedia.org", "upload.wikimedia.org"], "the first alone");
    let files = urls.iter().filter(|u| u.contains("commons")).count();
    assert!((4..=8).contains(&files), "{files} questions about 21 files");
    assert_eq!(urls.iter().filter(|u| u.contains("wikidata")).count(), 21);
    let named = w.asked.iter().position(|(_, u)| u.contains("musicbrainz")).unwrap();
    assert!(named < 10, "not after all others: {named}");
}

#[test]
fn musicbrainz_holds_up_only_those_who_need_it() {
    for no in [status(503), status(500), portal()] {
        let s = Stage::new();
        s.song("a/1.mp3", "Bell", "Known", None);
        s.song("b/1.mp3", "Mira Hale", "One", Some(HALE));
        s.web.set(|w| {
            w.files.insert(HALE.into(), "Hale.jpg".into());
            w.files.insert(BELL.into(), "Bell.jpg".into());
            w.records.insert(("Bell".into(), "Known".into()), BELL.into());
            w.instead.push(("musicbrainz", no));
        });
        let mut r = s.start();
        r.fetch(true);
        r.until("who has an ID", |r| r.names() == ["Mira Hale"]);
        r.until("the end of its patience", |r| r.photos.search == PhotoSearch::Unreachable);
        s.web.set(|w| w.instead.clear());
        r.until("both", |r| r.names().len() == 2 && r.photos.search == PhotoSearch::Done);
    }
}

#[test]
fn a_busy_server_is_asked_again_when_it_says() {
    let lag = ok(include_bytes!("fixtures/photos/wikidata-maxlag.json").as_slice());
    for busy in [status(429), status(503), lag] {
        asked_again_when_it_says(Answer { retry_after: Some("1".into()), ..busy });
    }
}

fn asked_again_when_it_says(busy: Answer) {
    let s = Stage::new();
    s.song("a/1.mp3", "Mira Hale", "One", Some(HALE));
    s.web.set(|w| {
        w.files.insert(HALE.into(), "Hale.jpg".into());
        w.instead.push(("wikidata", busy));
    });
    let mut r = s.start();
    r.fetch(true);
    s.web.wait_asked(1);
    s.web.set(|w| w.instead.clear());
    r.until("found", |r| r.names() == ["Mira Hale"]);
    let w = s.web.world.lock().unwrap();
    assert!(w.asked[1].0 - w.asked[0].0 >= Duration::from_millis(990));
}

#[test]
fn turning_off_and_closing_do_not_wait_for_a_request() {
    let s = Stage::new();
    s.song("a/1.mp3", "Mira Hale", "One", Some(HALE));
    s.web.set(|w| w.held = true);
    let mut r = s.start();
    r.fetch(true);
    s.web.wait_asked(1);
    r.until("looking", |r| matches!(r.photos.search, PhotoSearch::Looking { done: 0, of: 1 }));
    let t = Instant::now();
    r.fetch(false);
    r.until("off", |r| r.photos.search == PhotoSearch::Off);
    assert!(t.elapsed() < Duration::from_millis(100), "{:?}", t.elapsed());
    r.fetch(true);
    r.scanned();
    let Running { engine, events, .. } = r;
    let t = Instant::now();
    drop(engine);
    // The channel closes too, though the thread is still in its request.
    let end = loop {
        match events.recv_timeout(LONG) {
            Ok(_) => {}
            Err(e) => break e,
        }
    };
    assert_eq!(end, RecvTimeoutError::Disconnected);
    assert!(t.elapsed() < Duration::from_millis(100), "{:?}", t.elapsed());
    s.web.set(|w| w.held = false);
}

/// A start with 200 stored pictures: `cargo test --release -- --ignored --nocapture start_with`
#[test]
#[ignore = "prints how long it takes"]
fn start_with_200_stored_photos() {
    let s = Stage::new();
    std::fs::create_dir_all(s.lib()).unwrap();
    let mut db = Db::open(&s.data()).unwrap();
    phlow_library::write_synthetic(&mut db, 3_100, 1).unwrap();
    db.conn().execute("UPDATE artist SET key = 'name:' || name || id", []).unwrap();
    ArtStore::open(&s.data()).unwrap();
    let art = rusqlite::Connection::open(s.data().join("art.db")).unwrap();
    let keys: Vec<String> = {
        let mut stmt = db.conn().prepare("SELECT key FROM artist ORDER BY id LIMIT 200").unwrap();
        stmt.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
    };
    for (i, key) in keys.iter().enumerate() {
        art.execute(
            "INSERT INTO artist_photo VALUES(?1, 'web', ?2, 'Somebody', 'CC BY 4.0', 'https://x', NULL, NULL, NULL, 1)",
            (key, (i as u128).to_be_bytes()),
        )
        .unwrap();
    }
    drop((db, art));
    for _ in 0..5 {
        let mut r = s.start();
        r.fetch(true);
        let t = Instant::now();
        r.until("snapshot", |r| r.snap.is_some());
        let first = t.elapsed();
        r.until("photos", |r| !r.photos.photos.is_empty());
        println!("snapshot after {first:?}, {} photos {:?} later", r.photos.photos.len(), t.elapsed() - first);
        s.web.set(|w| w.away = true);
    }
}
