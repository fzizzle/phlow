//! What Phlow remembers between runs: `~/.local/state/phlow/state.toml`, or
//! `$XDG_STATE_HOME/phlow/state.toml`. Nobody edits it, so a missing or broken
//! file means a start like the first one, without a word.
//!
//! The file has one owner, the [`Saver`]. The volume and the place in the library
//! come to it by themselves, and writing one keeps the other, as well as whatever
//! a newer version has put there. Two windows of Phlow share the file: each adds
//! its own changes to it, one after the other.

use std::ffi::OsString;
use std::fs::{File, TryLockError};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Sender, never, select, unbounded};
use phlow_ui::experiments::ListeningStyle;
use phlow_ui::{Experiment, Experiments, Finish, SavedBrowse, SavedVolume};

/// Where the state is, with `--data` and `$XDG_STATE_HOME`. A run with a data
/// folder of its own has a state of its own in it.
pub fn state_file(home: &Path, data: Option<&Path>, xdg_state: Option<OsString>) -> PathBuf {
    let dir = match (data, xdg_state.filter(|v| !v.is_empty())) {
        (Some(data), _) => data.to_path_buf(),
        (None, Some(dir)) => PathBuf::from(dir).join("phlow"),
        (None, None) => home.join(".local/state/phlow"),
    };
    dir.join("state.toml")
}

/// What the last run left.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Remembered {
    pub volume: SavedVolume,
    /// Where browsing was, if that is known.
    pub browse: Option<SavedBrowse>,
    /// The new behaviours that are being tried. A saved choice replaces the entire starting set.
    pub experiments: Experiments,
    /// What the surfaces are made of. Glass, where the file says nothing.
    pub finish: Finish,
}

pub fn load(file: &Path) -> Remembered {
    let mut found = Remembered { experiments: Experiments::recommended(), ..Remembered::default() };
    let Some(table) = std::fs::read_to_string(file).ok().and_then(|t| t.parse::<toml::Table>().ok()) else {
        return found;
    };
    let level = table.get("volume").and_then(|v| v.as_float().or(v.as_integer().map(|i| i as f64)));
    if let Some(level) = level.filter(|l| (0.0..=1.0).contains(l)) {
        found.volume.level = level as f32;
    }
    if let Some(muted) = table.get("muted").and_then(|v| v.as_bool()) {
        found.volume.muted = muted;
    }
    if table.contains_key("experiments") {
        found.experiments = Experiments::none();
    }
    if let Some(tried) = table.get("experiments").and_then(|v| v.as_table()) {
        let says = |key: &str| tried.get(key).and_then(|v| v.as_bool()) == Some(true);
        found.experiments = Experiments::with(Experiment::ALL.into_iter().filter(|e| says(e.key())));
        if let Some(style) = tried.get("listening_style").and_then(|v| ListeningStyle::from_key(v.as_str()?)) {
            found.experiments.listening_style = style;
        }
        found.experiments.switch(says(SWITCH));
    }
    if let Some(finish) = table.get("finish").and_then(|v| Finish::from_key(v.as_str()?)) {
        found.finish = finish;
    }
    found.browse = table.try_into().ok();
    found
}

/// Whether the experiments are on, beside the names of those that are chosen.
const SWITCH: &str = "on";

/// What has changed and is not in the file yet.
#[derive(Clone, Copy, Debug, Default)]
struct Changes {
    volume: Option<SavedVolume>,
    browse: Option<SavedBrowse>,
    experiments: Option<Experiments>,
    finish: Option<Finish>,
}

impl Changes {
    fn is_empty(&self) -> bool {
        self.volume.is_none() && self.browse.is_none() && self.experiments.is_none() && self.finish.is_none()
    }

    /// Puts them in `table`, and leaves what it says of anything else.
    fn enter(&self, table: &mut toml::Table) -> std::io::Result<()> {
        if let Some(volume) = self.volume {
            // As a person would write it: .68 is not .68000000715.
            let level = (f64::from(volume.level) * 1e4).round() / 1e4;
            table.insert("volume".into(), level.into());
            table.insert("muted".into(), volume.muted.into());
        }
        if let Some(browse) = self.browse {
            for key in ["view", "album_id", "artist_id"] {
                table.remove(key);
            }
            table.extend(toml::Table::try_from(browse).map_err(std::io::Error::other)?);
        }
        if let Some(finish) = self.finish {
            table.insert("finish".into(), finish.key().into());
        }
        if let Some(experiments) = self.experiments {
            // Those that only a newer version knows stay as they are.
            let mut tried = match table.remove("experiments") {
                Some(toml::Value::Table(tried)) => tried,
                _ => toml::Table::new(),
            };
            tried.insert(SWITCH.into(), experiments.on.into());
            tried.insert("listening_style".into(), experiments.listening_style.key().into());
            for e in Experiment::ALL {
                tried.insert(e.key().into(), experiments.chosen(e).into());
            }
            table.insert("experiments".into(), tried.into());
        }
        Ok(())
    }
}

/// The file as it is, or nothing where it makes no sense. One that is there but
/// cannot be read is an error: what it says would be lost.
fn read(file: &Path) -> std::io::Result<toml::Table> {
    match std::fs::read(file) {
        Ok(bytes) => Ok(String::from_utf8(bytes).ok().and_then(|t| t.parse().ok()).unwrap_or_default()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(toml::Table::new()),
        Err(e) => Err(e),
    }
}

/// Longest wait for another Phlow to finish its save. A save takes a few
/// milliseconds, and a quit waits for the last one.
const LOCK_LIMIT: Duration = Duration::from_secs(1);

/// The right to change `file`, for as long as this is kept. It is on a file of
/// its own, as `file` is replaced, which stays: whoever waits has it open. The
/// kernel takes it back from a process that ends, however it does.
fn lock(file: &Path) -> std::io::Result<File> {
    let lock = File::create(file.with_extension("toml.lock"))?;
    let until = Instant::now() + LOCK_LIMIT;
    loop {
        match lock.try_lock() {
            Ok(()) => return Ok(lock),
            Err(TryLockError::WouldBlock) if Instant::now() < until => std::thread::sleep(Duration::from_millis(5)),
            Err(TryLockError::WouldBlock) => return Err(std::io::Error::other("another Phlow is busy with it")),
            // A file system without locks. Two at once are rare, and to remember
            // nothing is worse.
            Err(TryLockError::Error(_)) => return Ok(lock),
        }
    }
}

/// Replaces the file in one step, so that a crash leaves the old one or the new.
/// The new one is on the disk before it takes the name.
fn save(file: &Path, changes: &Changes) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let _lock = lock(file)?;
    let mut table = read(file)?;
    changes.enter(&mut table)?;
    // A name of its own, where there are no locks.
    let new = file.with_extension(format!("toml.{}.new", std::process::id()));
    let put = || {
        let mut out = File::create(&new)?;
        out.write_all(table.to_string().as_bytes())?;
        out.sync_all()?;
        std::fs::rename(&new, file)
    };
    put().inspect_err(|_| {
        let _ = std::fs::remove_file(&new);
    })
}

/// The ends that the window sends to.
pub struct Senders {
    pub volume: Sender<SavedVolume>,
    pub browse: Sender<SavedBrowse>,
    pub experiments: Sender<Experiments>,
    pub finish: Sender<Finish>,
}

/// Writes the state on a thread of its own: the window never waits for a disk.
pub struct Saver {
    stop: Sender<()>,
    thread: JoinHandle<()>,
}

impl Saver {
    /// Everything sent is written to `file`, or something newer of its kind in its place. What
    /// could not be is tried again with the next, and at the end.
    pub fn start(file: PathBuf) -> (Saver, Senders) {
        let (volume, mut volumes) = unbounded::<SavedVolume>();
        let (browse, mut places) = unbounded::<SavedBrowse>();
        let (experiments, mut trials) = unbounded::<Experiments>();
        let (finish, mut finishes) = unbounded::<Finish>();
        let (stop, stopped) = unbounded::<()>();
        let thread = std::thread::spawn(move || {
            // What could not be written stays. The place may be there again later.
            let mut unsaved = Changes::default();
            loop {
                let last = select! {
                    recv(volumes) -> v => {
                        match v {
                            Ok(v) => unsaved.volume = Some(v),
                            Err(_) => volumes = never(),
                        }
                        false
                    }
                    recv(places) -> p => {
                        match p {
                            Ok(p) => unsaved.browse = Some(p),
                            Err(_) => places = never(),
                        }
                        false
                    }
                    recv(trials) -> t => {
                        match t {
                            Ok(t) => unsaved.experiments = Some(t),
                            Err(_) => trials = never(),
                        }
                        false
                    }
                    recv(finishes) -> f => {
                        match f {
                            Ok(f) => unsaved.finish = Some(f),
                            Err(_) => finishes = never(),
                        }
                        false
                    }
                    recv(stopped) -> _ => true,
                };
                unsaved.volume = volumes.try_iter().last().or(unsaved.volume);
                unsaved.browse = places.try_iter().last().or(unsaved.browse);
                unsaved.experiments = trials.try_iter().last().or(unsaved.experiments);
                unsaved.finish = finishes.try_iter().last().or(unsaved.finish);
                if !unsaved.is_empty() {
                    match save(&file, &unsaved) {
                        Ok(()) => unsaved = Changes::default(),
                        Err(e) => eprintln!("phlow: {}: could not remember the state: {e}", file.display()),
                    }
                }
                if last {
                    return;
                }
            }
        });
        (Saver { stop, thread }, Senders { volume, browse, experiments, finish })
    }

    /// Returns when everything sent so far is on disk.
    pub fn finish(self) {
        drop(self.stop);
        let _ = self.thread.join();
    }
}
