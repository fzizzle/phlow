//! Finds a picture for as many artists as it can, on a thread of its own: those in
//! the music folders always, and those on the web once that is wanted.
//!
//! The thread works in steps of one request each and looks between them whether
//! something else is to be done. A request that is under way cannot be broken off.
//! So nobody waits for the thread: what is to be true at once, that there are no
//! more messages or no more pictures from the web, is done by who asks for it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crossbeam_channel::Sender;

use super::store::{FromFolder, FromWeb, Kept};
use super::transport::{Https, LONGEST, Transport};
use super::web::{self, Fail, Picture, Waits, Web};
use super::{ArtistPhoto, ArtistPhotos, PhotoSearch, folders};
use crate::art::{ArtError, ArtStore};
use crate::engine::LibraryEvent;
use crate::identity::names_someone;
use crate::ids::ArtistId;
use crate::snapshot::Snapshot;
use crate::text::fold;

/// How long "there is none" is believed: 30 days.
const NOTHING_FOR: u64 = 30 * 24 * 3600;
/// How many records of an artist without an ID are looked up.
const RECORDS: usize = 3;
/// No more artists than this are found by name before their pictures are asked for.
const NAMED_AHEAD: usize = 10;
/// Files are asked about together, to spare questions, but the first ones alone, so that
/// there is something to see soon.
const FILES_TOGETHER: u32 = 8;

/// The handle of the engine to the thread.
pub(crate) struct Finder {
    shared: Arc<Shared>,
}

struct Shared {
    data_dir: PathBuf,
    transport: Option<Arc<dyn Transport>>,
    waits: Waits,
    state: Mutex<State>,
    news: Condvar,
}

struct State {
    /// `None` once the engine shuts down.
    events: Option<Sender<LibraryEvent>>,
    started: bool,
    /// Whether the web may be asked.
    on: bool,
    /// Whether `on` changed since the thread looked.
    turned: bool,
    /// The newest library, until the thread takes it.
    library: Option<Library>,
    from_folders: HashMap<ArtistId, ArtistPhoto>,
    from_web: HashMap<ArtistId, ArtistPhoto>,
    /// What the search is at when it is on.
    search: PhotoSearch,
    sent: Arc<ArtistPhotos>,
    sent_at: Option<Instant>,
    /// Whether a message waits for the last one to be old enough.
    owed: bool,
}

struct Library {
    snap: Arc<Snapshot>,
    roots: Vec<PathBuf>,
    /// Whether the scan is over, so that it is known whose each folder is.
    whole: bool,
}

/// Why the thread wakes up.
enum Wake {
    Stop,
    News,
    Time,
}

impl State {
    /// Sends what there is, if it is something else than before. One message a second
    /// is enough while pictures come in. That a search began or ended is said at once: a
    /// request can take long, and nothing is sent before it is over.
    fn tell(&mut self, apart: Duration, at_once: bool) {
        self.owed = false;
        let mut now = ArtistPhotos::default();
        if self.on {
            now.search = self.search;
            now.photos.clone_from(&self.from_web);
        }
        now.photos.extend(self.from_folders.iter().map(|(id, photo)| (*id, photo.clone())));
        if now == *self.sent {
            return;
        }
        let other = std::mem::discriminant(&now.search) != std::mem::discriminant(&self.sent.search);
        if !at_once && !other && self.sent_at.is_some_and(|at| at.elapsed() < apart) {
            self.owed = true;
            return;
        }
        self.sent = Arc::new(now);
        self.sent_at = Some(Instant::now());
        if let Some(events) = &self.events {
            let _ = events.send(LibraryEvent::ArtistPhotos(self.sent.clone()));
        }
    }
}

impl Finder {
    pub(crate) fn new(
        data_dir: PathBuf,
        events: Sender<LibraryEvent>,
        transport: Option<Arc<dyn Transport>>,
        waits: Waits,
    ) -> Self {
        let state = State {
            events: Some(events),
            started: false,
            on: false,
            turned: false,
            library: None,
            from_folders: HashMap::new(),
            from_web: HashMap::new(),
            search: PhotoSearch::Done,
            sent: Arc::default(),
            sent_at: None,
            owed: false,
        };
        let shared = Shared { data_dir, transport, waits, state: Mutex::new(state), news: Condvar::new() };
        Self { shared: Arc::new(shared) }
    }

    /// The artists are these now. `whole` says that no scan is under way.
    pub(crate) fn library(&self, snap: Arc<Snapshot>, roots: &[PathBuf], whole: bool) {
        let mut s = self.shared.state.lock().unwrap();
        if s.events.is_none() || (!s.started && snap.artists.is_empty()) {
            return;
        }
        s.library = Some(Library { snap, roots: roots.to_vec(), whole });
        if !s.started {
            s.started = true;
            let shared = self.shared.clone();
            let spawned = thread::Builder::new().name("phlow-photos".into()).spawn(move || run(&shared));
            // Without it there are the covers.
            drop(spawned);
        }
        self.shared.news.notify_all();
    }

    /// Whether the web may be asked. Its pictures are gone, or there again, at once.
    pub(crate) fn turn(&self, on: bool) {
        let mut s = self.shared.state.lock().unwrap();
        if s.on != on {
            s.on = on;
            s.turned = true;
            s.tell(self.shared.waits.message, true);
            self.shared.news.notify_all();
        }
    }

    /// No message comes after this. It does not wait for a request to end.
    pub(crate) fn stop(&self) {
        self.shared.state.lock().unwrap().events = None;
        self.shared.news.notify_all();
    }
}

impl Shared {
    fn stopped(&self) -> bool {
        self.state.lock().unwrap().events.is_none()
    }

    /// Sleeps until there is news, but not past `until`, and sends what is owed.
    fn rest(&self, until: Option<Instant>) -> Wake {
        let mut s = self.state.lock().unwrap();
        loop {
            if s.events.is_none() {
                return Wake::Stop;
            }
            if s.library.is_some() || s.turned {
                return Wake::News;
            }
            if s.owed {
                s.tell(self.waits.message, false);
            }
            let now = Instant::now();
            if until.is_some_and(|t| t <= now) {
                return Wake::Time;
            }
            let owed = s.sent_at.filter(|_| s.owed).map(|at| at + self.waits.message);
            s = match [until, owed].into_iter().flatten().min() {
                Some(t) => self.news.wait_timeout(s, t.saturating_duration_since(now)).unwrap().0,
                None => self.news.wait(s).unwrap(),
            };
        }
    }
}

/// How far the search for one artist is.
#[derive(Clone, Debug)]
enum Stage {
    /// To be asked by name and record, of which so many did not help.
    Name(usize),
    /// The ID is known, from MusicBrainz as it is `now`, or from the files.
    Id { id: String, now: bool },
    /// Nothing has the ID of the files. MusicBrainz may have merged it into another.
    Merged(String),
    /// The file at Commons.
    File(String),
    Picture(Picture),
}

struct Sought {
    key: Arc<str>,
    name: Arc<str>,
    records: Vec<Arc<str>>,
    stage: Stage,
    /// This one failed alone. The others go on, and it is tried again with the next round.
    later: bool,
}

struct Artist {
    id: ArtistId,
    key: Arc<str>,
    name: Arc<str>,
    records: Vec<Arc<str>>,
}

struct Search<'a> {
    shared: &'a Shared,
    store: ArtStore,
    /// By the key of the artist.
    kept: HashMap<String, Kept>,
    artists: Vec<Artist>,
    whole: bool,
    on: bool,
    sought: Vec<Sought>,
    done: u32,
    /// Made with the first request.
    web: Option<Web>,
    /// Nothing is asked until then.
    halted: Option<Instant>,
    /// Whether the last halt was for want of a way to the web.
    cut_off: bool,
    failures: usize,
}

fn run(shared: &Shared) {
    // Whoever scans has the same file and says what is wrong with it.
    let Ok(store) = ArtStore::open(&shared.data_dir) else { return };
    let kept = store.artist_photos().unwrap_or_default();
    let mut search = Search {
        shared,
        store,
        kept,
        artists: Vec::new(),
        whole: false,
        on: false,
        sought: Vec::new(),
        done: 0,
        web: None,
        halted: None,
        cut_off: false,
        failures: 0,
    };
    loop {
        match shared.rest(search.next_step()) {
            Wake::Stop => return,
            Wake::News => search.hear(),
            Wake::Time => search.step(),
        }
        search.tell();
    }
}

impl Search<'_> {
    /// When there is something to do again, if nothing new comes.
    fn next_step(&self) -> Option<Instant> {
        if !self.on || !self.whole || self.sought.is_empty() {
            return None;
        }
        Some(self.halted.unwrap_or_else(Instant::now))
    }

    fn hear(&mut self) {
        let (library, on, turned) = {
            let mut s = self.shared.state.lock().unwrap();
            (s.library.take(), s.on, std::mem::take(&mut s.turned))
        };
        self.on = on;
        if turned {
            // Whoever turns it on wants it tried now.
            self.go_on();
            self.failures = 0;
        }
        if let Some(library) = library {
            self.artists = artists_of(&library.snap);
            self.whole = library.whole;
            if library.whole {
                // What is stored, before a slow drive is asked.
                self.plan();
                self.tell();
                self.read_folders(&library);
            }
        }
        self.plan();
    }

    fn go_on(&mut self) {
        self.halted = None;
        self.cut_off = false;
        for s in &mut self.sought {
            s.later = false;
        }
    }

    /// Who is still to be looked for. Whoever was before keeps the place reached.
    fn plan(&mut self) {
        if self.sought.is_empty() {
            self.done = 0;
        }
        let mut before: HashMap<Arc<str>, Sought> = self.sought.drain(..).map(|s| (s.key.clone(), s)).collect();
        let now = now();
        for a in &self.artists {
            let kept = self.kept.get(&*a.key);
            let in_folder = kept.and_then(|k| k.folder.as_ref()).is_some_and(|f| f.cover.is_some());
            let answered = kept
                .and_then(|k| k.web.as_ref())
                .is_some_and(|w| w.photo.is_some() || now.abs_diff(w.looked) < NOTHING_FOR);
            if in_folder || answered || !names_someone(&fold(&a.name)) {
                continue;
            }
            let id = a.key.strip_prefix("mbid:").and_then(web::mbid);
            let (stage, later) = match (before.remove(&a.key), id) {
                (Some(s), _) => (s.stage, s.later),
                (None, Some(id)) => (Stage::Id { id, now: false }, false),
                (None, None) => (Stage::Name(0), false),
            };
            self.sought.push(Sought {
                key: a.key.clone(),
                name: a.name.clone(),
                records: a.records.clone(),
                stage,
                later,
            });
        }
    }

    fn read_folders(&mut self, library: &Library) {
        let folders = folders::folders_of(&library.snap, &library.roots);
        for (i, a) in library.snap.artists.iter().enumerate() {
            if self.shared.stopped() {
                return;
            }
            let Some(key) = library.snap.artist_keys.get(&a.id) else { continue };
            let before = self.kept.get(&**key).and_then(|k| k.folder.as_ref()).map(|f| &f.file);
            let file = match folders.get(&(i as u32)) {
                Some(dirs) => folders::picture_in(dirs),
                None => Ok(None),
            };
            match file {
                // The drive may be away. Its songs are still listed, and so is the picture.
                Err(_) => {}
                Ok(None) if before.is_some() => {
                    if self.store.forget_folder(key).is_ok()
                        && let Some(kept) = self.kept.get_mut(&**key)
                    {
                        kept.folder = None;
                    }
                }
                Ok(Some(file)) if before != Some(&file) => {
                    let Ok(bytes) = std::fs::read(Path::new(&file.path)) else { continue };
                    let cover = match self.store.ingest_portrait(&bytes) {
                        Ok(cover) => Some(cover),
                        Err(ArtError::Db(_)) => continue,
                        Err(_) => None,
                    };
                    let found = FromFolder { file, cover };
                    if self.store.keep_from_folder(key, &found, now()).is_ok() {
                        self.kept.entry(key.to_string()).or_default().folder = Some(found);
                    }
                }
                Ok(_) => {}
            }
        }
    }

    /// Hands over what there is now.
    fn tell(&self) {
        let mut from_folders = HashMap::new();
        let mut from_web = HashMap::new();
        for a in &self.artists {
            let Some(kept) = self.kept.get(&*a.key) else { continue };
            if let Some(cover) = kept.folder.as_ref().and_then(|f| f.cover) {
                from_folders.insert(a.id, ArtistPhoto { cover, credit: None });
            }
            if let Some((cover, credit)) = kept.web.as_ref().and_then(|w| w.photo.clone()) {
                from_web.insert(a.id, ArtistPhoto { cover, credit: Some(credit) });
            }
        }
        let left = self.sought.len() as u32;
        let search = match () {
            _ if left == 0 => PhotoSearch::Done,
            _ if self.halted.is_none() => PhotoSearch::Looking { done: self.done, of: self.done + left },
            _ if self.cut_off => PhotoSearch::Unreachable,
            _ => PhotoSearch::Done,
        };
        let mut s = self.shared.state.lock().unwrap();
        s.from_folders = from_folders;
        s.from_web = from_web;
        s.search = search;
        s.tell(self.shared.waits.message, false);
    }

    /// One request, for whoever is nearest to a picture.
    fn step(&mut self) {
        if self.halted.is_some() {
            self.go_on();
        }
        match self.ask() {
            Ok(()) if !self.sought.is_empty() && self.sought.iter().all(|s| s.later) => self.halt(Duration::ZERO),
            Ok(()) | Err(Fail::Stopped | Fail::Busy) => {}
            Err(why) => {
                self.cut_off = true;
                self.halt(if let Fail::Later(d) = why { d } else { Duration::ZERO });
            }
        }
    }

    /// Nothing more for a while, `least` or longer.
    fn halt(&mut self, least: Duration) {
        let [first, then] = self.shared.waits.again;
        let wait = if self.failures == 0 { first } else { then };
        self.failures += 1;
        self.halted = Some(Instant::now() + wait.max(least));
    }

    fn ask(&mut self) -> Result<(), Fail> {
        let waiting = || self.sought.iter().enumerate().filter(|(_, s)| !s.later);
        if let Some(i) = waiting().find_map(|(i, s)| matches!(s.stage, Stage::Picture(_)).then_some(i)) {
            return self.ask_picture(i);
        }
        let files = waiting().filter(|(_, s)| matches!(s.stage, Stage::File(_))).count();
        let id = waiting().find_map(|(i, s)| matches!(s.stage, Stage::Id { .. }).then_some(i));
        let named = waiting().filter(|(_, s)| matches!(s.stage, Stage::Id { now: true, .. })).count();
        let unnamed = waiting().find_map(|(i, s)| matches!(s.stage, Stage::Name(_) | Stage::Merged(_)).then_some(i));
        // Wikidata and Commons have to be waited for most of the time. MusicBrainz is
        // asked meanwhile.
        if let Some(i) = unnamed
            && named < NAMED_AHEAD
            && self.web.as_ref().is_some_and(Web::musicbrainz_is_sooner)
        {
            return self.ask_musicbrainz(i);
        }
        let enough = files >= self.done.clamp(1, FILES_TOGETHER) as usize;
        match (id, unnamed) {
            _ if enough || (files > 0 && id.is_none() && unnamed.is_none()) => self.ask_files(),
            (Some(i), _) => self.ask_image(i),
            (None, Some(i)) => self.ask_musicbrainz(i),
            (None, None) => Ok(()),
        }
    }

    fn ask_musicbrainz(&mut self, i: usize) -> Result<(), Fail> {
        let asked = match &self.sought[i].stage {
            Stage::Merged(id) => self.ask_merged(i, id.clone()),
            _ => self.ask_name(i),
        };
        if !matches!(asked, Err(Fail::Unreachable | Fail::Later(_) | Fail::Status(_))) {
            return asked;
        }
        // Only those who need it are left for later. It is often busy, and the others can
        // be found without it.
        self.cut_off = true;
        for s in &mut self.sought {
            s.later |= matches!(s.stage, Stage::Name(_) | Stage::Merged(_));
        }
        Ok(())
    }

    fn get(&mut self, url: &str) -> Result<super::transport::Answer, Fail> {
        let shared = self.shared;
        let web = self.web.get_or_insert_with(|| {
            let transport = shared.transport.clone().unwrap_or_else(|| Arc::new(Https::new()));
            Web::new(transport, shared.waits.clone())
        });
        web.get(url, &|d| matches!(shared.rest(Some(Instant::now() + d)), Wake::Time))
    }

    /// Whose record this is.
    fn ask_name(&mut self, i: usize) -> Result<(), Fail> {
        let Sought { name, records, stage: Stage::Name(tried), .. } = &self.sought[i] else { return Ok(()) };
        let (name, tried) = (name.clone(), *tried);
        let Some(record) = records.get(tried).cloned() else { return self.found(i, None) };
        let url = web::record_url(&name, &record);
        let id = match self.get(&url).and_then(|answer| web::read_artist(&answer, &name, &record)) {
            Ok(id) => id,
            // It does not like this name or title. Any other refusal is not about them.
            Err(Fail::Status(400 | 414)) => None,
            Err(e) => return self.last(i, e),
        };
        match id {
            Some(id) => self.sought[i].stage = Stage::Id { id, now: true },
            None if tried + 1 < self.sought[i].records.len() => self.sought[i].stage = Stage::Name(tried + 1),
            None => return self.found(i, None),
        }
        Ok(())
    }

    /// Which ID an artist has now.
    fn ask_merged(&mut self, i: usize, old: String) -> Result<(), Fail> {
        let id = match self.get(&web::artist_url(&old)).and_then(|answer| web::read_current(&answer)) {
            Ok(id) => id,
            // It has never heard of it.
            Err(Fail::Status(400 | 404 | 410)) => return self.found(i, None),
            Err(e) => return self.last(i, e),
        };
        if id == old {
            return self.found(i, None);
        }
        self.sought[i].stage = Stage::Id { id, now: true };
        Ok(())
    }

    /// Which file an ID has.
    fn ask_image(&mut self, i: usize) -> Result<(), Fail> {
        let Stage::Id { id: asked, .. } = self.sought[i].stage.clone() else { return Ok(()) };
        let file = match self.get(&web::image_url(&asked)).and_then(|answer| web::read_image(&answer)) {
            Ok(file) => file,
            Err(e) => return self.last(i, e),
        };
        // All who have it. Backwards, since whoever has none goes from the list.
        for i in (0..self.sought.len()).rev() {
            let Stage::Id { id, now } = &self.sought[i].stage else { continue };
            if *id != asked {
                continue;
            }
            match (&file, now) {
                (Some(file), _) => self.sought[i].stage = Stage::File(file.clone()),
                (None, false) => self.sought[i].stage = Stage::Merged(asked.clone()),
                (None, true) => self.found(i, None)?,
            }
        }
        Ok(())
    }

    /// Where the files are, and who made them.
    fn ask_files(&mut self) -> Result<(), Fail> {
        let mut files: Vec<String> = Vec::new();
        for s in self.sought.iter().filter(|s| !s.later) {
            if let Stage::File(file) = &s.stage
                && !files.contains(file)
            {
                files.push(file.clone());
            }
        }
        let (url, n) = web::files_url(&files);
        let answer = self.get(&url)?;
        let found = web::read_files(&answer, &files[..n])?;
        if found.is_empty() {
            return Err(Fail::Unreachable);
        }
        for i in (0..self.sought.len()).rev() {
            let Stage::File(file) = &self.sought[i].stage else { continue };
            match found.get(file) {
                Some(Some(picture)) => self.sought[i].stage = Stage::Picture(picture.clone()),
                Some(None) => self.found(i, None)?,
                None => {}
            }
        }
        Ok(())
    }

    fn ask_picture(&mut self, i: usize) -> Result<(), Fail> {
        let Stage::Picture(picture) = self.sought[i].stage.clone() else { return Ok(()) };
        let body = match self.get(&picture.url) {
            Ok(answer) => answer.body,
            Err(Fail::Status(404 | 410)) => return self.found(i, None),
            Err(Fail::Status(_)) => {
                self.sought[i].later = true;
                return Ok(());
            }
            Err(e) => return self.last(i, e),
        };
        if body.len() > LONGEST {
            return self.found(i, None);
        }
        // Somebody else answered in its place.
        if image::guess_format(&body).is_err() {
            return self.last(i, Fail::Unreachable);
        }
        match self.store.ingest_portrait(&body) {
            Ok(cover) => self.found(i, Some((cover, picture.credit))),
            // Half a picture is asked for again, one that nobody can read is not.
            Err(ArtError::Image(image::ImageError::IoError(_)) | ArtError::Db(_)) => {
                self.sought[i].later = true;
                Ok(())
            }
            Err(_) => self.found(i, None),
        }
    }

    /// The search stops at this one, which goes behind the others, so that it cannot be
    /// what holds them up every time.
    fn last(&mut self, i: usize, why: Fail) -> Result<(), Fail> {
        if !matches!(why, Fail::Stopped | Fail::Busy) {
            let it = self.sought.remove(i);
            self.sought.push(it);
        }
        Err(why)
    }

    /// The end of the search for the artist at `i`. If it cannot be stored it is left for later.
    fn found(&mut self, i: usize, photo: Option<(crate::ids::CoverKey, super::PhotoCredit)>) -> Result<(), Fail> {
        let answer = FromWeb { photo, looked: now() };
        if self.store.keep_from_web(&self.sought[i].key, &answer).is_err() {
            self.sought[i].later = true;
            return Ok(());
        }
        self.failures = 0;
        let sought = self.sought.remove(i);
        self.kept.entry(sought.key.to_string()).or_default().web = Some(answer);
        self.done += 1;
        Ok(())
    }
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// The artists of a library, each with the records that say best who it is: those with
/// the most songs. What is called after its folder is no record: how somebody calls their
/// folders is nobody's business.
fn artists_of(snap: &Snapshot) -> Vec<Artist> {
    let artists = snap.artists.iter().filter_map(|a| {
        let key = snap.artist_keys.get(&a.id)?.clone();
        let mut albums: Vec<u32> = a.albums.clone();
        albums.sort_by_key(|&i| std::cmp::Reverse(snap.albums[i as usize].tracks.len()));
        let records = albums.iter().map(|&i| &snap.albums[i as usize]).filter(|r| !snap.called_by_folder.contains(&r.id));
        let titles = records.map(|r| &r.title).filter(|t| !t.trim().is_empty());
        let mut records: Vec<Arc<str>> = Vec::new();
        for title in titles {
            if records.len() < RECORDS && !records.contains(title) {
                records.push(title.clone());
            }
        }
        Some(Artist { id: a.id, key, name: a.name.clone(), records })
    });
    artists.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_search_that_begins_or_ends_is_said_at_once() {
        let (events, heard) = crossbeam_channel::unbounded();
        let hour = Duration::from_secs(3600);
        let finder = Finder::new(PathBuf::new(), events, None, Waits { message: hour, ..Waits::default() });
        finder.turn(true);
        let mut s = finder.shared.state.lock().unwrap();
        let mut said = |search| {
            s.search = search;
            s.tell(hour, false);
            heard.try_iter().map(|e| match e {
                LibraryEvent::ArtistPhotos(p) => p.search,
                other => panic!("{other:?}"),
            }).collect::<Vec<_>>()
        };
        let looking = |done| PhotoSearch::Looking { done, of: 9 };
        assert_eq!(said(looking(0)), [PhotoSearch::Done, looking(0)]);
        assert_eq!(said(looking(1)), []);
        assert_eq!(said(PhotoSearch::Unreachable), [PhotoSearch::Unreachable]);
    }
}
