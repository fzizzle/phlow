//! Library engine: plain OS threads and crossbeam channels driving scanning,
//! watching, snapshot publication, search, and on-demand cover loading.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, bounded, unbounded};

use crate::art::{ArtStore, VariantSize};
use crate::db::Db;
use crate::drive::PATIENCE;
use crate::folders::remember;
use crate::ids::CoverKey;
use crate::original::MissingOriginals;
use crate::photos::ArtistPhotos;
use crate::photos::finder::Finder;
use crate::photos::transport::Transport;
pub use crate::photos::Waits;
use crate::scan::{Early, Lates, Quiet, ScanProgress, ScanReport, aside, hear, scan_in_parts};
use crate::find::find;
use crate::search::{SearchHits, matching_album_order, search};
use crate::snapshot::{Order, Snapshot};
use crate::watch::{self, LibraryWatcher};

/// Maximum hits returned per category (albums, artists, tracks) by engine search.
const SEARCH_LIMIT_EACH: usize = 200;
/// Maximum hits returned by the forgiving search, of all kinds together.
const FIND_LIMIT: usize = 40;

/// Maximum pending cover requests retained in the replaceable demand queue.
const MAX_COVER_QUEUE: usize = 256;

/// Number of background art reader threads sharing the cover demand queue.
const ART_WORKERS: usize = 2;

/// How often the engine looks whether a music folder that was not there has come back.
const OFFLINE_CHECK: Duration = Duration::from_secs(10);

/// The longest that the end waits for the workers. One that reads from a server that does not
/// answer must not keep Phlow from closing.
const LAST_WAIT: Duration = Duration::from_secs(3);

/// How the words begin that say why there are songs without covers.
const NO_COVERS: &str = "Covers could not be stored: ";

/// Whether an error leaves the songs as they are: it is about watching their
/// folders, or about their covers.
pub fn is_warning(message: &str) -> bool {
    watch::is_warning(message) || message.starts_with(NO_COVERS)
}

#[derive(Clone, Debug)]
pub struct LibraryConfig {
    pub data_dir: PathBuf,
    pub roots: Vec<PathBuf>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct CoverRequest {
    pub key: CoverKey,
    pub size: VariantSize,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct SearchStamp {
    pub query: u64,
    pub snapshot: u64,
}

#[derive(Clone, Debug)]
pub enum LibraryCmd {
    Rescan,
    /// Other music folders from now on. A scan of the ones before ends where it
    /// is, and these are scanned: what is in none of them leaves the library.
    /// The songs of one that is only not there stay. The same folders again do
    /// nothing.
    SetRoots(Vec<PathBuf>),
    /// Whether pictures of the artists may be looked for on the web. Off until this
    /// says otherwise. Those in the music folders are used either way.
    FetchArtistPhotos(bool),
    Search {
        stamp: SearchStamp,
        query: String,
    },
    /// The same, answered by [`crate::find`]: forgiving, and in one order.
    Find {
        stamp: SearchStamp,
        query: String,
    },
    /// Replaces the pending cover demand queue; first item has highest priority.
    ///
    /// The pending queue holds at most 256 unique requests. Any unique request
    /// beyond that cap immediately emits [`LibraryEvent::CoverFailed`] so no
    /// request silently vanishes; the UI should re-request those covers when
    /// they are still needed.
    LoadCovers(Vec<CoverRequest>),
    /// Covers in their own shape, read from the music files, the first of them first. Replaces
    /// the ones that were asked for before and are not begun. Each that is begun is answered by
    /// a [`LibraryEvent::Whole`]. Nothing is stored.
    LoadWhole(Vec<CoverKey>),
    Shutdown,
}

#[derive(Clone, Debug)]
pub enum LibraryEvent {
    Snapshot(Arc<Snapshot>),
    ScanProgress(ScanProgress),
    ScanFinished(ScanReport),
    /// Results for a search query.
    ///
    /// The engine drops superseded queries before sending, but cannot close the
    /// last-instant race where a result was already enqueued on the event
    /// channel right before the UI issued a newer query. The UI must ignore any
    /// `SearchResults` whose `stamp.query` is below the newest query generation
    /// it has issued.
    SearchResults {
        stamp: SearchStamp,
        hits: SearchHits,
        order: Arc<Order>,
    },
    Cover {
        key: CoverKey,
        size: VariantSize,
        image: Arc<image::RgbaImage>,
    },
    CoverFailed {
        key: CoverKey,
        size: VariantSize,
    },
    /// The whole cover, 1024 pixels on its longer side at most. `None`: the stored square is all
    /// there is of it, or its original cannot be read.
    Whole {
        key: CoverKey,
        image: Option<Arc<image::RgbaImage>>,
    },
    /// Pictures of the artists, whenever there are others than before.
    ArtistPhotos(Arc<ArtistPhotos>),
    Error(String),
}

/// Deterministic synchronization gate for integration tests.
#[doc(hidden)]
pub struct TestGate {
    state: Mutex<GateState>,
    cvar: Condvar,
    only_size: Option<VariantSize>,
}

struct GateState {
    armed: bool,
    entered: usize,
    released: bool,
    #[cfg(test)]
    panic_once: bool,
}

impl TestGate {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(GateState {
                armed: true,
                entered: 0,
                released: false,
                #[cfg(test)]
                panic_once: false,
            }),
            cvar: Condvar::new(),
            only_size: None,
        })
    }

    /// Gate that pauses only cover jobs of `size`.
    pub fn for_size(size: VariantSize) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(GateState {
                armed: true,
                entered: 0,
                released: false,
                #[cfg(test)]
                panic_once: false,
            }),
            cvar: Condvar::new(),
            only_size: Some(size),
        })
    }

    #[cfg(test)]
    fn panic_once_for_size(size: VariantSize) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(GateState {
                armed: false,
                entered: 0,
                released: true,
                panic_once: true,
            }),
            cvar: Condvar::new(),
            only_size: Some(size),
        })
    }

    pub(crate) fn pause(&self) {
        let mut g = self.state.lock().unwrap();
        if !g.armed || g.released {
            return;
        }
        g.entered += 1;
        self.cvar.notify_all();
        while !g.released {
            g = self.cvar.wait(g).unwrap();
        }
    }

    pub(crate) fn pause_for(&self, size: VariantSize) {
        if self.only_size.is_some_and(|want| want != size) {
            return;
        }
        #[cfg(test)]
        {
            let mut g = self.state.lock().unwrap();
            if g.panic_once {
                g.panic_once = false;
                drop(g);
                panic!("simulated cover worker panic");
            }
        }
        self.pause();
    }

    pub fn wait_entered(&self, count: usize, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut g = self.state.lock().unwrap();
        while g.entered < count {
            let Some(rem) = deadline.checked_duration_since(Instant::now()) else {
                return false;
            };
            let (guard, res) = self.cvar.wait_timeout(g, rem).unwrap();
            g = guard;
            if res.timed_out() && g.entered < count {
                return false;
            }
        }
        true
    }

    pub fn release(&self) {
        let mut g = self.state.lock().unwrap();
        g.released = true;
        g.armed = false;
        self.cvar.notify_all();
    }
}

/// Optional test gates injected via [`spawn_with_hooks`].
#[doc(hidden)]
#[derive(Clone, Default)]
pub struct EngineHooks {
    pub scan_gate: Option<Arc<TestGate>>,
    pub search_gate: Option<Arc<TestGate>>,
    pub cover_gate: Option<Arc<TestGate>>,
    /// In place of [`OFFLINE_CHECK`].
    pub offline_check: Option<Duration>,
    /// Pauses a scan after each batch of songs that it has written.
    pub batch_gate: Option<Arc<TestGate>>,
    /// In place of the web, for the pictures of the artists.
    pub photo_transport: Option<Arc<dyn Transport>>,
    pub photo_waits: Option<Waits>,
}

impl EngineHooks {
    fn release_all(&self) {
        if let Some(g) = &self.scan_gate {
            g.release();
        }
        if let Some(g) = &self.search_gate {
            g.release();
        }
        if let Some(g) = &self.cover_gate {
            g.release();
        }
        if let Some(g) = &self.batch_gate {
            g.release();
        }
    }
}

enum InternalCmd {
    Rescan,
    SetRoots(Vec<PathBuf>),
    Search {
        stamp: SearchStamp,
        query: String,
        forgiving: bool,
    },
    LoadCovers {
        batch_gen: u64,
        reqs: Vec<CoverRequest>,
    },
    LoadWhole(Vec<CoverKey>),
    FetchArtistPhotos(bool),
    Shutdown,
}

/// Handle to a running library engine. Dropping the handle shuts the engine down.
pub struct LibraryHandle {
    cmd_tx: Mutex<Option<Sender<InternalCmd>>>,
    latest_search_query: Arc<AtomicU64>,
    cover_gen: Arc<AtomicU64>,
    shutdown: Arc<AtomicBool>,
    /// Ends the scan that runs. Set after `shutdown`, which says that no other follows.
    interrupt: Arc<AtomicBool>,
    early: Arc<AtomicBool>,
    cmd_thread: Mutex<Option<JoinHandle<()>>>,
}

impl LibraryHandle {
    /// Whether a first import sends snapshots of what it has read so far, so that
    /// the first records can play while the others are still being read. It counts
    /// from the next part of the import on. Off until this is called.
    pub fn show_early(&self, on: bool) {
        self.early.store(on, Ordering::Release);
    }

    pub fn send(&self, cmd: LibraryCmd) {
        let forgiving = matches!(cmd, LibraryCmd::Find { .. });
        let internal = match cmd {
            LibraryCmd::Rescan => InternalCmd::Rescan,
            LibraryCmd::SetRoots(roots) => InternalCmd::SetRoots(roots),
            LibraryCmd::FetchArtistPhotos(on) => InternalCmd::FetchArtistPhotos(on),
            LibraryCmd::Search { stamp, query } | LibraryCmd::Find { stamp, query } => {
                // Record the newest query generation immediately so an in-flight
                // search on the worker drops stale results without racing cmd_rx.
                self.latest_search_query
                    .fetch_max(stamp.query, Ordering::Release);
                InternalCmd::Search { stamp, query, forgiving }
            }
            LibraryCmd::LoadCovers(reqs) => {
                // Bump the batch generation immediately so art workers drop any
                // unstarted requests from earlier batches without racing cmd_rx.
                let batch_gen = self.cover_gen.fetch_add(1, Ordering::AcqRel) + 1;
                InternalCmd::LoadCovers { batch_gen, reqs }
            }
            LibraryCmd::LoadWhole(keys) => InternalCmd::LoadWhole(keys),
            LibraryCmd::Shutdown => {
                // Cancel any active scan immediately without waiting for cmd_rx.
                self.shutdown.store(true, Ordering::Release);
                self.interrupt.store(true, Ordering::Release);
                InternalCmd::Shutdown
            }
        };
        if let Ok(guard) = self.cmd_tx.lock()
            && let Some(tx) = guard.as_ref()
        {
            let _ = tx.send(internal);
        }
    }
}

impl Drop for LibraryHandle {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        self.interrupt.store(true, Ordering::Release);
        if let Ok(mut guard) = self.cmd_tx.lock()
            && let Some(tx) = guard.take()
        {
            let _ = tx.send(InternalCmd::Shutdown);
        }
        if let Ok(mut guard) = self.cmd_thread.lock()
            && let Some(handle) = guard.take()
        {
            let _ = handle.join();
        }
    }
}

struct ScanSignal {
    state: Mutex<ScanSignalState>,
    cvar: Condvar,
    /// Ends the scan that runs.
    interrupt: Arc<AtomicBool>,
}

struct ScanSignalState {
    pending: bool,
    closed: bool,
    /// The newest folders. `None` while nobody has said which there are: nothing
    /// is scanned then, since every song would seem to be gone.
    roots: Option<Vec<PathBuf>>,
    /// Whether the coordinator still has to take them.
    others: bool,
}

impl ScanSignal {
    fn new_armed(roots: Option<Vec<PathBuf>>) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(ScanSignalState { pending: true, closed: false, roots, others: false }),
            cvar: Condvar::new(),
            interrupt: Arc::default(),
        })
    }

    fn set_roots(&self, roots: Vec<PathBuf>) {
        let mut s = self.state.lock().unwrap();
        if s.roots.as_ref() == Some(&roots) {
            return;
        }
        (s.roots, s.others, s.pending) = (Some(roots), true, true);
        self.interrupt.store(true, Ordering::Release);
        self.cvar.notify_one();
    }

    fn request_scan(&self) {
        let mut s = self.state.lock().unwrap();
        if s.closed {
            return;
        }
        s.pending = true;
        self.cvar.notify_one();
    }

    fn close(&self) {
        let mut s = self.state.lock().unwrap();
        s.closed = true;
        self.cvar.notify_all();
    }

    /// Sleeps until a scan is asked for, but no longer than `patience`.
    /// With the scan come the folders, if there are others now.
    fn wait_next(&self, patience: Option<Duration>) -> Wake {
        let s = self.state.lock().unwrap();
        let idle = |s: &mut ScanSignalState| !(s.pending && s.roots.is_some()) && !s.closed;
        let mut s = match patience {
            Some(time) => self.cvar.wait_timeout_while(s, time, idle).unwrap().0,
            None => self.cvar.wait_while(s, idle).unwrap(),
        };
        if s.closed {
            return Wake::Closed;
        }
        if s.roots.is_none() || !std::mem::take(&mut s.pending) {
            return Wake::Check;
        }
        // Whatever it was set for is what starts now, or the shutdown, which is
        // looked for before the scan.
        self.interrupt.store(false, Ordering::Release);
        Wake::Scan(if std::mem::take(&mut s.others) { s.roots.clone() } else { None })
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Wake {
    Scan(Option<Vec<PathBuf>>),
    /// Nobody asked for a scan: it is time to look for the offline folders.
    Check,
    Closed,
}

/// Device and inode of a folder. Another drive in its place has others.
type FolderId = (u64, u64);

fn folder_id(path: &Path) -> Option<FolderId> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(path).ok().filter(|m| m.is_dir()).map(|m| (m.dev(), m.ino()))
}

/// The music folders: which are watched, and which were not there at the last scan.
struct Folders {
    roots: Vec<PathBuf>,
    /// What each was when the watcher started.
    watched: Vec<Option<FolderId>>,
    /// What each was before the last scan. A drive that is not mounted can leave an empty
    /// folder, which is there and offline.
    seen: Vec<Option<FolderId>>,
    offline: Vec<bool>,
    /// Where one has not answered yet: until when that is waited for.
    asked: Vec<Option<(Receiver<Option<FolderId>>, Instant)>>,
    /// What a scan has asked of them and still waits for.
    late: Lates,
    /// Set when something changed while one of them was still being listed: the list may be from
    /// before.
    changed: bool,
    check: Duration,
    /// Set when nobody wants to know any more.
    stop: Arc<AtomicBool>,
}

impl Folders {
    fn new(roots: Vec<PathBuf>, check: Duration, stop: Arc<AtomicBool>) -> Self {
        let n = roots.len();
        let asked = (0..n).map(|_| None).collect();
        Self {
            roots,
            watched: vec![None; n],
            seen: vec![None; n],
            offline: vec![false; n],
            asked,
            late: Lates::default(),
            changed: false,
            check,
            stop,
        }
    }

    /// What each is now. All are asked at once, and one that still has to answer is not
    /// asked, or waited for, again.
    fn ids(&mut self) -> Vec<Option<FolderId>> {
        for (root, asked) in self.roots.iter().zip(&mut self.asked) {
            asked.get_or_insert_with(|| {
                let root = root.clone();
                (aside(move || folder_id(&root)), Instant::now() + PATIENCE)
            });
        }
        let answer = |asked: &mut Option<(Receiver<_>, Instant)>| {
            let (from, until) = asked.as_ref()?;
            let id = match hear(from, *until, &self.stop) {
                Ok(id) => id,
                Err(Quiet::Ended) => None,
                Err(Quiet::Late | Quiet::Stopped) => return None,
            };
            *asked = None;
            id
        };
        self.asked.iter_mut().map(answer).collect()
    }

    /// Those that did not answer when they were asked last.
    fn silent(&self) -> Vec<PathBuf> {
        self.roots.iter().zip(&self.asked).filter(|(_, asked)| asked.is_some()).map(|(root, _)| root.clone()).collect()
    }

    /// Those that were there when they were looked at last.
    fn there(&self) -> Vec<PathBuf> {
        self.roots.iter().zip(&self.seen).filter(|(_, seen)| seen.is_some()).map(|(root, _)| root.clone()).collect()
    }

    /// How long to sleep before looking for the offline ones; for good if there are none.
    fn patience(&self) -> Option<Duration> {
        self.offline.contains(&true).then_some(self.check)
    }

    /// Whether an offline one is there now.
    fn back(&mut self) -> bool {
        let ids = self.ids();
        let silent = |root| self.late.folders.get(root).is_some_and(|late| late.is_silent());
        let mut all = self.roots.iter().zip(ids).zip(&self.seen).zip(&self.offline);
        all.any(|(((root, now), seen), off)| *off && now.is_some() && now != *seen && !silent(root))
    }

    fn is_listed(&self) -> bool {
        self.late.folders.values().any(|late| late.is_a_list())
    }

    /// Whether one is there that the watcher does not know.
    fn unwatched(&mut self) -> bool {
        self.ids().iter().zip(&self.watched).any(|(now, watched)| now.is_some() && now != watched)
    }

    fn scanned(&mut self, report: &ScanReport) {
        self.offline = self.roots.iter().map(|r| report.offline_roots.contains(r)).collect();
        // One that fell silent is back when it answers, whatever it was before.
        for (root, seen) in self.roots.iter().zip(&mut self.seen) {
            if report.unanswered.contains(root) {
                *seen = None;
            }
        }
    }
}

/// The watcher of the music folders. A thread of its own starts it, since that goes through all
/// of them.
#[derive(Default)]
struct Watching {
    /// Who may put a watcher here: the newest one that was asked for.
    turn: u64,
    watcher: Option<LibraryWatcher>,
    /// What could not be watched, for the window.
    warnings: Vec<String>,
}

/// Ends the watcher, and the start of one. Returns the turn of the next one.
fn stop_watching(watching: &Mutex<Watching>) -> u64 {
    let (old, turn) = {
        let mut w = watching.lock().unwrap();
        w.turn += 1;
        (w.watcher.take(), w.turn)
    };
    if let Some(old) = old {
        old.stop();
    }
    turn
}

struct PendingSearch {
    stamp: SearchStamp,
    query: String,
    forgiving: bool,
}

struct SearchSlot {
    latest_query: Arc<AtomicU64>,
    state: Mutex<SearchSlotState>,
    cvar: Condvar,
}

struct SearchSlotState {
    snapshot: Option<Arc<Snapshot>>,
    pending: Option<PendingSearch>,
    closed: bool,
}

impl SearchSlot {
    fn new(latest_query: Arc<AtomicU64>) -> Arc<Self> {
        Arc::new(Self {
            latest_query,
            state: Mutex::new(SearchSlotState {
                snapshot: None,
                pending: None,
                closed: false,
            }),
            cvar: Condvar::new(),
        })
    }

    fn set_snapshot(&self, snap: Arc<Snapshot>) {
        let mut s = self.state.lock().unwrap();
        s.snapshot = Some(snap);
        self.cvar.notify_one();
    }

    fn snapshot(&self) -> Option<Arc<Snapshot>> {
        self.state.lock().unwrap().snapshot.clone()
    }

    fn submit(&self, stamp: SearchStamp, query: String, forgiving: bool) {
        let mut s = self.state.lock().unwrap();
        if s.closed {
            return;
        }
        if self.latest_query.load(Ordering::Acquire) > stamp.query {
            return;
        }
        if let Some(cur) = &s.pending
            && cur.stamp.query > stamp.query
        {
            return;
        }
        s.pending = Some(PendingSearch { stamp, query, forgiving });
        self.cvar.notify_one();
    }

    fn close(&self) {
        let mut s = self.state.lock().unwrap();
        s.closed = true;
        s.pending = None;
        self.cvar.notify_all();
    }

    fn wait_next(&self) -> Option<(Arc<Snapshot>, PendingSearch)> {
        let mut s = self.state.lock().unwrap();
        loop {
            if s.closed {
                return None;
            }
            if s.snapshot.is_some() && s.pending.is_some() {
                let snap = s.snapshot.as_ref().unwrap().clone();
                let req = s.pending.take().unwrap();
                return Some((snap, req));
            }
            s = self.cvar.wait(s).unwrap();
        }
    }
}

struct CoverQueue {
    latest_gen: Arc<AtomicU64>,
    state: Mutex<CoverQueueState>,
    cvar: Condvar,
}

struct CoverQueueState {
    batch_gen: u64,
    pending: VecDeque<CoverRequest>,
    in_flight: Vec<CoverRequest>,
    /// Whole covers go before the others. One at a time, and not beside a large one: an
    /// original can be large.
    whole: VecDeque<CoverKey>,
    whole_in_flight: Option<CoverKey>,
    closed: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum Work {
    Cover(CoverRequest),
    Whole(CoverKey),
}

impl CoverQueue {
    fn new(latest_gen: Arc<AtomicU64>) -> Arc<Self> {
        Arc::new(Self {
            latest_gen,
            state: Mutex::new(CoverQueueState {
                batch_gen: 0,
                pending: VecDeque::new(),
                in_flight: Vec::with_capacity(ART_WORKERS),
                whole: VecDeque::new(),
                whole_in_flight: None,
                closed: false,
            }),
            cvar: Condvar::new(),
        })
    }

    /// Replaces the pending queue with up to `MAX_COVER_QUEUE` unique requests,
    /// returning any unique requests beyond the cap so the caller can emit
    /// `LibraryEvent::CoverFailed` for each overflowed item.
    fn replace(&self, batch_gen: u64, reqs: Vec<CoverRequest>) -> Vec<CoverRequest> {
        let mut s = self.state.lock().unwrap();
        if s.closed {
            return Vec::new();
        }
        if batch_gen < self.latest_gen.load(Ordering::Acquire) || batch_gen < s.batch_gen {
            return Vec::new();
        }
        s.batch_gen = batch_gen;
        s.pending.clear();
        let mut seen = HashSet::with_capacity(reqs.len().min(MAX_COVER_QUEUE));
        let mut overflow = Vec::new();
        for req in reqs {
            if s.in_flight.contains(&req) || !seen.insert(req) {
                continue;
            }
            if s.pending.len() < MAX_COVER_QUEUE {
                s.pending.push_back(req);
            } else {
                overflow.push(req);
            }
        }
        self.cvar.notify_all();
        overflow
    }

    fn replace_whole(&self, keys: Vec<CoverKey>) {
        let mut s = self.state.lock().unwrap();
        if !s.closed {
            let mut wanted = VecDeque::with_capacity(keys.len());
            for key in keys {
                // The one that is being read is answered as it is.
                if s.whole_in_flight != Some(key) && !wanted.contains(&key) {
                    wanted.push_back(key);
                }
            }
            s.whole = wanted;
            self.cvar.notify_all();
        }
    }

    fn finish_whole(&self) {
        self.state.lock().unwrap().whole_in_flight = None;
        self.cvar.notify_all();
    }

    fn pop(&self) -> Option<Work> {
        let mut s = self.state.lock().unwrap();
        loop {
            if s.closed {
                return None;
            }
            if s.batch_gen < self.latest_gen.load(Ordering::Acquire) {
                s.pending.clear();
            }
            let large_busy = s.whole_in_flight.is_some() || s.in_flight.iter().any(|r| r.size == VariantSize::S1024);
            if !large_busy && let Some(key) = s.whole.pop_front() {
                s.whole_in_flight = Some(key);
                return Some(Work::Whole(key));
            }
            let idx = if large_busy {
                s.pending.iter().position(|r| r.size != VariantSize::S1024)
            } else if !s.pending.is_empty() {
                Some(0)
            } else {
                None
            };
            if let Some(i) = idx {
                let req = s.pending.remove(i).unwrap();
                s.in_flight.push(req);
                return Some(Work::Cover(req));
            }
            s = self.cvar.wait(s).unwrap();
        }
    }

    fn finish_in_flight(&self, req: CoverRequest) {
        let mut s = self.state.lock().unwrap();
        if let Some(pos) = s.in_flight.iter().position(|r| *r == req) {
            s.in_flight.swap_remove(pos);
        }
        if req.size == VariantSize::S1024 && !(s.pending.is_empty() && s.whole.is_empty()) {
            self.cvar.notify_all();
        }
    }

    fn close(&self) {
        let mut s = self.state.lock().unwrap();
        s.closed = true;
        s.pending.clear();
        s.whole.clear();
        self.cvar.notify_all();
    }
}

/// Spawns the library engine threads and returns its command handle and event receiver.
pub fn spawn(cfg: LibraryConfig) -> (LibraryHandle, Receiver<LibraryEvent>) {
    spawn_with_early_import(cfg, false)
}

/// Set the initial value of [`LibraryHandle::show_early`] before the scan thread starts.
pub fn spawn_with_early_import(
    cfg: LibraryConfig,
    show_early: bool,
) -> (LibraryHandle, Receiver<LibraryEvent>) {
    start_engine(cfg, Roots::Known, EngineHooks::default(), show_early)
}

/// The same while it is not known where the music is: the library is shown as it
/// was, and nothing is scanned before the first [`LibraryCmd::SetRoots`].
pub fn spawn_waiting(data_dir: PathBuf, show_early: bool) -> (LibraryHandle, Receiver<LibraryEvent>) {
    start_engine(LibraryConfig { data_dir, roots: Vec::new() }, Roots::Unknown, EngineHooks::default(), show_early)
}

/// The same with folders that count for this run only: the library does not
/// remember them as its own.
pub fn spawn_for_one_run(cfg: LibraryConfig, show_early: bool) -> (LibraryHandle, Receiver<LibraryEvent>) {
    start_engine(cfg, Roots::OneRun, EngineHooks::default(), show_early)
}

/// What the folders that the engine starts with are.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Roots {
    Known,
    Unknown,
    OneRun,
}

/// Spawns the library engine with optional deterministic synchronization gates for tests.
#[doc(hidden)]
pub fn spawn_with_hooks(
    cfg: LibraryConfig,
    hooks: EngineHooks,
) -> (LibraryHandle, Receiver<LibraryEvent>) {
    start_engine(cfg, Roots::Known, hooks, false)
}

fn start_engine(
    cfg: LibraryConfig,
    kind: Roots,
    hooks: EngineHooks,
    show_early: bool,
) -> (LibraryHandle, Receiver<LibraryEvent>) {
    let (cmd_tx, cmd_rx) = unbounded::<InternalCmd>();
    let (event_tx, event_rx) = unbounded::<LibraryEvent>();

    let latest_search_query = Arc::new(AtomicU64::new(0));
    let cover_gen = Arc::new(AtomicU64::new(0));
    let shutdown = Arc::new(AtomicBool::new(false));
    let early = Arc::new(AtomicBool::new(show_early));

    let scan_signal = ScanSignal::new_armed((kind != Roots::Unknown).then(|| cfg.roots.clone()));
    let interrupt = scan_signal.interrupt.clone();
    let search_slot = SearchSlot::new(latest_search_query.clone());
    let cover_queue = CoverQueue::new(cover_gen.clone());
    let missing_originals = Arc::new(MissingOriginals::new());
    let watching = Arc::<Mutex<Watching>>::default();
    let photos = Arc::new(Finder::new(
        cfg.data_dir.clone(),
        event_tx.clone(),
        hooks.photo_transport.clone(),
        hooks.photo_waits.clone().unwrap_or_default(),
    ));

    // Closed when all workers are at their end.
    let (working, workers_done) = bounded::<()>(0);

    // Spawn search worker thread.
    {
        let working = working.clone();
        let search_slot = search_slot.clone();
        let latest_query = latest_search_query.clone();
        let shutdown = shutdown.clone();
        let event_tx = event_tx.clone();
        let search_gate = hooks.search_gate.clone();
        thread::Builder::new()
            .name("phlow-lib-search".into())
            .spawn(move || {
                let _working = working;
                run_search_worker(search_slot, latest_query, shutdown, event_tx, search_gate);
            })
            .expect("spawn phlow-lib-search thread");
    }

    // Spawn two art reader threads, each owning its own ArtStore connection.
    for idx in 0..ART_WORKERS {
        let data_dir = cfg.data_dir.clone();
        let cover_queue = cover_queue.clone();
        let missing_originals = missing_originals.clone();
        let search_slot = search_slot.clone();
        let shutdown = shutdown.clone();
        let event_tx = event_tx.clone();
        let cover_gate = hooks.cover_gate.clone();
        let working = working.clone();
        thread::Builder::new()
            .name(format!("phlow-lib-art-{idx}"))
            .spawn(move || {
                let _working = working;
                run_art_worker(
                    data_dir,
                    cover_queue,
                    missing_originals,
                    search_slot,
                    shutdown,
                    event_tx,
                    cover_gate,
                );
            })
            .expect("spawn phlow-lib-art thread");
    }

    // Spawn scan coordinator thread (owns writer Db and runs scans one at a time).
    {
        let cfg = cfg.clone();
        let scan_signal = scan_signal.clone();
        let search_slot = search_slot.clone();
        let watching = watching.clone();
        let shutdown = shutdown.clone();
        let event_tx = event_tx.clone();
        let hooks = hooks.clone();
        let early = early.clone();
        let photos = photos.clone();
        thread::Builder::new()
            .name("phlow-lib-scan".into())
            .spawn(move || {
                let _working = working;
                run_scan_coordinator(
                    cfg,
                    kind != Roots::OneRun,
                    scan_signal,
                    search_slot,
                    watching,
                    shutdown,
                    event_tx,
                    hooks,
                    early,
                    photos,
                );
            })
            .expect("spawn phlow-lib-scan thread");
    }

    // Spawn command thread: dispatches commands without ever blocking on a scan,
    // and coordinates clean shutdown of all workers and the file watcher.
    let cmd_shutdown = shutdown.clone();
    let cmd_thread = thread::Builder::new()
        .name("phlow-lib-cmd".into())
        .spawn(move || {
            for cmd in cmd_rx.iter() {
                match cmd {
                    InternalCmd::Rescan => scan_signal.request_scan(),
                    InternalCmd::SetRoots(roots) => scan_signal.set_roots(roots),
                    InternalCmd::Search { stamp, query, forgiving } => search_slot.submit(stamp, query, forgiving),
                    InternalCmd::LoadCovers { batch_gen, reqs } => {
                        let overflow = cover_queue.replace(batch_gen, reqs);
                        for req in overflow {
                            if event_tx
                                .send(LibraryEvent::CoverFailed {
                                    key: req.key,
                                    size: req.size,
                                })
                                .is_err()
                            {
                                break;
                            }
                        }
                    }
                    InternalCmd::LoadWhole(keys) => cover_queue.replace_whole(keys),
                    InternalCmd::FetchArtistPhotos(on) => photos.turn(on),
                    InternalCmd::Shutdown => break,
                }
            }

            // Shutdown sequence: signal all workers, release any test gates,
            // stop the file watcher, and wait for every thread before dropping event_tx.
            cmd_shutdown.store(true, Ordering::Release);
            scan_signal.interrupt.store(true, Ordering::Release);
            // Not joined: it may be in the middle of a request.
            photos.stop();
            hooks.release_all();
            scan_signal.close();
            search_slot.close();
            cover_queue.close();

            stop_watching(&watching);

            let _ = workers_done.recv_timeout(LAST_WAIT);

            stop_watching(&watching);

            drop(event_tx);
        })
        .expect("spawn phlow-lib-cmd thread");

    let handle = LibraryHandle {
        cmd_tx: Mutex::new(Some(cmd_tx)),
        latest_search_query,
        cover_gen,
        shutdown,
        interrupt,
        early,
        cmd_thread: Mutex::new(Some(cmd_thread)),
    };

    (handle, event_rx)
}

#[allow(clippy::too_many_arguments)]
fn run_scan_coordinator(
    cfg: LibraryConfig,
    remembers: bool,
    scan_signal: Arc<ScanSignal>,
    search_slot: Arc<SearchSlot>,
    watching: Arc<Mutex<Watching>>,
    shutdown: Arc<AtomicBool>,
    event_tx: Sender<LibraryEvent>,
    hooks: EngineHooks,
    early: Arc<AtomicBool>,
    photos: Arc<Finder>,
) {
    let mut db = match Db::open(&cfg.data_dir) {
        Ok(db) => db,
        Err(e) => {
            let _ = event_tx.send(LibraryEvent::Error(e.to_string()));
            return;
        }
    };
    let art = match ArtStore::open(&cfg.data_dir) {
        Ok(art) => art,
        Err(e) => {
            let _ = event_tx.send(LibraryEvent::Error(e.to_string()));
            return;
        }
    };

    // Publish the stored snapshot immediately before any scan or watcher setup.
    let mut generation: u64 = 1;
    let initial = match Snapshot::build(&db, &art, generation) {
        Ok(snap) => Arc::new(snap),
        Err(e) => {
            let _ = event_tx.send(LibraryEvent::Error(e.to_string()));
            return;
        }
    };
    search_slot.set_snapshot(initial.clone());
    if event_tx.send(LibraryEvent::Snapshot(initial.clone())).is_err() {
        return;
    }
    photos.library(initial, &cfg.roots, false);

    if shutdown.load(Ordering::Acquire) {
        return;
    }

    let check = hooks.offline_check.unwrap_or(OFFLINE_CHECK);
    let mut folders = Folders::new(cfg.roots, check, scan_signal.interrupt.clone());
    // Set when a folder went and took its watch along.
    let mut lost = Arc::new(AtomicBool::new(false));
    // Whether a scan that did not get to its end has changed the library.
    let mut unpublished = false;

    loop {
        match scan_signal.wait_next(folders.patience()) {
            Wake::Scan(None) => folders.changed |= folders.is_listed(),
            Wake::Scan(Some(roots)) => {
                // The folders from before are not watched any more, whether or not
                // there is one now that can be.
                folders = Folders::new(roots, check, scan_signal.interrupt.clone());
                lost = Arc::default();
                stop_watching(&watching);
            }
            Wake::Check if folders.back() => {}
            Wake::Check => continue,
            Wake::Closed => break,
        }
        if lost.swap(false, Ordering::AcqRel) {
            folders.watched.fill(None);
        }
        folders.seen = folders.ids();
        // Start watching before the scan, so that any change during or after it
        // triggers a follow-up scan.
        if folders.unwatched() {
            folders.watched = folders.seen.clone();
            watch_folders(folders.there(), &scan_signal, &lost, &watching, &shutdown);
        }
        for warning in std::mem::take(&mut watching.lock().unwrap().warnings) {
            let _ = event_tx.send(LibraryEvent::Error(warning));
        }
        if let Some(gate) = &hooks.scan_gate {
            gate.pause();
        }
        if shutdown.load(Ordering::Acquire) {
            break;
        }

        if remembers && let Err(e) = remember(&mut db, &folders.roots) {
            // It only counts once the config does not say it any more.
            eprintln!("phlow: the music folders are not remembered: {e}");
        }
        let silent = folders.silent();
        let changes_before = db.conn().total_changes();
        let tx_progress = event_tx.clone();
        let mut progress = |p| {
            let _ = tx_progress.send(LibraryEvent::ScanProgress(p));
        };
        // What cannot be shown now is for the end of the scan to report.
        let mut show = |db: &Db, art: &ArtStore| {
            let palettes = art.palettes().unwrap_or_default();
            if let Ok(snap) = Snapshot::build_with(db, &palettes, generation + 1) {
                generation += 1;
                let snap = Arc::new(snap);
                search_slot.set_snapshot(snap.clone());
                let _ = event_tx.send(LibraryEvent::Snapshot(snap.clone()));
                photos.library(snap, &folders.roots, false);
            }
        };
        let early = Early { wanted: &early, show: &mut show };
        let mut written = || {
            if let Some(gate) = &hooks.batch_gate {
                gate.pause();
            }
        };
        let scan_res = scan_in_parts(
            &mut db,
            &art,
            &folders.roots,
            &silent,
            &mut folders.late,
            &scan_signal.interrupt,
            &mut progress,
            &mut written,
            Some(early),
        );
        unpublished |= db.conn().total_changes() > changes_before;

        match scan_res {
            Ok(mut report) => {
                if report.cancelled {
                    if !shutdown.load(Ordering::Acquire) {
                        // There are other folders. Their scan says how it ended.
                        continue;
                    }
                    let _ = event_tx.send(LibraryEvent::ScanFinished(report));
                    break;
                }
                folders.scanned(&report);
                let changed = folders.changed && !folders.is_listed();
                folders.changed &= !changed;
                if folders.unwatched() || changed {
                    // It came while the watcher started or the scan ran.
                    scan_signal.request_scan();
                }
                if unpublished {
                    generation += 1;
                    // Without the colours of the covers there are still the songs.
                    let palettes = art.palettes().unwrap_or_else(|e| {
                        report.covers_failed.get_or_insert(e.reason());
                        HashMap::new()
                    });
                    match Snapshot::build_with(&db, &palettes, generation) {
                        Ok(snap) => {
                            unpublished = false;
                            let snap = Arc::new(snap);
                            search_slot.set_snapshot(snap.clone());
                            if event_tx.send(LibraryEvent::Snapshot(snap)).is_err() {
                                break;
                            }
                        }
                        Err(e) => {
                            let _ = event_tx.send(LibraryEvent::Error(e.to_string()));
                        }
                    }
                }
                // Also when no song changed: there may be another picture beside them.
                if let Some(snap) = search_slot.snapshot() {
                    photos.library(snap, &folders.roots, true);
                }
                if let Some(why) = &report.covers_failed {
                    let _ = event_tx.send(LibraryEvent::Error(format!("{NO_COVERS}{why}")));
                }
                if event_tx.send(LibraryEvent::ScanFinished(report)).is_err() {
                    break;
                }
            }
            Err(e) => {
                if let Some(snap) = search_slot.snapshot() {
                    photos.library(snap, &folders.roots, true);
                }
                if event_tx.send(LibraryEvent::Error(e.to_string())).is_err() {
                    break;
                }
            }
        }
    }
}

/// Watches the folders that are there now, in place of those watched before. Where that takes too
/// long they are watched later, and scanned once more then: what changes until then is not seen.
fn watch_folders(
    roots: Vec<PathBuf>,
    scan_signal: &Arc<ScanSignal>,
    lost: &Arc<AtomicBool>,
    watching: &Arc<Mutex<Watching>>,
    shutdown: &Arc<AtomicBool>,
) {
    let turn = stop_watching(watching);
    let (signal, lost, watching, shutdown) = (scan_signal.clone(), lost.clone(), watching.clone(), shutdown.clone());
    // Whoever says something here knows whether it was heard.
    let (tx, started) = bounded(0);
    let start = move || {
        let changed = signal.clone();
        let new = LibraryWatcher::start(&roots, move |root_went| {
            if root_went {
                lost.store(true, Ordering::Release);
            }
            changed.request_scan();
        });
        let mut w = watching.lock().unwrap();
        if w.turn != turn || shutdown.load(Ordering::Acquire) {
            drop(w);
            if let Ok((watcher, _)) = new {
                watcher.stop();
            }
            return;
        }
        match new {
            Ok((watcher, warnings)) => {
                w.watcher = Some(watcher);
                w.warnings.extend(warnings);
            }
            Err(e) => w.warnings.push(e),
        }
        drop(w);
        if tx.send(()).is_err() {
            signal.request_scan();
        }
    };
    if thread::Builder::new().name("phlow-lib-watch".into()).spawn(start).is_ok() {
        let _ = hear(&started, Instant::now() + PATIENCE, &scan_signal.interrupt);
    }
}

fn run_search_worker(
    search_slot: Arc<SearchSlot>,
    latest_query: Arc<AtomicU64>,
    shutdown: Arc<AtomicBool>,
    event_tx: Sender<LibraryEvent>,
    search_gate: Option<Arc<TestGate>>,
) {
    while let Some((snap, req)) = search_slot.wait_next() {
        if latest_query.load(Ordering::Acquire) > req.stamp.query
            || shutdown.load(Ordering::Acquire)
        {
            continue;
        }

        let (hits, albums) = if req.forgiving {
            find(&snap, &req.query, FIND_LIMIT)
        } else {
            (search(&snap, &req.query, SEARCH_LIMIT_EACH), matching_album_order(&snap, &req.query))
        };
        let order = Arc::new(Order::from_rows(albums, &snap));

        if let Some(gate) = &search_gate {
            gate.pause();
        }

        if latest_query.load(Ordering::Acquire) > req.stamp.query
            || shutdown.load(Ordering::Acquire)
        {
            continue;
        }

        let stamp = SearchStamp {
            query: req.stamp.query,
            snapshot: snap.generation,
        };
        if event_tx
            .send(LibraryEvent::SearchResults { stamp, hits, order })
            .is_err()
        {
            break;
        }
    }
}

/// The large variant of `key`, made now if its original is still there and has
/// more to show than what is stored.
fn grow_cover(
    store: &ArtStore,
    snaps: &SearchSlot,
    missing_originals: &MissingOriginals,
    key: CoverKey,
    stop: &AtomicBool,
) -> Option<Arc<image::RgbaImage>> {
    if stop.load(Ordering::Acquire) {
        return None;
    }
    store.can_grow(key).ok().filter(|more| *more)?;
    if stop.load(Ordering::Acquire) {
        return None;
    }
    let snap = snaps.snapshot()?;
    let original = missing_originals.find(&snap, key, stop)?;
    if stop.load(Ordering::Acquire) {
        return None;
    }
    ArtStore::large_until(&original, stop).ok().flatten().map(Arc::new)
}

/// The cover of `key` in its own shape, if its square leaves something out and its original is
/// still there.
fn whole_cover(
    store: &ArtStore,
    snaps: &SearchSlot,
    missing_originals: &MissingOriginals,
    key: CoverKey,
    stop: &AtomicBool,
) -> Option<Arc<image::RgbaImage>> {
    store.has_sides(key).ok().filter(|has| *has)?;
    let original = missing_originals.find(&*snaps.snapshot()?, key, stop)?;
    ArtStore::whole_until(&original, stop).ok().flatten().map(Arc::new)
}

/// Answers for a whole cover, also if its reading panics.
struct WholeGuard<'a> {
    queue: &'a CoverQueue,
    event_tx: &'a Sender<LibraryEvent>,
    key: CoverKey,
    image: Option<Arc<image::RgbaImage>>,
}

impl Drop for WholeGuard<'_> {
    fn drop(&mut self) {
        self.queue.finish_whole();
        let _ = self.event_tx.send(LibraryEvent::Whole { key: self.key, image: self.image.take() });
    }
}

struct InFlightGuard<'a> {
    queue: &'a CoverQueue,
    event_tx: &'a Sender<LibraryEvent>,
    req: Option<CoverRequest>,
}

impl<'a> InFlightGuard<'a> {
    fn new(queue: &'a CoverQueue, event_tx: &'a Sender<LibraryEvent>, req: CoverRequest) -> Self {
        Self { queue, event_tx, req: Some(req) }
    }

    fn finish(&mut self) {
        if let Some(req) = self.req.take() {
            self.queue.finish_in_flight(req);
        }
    }
}

impl Drop for InFlightGuard<'_> {
    fn drop(&mut self) {
        if let Some(req) = self.req.take() {
            self.queue.finish_in_flight(req);
            if std::thread::panicking() {
                let _ = self.event_tx.send(LibraryEvent::CoverFailed {
                    key: req.key,
                    size: req.size,
                });
            }
        }
    }
}

fn run_art_worker(
    data_dir: PathBuf,
    cover_queue: Arc<CoverQueue>,
    missing_originals: Arc<MissingOriginals>,
    search_slot: Arc<SearchSlot>,
    shutdown: Arc<AtomicBool>,
    event_tx: Sender<LibraryEvent>,
    cover_gate: Option<Arc<TestGate>>,
) {
    let mut store: Option<ArtStore> = None;
    let mut reported_open_err = false;

    while let Some(work) = cover_queue.pop() {
        let req = match work {
            Work::Cover(req) => req,
            Work::Whole(key) => {
                let mut answer = WholeGuard { queue: &cover_queue, event_tx: &event_tx, key, image: None };
                if store.is_none() {
                    store = ArtStore::open(&data_dir).ok();
                }
                answer.image = store.as_ref().and_then(|s| whole_cover(s, &search_slot, &missing_originals, key, &shutdown));
                continue;
            }
        };
        let mut guard = InFlightGuard::new(&cover_queue, &event_tx, req);
        if shutdown.load(Ordering::Acquire) {
            break;
        }
        if let Some(gate) = &cover_gate {
            gate.pause_for(req.size);
        }
        if shutdown.load(Ordering::Acquire) {
            break;
        }

        let art = match &mut store {
            Some(s) => Some(s),
            None => match ArtStore::open(&data_dir) {
                Ok(s) => Some(store.insert(s)),
                Err(e) => {
                    if !reported_open_err {
                        reported_open_err = true;
                        let _ = event_tx.send(LibraryEvent::Error(e.to_string()));
                    }
                    None
                }
            },
        };

        let CoverRequest { key, size } = req;
        let grown = art
            .as_ref()
            .filter(|_| size == VariantSize::S1024)
            .and_then(|s| grow_cover(s, &search_slot, &missing_originals, key, &shutdown));
        if shutdown.load(Ordering::Acquire) {
            break;
        }
        let stored = || art.as_ref()?.variant(key, size).ok().flatten().map(Arc::new);
        let event = match grown.clone().or_else(stored) {
            Some(image) => LibraryEvent::Cover { key, size, image },
            None => LibraryEvent::CoverFailed { key, size },
        };

        // Remove from in_flight before sending so any re-request after receipt is honoured.
        guard.finish();
        if event_tx.send(event).is_err() || shutdown.load(Ordering::Acquire) {
            break;
        }
        // Kept for the next time, after who waits for it has it.
        if let (Some(s), Some(image)) = (art, grown) {
            let _ = s.keep_large(key, &image);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handle_and_watcher_are_send() {
        fn assert_send<T: Send>() {}
        fn assert_sync<T: Sync>() {}
        assert_send::<LibraryHandle>();
        assert_sync::<LibraryHandle>();
        assert_send::<LibraryWatcher>();
    }

    #[test]
    fn cover_queue_deduplicates_bounds_and_preserves_order() {
        let latest = Arc::new(AtomicU64::new(1));
        let q = CoverQueue::new(latest);
        let mut reqs = Vec::new();
        for i in 0..(MAX_COVER_QUEUE + 20) as u128 {
            reqs.push(CoverRequest {
                key: CoverKey(i),
                size: VariantSize::S256,
            });
            // Duplicate immediately after each item.
            reqs.push(CoverRequest {
                key: CoverKey(i),
                size: VariantSize::S256,
            });
        }
        let overflow = q.replace(1, reqs);
        assert_eq!(overflow.len(), 20);
        for (i, r) in overflow.iter().enumerate() {
            assert_eq!(r.key, CoverKey((MAX_COVER_QUEUE + i) as u128));
            assert_eq!(r.size, VariantSize::S256);
        }

        let mut popped = Vec::new();
        for _ in 0..MAX_COVER_QUEUE {
            let Some(Work::Cover(req)) = q.pop() else { panic!("a cover") };
            popped.push(req);
        }
        assert_eq!(popped.len(), MAX_COVER_QUEUE);
        for (i, r) in popped.iter().enumerate() {
            assert_eq!(r.key, CoverKey(i as u128));
            assert_eq!(r.size, VariantSize::S256);
        }
        assert!(q.state.lock().unwrap().pending.is_empty());
    }

    #[test]
    fn cover_queue_allows_at_most_one_large_cover_in_flight() {
        let latest = Arc::new(AtomicU64::new(1));
        let q = CoverQueue::new(latest);
        let r1 = CoverRequest { key: CoverKey(1), size: VariantSize::S1024 };
        let r2 = CoverRequest { key: CoverKey(2), size: VariantSize::S1024 };
        let thumb = CoverRequest { key: CoverKey(3), size: VariantSize::S128 };
        q.replace(1, vec![r1, r2, thumb]);

        assert_eq!(q.pop(), Some(Work::Cover(r1)));
        // While r1 (S1024) is in flight, a second pop must skip r2 (S1024) and take thumb.
        assert_eq!(q.pop(), Some(Work::Cover(thumb)));
        q.finish_in_flight(thumb);
        q.finish_in_flight(r1);
        assert_eq!(q.pop(), Some(Work::Cover(r2)));
    }

    #[test]
    fn whole_covers_go_first_and_one_at_a_time() {
        let q = CoverQueue::new(Arc::new(AtomicU64::new(1)));
        let large = CoverRequest { key: CoverKey(1), size: VariantSize::S1024 };
        let thumb = CoverRequest { key: CoverKey(2), size: VariantSize::S64 };
        assert!(q.replace(1, vec![large, thumb]).is_empty());
        q.replace_whole(vec![CoverKey(8), CoverKey(9)]);
        assert_eq!(q.pop(), Some(Work::Whole(CoverKey(8))));
        assert_eq!(q.pop(), Some(Work::Cover(thumb)), "nothing else that is large meanwhile");
        q.replace_whole(vec![CoverKey(8), CoverKey(7), CoverKey(7)]);
        q.finish_whole();
        assert_eq!(q.pop(), Some(Work::Whole(CoverKey(7))), "8 was begun, and 9 is not wanted any more");
        q.finish_whole();
        assert_eq!(q.pop(), Some(Work::Cover(large)));
    }

    #[test]
    fn panic_in_large_cover_releases_slot_and_emits_cover_failed() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let lib = dir.path().join("lib");
        std::fs::create_dir_all(&lib).unwrap();

        let img = image::RgbaImage::from_pixel(64, 64, image::Rgba([30, 60, 90, 255]));
        let mut png = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let k2 = ArtStore::open(&data).unwrap().ingest(&png).unwrap();
        let k1 = CoverKey(99_999);

        let gate = TestGate::panic_once_for_size(VariantSize::S1024);
        let (h, rx) = spawn_with_hooks(
            LibraryConfig { data_dir: data, roots: vec![lib] },
            EngineHooks { cover_gate: Some(gate), ..EngineHooks::default() },
        );
        // Wait for initial snapshot so the engine is up.
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let rem = deadline.saturating_duration_since(Instant::now());
            if matches!(rx.recv_timeout(rem).unwrap(), LibraryEvent::Snapshot(_)) {
                break;
            }
        }

        h.send(LibraryCmd::LoadCovers(vec![
            CoverRequest { key: k1, size: VariantSize::S1024 },
            CoverRequest { key: k2, size: VariantSize::S1024 },
        ]));

        let mut failed_k1 = false;
        let mut got_k2 = false;
        let wait_until = Instant::now() + Duration::from_secs(10);
        while !(failed_k1 && got_k2) {
            let Some(rem) = wait_until.checked_duration_since(Instant::now()) else {
                break;
            };
            match rx.recv_timeout(rem) {
                Ok(LibraryEvent::CoverFailed { key, size: VariantSize::S1024 }) if key == k1 => {
                    failed_k1 = true;
                }
                Ok(LibraryEvent::Cover { key, size: VariantSize::S1024, .. }) if key == k2 => {
                    got_k2 = true;
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
        assert!(failed_k1, "panicking 1024 px job must emit CoverFailed for its key");
        assert!(got_k2, "panicking 1024 px job must release the 1024 px slot for later jobs");
        h.send(LibraryCmd::Shutdown);
    }

    #[test]
    fn scan_signal_coalesces_multiple_requests() {
        let sig = ScanSignal::new_armed(Some(Vec::new()));
        // Initial armed scan.
        assert_eq!(sig.wait_next(None), Wake::Scan(None));
        // Multiple requests arriving while a scan runs coalesce into one follow-up.
        sig.request_scan();
        sig.request_scan();
        sig.request_scan();
        assert_eq!(sig.wait_next(None), Wake::Scan(None));
        // Without one it waits as long as it is told.
        assert_eq!(sig.wait_next(Some(Duration::from_millis(5))), Wake::Check);
        // Closing stops further scans even if a request arrives.
        sig.close();
        sig.request_scan();
        assert_eq!(sig.wait_next(None), Wake::Closed);
    }

    #[test]
    fn scan_signal_takes_the_newest_folders_and_scans_nothing_before_the_first() {
        let sig = ScanSignal::new_armed(None);
        sig.request_scan();
        assert_eq!(sig.wait_next(Some(Duration::from_millis(5))), Wake::Check);
        sig.set_roots(vec!["/a".into()]);
        sig.set_roots(vec!["/b".into()]);
        assert!(sig.interrupt.load(Ordering::Acquire));
        assert_eq!(sig.wait_next(None), Wake::Scan(Some(vec!["/b".into()])));
        assert!(!sig.interrupt.load(Ordering::Acquire));
        // The same ones do not end the scan that they are in.
        sig.set_roots(vec!["/b".into()]);
        assert!(!sig.interrupt.load(Ordering::Acquire));
        assert_eq!(sig.wait_next(Some(Duration::from_millis(5))), Wake::Check);
        sig.request_scan();
        assert_eq!(sig.wait_next(None), Wake::Scan(None));
    }

    #[test]
    fn folders_are_looked_for_only_while_one_is_offline() {
        let dir = tempfile::tempdir().unwrap();
        let (here, gone) = (dir.path().join("here"), dir.path().join("gone"));
        std::fs::create_dir(&here).unwrap();
        let mut f = Folders::new(vec![here.clone(), gone.clone()], OFFLINE_CHECK, Arc::default());
        let scanned = |f: &mut Folders, offline: &[&PathBuf]| {
            f.seen = f.ids();
            f.scanned(&ScanReport { offline_roots: offline.iter().map(|p| (*p).clone()).collect(), ..Default::default() });
        };
        assert_eq!((f.patience(), f.back(), f.unwatched()), (None, false, true));
        f.watched = f.ids();
        scanned(&mut f, &[&gone]);
        assert_eq!((f.patience(), f.back(), f.unwatched()), (Some(OFFLINE_CHECK), false, false));
        std::fs::write(&gone, "no folder").unwrap();
        assert!(!f.back());
        std::fs::remove_file(&gone).unwrap();
        std::fs::create_dir(&gone).unwrap();
        assert_eq!((f.back(), f.unwatched()), (true, true));
        f.watched = f.ids();
        scanned(&mut f, &[]);
        assert_eq!((f.patience(), f.back(), f.unwatched()), (None, false, false));
        // There and empty, as a drive that is not mounted leaves it: nothing new to look at.
        scanned(&mut f, &[&here]);
        assert_eq!((f.patience(), f.back()), (Some(OFFLINE_CHECK), false));
    }
}
