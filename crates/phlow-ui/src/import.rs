//! What the window says while the library holds no music: the running import,
//! a failed scan, folders that are not there, or folders without music.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use phlow_library::{AlbumId, ScanProgress, ScanReport, Snapshot};

/// The state of the library's scans, folded from its events.
#[derive(Clone, Debug, Default)]
pub struct ImportStatus {
    /// Set while a scan runs.
    progress: Option<ScanProgress>,
    /// The last finished scan.
    report: Option<ScanReport>,
    /// The last library error, kept until the next scan makes progress.
    error: Option<String>,
}

/// What to show in place of music.
#[derive(Clone, Debug, PartialEq)]
pub enum ImportView<'a> {
    /// Nothing is known yet.
    Waiting,
    /// The scan is walking the folders and has no total yet.
    Walking,
    /// The scan is reading `total` files.
    Reading { done: usize, total: usize },
    Failed(&'a str),
    /// These folders are not there (an unplugged drive, a wrong path).
    Offline(&'a [PathBuf]),
    /// The folders were scanned and hold no music.
    Empty,
}

impl ImportStatus {
    pub fn progress(&mut self, p: ScanProgress) {
        self.progress = Some(p);
        self.error = None;
    }

    /// The scan ended. An error from the same scan stays: the library could
    /// not turn the scan into a library, whatever the report counts.
    pub fn finished(&mut self, r: ScanReport) {
        self.progress = None;
        self.report = Some(r);
    }

    /// A library error. A failed scan ends with one and no report.
    pub fn failed(&mut self, message: &str) {
        self.progress = None;
        self.error = Some(message.to_owned());
    }

    /// Whether the last scan has ended, well or badly.
    pub fn settled(&self) -> bool {
        self.progress.is_none() && (self.report.is_some() || self.error.is_some())
    }

    /// The scan that runs.
    pub fn running(&self) -> Option<ScanProgress> {
        self.progress
    }

    /// What came of the last one.
    pub fn report(&self) -> Option<&ScanReport> {
        self.report.as_ref()
    }

    /// The folders that were not there when it looked.
    pub fn offline(&self) -> &[PathBuf] {
        self.report.as_ref().map_or(&[], |r| &r.offline_roots)
    }

    pub fn view(&self) -> ImportView<'_> {
        if let Some(p) = &self.progress {
            return match p.total {
                0 => ImportView::Walking,
                total => ImportView::Reading { done: p.done.min(total), total },
            };
        }
        if let Some(e) = &self.error {
            return ImportView::Failed(e);
        }
        match &self.report {
            Some(r) if r.cancelled => ImportView::Waiting,
            Some(r) if !r.offline_roots.is_empty() => ImportView::Offline(&r.offline_roots),
            Some(_) => ImportView::Empty,
            None => ImportView::Waiting,
        }
    }

    /// The message for the current view, if it is one that needs words.
    pub fn message(&self, roots: &[PathBuf]) -> Option<String> {
        match self.view() {
            ImportView::Waiting | ImportView::Walking | ImportView::Reading { .. } => None,
            ImportView::Failed(e) => Some(format!("Phlow could not read the music library.\n{e}")),
            ImportView::Offline(dirs) => {
                let names: Vec<String> = dirs.iter().map(|p| tilde(p)).collect();
                let (subject, them) = match names.split_last() {
                    Some((last, rest)) if !rest.is_empty() => (format!("{} and {last} are", rest.join(", ")), "them"),
                    _ => (format!("{} is", names.concat()), "it"),
                };
                Some(format!(
                    "{subject} unavailable.\nReconnect {them}, or change the folders in Settings."
                ))
            }
            ImportView::Empty => {
                let dirs = roots.iter().map(|p| tilde(p)).collect::<Vec<_>>().join(", ");
                Some(format!("No music found in {dirs}.\nAdd folders in Settings."))
            }
        }
    }
}

/// What a scan came to, in a few words.
pub fn outcome(r: &ScanReport) -> String {
    let counts = [(r.added, "new"), (r.updated, "changed"), (r.missing, "gone"), (r.failed.len(), "not readable")];
    let said: Vec<_> = counts.iter().filter(|(n, _)| *n > 0).map(|(n, what)| format!("{n} {what}")).collect();
    if said.is_empty() { "Nothing new".into() } else { said.join(", ") }
}

/// Shows `~` for the home directory, as people write it in the config.
pub(crate) fn tilde(path: &Path) -> String {
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from)
        && let Ok(rest) = path.strip_prefix(&home)
    {
        return if rest.as_os_str().is_empty() { "~".into() } else { format!("~/{}", rest.display()) };
    }
    path.display().to_string()
}

/// Width of the indeterminate bar's moving part, as a fraction of the track.
const SWEEP_WIDTH: f32 = 0.3;
/// One pass of the indeterminate bar, in seconds.
const SWEEP_SECS: f32 = 1.6;

/// The moving part of the indeterminate bar `secs` into the scan, as (start,
/// width) fractions of the track. It enters at the left and leaves at the right.
pub fn sweep(secs: f32) -> (f32, f32) {
    let t = (secs / SWEEP_SECS).rem_euclid(1.0);
    let eased = t * t * (3.0 - 2.0 * t);
    let start = eased * (1.0 + SWEEP_WIDTH) - SWEEP_WIDTH;
    let (x0, x1) = (start.max(0.0), (start + SWEEP_WIDTH).min(1.0));
    (x0, (x1 - x0).max(0.0))
}

/// The moving part at rest, for reduced motion.
pub fn still_sweep() -> (f32, f32) {
    ((1.0 - SWEEP_WIDTH) / 2.0, SWEEP_WIDTH)
}

// ------------------------------------------------------------------- feedback
//
// The import experiment: what a scan is doing is said also while there is music,
// and what cannot play is known record by record.

/// How long a scan of a library that is there goes on before it is mentioned.
/// Most end sooner, at every start and after every change of a file.
const PATIENCE: Duration = Duration::from_millis(1200);
/// How long the result of a scan is said.
const RESULT_FOR: Duration = Duration::from_secs(7);
/// How long songs are mentioned that could not be read, if nothing else is new.
const UNREAD_FOR: Duration = Duration::from_secs(14);

/// Why songs could not be read, as far as it tells what to do about them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Cause {
    NotAllowed,
    Drive,
    Gone,
    Kind,
    Unclear,
}

impl Cause {
    const ALL: [Self; 5] = [Self::NotAllowed, Self::Drive, Self::Gone, Self::Kind, Self::Unclear];

    /// From the scanner's words about one file.
    pub fn of(message: &str) -> Self {
        let m = message.to_lowercase();
        let any = |words: &[&str]| words.iter().any(|w| m.contains(w));
        match () {
            _ if any(&["permission denied", "operation not permitted"]) => Self::NotAllowed,
            _ if any(&["no such file"]) => Self::Gone,
            _ if any(&["cannot play", "no format could be determined"]) => Self::Kind,
            _ if any(&["os error"]) => Self::Drive,
            _ => Self::Unclear,
        }
    }

    /// What is wrong, and what helps.
    pub fn words(self) -> (&'static str, &'static str) {
        match self {
            Self::NotAllowed => ("Phlow may not open these", "Allow your user to read them, then look again."),
            Self::Drive => ("The drive did not give these up", "Check the drive and its connection, then look again."),
            Self::Gone => ("These went away during the scan", "Look again once they are back."),
            Self::Kind => ("Phlow cannot play this kind yet", "They stay as they are. An MP3 or FLAC of the same song plays."),
            Self::Unclear => ("Phlow could not make sense of these", "They may be damaged or cut off. A fresh copy usually helps."),
        }
    }
}

/// The files that one cause kept out of the library, in the order of the scan.
#[derive(Clone, Debug, PartialEq)]
pub struct Trouble {
    pub cause: Cause,
    pub files: Vec<PathBuf>,
}

/// The files that a scan could not read, by what can be done about them.
pub fn troubles(failed: &[(PathBuf, String)]) -> Vec<Trouble> {
    let of = |cause| {
        let files: Vec<PathBuf> = failed.iter().filter(|(_, why)| Cause::of(why) == cause).map(|(p, _)| p.clone()).collect();
        (!files.is_empty()).then_some(Trouble { cause, files })
    };
    Cause::ALL.into_iter().filter_map(of).collect()
}

/// The records of which no song is there now, because their folders are not.
pub fn away(s: &Snapshot, roots: &[PathBuf], offline: &[PathBuf]) -> HashSet<AlbumId> {
    if offline.is_empty() {
        return HashSet::new();
    }
    // A music folder may be inside another one, which can be there without it.
    let gone = |path: &Path| {
        let nearest = roots.iter().chain(offline).filter(|r| path.starts_with(r)).max_by_key(|r| r.as_os_str().len());
        nearest.is_some_and(|r| offline.contains(r))
    };
    let all_gone = |tracks: &[u32]| !tracks.is_empty() && tracks.iter().all(|&t| gone(&s.tracks[t as usize].path));
    s.albums.iter().filter(|a| all_gone(&a.tracks)).map(|a| a.id).collect()
}

/// What the one line about the library says.
#[derive(Clone, Debug, PartialEq)]
pub enum Note {
    /// The folders are being walked, and so many songs were seen.
    Looking { found: usize },
    /// `ready` is how many records can play already, during a first import.
    Reading { done: usize, total: usize, ready: Option<usize> },
    /// Everything is read, and is being put in its place.
    Sorting { total: usize },
    Failed,
    /// These folders are not there, and so many records with them. `again` if
    /// somebody has just asked to look for them.
    Away { folders: Vec<PathBuf>, records: usize, again: bool },
    /// So many songs could not be read.
    Unread { songs: usize, records: Option<usize> },
    Result { added: usize, updated: usize, missing: usize, records: Option<usize> },
}

/// What a button beside those words does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    LookAgain,
    SeeUnread,
}

impl Ask {
    pub fn words(self) -> &'static str {
        match self {
            Ask::LookAgain => "Look again",
            Ask::SeeUnread => "See which",
        }
    }
}

impl Note {
    /// The words, and shorter ones for a narrow window.
    pub fn words(&self) -> (String, String) {
        let both = |s: String| (s.clone(), s);
        match self {
            Note::Looking { found: 0 } => both("Looking for music".into()),
            Note::Looking { found } => both(format!("Looking for music, {} so far", count(*found, "song"))),
            Note::Reading { done, total, ready } => {
                let read = format!("{} of {} read", number(*done), count(*total, "song"));
                match ready {
                    Some(n) if *n > 0 => (format!("{} ready to play, {read}", count(*n, "record")), read),
                    _ => both(read),
                }
            }
            Note::Sorting { total } => (format!("{} read, adding covers", count(*total, "song")), "Adding covers".into()),
            Note::Failed => both("The library could not be updated".into()),
            Note::Away { folders, records, again } => {
                let still = if *again { "still " } else { "" };
                let is = if folders.len() == 1 { "is" } else { "are" };
                let gone = format!("{} {is} {still}not available", names(folders));
                match records {
                    0 => both(gone),
                    n => (format!("{gone}, so {} {} in ink", count(*n, "record"), if *n == 1 { "waits" } else { "wait" }), gone),
                }
            }
            Note::Unread { songs, records } => {
                let unread = format!("{} could not be read", count(*songs, "song"));
                match records {
                    Some(n) if *n > 0 => (format!("{} ready, {unread}", count(*n, "record")), unread),
                    _ => both(unread),
                }
            }
            Note::Result { records: Some(n), .. } => both(format!("{} ready to play", count(*n, "record"))),
            Note::Result { added, updated, missing, .. } => {
                let parts = [(added, "added"), (updated, "updated"), (missing, "gone")];
                let mut parts = parts.iter().filter(|(n, _)| **n > 0);
                let first = parts.next().map_or(String::new(), |(n, what)| format!("{} {what}", count(**n, "song")));
                both(parts.fold(first, |all, (n, what)| format!("{all}, {} {what}", number(**n))))
            }
        }
    }

    /// How much is done, while something is.
    pub fn done(&self) -> Option<f32> {
        match self {
            Note::Looking { .. } => Some(0.0),
            Note::Reading { done, total, .. } => Some(*done as f32 / (*total).max(1) as f32),
            Note::Sorting { .. } => Some(1.0),
            _ => None,
        }
    }

    pub fn ask(&self) -> Option<Ask> {
        match self {
            Note::Failed | Note::Away { .. } => Some(Ask::LookAgain),
            Note::Unread { .. } => Some(Ask::SeeUnread),
            _ => None,
        }
    }

    /// Whether it stays until it is put away.
    pub fn stays(&self) -> bool {
        self.ask().is_some()
    }
}

/// What stands in the middle of the window while there is no music.
#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub title: String,
    pub lines: Vec<String>,
    /// How much of the blank record has its colour.
    pub done: f32,
    /// Whether a scan is running.
    pub busy: bool,
    pub ask: Option<Ask>,
}

/// The scans of this run, with their times.
#[derive(Debug, Default)]
pub struct Feedback {
    running: Option<(Instant, ScanProgress)>,
    /// The library had no music when the running scan, or the last one, began.
    first: bool,
    /// Somebody asked for the running scan, or the last one, or for the next.
    asked: bool,
    asks: bool,
    ended: Option<Instant>,
    report: Option<ScanReport>,
    troubles: Arc<[Trouble]>,
    error: Option<String>,
    /// The note that was put away, which counts as long as it is the same.
    put_away: Option<Note>,
}

impl Feedback {
    /// `empty` is whether there is no music yet.
    pub fn progress(&mut self, p: ScanProgress, empty: bool, now: Instant) {
        if self.running.is_none() {
            self.first = empty;
            self.asked = std::mem::take(&mut self.asks);
        }
        let since = self.running.map_or(now, |(since, _)| since);
        self.running = Some((since, p));
        self.error = None;
    }

    pub fn finished(&mut self, r: &ScanReport, now: Instant) {
        self.running = None;
        self.ended = Some(now);
        self.troubles = troubles(&r.failed).into();
        self.report = Some(r.clone());
    }

    pub fn failed(&mut self, message: &str, now: Instant) {
        self.running = None;
        self.ended = Some(now);
        self.error = Some(message.to_owned());
        // It is another one than what was put away.
        self.put_away.take_if(|n| *n == Note::Failed);
    }

    /// Somebody wants to know. What was put away comes back.
    pub fn asks(&mut self) {
        self.asks = true;
        self.put_away = None;
    }

    pub fn put_away(&mut self, note: Note) {
        self.put_away = Some(note);
        self.asked = false;
    }

    /// Whether this is a library that is being filled for the first time.
    pub fn first_import(&self) -> bool {
        self.first && self.running.is_some()
    }

    /// The folders that were not there in the last scan.
    pub fn offline(&self) -> &[PathBuf] {
        self.report.as_ref().map_or(&[], |r| &r.offline_roots)
    }

    pub fn troubles(&self) -> &Arc<[Trouble]> {
        &self.troubles
    }

    /// The line to show beside music: `records` there are, `away` of them in ink.
    pub fn note(&self, records: usize, away: usize, now: Instant) -> Option<Note> {
        if let Some((since, p)) = self.running
            && (self.first || self.asked || now >= since + PATIENCE)
        {
            return Some(match p {
                ScanProgress { done, total: 0 } => Note::Looking { found: done },
                ScanProgress { done, total } if done >= total => Note::Sorting { total },
                ScanProgress { done, total } => Note::Reading { done, total, ready: self.first.then_some(records) },
            });
        }
        let shown = |note: &Note| self.put_away.as_ref() != Some(note);
        if self.error.is_some() {
            return Some(Note::Failed).filter(shown);
        }
        let r = self.report.as_ref().filter(|r| !r.cancelled)?;
        if !r.offline_roots.is_empty() {
            let note = Note::Away { folders: r.offline_roots.clone(), records: away, again: false };
            if shown(&note) {
                return Some(match note {
                    Note::Away { folders, records, .. } => Note::Away { folders, records, again: self.asked },
                    note => note,
                });
            }
        }
        let since = now.saturating_duration_since(self.ended?);
        let first = self.first.then_some(records);
        let changed = r.added + r.updated + r.missing > 0;
        let songs = r.failed.len();
        if songs > 0 && (changed || self.asked || since < UNREAD_FOR) {
            let note = Note::Unread { songs, records: first };
            if shown(&note) {
                return Some(note);
            }
        } else if changed && since < RESULT_FOR {
            return Some(Note::Result { added: r.added, updated: r.updated, missing: r.missing, records: first });
        }
        None
    }

    /// The next moment at which [`Self::note`] changes by itself.
    pub fn next_wake(&self, now: Instant) -> Option<Instant> {
        let due = self.running.map(|(since, _)| since + PATIENCE);
        let over = self.ended.into_iter().flat_map(|at| [at + RESULT_FOR, at + UNREAD_FOR]);
        due.into_iter().chain(over).filter(|at| *at > now).min()
    }

    /// What to say while there is no music. `open` is whether there is a library
    /// at all that could be read again.
    pub fn notice(&self, roots: &[PathBuf], open: bool) -> Option<Notice> {
        let say = |title: &str, lines: Vec<String>, ask| Notice { title: title.into(), lines, done: 0.0, busy: false, ask };
        if let Some((_, p)) = self.running {
            let busy = |title, line: String, done| Notice { title, lines: vec![line], done, busy: true, ask: None };
            return Some(match p {
                ScanProgress { done: 0, total: 0 } => busy("Looking for music".into(), format!("in {}", names(roots)), 0.0),
                ScanProgress { done, total: 0 } => busy("Looking for music".into(), format!("{} so far", count(done, "song")), 0.0),
                ScanProgress { done, total } if done >= total && total > 0 => {
                    busy(format!("{} read", count(total, "song")), "Adding their covers".into(), 1.0)
                }
                ScanProgress { done, total } => busy(
                    format!("Reading {}", count(total, "song")),
                    format!("{} done", number(done)),
                    done as f32 / total as f32,
                ),
            });
        }
        if let Some(e) = &self.error {
            let safe = "Your music files are as they were.".into();
            return Some(match open {
                true => say("The library could not be read", vec![e.clone(), safe], Some(Ask::LookAgain)),
                false => say(
                    "The library could not be opened",
                    vec![e.clone(), safe, "Close Phlow and open it again to retry.".into()],
                    None,
                ),
            });
        }
        let r = self.report.as_ref().filter(|r| !r.cancelled)?;
        let config = "You choose the music folders in Settings.";
        if !r.offline_roots.is_empty() {
            let is = if r.offline_roots.len() == 1 { "is" } else { "are" };
            return Some(say(
                &format!("{} {is} not available", names(&r.offline_roots)),
                vec!["Connect the drive, and Phlow finds the music by itself.".into(), config.into()],
                Some(Ask::LookAgain),
            ));
        }
        if !r.failed.is_empty() {
            let title = match r.failed.len() {
                1 => "The one song here could not be read".into(),
                n => format!("None of the {} could be read", count(n, "song")),
            };
            return Some(say(&title, vec![format!("in {}", names(roots))], Some(Ask::SeeUnread)));
        }
        if roots.is_empty() {
            return Some(say("No music folder yet", vec![config.into()], None));
        }
        Some(say(
            &format!("No music in {}", names(roots)),
            vec!["Put songs there, and they show up by themselves.".into(), config.into()],
            Some(Ask::LookAgain),
        ))
    }
}

/// `a, b and c`, as in a sentence.
fn names(paths: &[PathBuf]) -> String {
    let names: Vec<String> = paths.iter().map(|p| tilde(p)).collect();
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => names.concat(),
    }
}

/// 3088 as `3,088`.
pub fn number(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(d);
    }
    out
}

/// `1 song`, `3,088 songs`.
pub fn count(n: usize, what: &str) -> String {
    format!("{} {what}{}", number(n), if n == 1 { "" } else { "s" })
}

/// A file as the list of unread ones shows it: its name, and the folder it is in.
pub fn file_words(path: &Path) -> (String, String) {
    let name = path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
    (name, path.parent().map(tilde).unwrap_or_default())
}
