//! Looks up pictures of a few well-known artists with the real services, through the
//! engine as the app does it, in a made-up library that is gone afterwards:
//! `cargo run -p phlow-library --example artist_photos [FOLDER FOR THE PICTURES]`
//! Prints each request, how long it took, how much came, and the credits.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lofty::config::WriteOptions;
use lofty::prelude::*;
use lofty::tag::{ItemKey, Tag, TagType};
use phlow_library::engine::{EngineHooks, spawn_with_hooks};
use phlow_library::photos::transport::{Answer, Https, Transport};
use phlow_library::{ArtStore, LibraryCmd, LibraryConfig, LibraryEvent, PhotoSearch, VariantSize};

/// Name, a record, and the MusicBrainz ID if the files are to have one.
const ARTISTS: [(&str, &str, Option<&str>); 6] = [
    ("Radiohead", "Kid A", Some("a74b1b7f-71a5-4011-9441-d0b5e4122711")),
    ("Björk", "Homogenic", Some("87c5dedd-371d-4a53-9f7f-80522fb7f3cb")),
    ("Miles Davis", "Kind of Blue", Some("561d854a-6a28-4aa7-8c99-323e6ce46c2a")),
    // The ID that means nobody, which the library leaves out, so by name: without a picture.
    ("Nobody", "Hits", Some("89ad4ac3-39f7-470e-963a-56509c546377")),
    ("Nina Simone", "Pastel Blues", None),
    ("David Bowie", "Low", None),
];

/// Prints what is asked. A server that answers 429 is not asked again, which is more
/// than the app does: that comes back when it may.
struct Told {
    web: Https,
    start: Instant,
    refused: Mutex<Vec<String>>,
}

impl Transport for Told {
    fn get(&self, url: &str) -> Result<Answer, String> {
        let host = url.split('/').nth(2).unwrap_or_default().to_owned();
        let mut refused = self.refused.lock().unwrap();
        if refused.contains(&host) {
            return Err("refused before".into());
        }
        let t = Instant::now();
        let answer = self.web.get(url);
        let (at, took) = ((t - self.start).as_millis(), t.elapsed().as_millis());
        match &answer {
            Ok(a) => {
                let later = a.retry_after.as_deref().map_or(String::new(), |s| format!(" (again after {s})"));
                println!("at {at:>6} ms, {took:>5} ms {:>7} B  {}{later} {url}", a.body.len(), a.status);
                if a.body.len() < 1000 {
                    println!("    {}", String::from_utf8_lossy(&a.body));
                }
                if a.status == 429 {
                    refused.push(host);
                }
            }
            Err(e) => println!("at {at:>6} ms, {took:>5} ms  {e}  {url}"),
        }
        answer
    }
}

fn song(path: &Path, artist: &str, album: &str, id: Option<&str>) {
    let silent = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/lib/Loose/untagged.mp3");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::copy(silent, path).unwrap();
    let mut tag = Tag::new(TagType::Id3v2);
    tag.set_artist(artist.into());
    tag.set_album(album.into());
    if let Some(id) = id {
        tag.insert_text(ItemKey::MusicBrainzArtistId, id.into());
    }
    tag.save_to_path(path, WriteOptions::default()).unwrap();
}

fn main() {
    let out = std::env::args().nth(1).map(PathBuf::from);
    let dir = tempfile::tempdir().unwrap();
    let (lib, data) = (dir.path().join("music"), dir.path().join("data"));
    for (i, (artist, album, id)) in ARTISTS.iter().enumerate() {
        song(&lib.join(format!("{i}/1.mp3")), artist, album, *id);
    }
    let start = Instant::now();
    let told = Told { web: Https::new(), start, refused: Mutex::default() };
    let hooks = EngineHooks { photo_transport: Some(Arc::new(told)), ..Default::default() };
    let (engine, events) = spawn_with_hooks(LibraryConfig { data_dir: data.clone(), roots: vec![lib] }, hooks);
    engine.send(LibraryCmd::FetchArtistPhotos(true));
    let mut snap = None;
    let photos = loop {
        match events.recv_timeout(Duration::from_secs(180)) {
            Ok(LibraryEvent::Snapshot(s)) => snap = Some(s),
            Ok(LibraryEvent::ArtistPhotos(p)) => {
                println!("{:>5} ms after the start: {} pictures, {:?}", start.elapsed().as_millis(), p.photos.len(), p.search);
                if p.search == PhotoSearch::Unreachable || (p.search == PhotoSearch::Done && !p.photos.is_empty()) {
                    break p;
                }
            }
            Ok(_) => {}
            Err(_) => return println!("nothing more came"),
        }
    };
    let store = ArtStore::open(&data).unwrap();
    for a in &snap.expect("a library").artists {
        let Some(photo) = photos.of(a.id) else {
            println!("{}: none", a.name);
            continue;
        };
        let image = store.variant(photo.cover, VariantSize::S512).unwrap().expect("stored");
        let credit = photo.credit.as_ref().expect("from the web");
        println!("{}: {} px, {}, {}, {}", a.name, image.width(), credit.author, credit.licence, credit.page);
        if let Some(out) = &out {
            image.save(out.join(format!("{}.png", a.name.replace(' ', "-")))).unwrap();
        }
    }
    println!("art.db: {} KB", std::fs::metadata(data.join("art.db")).map_or(0, |m| m.len() / 1024));
}
