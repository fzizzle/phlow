//! Library scanner: four phases (walk/stat, parallel tag read, identity, batched commit) plus covers.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, bounded, unbounded};
use rayon::prelude::*;
use rusqlite::{Transaction, params};
use walkdir::WalkDir;
use xxhash_rust::xxh3::xxh3_128;

use crate::art::{ArtError, ArtStore};
use crate::db::{Db, DbError};
use crate::drive::{Drive, Drives, PATIENCE};
use crate::group::{self, Split};
use crate::identity::{
    album_artist, album_artist_key, album_key, artist_key, display_album, display_title, id_of_first,
    sort_name,
};
use crate::ids::CoverKey;
use crate::tags::{AudioFormat, TagError, TagRecord, read_front_cover_from, read_tags_from};

const BATCH_SIZE: usize = 500;
/// Songs of a first import that are read before the library is shown for the
/// first time, and how many times more there are each time after that. So a
/// large library is shown a handful of times, and not once for each record.
const FIRST_PART: usize = 24;
const NEXT_PART: usize = 4;
const PROGRESS_INTERVAL: Duration = Duration::from_millis(250);
const CANCEL_POLL_INTERVAL: Duration = Duration::from_millis(25);
const MAX_THREADS: usize = 16;
/// So many threads read covers at once, however many read tags.
const COVER_THREADS: usize = 3;
const UNKNOWN_ARTIST: &str = "Unknown artist";
/// In `meta`, once the covers that an earlier version did not find were looked for again. It
/// took a drive that was pulled for albums without covers.
const COVERS_LOOKED_AGAIN: &str = "covers_looked_again";
/// In `meta`, once the songs of artists with an ID are read again. An earlier version gave the ID
/// of the first to several artists of one name ("Hale & Bell").
const ARTIST_IDS_CHECKED: &str = "artist_ids_checked";

/// Progress reported during [`scan`].
///
/// While walking the filesystem (before the total file count is known), `total`
/// is `0` and `done` is the number of audio files stat'ed so far. Once the walk
/// completes, `total` is the total number of discovered audio files and `done`
/// advances monotonically up to `total`, ending with `done == total`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ScanProgress {
    pub done: usize,
    pub total: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScanReport {
    pub added: usize,
    pub updated: usize,
    pub missing: usize,
    pub unchanged: usize,
    pub failed: Vec<(PathBuf, String)>,
    pub offline_roots: Vec<PathBuf>,
    /// Those of them that did not answer in time.
    pub unanswered: Vec<PathBuf>,
    /// Why the covers could not be stored. The songs were all the same.
    pub covers_failed: Option<String>,
    pub cancelled: bool,
}

#[derive(Debug)]
pub enum ScanError {
    Db(DbError),
    Art(ArtError),
    Io(std::io::Error),
    Pool(String),
    /// The file that keeps the covers could not be read or written.
    Covers(String),
}

impl fmt::Display for ScanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ScanError::Db(e) => write!(f, "scan database error: {e}"),
            ScanError::Art(e) => write!(f, "scan cover store error: {e}"),
            ScanError::Io(e) => write!(f, "scan I/O error: {e}"),
            ScanError::Pool(e) => write!(f, "scan worker pool error: {e}"),
            ScanError::Covers(e) => write!(f, "scan cover store error: {e}"),
        }
    }
}

impl std::error::Error for ScanError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ScanError::Db(e) => Some(e),
            ScanError::Art(e) => Some(e),
            ScanError::Io(e) => Some(e),
            ScanError::Pool(_) | ScanError::Covers(_) => None,
        }
    }
}

impl From<DbError> for ScanError {
    fn from(e: DbError) -> Self {
        ScanError::Db(e)
    }
}

impl From<rusqlite::Error> for ScanError {
    fn from(e: rusqlite::Error) -> Self {
        ScanError::Db(e.into())
    }
}

impl From<ArtError> for ScanError {
    fn from(e: ArtError) -> Self {
        ScanError::Art(e)
    }
}

impl From<std::io::Error> for ScanError {
    fn from(e: std::io::Error) -> Self {
        ScanError::Io(e)
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
struct FileStat {
    size: i64,
    mtime_ns: i64,
    dev: i64,
    inode: i64,
}

impl FileStat {
    /// Compares size, mtime_ns and inode only: btrfs device numbers can change
    /// across reboots, so a `dev` change alone is not treated as a file change.
    fn matches_unchanged(self, other: Self) -> bool {
        self.size == other.size && self.mtime_ns == other.mtime_ns && self.inode == other.inode
    }
}

struct ExistingFile {
    id: i64,
    stat: FileStat,
    present: bool,
    album_id: Option<i64>,
    /// Imported by a Phlow that still listed what it cannot play.
    opus: bool,
}

/// A music folder that is there.
struct Root {
    /// As it is listed.
    listed: PathBuf,
    path: PathBuf,
    /// Without links.
    real: PathBuf,
    drive: Arc<Drive>,
}

impl Root {
    /// Whether a way through `other` meets the songs of this one as well, so that no other is
    /// needed. That is so for a link to a place in it: under their real names the songs stay the
    /// same when the link comes and goes.
    fn is_in(&self, other: &Root) -> bool {
        self.real.strip_prefix(&other.real).is_ok_and(|below| {
            !below.as_os_str().is_empty()
                && self.path != self.real
                && self.path != other.path.join(below)
                && !is_hidden(&self.real, &other.real)
        })
    }
}

/// What a music folder still owes that fell silent when it was asked.
pub(crate) struct Late {
    drive: Arc<Drive>,
    list: Option<List>,
}

/// What is in a music folder, as far as it has said, and the rest when it comes.
struct List {
    without: Vec<PathBuf>,
    met: Vec<Met>,
    rest: Receiver<Met>,
}

impl Late {
    /// Whether it still says nothing. To ask again would only leave another one waiting.
    pub(crate) fn is_silent(&self) -> bool {
        self.drive.is_asked()
    }

    /// Whether a list of it comes that was begun a while ago.
    pub(crate) fn is_a_list(&self) -> bool {
        self.list.is_some()
    }
}

/// Who did not answer in time.
#[derive(Default)]
pub(crate) struct Lates {
    /// By the music folders as they are listed.
    pub(crate) folders: HashMap<PathBuf, Late>,
    /// The files that were waited for when a folder fell silent. They answer for themselves.
    files: HashMap<PathBuf, Arc<Drive>>,
}

/// Why there is nothing to hear.
pub(crate) enum Quiet {
    /// Who should answer is at its end.
    Ended,
    Late,
    /// Nobody wants to know any more.
    Stopped,
}

/// Has `look` done by a thread of its own, which nobody waits for: a server that does not
/// answer holds up whoever asks it, for as long as it likes.
pub(crate) fn aside<T: Send + 'static>(look: impl FnOnce() -> T + Send + 'static) -> Receiver<T> {
    let (tx, rx) = bounded(1);
    // Without the thread nobody answers, which is an end too.
    let _ = std::thread::Builder::new().name("phlow-lib-look".into()).spawn(move || drop(tx.send(look())));
    rx
}

/// What `from` says next, unless it takes longer than `until`.
pub(crate) fn hear<T>(from: &Receiver<T>, until: Instant, stop: &AtomicBool) -> Result<T, Quiet> {
    loop {
        if is_cancelled(stop) {
            return Err(Quiet::Stopped);
        }
        match from.recv_timeout(until.saturating_duration_since(Instant::now()).min(CANCEL_POLL_INTERVAL)) {
            Ok(said) => return Ok(said),
            Err(RecvTimeoutError::Disconnected) => return Err(Quiet::Ended),
            Err(RecvTimeoutError::Timeout) if Instant::now() >= until => return Err(Quiet::Late),
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

/// What is met on the way through a music folder.
enum Met {
    File(PathBuf, Result<FileStat, walkdir::Error>),
    /// Nothing that counts.
    Other,
    /// What could not be read, and why.
    Unread(PathBuf, walkdir::Error),
    /// That was all of it.
    End,
}

/// Goes through `root`, but not into the folders `without`.
fn walk(root: &Path, without: &[PathBuf], met: &Sender<Met>) {
    let wanted = |e: &walkdir::DirEntry| !is_hidden(e.path(), root) && !without.iter().any(|w| w == e.path());
    // The folder that is being listed, and those it is in.
    let mut within: Vec<PathBuf> = Vec::new();
    for entry in WalkDir::new(root).into_iter().filter_entry(wanted) {
        let one = match entry {
            Ok(e) => {
                if e.depth() == 0 || e.file_type().is_dir() {
                    within.truncate(e.depth());
                    within.push(e.path().to_path_buf());
                }
                let counts = is_audio_extension(e.path()) || e.file_name().to_str().and_then(sidecar_priority).is_some();
                if e.file_type().is_file() && counts {
                    let stat = e.metadata().map(|m| file_stat(&m));
                    Met::File(e.into_path(), stat)
                } else {
                    Met::Other
                }
            }
            Err(e) => {
                // A list that breaks off does not say itself of which folder it was.
                let listed = || within.get(e.depth().checked_sub(1)?).map(PathBuf::as_path);
                Met::Unread(e.path().or_else(listed).unwrap_or(root).to_path_buf(), e)
            }
        };
        if met.send(one).is_err() {
            return;
        }
    }
    let _ = met.send(Met::End);
}

/// Tells the workers that nobody waits for them any more.
#[derive(Default)]
struct StopAtEnd(Arc<AtomicBool>);

impl Drop for StopAtEnd {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

struct SidecarCandidate {
    rank: u8,
    path: PathBuf,
    size: i64,
    mtime_ns: i64,
}

struct WorkItem {
    abs_path: PathBuf,
    abs_path_str: String,
    rel_path: PathBuf,
    stat: FileStat,
    is_new: bool,
    old_album_id: Option<i64>,
    /// The row that goes if this file turns out not to be a song that plays.
    present_id: Option<i64>,
}

struct VanishedFile {
    id: i64,
    album_id: Option<i64>,
}

struct ArtistSpec {
    key: String,
    name: String,
    sort_name: String,
    mbid: Option<String>,
}

struct ResolvedTrack {
    abs_path_str: String,
    stat: FileStat,
    is_new: bool,
    old_album_id: Option<i64>,
    album_artist: ArtistSpec,
    album_key: String,
    album_title: String,
    album_mbid: Option<String>,
    track_artists: Vec<ArtistSpec>,
    track_artist_display: String,
    composers: Vec<ArtistSpec>,
    title: String,
    track_no: Option<i64>,
    disc_no: Option<i64>,
    year: Option<i64>,
    original_year: Option<i64>,
    genre: Option<String>,
    composer: Option<String>,
    mb_recording_id: Option<String>,
    mb_release_track_id: Option<String>,
    rg_track_gain: Option<f64>,
    rg_track_peak: Option<f64>,
    rg_album_gain: Option<f64>,
    rg_album_peak: Option<f64>,
    duration_ms: i64,
    sample_rate: i64,
    bitrate_kbps: i64,
    format: &'static str,
}

struct AlbumArtRow {
    album_id: i64,
    has_cover: bool,
    track_paths: Vec<PathBuf>,
}

struct AlbumArtJob {
    album_id: i64,
    track_paths: Vec<PathBuf>,
    sidecar_paths: Vec<PathBuf>,
    sidecar_sig: String,
}

/// Scans `roots` into `db` and ingests album cover art into `art`.
///
/// Checks `cancel` between phases, directory entries, parallel tag reads,
/// write batches, and cover ingests. If cancelled, already-committed write
/// batches remain intact and the returned report has `cancelled == true`.
pub fn scan(
    db: &mut Db,
    art: &ArtStore,
    roots: &[PathBuf],
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(ScanProgress),
) -> Result<ScanReport, ScanError> {
    scan_with_batch_hook(db, art, roots, cancel, progress, &mut || {})
}

/// Like [`scan`], invoking `after_write_batch` immediately after each committed
/// Phase 4 write transaction so tests can deterministically cancel between
/// track writes and cover resolution.
#[doc(hidden)]
pub fn scan_with_batch_hook(
    db: &mut Db,
    art: &ArtStore,
    roots: &[PathBuf],
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(ScanProgress),
    after_write_batch: &mut dyn FnMut(),
) -> Result<ScanReport, ScanError> {
    scan_in_parts(db, art, roots, &[], &mut Lates::default(), cancel, progress, after_write_batch, None)
}

/// Shows a library while it is still being imported.
pub(crate) struct Early<'a> {
    /// Looked at before each part.
    pub(crate) wanted: &'a AtomicBool,
    /// Called with whole songs and their covers in the database, any number of
    /// times and never for the last part: that one ends with the report.
    pub(crate) show: &'a mut dyn FnMut(&Db, &ArtStore),
}

/// Like [`scan`]. With `early`, a library that has no songs yet is read in a few
/// parts, each larger than the one before, and shown after each of them. In the
/// end it holds the same as if it had been read at once. Those of `roots` that are
/// `silent` do not answer, and are not asked. Those that are `late` were asked before: what
/// they have said since counts, and until then they are not asked again.
#[allow(clippy::too_many_arguments)]
pub(crate) fn scan_in_parts(
    db: &mut Db,
    art: &ArtStore,
    roots: &[PathBuf],
    silent: &[PathBuf],
    late: &mut Lates,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(ScanProgress),
    after_write_batch: &mut dyn FnMut(),
    mut early: Option<Early<'_>>,
) -> Result<ScanReport, ScanError> {
    let mut report = ScanReport::default();
    let mut last_progress = Instant::now();

    if is_cancelled(cancel) {
        report.cancelled = true;
        return Ok(report);
    }

    // Partition roots into online directories and offline/missing roots. All are asked at once.
    let mut lists: HashMap<PathBuf, List> =
        late.folders.extract_if(|_, l| !l.is_silent()).filter_map(|(root, l)| Some((root, l.list?))).collect();
    let mut online_roots: Vec<Root> = Vec::new();
    let mut drives = Vec::with_capacity(roots.len());
    let mut offline_prefixes: Vec<PathBuf> = Vec::new();
    let mut asked = Vec::with_capacity(roots.len());
    for root in roots {
        let path = absolutize(root)?;
        let answer = (!silent.contains(root) && !late.folders.contains_key(root)).then(|| {
            let path = path.clone();
            aside(move || {
                let there = std::fs::metadata(&path).is_ok_and(|meta| meta.is_dir());
                there.then(|| std::fs::canonicalize(&path).unwrap_or(path))
            })
        });
        asked.push((root, path, answer));
    }
    let until = Instant::now() + PATIENCE;
    for (root, path, answer) in asked {
        let there = match answer.map_or(Err(Quiet::Late), |answer| hear(&answer, until, cancel)) {
            Ok(there) => there,
            Err(Quiet::Stopped) => {
                report.cancelled = true;
                return Ok(report);
            }
            Err(Quiet::Late | Quiet::Ended) => {
                report.unanswered.push(root.clone());
                None
            }
        };
        let drive = Drive::new();
        drives.push((path.clone(), drive.clone()));
        match there {
            Some(real) => online_roots.push(Root { listed: root.clone(), path, real, drive }),
            None => {
                drive.give_up();
                put_offline(root, &path, &mut report, &mut offline_prefixes);
            }
        }
    }
    // One that still says nothing is not asked again either.
    for file in late.files.values_mut().filter(|file| !file.is_asked()) {
        *file = Drive::new();
    }
    let drives = Drives::new(drives, late.files.clone());
    // Listed twice, or once as itself and once through a link.
    online_roots.sort_by_key(|r| r.path != r.real);
    let mut reals = HashSet::new();
    online_roots.retain(|r| reals.insert(r.real.clone()));
    let needed: Vec<bool> = online_roots.iter().map(|r| !online_roots.iter().any(|other| r.is_in(other))).collect();
    let mut needed = needed.into_iter();
    online_roots.retain(|_| needed.next() == Some(true));

    once(
        db,
        ARTIST_IDS_CHECKED,
        // No file is of that size, so they are read when they are there.
        "UPDATE file SET size = -1 WHERE id IN (
             SELECT t.file_id FROM track t
             LEFT JOIN artist a ON a.id = t.artist_id
             LEFT JOIN album b ON b.id = t.album_id
             LEFT JOIN artist c ON c.id = b.artist_id
             WHERE a.key GLOB 'mbid:*' OR c.key GLOB 'mbid:*')",
    )?;

    // Phase 1: load existing file state, walk online roots, stat audio & sidecar files.
    let existing = load_existing_files(db)?;
    let mut seen_existing_ids: HashSet<i64> = HashSet::with_capacity(existing.len());
    let mut seen_new_paths: HashSet<String> = HashSet::new();
    let mut work_items: Vec<WorkItem> = Vec::new();
    let mut dir_sidecars: HashMap<PathBuf, SidecarCandidate> = HashMap::new();
    let mut errored_prefixes: Vec<PathBuf> = Vec::new();
    let mut walked_audio: usize = 0;

    for Root { listed: orig_root, path: abs_root, real, drive } in &online_roots {
        let mut audio_seen_in_root: usize = 0;

        // One that is in this folder and listed through a link has its songs there, once.
        let without: Vec<PathBuf> = online_roots
            .iter()
            .filter_map(|other| {
                let below = other.real.strip_prefix(real).ok().filter(|below| !below.as_os_str().is_empty())?;
                Some(abs_root.join(below)).filter(|at| *at != other.path)
            })
            .collect();
        let mut list = lists.remove(orig_root).filter(|list| list.without == without).unwrap_or_else(|| {
            let (tx, rest) = unbounded();
            let (root, without, asking) = (abs_root.clone(), without.clone(), drive.ask(abs_root));
            let _ = std::thread::Builder::new().name("phlow-lib-walk".into()).spawn(move || {
                walk(&root, &without, &tx);
                drop(asking);
            });
            List { without: Vec::new(), met: Vec::new(), rest }
        });
        let is_song = |one: &Met| matches!(one, Met::File(path, _) if is_audio_extension(path));
        walked_audio += list.met.iter().filter(|one| is_song(one)).count();
        let answers = loop {
            match hear(&list.rest, Instant::now() + PATIENCE, cancel) {
                Ok(Met::End) => break Ok(()),
                Ok(Met::Other) => {}
                Ok(one) => {
                    walked_audio += usize::from(is_song(&one));
                    list.met.push(one);
                }
                Err(why) => break Err(why),
            }
            maybe_progress(walked_audio, 0, &mut last_progress, progress);
        };
        if let Err(why) = answers {
            if matches!(why, Quiet::Stopped) {
                report.cancelled = true;
                return Ok(report);
            }
            // Its songs stay as they are. A list that is only slow goes on, and counts once it
            // is whole.
            if matches!(why, Quiet::Late) {
                list.without = without;
                late.folders.insert(orig_root.clone(), Late { drive: drive.clone(), list: Some(list) });
            }
            drive.give_up();
            report.unanswered.push(orig_root.clone());
            put_offline(orig_root, abs_root, &mut report, &mut offline_prefixes);
            continue;
        }

        for one in list.met {
            let (path, stat) = match one {
                Met::File(path, stat) => (path, stat),
                Met::Unread(at, e) => {
                    report.failed.push((at.clone(), e.to_string()));
                    errored_prefixes.push(at);
                    continue;
                }
                Met::Other | Met::End => continue,
            };
            if is_audio_extension(&path) {
                audio_seen_in_root += 1;

                let existing_entry = lookup_existing(&existing, &path);
                if let Some(ex) = existing_entry {
                    if !seen_existing_ids.insert(ex.id) {
                        continue;
                    }
                } else if !seen_new_paths.insert(path.to_string_lossy().into_owned()) {
                    continue;
                }

                let stat = match stat {
                    Ok(stat) => stat,
                    Err(e) => {
                        report.failed.push((path.clone(), e.to_string()));
                        errored_prefixes.push(path);
                        continue;
                    }
                };
                if existing_entry.is_some_and(|ex| ex.present && !ex.opus && ex.stat.matches_unchanged(stat)) {
                    report.unchanged += 1;
                } else {
                    work_items.push(WorkItem {
                        abs_path_str: path.to_string_lossy().into_owned(),
                        rel_path: path.strip_prefix(abs_root).unwrap_or(&path).to_path_buf(),
                        abs_path: path,
                        stat,
                        is_new: existing_entry.is_none(),
                        old_album_id: existing_entry.and_then(|ex| ex.album_id),
                        present_id: existing_entry.filter(|ex| ex.present).map(|ex| ex.id),
                    });
                }
            } else if let Some(rank) = path.file_name().and_then(|n| n.to_str()).and_then(sidecar_priority)
                && let Some(dir) = path.parent()
            {
                let should_take = match dir_sidecars.get(dir) {
                    None => true,
                    Some(cur) => rank < cur.rank || (rank == cur.rank && path < cur.path),
                };
                if should_take && let Ok(st) = stat {
                    dir_sidecars.insert(
                        dir.to_path_buf(),
                        SidecarCandidate { rank, size: st.size, mtime_ns: st.mtime_ns, path: path.clone() },
                    );
                }
            }
        }

        // An existing directory yielding zero audio files while the DB holds
        // present files under it (e.g. an unmounted mountpoint) is treated as offline.
        // Files that are passed over even when they are there say nothing about that.
        if audio_seen_in_root == 0 {
            let has_present_in_db = existing.iter().any(|(path, ex)| {
                if !ex.present {
                    return false;
                }
                let p = Path::new(path.as_str());
                is_audio_extension(p)
                    && !is_under_any(p, &without)
                    && [abs_root, orig_root].iter().any(|root| p.starts_with(root) && !is_hidden(p, root))
            });
            if has_present_in_db {
                put_offline(orig_root, abs_root, &mut report, &mut offline_prefixes);
            }
        }
    }

    work_items.sort_by(|a, b| a.abs_path_str.cmp(&b.abs_path_str));

    let protected_prefixes = [&offline_prefixes[..], &errored_prefixes[..]].concat();

    let mut vanished: Vec<VanishedFile> = existing
        .iter()
        .filter(|(path, ex)| {
            ex.present
                && !seen_existing_ids.contains(&ex.id)
                && !is_under_any(Path::new(path.as_str()), &protected_prefixes)
        })
        .map(|(_, ex)| VanishedFile {
            id: ex.id,
            album_id: ex.album_id,
        })
        .collect();

    let total = report.unchanged + work_items.len();
    let mut done = report.unchanged;
    progress(ScanProgress { done, total });
    last_progress = Instant::now();

    let mut pool: Option<rayon::ThreadPool> = None;

    if is_cancelled(cancel) {
        report.cancelled = true;
        return Ok(report);
    }

    // Only a library without songs is worth showing before it is whole.
    let first_import = !existing.values().any(|ex| ex.present);
    let mut dirty_albums: HashSet<i64> = HashSet::new();
    let now_ns = now_epoch_ns();
    let mut cancelled_in_phase4 = false;
    let mut part = FIRST_PART;

    // Phases 2 to 4, over everything at once, or over one part after another.
    while !work_items.is_empty() && !cancelled_in_phase4 {
        let in_parts = first_import && early.as_ref().is_some_and(|e| e.wanted.load(Ordering::Acquire));
        let rest = if in_parts { work_items.split_off(end_of_folder(&work_items, part)) } else { Vec::new() };
        let items = std::mem::replace(&mut work_items, rest);
        part = part.saturating_mul(NEXT_PART);

        // Phase 2: read tags in parallel on the rayon pool (built lazily only if needed).
        let tags = read_tags_parallel(
            &mut pool,
            &drives,
            &items,
            cancel,
            &mut done,
            total,
            &mut last_progress,
            progress,
        )?;
        let Some(parsed_tags) = tags else {
            report.cancelled = true;
            return Ok(report);
        };

        // What a drive has not said by now is for the scan after it is back.
        put_silent_offline(&online_roots, &mut report, &mut offline_prefixes, late);
        work_items.retain(|item| !is_under_any(&item.abs_path, &offline_prefixes));

        // Phase 3: resolve identity.
        let mut resolved: Vec<ResolvedTrack> = Vec::with_capacity(items.len());
        for (idx, (item, tag_res)) in items.into_iter().zip(parsed_tags).enumerate() {
            if idx & 0xff == 0 && is_cancelled(cancel) {
                report.cancelled = true;
                return Ok(report);
            }
            match tag_res {
                // Opus has no decoder yet. In a file named .ogg only its content says so.
                Ok(tag) if tag.format == AudioFormat::Opus => {
                    vanished.extend(item.present_id.map(|id| VanishedFile { id, album_id: item.old_album_id }));
                    report.failed.push((item.abs_path, "Phlow cannot play Opus yet".into()));
                }
                Ok(tag) => resolved.push(resolve_track(item, tag)),
                Err(_) if is_under_any(&item.abs_path, &offline_prefixes) => {}
                Err(err) => report.failed.push((item.abs_path, err.to_string())),
            }
        }

        // Phase 4: upsert in transactions of 500 rows on the calling thread, then mark vanished files.
        // Each batch atomically invalidates `meta` (`album_art:{id}`) and refreshes `album.year`
        // for every album it touches, so cancelling before Phase 5 never leaves stale covers or years.
        for chunk in resolved.chunks(BATCH_SIZE) {
            if is_cancelled(cancel) {
                cancelled_in_phase4 = true;
                break;
            }
            let mut batch_dirty: HashSet<i64> = HashSet::new();
            let tx = db.conn_mut().transaction()?;
            for track in chunk {
                let album_id = upsert_track(&tx, track, now_ns)?;
                dirty_albums.insert(album_id);
                batch_dirty.insert(album_id);
                if let Some(old_id) = track.old_album_id {
                    dirty_albums.insert(old_id);
                    batch_dirty.insert(old_id);
                }
                if track.is_new {
                    report.added += 1;
                } else {
                    report.updated += 1;
                }
            }
            invalidate_art_and_update_year(&tx, &batch_dirty)?;
            not_grouped(&tx)?;
            tx.commit()?;
            after_write_batch();
            maybe_progress(done, total, &mut last_progress, progress);
        }

        // More is to come: what is there gets its covers and is shown.
        if let Some(e) = early.as_mut().filter(|_| in_parts && !cancelled_in_phase4)
            && !work_items.is_empty()
            && !dirty_albums.is_empty()
        {
            let unread: HashSet<&Path> = work_items.iter().filter_map(|i| i.abs_path.parent()).collect();
            let Some((split, guesses)) = read_split_albums(db, &mut pool, &drives, &unread, cancel)? else {
                report.cancelled = true;
                return Ok(report);
            };
            let tx = db.conn_mut().transaction()?;
            let joined = group::join(&tx, split, &guesses)?;
            invalidate_art_and_update_year(&tx, &joined)?;
            tx.commit()?;
            dirty_albums.extend(joined);
            let covers = run_cover_phase(
                db,
                art,
                &mut pool,
                &drives,
                &dirty_albums,
                &[&offline_prefixes[..], &errored_prefixes[..]].concat(),
                &dir_sidecars,
                cancel,
                done,
                total,
                &mut last_progress,
                progress,
            );
            match covers {
                // Theirs are done, unless a later part has more of their songs.
                Ok(false) => dirty_albums.clear(),
                Ok(true) => {
                    report.cancelled = true;
                    return Ok(report);
                }
                // The last part tries again, and reports it.
                Err(_) => {}
            }
            put_silent_offline(&online_roots, &mut report, &mut offline_prefixes, late);
            work_items.retain(|item| !is_under_any(&item.abs_path, &offline_prefixes));
            (e.show)(db, art);
        }
    }
    vanished.sort_by_key(|v| v.id);

    if !cancelled_in_phase4 {
        for chunk in vanished.chunks(BATCH_SIZE) {
            if is_cancelled(cancel) {
                cancelled_in_phase4 = true;
                break;
            }
            let mut batch_dirty: HashSet<i64> = HashSet::new();
            let tx = db.conn_mut().transaction()?;
            {
                let mut stmt =
                    tx.prepare_cached("UPDATE file SET status = 'missing' WHERE id = ?1")?;
                for vf in chunk {
                    stmt.execute([vf.id])?;
                    report.missing += 1;
                    if let Some(aid) = vf.album_id {
                        dirty_albums.insert(aid);
                        batch_dirty.insert(aid);
                    }
                }
            }
            invalidate_art_and_update_year(&tx, &batch_dirty)?;
            not_grouped(&tx)?;
            tx.commit()?;
            after_write_batch();
            maybe_progress(done, total, &mut last_progress, progress);
        }
    }

    if cancelled_in_phase4 || is_cancelled(cancel) {
        report.cancelled = true;
        return Ok(report);
    }

    // Albums that only their tags take apart, once for a library from before this was done, and
    // then whenever something came or went. See `not_grouped`.
    let grouped: bool =
        db.conn().query_row("SELECT count(*) FROM meta WHERE key = ?1", [group::DONE], |r| r.get(0))?;
    if !grouped {
        let Some((mut split, guesses)) = read_split_albums(db, &mut pool, &drives, &HashSet::new(), cancel)? else {
            report.cancelled = true;
            return Ok(report);
        };
        put_silent_offline(&online_roots, &mut report, &mut offline_prefixes, late);
        // Those in a folder that is not there are for the scan after it is back.
        let found = split.len();
        split.retain(|s| !s.songs().any(|song| is_under_any(song, &offline_prefixes)));
        let is_all = split.len() == found;
        let tx = db.conn_mut().transaction()?;
        let mut joined = group::join(&tx, split, &guesses)?;
        joined.extend(group::part_folders(&tx)?);
        invalidate_art_and_update_year(&tx, &joined)?;
        if is_all {
            tx.execute("INSERT OR IGNORE INTO meta (key, value) VALUES (?1, 1)", [group::DONE])?;
        }
        tx.commit()?;
        dirty_albums.extend(joined);
    }

    once(db, COVERS_LOOKED_AGAIN, "DELETE FROM meta WHERE key GLOB 'album_art:*' AND value GLOB '0|*'")?;

    // Phase 5: cover art resolution & parallel ingestion (after tag commits; no writer lock held).
    // The songs are in the library by now, so a failure is for the report. What has no cover yet
    // is tried again by the next scan.
    let covers = run_cover_phase(
        db,
        art,
        &mut pool,
        &drives,
        &dirty_albums,
        &[&offline_prefixes[..], &errored_prefixes[..]].concat(),
        &dir_sidecars,
        cancel,
        done,
        total,
        &mut last_progress,
        progress,
    );
    put_silent_offline(&online_roots, &mut report, &mut offline_prefixes, late);
    match covers {
        Ok(false) => {}
        Ok(true) => {
            report.cancelled = true;
            return Ok(report);
        }
        Err(ScanError::Db(e)) => report.covers_failed = Some(e.reason()),
        Err(ScanError::Covers(e)) => report.covers_failed = Some(e),
        Err(e) => report.covers_failed = Some(e.to_string()),
    }

    progress(ScanProgress { done: total, total });
    Ok(report)
}

fn put_offline(listed: &Path, path: &Path, report: &mut ScanReport, prefixes: &mut Vec<PathBuf>) {
    report.offline_roots.push(listed.to_path_buf());
    prefixes.push(listed.to_path_buf());
    if path != listed {
        prefixes.push(path.to_path_buf());
    }
}

/// Puts those offline that were given up since they were listed.
fn put_silent_offline(roots: &[Root], report: &mut ScanReport, prefixes: &mut Vec<PathBuf>, late: &mut Lates) {
    for root in roots.iter().filter(|r| r.drive.is_given_up()) {
        if !report.offline_roots.contains(&root.listed) {
            report.unanswered.push(root.listed.clone());
            put_offline(&root.listed, &root.path, report, prefixes);
            late.folders.insert(root.listed.clone(), Late { drive: root.drive.clone(), list: None });
            late.files.extend(root.drive.unanswered().iter().map(|file| (file.clone(), Drive::new())));
        }
    }
}

/// Does `what` in a library where that was not done yet, and writes down in `meta` that it was.
fn once(db: &mut Db, name: &str, what: &str) -> Result<(), ScanError> {
    let done: bool = db.conn().query_row("SELECT count(*) FROM meta WHERE key = ?1", [name], |r| r.get(0))?;
    if !done {
        let tx = db.conn_mut().transaction()?;
        tx.execute(what, [])?;
        tx.execute("INSERT INTO meta (key, value) VALUES (?1, 1)", [name])?;
        tx.commit()?;
    }
    Ok(())
}

/// The albums that only their tags may take apart, and those of their songs whose album artist is
/// a guess. `None` if cancelled.
#[allow(clippy::type_complexity)]
fn read_split_albums(
    db: &Db,
    pool: &mut Option<rayon::ThreadPool>,
    drives: &Drives,
    unread: &HashSet<&Path>,
    cancel: &AtomicBool,
) -> Result<Option<(Vec<Split>, HashSet<PathBuf>)>, ScanError> {
    let split = group::split_albums(db.conn(), unread)?;
    let songs: Vec<PathBuf> = split.iter().flat_map(Split::songs).map(Path::to_path_buf).collect();
    let songs = Arc::new(songs);
    let from = drives.clone();
    let is_guess = move |_: &mut (), song: &PathBuf, _: &AtomicBool| {
        from.open(song).map_err(TagError::from).and_then(|f| read_tags_from(song, f)).is_ok_and(|t| group::is_guess(&t))
    };
    let guesses = each(pool, drives, &songs, is_guess, cancel, &mut |_| {})?;
    Ok(guesses.map(|guesses| {
        let all = songs.iter().zip(guesses).filter(|(_, guess)| *guess == Some(true));
        (split, all.map(|(song, _)| song.clone()).collect())
    }))
}

/// Has `work` done for each of `jobs` by all threads. `heard` is told how many more are done, and
/// now and then that there are none. A drive that is silent for too long is given up: who waits
/// for it is left behind with the threads, and others do the rest, where reading from it fails.
/// `None` if cancelled, and in the place of a job that broke down.
fn each<J, S, R>(
    pool: &mut Option<rayon::ThreadPool>,
    drives: &Drives,
    jobs: &Arc<Vec<J>>,
    work: impl Fn(&mut S, &J, &AtomicBool) -> R + Send + Sync + 'static,
    cancel: &AtomicBool,
    heard: &mut dyn FnMut(usize),
) -> Result<Option<Vec<Option<R>>>, ScanError>
where
    J: Send + Sync + 'static,
    S: Default,
    R: Send + 'static,
{
    let work = Arc::new(work);
    let mut done: Vec<Option<R>> = jobs.iter().map(|_| None).collect();
    let mut open: Vec<usize> = (0..jobs.len()).collect();
    while !open.is_empty() {
        let (tx, rx) = mpsc::channel::<(usize, R)>();
        let at_end = StopAtEnd::default();
        let (stop, jobs, work, todo) = (at_end.0.clone(), jobs.clone(), work.clone(), open.clone());
        get_or_build_pool(pool)?.spawn(move || {
            todo.into_par_iter()
                .map_init(S::default, |state, i| {
                    (!stop.load(Ordering::Relaxed)).then(|| (i, work(state, &jobs[i], &stop)))
                })
                .for_each_with(tx, |tx, one| {
                    if let Some(one) = one {
                        let _ = tx.send(one);
                    }
                });
        });
        let mut left = open.len();
        let ended = loop {
            if is_cancelled(cancel) {
                return Ok(None);
            }
            match rx.recv_timeout(CANCEL_POLL_INTERVAL) {
                Ok((i, one)) => {
                    done[i] = Some(one);
                    heard(1);
                    left -= 1;
                    if left == 0 {
                        break true;
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    heard(0);
                    if drives.give_up_silent() {
                        *pool = None;
                        break false;
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break true,
            }
        };
        if ended {
            break;
        }
        open.retain(|&i| done[i].is_none());
    }
    Ok(Some(done))
}

/// Where to cut `items`, which are in the order of their paths, after at least
/// `least` of them, so that the songs of a folder that stand together stay so.
fn end_of_folder(items: &[WorkItem], least: usize) -> usize {
    let folder = |i: usize| items[i].abs_path.parent();
    (least.max(1)..items.len()).find(|&i| folder(i) != folder(i - 1)).unwrap_or(items.len())
}

#[inline]
fn is_cancelled(cancel: &AtomicBool) -> bool {
    cancel.load(Ordering::Relaxed)
}

/// The albums are to be grouped again: by this scan, or by the next one if this
/// one does not get to it.
fn not_grouped(tx: &Transaction<'_>) -> Result<(), rusqlite::Error> {
    tx.execute("DELETE FROM meta WHERE key = ?1", [group::DONE]).map(|_| ())
}

/// Deletes persisted `album_art:{id}` metadata and recomputes `album.year`
/// inside the same transaction as the track/file batch that modified those albums.
fn invalidate_art_and_update_year(
    tx: &Transaction<'_>,
    batch_dirty: &HashSet<i64>,
) -> Result<(), rusqlite::Error> {
    if batch_dirty.is_empty() {
        return Ok(());
    }
    let mut sorted: Vec<i64> = batch_dirty.iter().copied().collect();
    sorted.sort_unstable();
    let mut del_art = tx.prepare_cached("DELETE FROM meta WHERE key = ?1")?;
    let mut upd_year = tx.prepare_cached(
        "UPDATE album
         SET year = (
             SELECT MIN(t.year)
             FROM track t
             JOIN file f ON f.id = t.file_id
             WHERE t.album_id = album.id
               AND f.status = 'present'
               AND t.year IS NOT NULL
         )
         WHERE id = ?1",
    )?;
    for album_id in sorted {
        let meta_key = format!("album_art:{album_id}");
        del_art.execute([&meta_key])?;
        upd_year.execute([album_id])?;
    }
    Ok(())
}

fn get_or_build_pool(pool: &mut Option<rayon::ThreadPool>) -> Result<&rayon::ThreadPool, ScanError> {
    if pool.is_none() {
        *pool = Some(build_pool(threads())?);
    }
    Ok(pool.as_ref().unwrap())
}

/// As many threads as the computer runs at once, up to a limit.
fn threads() -> usize {
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).clamp(1, MAX_THREADS)
}

fn build_pool(threads: usize) -> Result<rayon::ThreadPool, ScanError> {
    rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        // Nobody waits for the threads. What one of them leaves undone is missed.
        .panic_handler(|_| {})
        .build()
        .map_err(|e| ScanError::Pool(e.to_string()))
}

fn lookup_existing<'a>(
    existing: &'a HashMap<String, ExistingFile>,
    path: &Path,
) -> Option<&'a ExistingFile> {
    if let Some(s) = path.to_str() {
        existing.get(s)
    } else {
        let cow = path.to_string_lossy();
        existing.get(cow.as_ref())
    }
}

pub(crate) fn absolutize(path: &Path) -> Result<PathBuf, std::io::Error> {
    if path.is_absolute() {
        Ok(path.to_path_buf())
    } else {
        std::path::absolute(path)
    }
}

/// Whether `path` is below `root` and it, or a folder on the way there, has a name that starts
/// with a dot: the trash of a drive, old versions that a sync keeps, what a Mac leaves behind.
/// What such a root itself is called says nothing.
pub(crate) fn is_hidden(path: &Path, root: &Path) -> bool {
    path.strip_prefix(root)
        .is_ok_and(|below| below.iter().any(|name| name.as_encoded_bytes().starts_with(b".")))
}

/// Whether `path` is named like a song that Phlow can play. Not `.opus`: there is no decoder.
pub(crate) fn is_audio_extension(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        e.eq_ignore_ascii_case("mp3")
            || e.eq_ignore_ascii_case("flac")
            || e.eq_ignore_ascii_case("ogg")
            || e.eq_ignore_ascii_case("m4a")
            || e.eq_ignore_ascii_case("wav")
    })
}

/// Priority rank matching `art::folder_cover`: stems `cover`, `folder`, `front`,
/// `album` (in order) × extensions `jpg`, `jpeg`, `png`, `webp` (in order),
/// case-insensitive. Lower rank wins.
pub(crate) fn sidecar_priority(file_name: &str) -> Option<u8> {
    let dot = file_name.rfind('.')?;
    let stem = &file_name[..dot];
    let ext = &file_name[dot + 1..];
    let stem_rank: u8 = if stem.eq_ignore_ascii_case("cover") {
        0
    } else if stem.eq_ignore_ascii_case("folder") {
        1
    } else if stem.eq_ignore_ascii_case("front") {
        2
    } else if stem.eq_ignore_ascii_case("album") {
        3
    } else {
        return None;
    };
    let ext_rank: u8 = if ext.eq_ignore_ascii_case("jpg") {
        0
    } else if ext.eq_ignore_ascii_case("jpeg") {
        1
    } else if ext.eq_ignore_ascii_case("png") {
        2
    } else if ext.eq_ignore_ascii_case("webp") {
        3
    } else {
        return None;
    };
    Some(stem_rank * 4 + ext_rank)
}

fn is_under_any(path: &Path, prefixes: &[PathBuf]) -> bool {
    prefixes.iter().any(|p| path.starts_with(p))
}

#[cfg(unix)]
fn file_stat(meta: &std::fs::Metadata) -> FileStat {
    use std::os::unix::fs::MetadataExt;
    let mtime_ns = meta
        .mtime()
        .saturating_mul(1_000_000_000)
        .saturating_add(meta.mtime_nsec());
    FileStat {
        size: meta.len() as i64,
        mtime_ns,
        dev: meta.dev() as i64,
        inode: meta.ino() as i64,
    }
}

#[cfg(not(unix))]
fn file_stat(meta: &std::fs::Metadata) -> FileStat {
    let mtime_ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as i64)
        .unwrap_or(0);
    FileStat {
        size: meta.len() as i64,
        mtime_ns,
        dev: 0,
        inode: 0,
    }
}

fn now_epoch_ns() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as i64
}

fn maybe_progress(
    done: usize,
    total: usize,
    last_progress: &mut Instant,
    progress: &mut dyn FnMut(ScanProgress),
) {
    if last_progress.elapsed() >= PROGRESS_INTERVAL {
        progress(ScanProgress { done, total });
        *last_progress = Instant::now();
    }
}

fn load_existing_files(db: &Db) -> Result<HashMap<String, ExistingFile>, ScanError> {
    let mut stmt = db.conn().prepare(
        "SELECT f.id, f.path, f.size, f.mtime_ns, f.dev, f.inode, f.status = 'present', t.album_id,
                COALESCE(t.format, '') = 'opus'
         FROM file f
         LEFT JOIN track t ON t.file_id = f.id",
    )?;
    let mut map = HashMap::new();
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(1)?,
            ExistingFile {
                id: r.get(0)?,
                stat: FileStat {
                    size: r.get(2)?,
                    mtime_ns: r.get(3)?,
                    dev: r.get(4)?,
                    inode: r.get(5)?,
                },
                present: r.get::<_, bool>(6)?,
                album_id: r.get(7)?,
                opus: r.get(8)?,
            },
        ))
    })?;
    for row in rows {
        let (path, ex) = row?;
        map.insert(path, ex);
    }
    Ok(map)
}

#[allow(clippy::too_many_arguments)]
fn read_tags_parallel(
    pool: &mut Option<rayon::ThreadPool>,
    drives: &Drives,
    work_items: &[WorkItem],
    cancel: &AtomicBool,
    done: &mut usize,
    total: usize,
    last_progress: &mut Instant,
    progress: &mut dyn FnMut(ScanProgress),
) -> Result<Option<Vec<Result<TagRecord, TagError>>>, ScanError> {
    let paths: Arc<Vec<PathBuf>> = Arc::new(work_items.iter().map(|item| item.abs_path.clone()).collect());
    let from = drives.clone();
    let read = move |_: &mut (), path: &PathBuf, _: &AtomicBool| read_tags_from(path, from.open(path)?);
    let tags = each(pool, drives, &paths, read, cancel, &mut |more| {
        *done += more;
        maybe_progress(*done, total, last_progress, progress);
    })?;
    let early = || Err(TagError::Io(std::io::Error::other("tag reader worker exited early")));
    Ok(tags.map(|tags| tags.into_iter().map(|tag| tag.unwrap_or_else(early)).collect()))
}

fn non_empty_opt(s: Option<&str>) -> Option<String> {
    s.map(str::trim)
        .filter(|v| !v.is_empty())
        .map(ToOwned::to_owned)
}

fn resolve_track(item: WorkItem, tag: TagRecord) -> ResolvedTrack {
    // Album artist
    let aa_name = album_artist(&tag);
    let aa_key = album_artist_key(&tag);
    let aa_sort = sort_name(&tag);
    let aa_mbid = if non_empty_opt(tag.album_artist.as_deref()).is_some() {
        non_empty_opt(id_of_first(&tag.album_artist_mbids, 1))
    } else if tag.compilation {
        None
    } else if tag.artists.iter().any(|a| !a.trim().is_empty()) {
        non_empty_opt(id_of_first(&tag.artist_mbids, tag.artists.len()))
    } else {
        None
    };

    // Album identity uses root-relative path so Folder keys survive a root move.
    let alb_key = album_key(&tag, &item.rel_path).as_db_key();
    let alb_title = display_album(&tag, &item.abs_path);
    let alb_mbid = non_empty_opt(tag.mb_release_id.as_deref());

    // Track artists (role = 'artist')
    let mut track_artists: Vec<ArtistSpec> = Vec::new();
    let clean_artists: Vec<&str> = tag
        .artists
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    if clean_artists.is_empty() {
        let fallback_name = non_empty_opt(tag.album_artist.as_deref())
            .unwrap_or_else(|| UNKNOWN_ARTIST.to_string());
        let fallback_mbid = if tag.album_artist.as_deref().is_some_and(|s| !s.trim().is_empty()) {
            non_empty_opt(id_of_first(&tag.album_artist_mbids, 1))
        } else {
            None
        };
        let key = artist_key(&fallback_name, fallback_mbid.as_deref());
        track_artists.push(ArtistSpec {
            key,
            sort_name: fallback_name.clone(),
            name: fallback_name,
            mbid: fallback_mbid,
        });
    } else {
        let ids = id_of_first(&tag.artist_mbids, clean_artists.len()).map_or(&[][..], |_| &tag.artist_mbids);
        for (idx, name) in clean_artists.iter().enumerate() {
            let mbid = non_empty_opt(ids.get(idx).map(String::as_str));
            let key = artist_key(name, mbid.as_deref());
            track_artists.push(ArtistSpec {
                key,
                name: (*name).to_string(),
                sort_name: (*name).to_string(),
                mbid,
            });
        }
    }

    let track_artist_display = track_artists
        .iter()
        .map(|a| a.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");

    // Composers (role = 'composer')
    let mut composers: Vec<ArtistSpec> = Vec::new();
    if let Some(comp) = non_empty_opt(tag.composer.as_deref()) {
        for part in comp.split("; ").map(str::trim).filter(|s| !s.is_empty()) {
            composers.push(ArtistSpec {
                key: artist_key(part, None),
                name: part.to_string(),
                sort_name: part.to_string(),
                mbid: None,
            });
        }
    }

    let title = display_title(&tag, &item.abs_path);

    ResolvedTrack {
        abs_path_str: item.abs_path_str,
        stat: item.stat,
        is_new: item.is_new,
        old_album_id: item.old_album_id,
        album_artist: ArtistSpec {
            key: aa_key,
            name: aa_name,
            sort_name: aa_sort,
            mbid: aa_mbid,
        },
        album_key: alb_key,
        album_title: alb_title,
        album_mbid: alb_mbid,
        track_artists,
        track_artist_display,
        composers,
        title,
        track_no: tag.track_no.map(i64::from),
        disc_no: tag.disc_no.map(i64::from),
        year: tag.year.map(i64::from),
        original_year: tag.original_year.map(i64::from),
        genre: tag.genre,
        composer: tag.composer,
        mb_recording_id: tag.mb_recording_id,
        mb_release_track_id: tag.mb_release_track_id,
        rg_track_gain: tag.rg_track_gain.map(f64::from),
        rg_track_peak: tag.rg_track_peak.map(f64::from),
        rg_album_gain: tag.rg_album_gain.map(f64::from),
        rg_album_peak: tag.rg_album_peak.map(f64::from),
        duration_ms: i64::try_from(tag.duration_ms).unwrap_or(i64::MAX),
        sample_rate: i64::from(tag.sample_rate),
        bitrate_kbps: i64::from(tag.bitrate_kbps),
        format: tag.format.as_str(),
    }
}

fn upsert_artist(
    tx: &Transaction<'_>,
    spec: &ArtistSpec,
    is_album_artist: bool,
) -> Result<i64, rusqlite::Error> {
    if is_album_artist {
        let mut stmt = tx.prepare_cached(
            "INSERT INTO artist (key, name, sort_name, mbid)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(key) DO UPDATE SET
                 name = excluded.name,
                 sort_name = excluded.sort_name,
                 mbid = COALESCE(excluded.mbid, artist.mbid)
             RETURNING id",
        )?;
        stmt.query_row(
            params![spec.key, spec.name, spec.sort_name, spec.mbid],
            |r| r.get(0),
        )
    } else {
        let mut stmt = tx.prepare_cached(
            "INSERT INTO artist (key, name, sort_name, mbid)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(key) DO UPDATE SET
                 mbid = COALESCE(excluded.mbid, artist.mbid)
             RETURNING id",
        )?;
        stmt.query_row(
            params![spec.key, spec.name, spec.sort_name, spec.mbid],
            |r| r.get(0),
        )
    }
}

fn upsert_track(
    tx: &Transaction<'_>,
    t: &ResolvedTrack,
    now_ns: i64,
) -> Result<i64, rusqlite::Error> {
    let album_artist_id = upsert_artist(tx, &t.album_artist, true)?;

    let album_id: i64 = {
        let mut stmt = tx.prepare_cached(
            "INSERT INTO album (key, title, artist_id, year, mbid)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(key) DO UPDATE SET
                 title = excluded.title,
                 artist_id = excluded.artist_id,
                 mbid = COALESCE(excluded.mbid, album.mbid)
             RETURNING id",
        )?;
        stmt.query_row(
            params![t.album_key, t.album_title, album_artist_id, t.year, t.album_mbid],
            |r| r.get(0),
        )?
    };

    {
        let mut del = tx.prepare_cached("DELETE FROM album_artist WHERE album_id = ?1")?;
        del.execute([album_id])?;
        let mut ins = tx.prepare_cached(
            "INSERT OR IGNORE INTO album_artist (album_id, artist_id, position)
             VALUES (?1, ?2, 0)",
        )?;
        ins.execute(params![album_id, album_artist_id])?;
    }

    let mut track_artist_ids: Vec<i64> = Vec::with_capacity(t.track_artists.len());
    for a in &t.track_artists {
        let id = if a.key == t.album_artist.key {
            album_artist_id
        } else {
            upsert_artist(tx, a, false)?
        };
        track_artist_ids.push(id);
    }
    let primary_artist_id = track_artist_ids[0];

    let mut composer_ids: Vec<i64> = Vec::with_capacity(t.composers.len());
    for c in &t.composers {
        let id = if c.key == t.album_artist.key {
            album_artist_id
        } else {
            upsert_artist(tx, c, false)?
        };
        composer_ids.push(id);
    }

    let file_id: i64 = {
        let mut stmt = tx.prepare_cached(
            "INSERT INTO file (path, size, mtime_ns, dev, inode, status)
             VALUES (?1, ?2, ?3, ?4, ?5, 'present')
             ON CONFLICT(path) DO UPDATE SET
                 size = excluded.size,
                 mtime_ns = excluded.mtime_ns,
                 dev = excluded.dev,
                 inode = excluded.inode,
                 status = 'present'
             RETURNING id",
        )?;
        stmt.query_row(
            params![
                t.abs_path_str,
                t.stat.size,
                t.stat.mtime_ns,
                t.stat.dev,
                t.stat.inode
            ],
            |r| r.get(0),
        )?
    };

    let track_id: i64 = {
        let mut stmt = tx.prepare_cached(
            "INSERT INTO track (
                 file_id, title, artist, album_id, artist_id,
                 track_no, disc_no, year, original_year, genre, composer,
                 mb_recording_id, mb_release_track_id,
                 rg_track_gain, rg_track_peak, rg_album_gain, rg_album_peak,
                 duration_ms, sample_rate, bitrate_kbps, format, added_ns
             ) VALUES (
                 ?1, ?2, ?3, ?4, ?5,
                 ?6, ?7, ?8, ?9, ?10, ?11,
                 ?12, ?13,
                 ?14, ?15, ?16, ?17,
                 ?18, ?19, ?20, ?21, ?22
             )
             ON CONFLICT(file_id) DO UPDATE SET
                 title = excluded.title,
                 artist = excluded.artist,
                 album_id = excluded.album_id,
                 artist_id = excluded.artist_id,
                 track_no = excluded.track_no,
                 disc_no = excluded.disc_no,
                 year = excluded.year,
                 original_year = excluded.original_year,
                 genre = excluded.genre,
                 composer = excluded.composer,
                 mb_recording_id = excluded.mb_recording_id,
                 mb_release_track_id = excluded.mb_release_track_id,
                 rg_track_gain = excluded.rg_track_gain,
                 rg_track_peak = excluded.rg_track_peak,
                 rg_album_gain = excluded.rg_album_gain,
                 rg_album_peak = excluded.rg_album_peak,
                 duration_ms = excluded.duration_ms,
                 sample_rate = excluded.sample_rate,
                 bitrate_kbps = excluded.bitrate_kbps,
                 format = excluded.format
             RETURNING id",
        )?;
        stmt.query_row(
            params![
                file_id,
                t.title,
                t.track_artist_display,
                album_id,
                primary_artist_id,
                t.track_no,
                t.disc_no,
                t.year,
                t.original_year,
                t.genre,
                t.composer,
                t.mb_recording_id,
                t.mb_release_track_id,
                t.rg_track_gain,
                t.rg_track_peak,
                t.rg_album_gain,
                t.rg_album_peak,
                t.duration_ms,
                t.sample_rate,
                t.bitrate_kbps,
                t.format,
                now_ns,
            ],
            |r| r.get(0),
        )?
    };

    {
        let mut del = tx.prepare_cached("DELETE FROM track_artist WHERE track_id = ?1")?;
        del.execute([track_id])?;
        let mut ins = tx.prepare_cached(
            "INSERT OR IGNORE INTO track_artist (track_id, artist_id, role, position)
             VALUES (?1, ?2, ?3, ?4)",
        )?;
        for (pos, aid) in track_artist_ids.into_iter().enumerate() {
            ins.execute(params![track_id, aid, "artist", pos as i64])?;
        }
        for (pos, cid) in composer_ids.into_iter().enumerate() {
            ins.execute(params![track_id, cid, "composer", pos as i64])?;
        }
    }

    Ok(album_id)
}

#[allow(clippy::too_many_arguments)]
fn run_cover_phase(
    db: &mut Db,
    art: &ArtStore,
    pool: &mut Option<rayon::ThreadPool>,
    drives: &Drives,
    dirty_albums: &HashSet<i64>,
    protected_prefixes: &[PathBuf],
    dir_sidecars: &HashMap<PathBuf, SidecarCandidate>,
    cancel: &AtomicBool,
    done: usize,
    total: usize,
    last_progress: &mut Instant,
    progress: &mut dyn FnMut(ScanProgress),
) -> Result<bool, ScanError> {
    if is_cancelled(cancel) {
        return Ok(true);
    }
    let albums = load_albums_for_art(db)?;
    let stored_art_meta = load_album_art_meta(db)?;

    let mut jobs: Vec<AlbumArtJob> = Vec::new();
    for album in albums {
        if is_cancelled(cancel) {
            return Ok(true);
        }
        // Leave albums belonging to offline roots or errored subtrees untouched.
        if !protected_prefixes.is_empty()
            && album
                .track_paths
                .iter()
                .any(|p| is_under_any(p, protected_prefixes))
        {
            continue;
        }

        let (sidecar_paths, sidecar_sig) = find_album_sidecars(&album.track_paths, dir_sidecars);
        let stored = stored_art_meta.get(&album.album_id);
        let needs_recompute = dirty_albums.contains(&album.album_id)
            || match stored {
                None => true,
                Some((had_cover, prev_sig)) => {
                    *prev_sig != sidecar_sig || (!album.has_cover && *had_cover)
                }
            };

        if needs_recompute {
            jobs.push(AlbumArtJob {
                album_id: album.album_id,
                track_paths: album.track_paths,
                sidecar_paths,
                sidecar_sig,
            });
        }
    }

    if jobs.is_empty() {
        return Ok(false);
    }

    // Resolve and ingest album covers in parallel (no DB write lock held).
    // Workers deduplicate identical cover images by CoverKey via CoverDedup,
    // each worker lazily opening its own ArtStore.
    // A cover at full size can take tens of megabytes while it is read, so few are at a time.
    let mut few;
    let pool = if threads() > COVER_THREADS && jobs.len() > COVER_THREADS {
        few = Some(build_pool(COVER_THREADS)?);
        &mut few
    } else {
        pool
    };
    let jobs = Arc::new(jobs);
    let Some(resolved_covers) = resolve_and_ingest_parallel(
        pool,
        drives,
        art.dir(),
        &jobs,
        cancel,
        done,
        total,
        last_progress,
        progress,
    )?
    else {
        return Ok(true);
    };

    // Sole writer commits album.cover_key and sidecar metadata.
    // Where a file could not be read the album keeps what it has, and the next scan looks again.
    let updates: Vec<(i64, &str, Option<CoverKey>)> = jobs
        .iter()
        .zip(resolved_covers)
        .filter_map(|(job, found)| {
            let key = match found {
                Found::Cover(key) => Some(key),
                Found::Nothing => None,
                Found::Unread => return None,
            };
            Some((job.album_id, job.sidecar_sig.as_str(), key))
        })
        .collect();

    for chunk in updates.chunks(BATCH_SIZE) {
        if is_cancelled(cancel) {
            return Ok(true);
        }
        let tx = db.conn_mut().transaction()?;
        {
            let mut upd = tx.prepare_cached("UPDATE album SET cover_key = ?1 WHERE id = ?2")?;
            let mut meta = tx.prepare_cached(
                "INSERT INTO meta (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            )?;
            for (album_id, sidecar_sig, final_key) in chunk {
                let blob = final_key.map(|k| k.0.to_be_bytes().to_vec());
                upd.execute(params![blob, album_id])?;
                let meta_key = format!("album_art:{album_id}");
                let meta_val =
                    format!("{}|{sidecar_sig}", if final_key.is_some() { 1 } else { 0 });
                meta.execute(params![meta_key, meta_val])?;
            }
        }
        tx.commit()?;
        maybe_progress(done, total, last_progress, progress);
    }

    Ok(false)
}

fn load_albums_for_art(db: &Db) -> Result<Vec<AlbumArtRow>, ScanError> {
    let mut stmt = db.conn().prepare(
        "SELECT a.id, a.cover_key IS NOT NULL, f.path
         FROM album a
         LEFT JOIN track t ON t.album_id = a.id
         LEFT JOIN file f ON f.id = t.file_id AND f.status = 'present'
         ORDER BY a.id ASC, COALESCE(t.disc_no, 0) ASC, COALESCE(t.track_no, 0) ASC, f.path ASC",
    )?;
    let mut out: Vec<AlbumArtRow> = Vec::new();
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, bool>(1)?,
            r.get::<_, Option<String>>(2)?,
        ))
    })?;
    for row in rows {
        let (album_id, has_cover, path_opt) = row?;
        if out.last().is_none_or(|a| a.album_id != album_id) {
            out.push(AlbumArtRow {
                album_id,
                has_cover,
                track_paths: Vec::new(),
            });
        }
        if let Some(p) = path_opt {
            out.last_mut().unwrap().track_paths.push(PathBuf::from(p));
        }
    }
    Ok(out)
}

fn load_album_art_meta(db: &Db) -> Result<HashMap<i64, (bool, String)>, ScanError> {
    let mut stmt = db
        .conn()
        .prepare("SELECT key, value FROM meta WHERE key >= 'album_art:' AND key < 'album_art;'")?;
    let mut map = HashMap::new();
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    for row in rows {
        let (key, val) = row?;
        let Some(id_str) = key.strip_prefix("album_art:") else {
            continue;
        };
        let Ok(album_id) = id_str.parse::<i64>() else {
            continue;
        };
        if let Some((flag, sig)) = val.split_once('|') {
            map.insert(album_id, (flag == "1", sig.to_string()));
        }
    }
    Ok(map)
}

/// Collects candidate folder covers for an album's track directories in stable
/// track order using only the sidecars gathered during Phase 1 (zero `read_dir`).
fn find_album_sidecars(
    track_paths: &[PathBuf],
    dir_sidecars: &HashMap<PathBuf, SidecarCandidate>,
) -> (Vec<PathBuf>, String) {
    let mut seen_dirs: HashSet<&Path> = HashSet::new();
    let mut paths: Vec<PathBuf> = Vec::new();
    let mut sig = String::new();

    for path in track_paths {
        let Some(dir) = path.parent() else {
            continue;
        };
        if !seen_dirs.insert(dir) {
            continue;
        }
        if let Some(cand) = dir_sidecars.get(dir) {
            if !sig.is_empty() {
                sig.push('\n');
            }
            use std::fmt::Write as _;
            let _ = write!(
                &mut sig,
                "{}\t{}\t{}",
                cand.path.to_string_lossy(),
                cand.size,
                cand.mtime_ns
            );
            paths.push(cand.path.clone());
        }
    }

    (paths, sig)
}

/// What came of the search for the cover of an album.
#[derive(Clone, Copy)]
enum Found {
    Cover(CoverKey),
    Nothing,
    /// Nobody knows: a file could not be read. Its drive may be gone.
    Unread,
}

type IngestOutcome = Result<Option<CoverKey>, String>;
type DedupCell = Arc<OnceLock<IngestOutcome>>;

#[derive(Default)]
struct CoverDedup {
    cells: Mutex<HashMap<CoverKey, DedupCell>>,
}

impl CoverDedup {
    fn ingest_or_get(&self, store: &ArtStore, bytes: &[u8]) -> Result<Option<CoverKey>, ScanError> {
        let key = CoverKey(xxh3_128(bytes));
        let cell = {
            let mut guard = self.cells.lock().unwrap();
            guard
                .entry(key)
                .or_insert_with(|| Arc::new(OnceLock::new()))
                .clone()
        };
        let outcome = cell.get_or_init(|| match store.ingest(bytes) {
            Ok(k) => Ok(Some(k)),
            Err(ArtError::Db(e)) => Err(e.reason()),
            // Corrupt/unsupported image bytes are non-fatal so fallback candidates can be tried.
            Err(ArtError::Image(_) | ArtError::Resize(_) | ArtError::Corrupt(_)) => Ok(None),
        });
        match outcome {
            Ok(opt) => Ok(*opt),
            Err(msg) => Err(ScanError::Covers(msg.clone())),
        }
    }
}

fn resolve_and_ingest_album(
    store: &ArtStore,
    dedup: &CoverDedup,
    drives: &Drives,
    job: &AlbumArtJob,
    stop: &AtomicBool,
) -> Result<Found, ScanError> {
    // 1. Try embedded front covers across tracks in stable (disc, track, path) order.
    let embedded = job.track_paths.iter().map(|path| match drives.open(path).map_err(TagError::from).and_then(|f| read_front_cover_from(path, f)) {
        Ok(bytes) => Ok(bytes),
        Err(e) if e.is_of_the_system() => Err(()),
        Err(_) => Ok(None),
    });
    // 2. Folder fallback: try each track directory's candidate cover in order until one ingests.
    let whole = |path: &PathBuf| {
        let mut bytes = Vec::new();
        drives.open(path)?.read_to_end(&mut bytes).map(|_| bytes)
    };
    let beside = job.sidecar_paths.iter().map(|path| whole(path).map(Some).map_err(|_| ()));
    let mut found = Found::Nothing;
    for read in embedded.chain(beside) {
        match read {
            Ok(Some(bytes)) if !bytes.is_empty() => {
                if let Some(key) = dedup.ingest_or_get(store, &bytes)? {
                    return Ok(Found::Cover(key));
                }
            }
            Ok(_) => {}
            Err(()) => found = Found::Unread,
        }
        if is_cancelled(stop) {
            return Ok(Found::Unread);
        }
    }
    Ok(found)
}

#[allow(clippy::too_many_arguments)]
fn resolve_and_ingest_parallel(
    pool: &mut Option<rayon::ThreadPool>,
    drives: &Drives,
    art_dir: &Path,
    jobs: &Arc<Vec<AlbumArtJob>>,
    cancel: &AtomicBool,
    done: usize,
    total: usize,
    last_progress: &mut Instant,
    progress: &mut dyn FnMut(ScanProgress),
) -> Result<Option<Vec<Found>>, ScanError> {
    let (from, art_dir, dedup) = (drives.clone(), art_dir.to_path_buf(), CoverDedup::default());
    let find = move |store: &mut Option<Result<ArtStore, String>>, job: &AlbumArtJob, stop: &AtomicBool| {
        match store.get_or_insert_with(|| ArtStore::open(&art_dir).map_err(|e| e.reason())) {
            Ok(store) => resolve_and_ingest_album(store, &dedup, &from, job, stop),
            Err(e) => Err(ScanError::Covers(e.clone())),
        }
    };
    let found = each(pool, drives, jobs, find, cancel, &mut |_| maybe_progress(done, total, last_progress, progress))?;
    found.map(|all| all.into_iter().map(|one| one.unwrap_or(Ok(Found::Unread))).collect()).transpose()
}
