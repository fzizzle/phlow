//! What is asked of the drives that the music folders are on, and since when one says nothing.
//!
//! A read from a server that is gone does not fail: it waits, and nothing can end it. So each
//! drive is listened to while its files are read, and given up once it has been silent for too
//! long. Whoever waits for it by then is left behind, and until they have their answer nobody
//! else asks.
//!
//! It may have been one damaged file that a healthy disk tried again and again. So the files that
//! were waited for answer for themselves from then on: silent once more, only they are given up.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, ErrorKind, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// How long a music folder may say nothing. A disk that sleeps needs some seconds, and a
/// server that is gone never answers.
pub(crate) const PATIENCE: Duration = Duration::from_secs(10);

/// The most that is read at once, so that a large picture on a slow drive is no silence.
const SIP: usize = 64 * 1024;

pub(crate) struct Drive {
    since: Instant,
    /// When something was last heard of it, in milliseconds from `since`.
    heard: AtomicU64,
    /// What it is asked for, and which of its files are open.
    waiting: Mutex<Vec<PathBuf>>,
    /// Set when it is given up, to what it was asked for then.
    given_up: OnceLock<Vec<PathBuf>>,
}

impl Drive {
    pub(crate) fn new() -> Arc<Drive> {
        Arc::new(Drive {
            since: Instant::now(),
            heard: AtomicU64::new(0),
            waiting: Mutex::default(),
            given_up: OnceLock::new(),
        })
    }

    fn hears(&self) {
        self.heard.store(self.since.elapsed().as_millis() as u64, Ordering::Release);
    }

    /// To be kept for as long as it is asked for `path`.
    pub(crate) fn ask(self: &Arc<Self>, path: &Path) -> Asking {
        self.hears();
        self.waiting.lock().unwrap().push(path.to_path_buf());
        Asking { drive: self.clone(), path: path.to_path_buf() }
    }

    /// Whether somebody still waits for it.
    pub(crate) fn is_asked(&self) -> bool {
        !self.waiting.lock().unwrap().is_empty()
    }

    /// From now on none of its files can be read.
    pub(crate) fn give_up(&self) {
        self.given_up.get_or_init(|| self.waiting.lock().unwrap().clone());
    }

    pub(crate) fn is_given_up(&self) -> bool {
        self.given_up.get().is_some()
    }

    /// What it was asked for in vain when it was given up.
    pub(crate) fn unanswered(&self) -> &[PathBuf] {
        self.given_up.get().map_or(&[], Vec::as_slice)
    }

    fn is_silent(&self) -> bool {
        let heard = Duration::from_millis(self.heard.load(Ordering::Acquire));
        self.is_asked() && self.since.elapsed().saturating_sub(heard) >= PATIENCE
    }
}

pub(crate) struct Asking {
    drive: Arc<Drive>,
    path: PathBuf,
}

impl Drop for Asking {
    fn drop(&mut self) {
        self.drive.hears();
        let mut waiting = self.drive.waiting.lock().unwrap();
        if let Some(i) = waiting.iter().position(|path| *path == self.path) {
            waiting.swap_remove(i);
        }
    }
}

/// The drives by the music folders that are on them.
#[derive(Clone)]
pub(crate) struct Drives {
    folders: Arc<Vec<(PathBuf, Arc<Drive>)>>,
    /// Files that answer for themselves.
    files: Arc<HashMap<PathBuf, Arc<Drive>>>,
}

impl Drives {
    pub(crate) fn new(folders: Vec<(PathBuf, Arc<Drive>)>, files: HashMap<PathBuf, Arc<Drive>>) -> Drives {
        Drives { folders: Arc::new(folders), files: Arc::new(files) }
    }

    /// Opens a file, unless its drive was given up.
    pub(crate) fn open(&self, path: &Path) -> io::Result<Heard> {
        // Of two folders one in the other, the inner one.
        let on = self.folders.iter().filter(|(folder, _)| path.starts_with(folder));
        let folder = on.max_by_key(|(folder, _)| folder.as_os_str().len()).map(|(_, drive)| drive);
        let drive = self.files.get(path).or(folder);
        let asking = drive.map(|drive| drive.ask(path));
        if folder.into_iter().chain(drive).any(|drive| drive.is_given_up()) {
            return Err(gone());
        }
        Ok(Heard { file: File::open(path)?, asking })
    }

    /// Gives up those that have been silent for too long. Whether there were any.
    pub(crate) fn give_up_silent(&self) -> bool {
        let mut any = false;
        let all = self.folders.iter().map(|(_, drive)| drive).chain(self.files.values());
        for drive in all.filter(|d| !d.is_given_up() && d.is_silent()) {
            drive.give_up();
            any = true;
        }
        any
    }
}

fn gone() -> io::Error {
    io::Error::new(ErrorKind::TimedOut, "it does not answer")
}

/// A file whose drive is listened to.
pub(crate) struct Heard {
    file: File,
    asking: Option<Asking>,
}

impl Read for Heard {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if let Some(Asking { drive, .. }) = &self.asking {
            if drive.is_given_up() {
                return Err(gone());
            }
            drive.hears();
        }
        let sip = buf.len().min(SIP);
        self.file.read(&mut buf[..sip])
    }
}

impl Seek for Heard {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.file.seek(to)
    }
}
