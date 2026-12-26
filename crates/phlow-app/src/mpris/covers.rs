//! Cover files for players on the bus.
//!
//! Each run writes to `art/<pid>/` and holds a lock on `art/<pid>.lock` for as
//! long as it lives. The lock is what tells a live run from a dead one: a
//! process number can belong to somebody else by now, or to a run in another
//! container. A start removes the folders of dead runs.

use std::collections::{BTreeSet, VecDeque};
use std::fs::{self, DirBuilder, File, OpenOptions, Permissions, TryLockError};
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, RgbaImage};
use phlow_library::CoverKey;

/// Maximum number of exported cover files retained by this run.
pub const MAX_EXPORTED_COVERS: usize = 8;

/// How long a start waits for a sweep by another one to let go of its number.
const CLAIM_LIMIT: Duration = Duration::from_secs(1);

/// The answer to a wanted cover; without an address when it could not be exported.
pub(super) struct ExportedCover {
    pub key: CoverKey,
    pub url: Option<String>,
}

/// This run's folder. Dropping it removes the folder with what this module wrote.
pub(super) struct CoverFolder {
    path: PathBuf,
    lock_path: PathBuf,
    _lock: File,
    /// The covers in the folder, oldest first.
    covers: VecDeque<CoverKey>,
    written: u64,
}

impl CoverFolder {
    /// Takes `phlow/art/<pid>/` in `runtime` and sweeps the folders of runs that are gone.
    pub fn claim(runtime: &Path) -> io::Result<Self> {
        let phlow = runtime.join("phlow");
        let art = &phlow.join("art");
        own(&phlow)?;
        own(art)?;

        let pid = std::process::id();
        let (path, lock_path) = paths(art, pid);
        let deadline = Instant::now() + CLAIM_LIMIT;
        let lock = loop {
            if let Some(lock) = hold(&lock_path)? {
                break lock;
            }
            if Instant::now() >= deadline {
                return Err(io::Error::new(io::ErrorKind::WouldBlock, format!("{} is taken", path.display())));
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        // With the lock held, what is there is from a dead run that had the same number.
        remove(&path);
        own(&path)?;
        sweep(art, pid);
        Ok(Self { path, lock_path, _lock: lock, covers: VecDeque::new(), written: 0 })
    }

    /// The address of the cover's file, which is written if it is not there yet.
    pub fn export(
        &mut self,
        key: CoverKey,
        load: &mut impl FnMut(CoverKey) -> Option<RgbaImage>,
    ) -> Option<String> {
        let path = self.path.join(format!("{:032x}.jpg", key.0));
        self.covers.retain(|k| *k != key);
        if !path.is_file() {
            self.write(&path, key, load(key)?).ok()?;
        }
        self.covers.push_back(key);
        if self.covers.len() > MAX_EXPORTED_COVERS
            && let Some(old) = self.covers.pop_front()
        {
            let _ = fs::remove_file(self.path.join(format!("{:032x}.jpg", old.0)));
        }
        Some(file_url(&path))
    }

    /// Written beside its place and moved there, so nobody reads half a cover.
    fn write(&mut self, path: &Path, key: CoverKey, image: RgbaImage) -> io::Result<()> {
        let mut jpeg = Vec::new();
        JpegEncoder::new_with_quality(&mut jpeg, 90)
            .encode_image(&DynamicImage::ImageRgba8(image).to_rgb8())
            .map_err(io::Error::other)?;
        self.written += 1;
        let half = self.path.join(format!(".{:032x}.{}.tmp", key.0, self.written));
        let done = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&half)
            .and_then(|mut file| file.write_all(&jpeg))
            .and_then(|()| fs::rename(&half, path));
        if done.is_err() {
            let _ = fs::remove_file(&half);
        }
        done
    }
}

impl Drop for CoverFolder {
    fn drop(&mut self) {
        remove(&self.path);
        // The lock file goes while it is locked: see `hold`.
        let _ = fs::remove_file(&self.lock_path);
    }
}

fn paths(art: &Path, pid: u32) -> (PathBuf, PathBuf) {
    (art.join(pid.to_string()), art.join(format!("{pid}.lock")))
}

/// Makes the folder at `path`, or takes the one that is there, for this user alone. A link
/// in its place is an error: nothing is written or cleared where it leads.
fn own(path: &Path) -> io::Result<()> {
    match DirBuilder::new().mode(0o700).create(path) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    let folder = OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW).open(path)?;
    folder.set_permissions(Permissions::from_mode(0o700))
}

/// Locks the file at `path`, which must not be a link, or returns `None` while somebody else does.
fn hold(path: &Path) -> io::Result<Option<File>> {
    let mut open = OpenOptions::new();
    open.write(true).create(true).truncate(false).mode(0o600).custom_flags(libc::O_NOFOLLOW);
    let file = open.open(path)?;
    match file.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return Ok(None),
        Err(TryLockError::Error(e)) => return Err(e),
    }
    // The holder before may have removed the file since it was opened here. Then
    // this lock guards nothing, and the next try makes a new file.
    let same = fs::symlink_metadata(path).is_ok_and(|now| {
        file.metadata().is_ok_and(|held| (held.dev(), held.ino()) == (now.dev(), now.ino()))
    });
    Ok(same.then_some(file))
}

/// Removes what dead runs left in `art`.
fn sweep(art: &Path, own: u32) {
    let Ok(entries) = fs::read_dir(art) else { return };
    let runs: BTreeSet<u32> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name();
            let name = name.to_str()?;
            run_number(name.strip_suffix(".lock").unwrap_or(name))
        })
        .filter(|pid| *pid != own)
        .collect();
    for pid in runs {
        let (path, lock_path) = paths(art, pid);
        // An exact folder name that is not a folder is not this module's.
        if fs::symlink_metadata(&path).is_ok_and(|m| !m.is_dir()) {
            continue;
        }
        if let Ok(Some(_lock)) = hold(&lock_path) {
            remove(&path);
            let _ = fs::remove_file(&lock_path);
        }
    }
}

/// A process number, spelled the way this module spells it.
fn run_number(name: &str) -> Option<u32> {
    name.parse().ok().filter(|pid: &u32| *pid > 0 && pid.to_string() == name)
}

/// Removes the covers in a run's folder, and the folder unless something else is in it.
fn remove(folder: &Path) {
    if !fs::symlink_metadata(folder).is_ok_and(|m| m.is_dir()) {
        return;
    }
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        if entry.file_name().to_str().is_some_and(is_cover_name) {
            let _ = fs::remove_file(entry.path());
        }
    }
    let _ = fs::remove_dir(folder);
}

/// `<key>.jpg` or `.<key>.<number>.tmp`, with the key as 32 hexadecimal digits.
fn is_cover_name(name: &str) -> bool {
    let is_key = |s: &str| s.len() == 32 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    if let Some(key) = name.strip_suffix(".jpg") {
        return is_key(key);
    }
    name.strip_prefix('.')
        .and_then(|s| s.strip_suffix(".tmp"))
        .and_then(|s| s.split_once('.'))
        .is_some_and(|(key, n)| is_key(key) && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Formats an absolute filesystem path as a percent-encoded `file://` URL.
fn file_url(path: &Path) -> String {
    use std::fmt::Write as _;
    let mut out = String::from("file://");
    for &b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}
