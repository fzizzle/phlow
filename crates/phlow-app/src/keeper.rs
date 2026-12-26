//! The keeper of `config.toml`: one thread that reads it, changes it, and tells
//! the window what is in it. It looks after the themes as well, since which one
//! is on stands in the file.
//!
//! The file is the truth. A change is applied to what is in it at that moment,
//! written beside it, and put in its place in one step, so that it is never
//! half there. Of a link the file behind it is written, as dotfiles want it.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, ErrorKind, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, bounded, never, select, unbounded};
use notify::RecommendedWatcher;
use notify::RecursiveMode;
use notify_debouncer_full::{DebounceEventResult, Debouncer, RecommendedCache, new_debouncer};
use phlow_theme::{Theme, ThemeError};
use phlow_ui::settings::{Change, FileState, Problem, Saved, SettingsCmd, SettingsEvent, ThemeChoice};

use crate::config::{self, Folders};
use crate::document;

/// Where everything is.
#[derive(Clone, Debug)]
pub struct Files {
    pub config: PathBuf,
    pub themes: PathBuf,
    pub home: PathBuf,
    /// The folder of the library, which knows the music folders of the last time.
    pub library: PathBuf,
    /// Whether this run may write the config. One that is not somebody's player
    /// leaves everything as it is.
    pub writes: bool,
}

impl Files {
    pub fn of(home: &Path, library: &Path, writes: bool) -> Files {
        Files {
            config: config::path(home),
            themes: config::config_dir(home).join("themes"),
            home: home.to_path_buf(),
            library: library.to_path_buf(),
            writes,
        }
    }
}

type ThemeResult = Result<Arc<Theme>, ThemeError>;

/// The theme that is there without a file.
const GLASS: &str = "glass";

/// Nothing is written behind such a link. Perhaps its disk is not there yet.
const NO_TARGET: &str = "the file behind this link is not there";

/// How long an empty file may be one that an editor is just writing, and how
/// often it is looked at meanwhile.
const FILLING: Duration = Duration::from_millis(500);
const LOOKS: u32 = 10;

/// The longest that the end waits for what was asked for last, on a disk that is slow.
const PATIENCE: Duration = Duration::from_secs(10);

/// How long a music folder may take to say whether it can be added. A disk that sleeps needs
/// some seconds. The other settings wait meanwhile.
const FOLDER_PATIENCE: Duration = Duration::from_secs(5);

/// How long all of them together may take once Phlow ends. One on a server that does not answer
/// must not keep it from closing, or the settings that were asked for later from being stored.
const LAST_PATIENCE: Duration = Duration::from_secs(1);

/// What was read of the theme that is on.
#[derive(Clone, Debug, PartialEq, Eq)]
enum ThemeFile {
    /// It is the one that is built in.
    BuiltIn,
    Gone,
    Has(Vec<u8>),
}

/// Both files as they were read last.
pub struct Keeper {
    files: Files,
    state: FileState,
    /// What the config said. `None` while there is none.
    bytes: Option<Vec<u8>>,
    /// Why it could not be read.
    unread: Option<String>,
    theme: Option<(String, ThemeFile)>,
    /// Closed when Phlow ends, and until when folders are waited for then.
    stopped: Receiver<()>,
    end: Option<Instant>,
}

/// A running keeper.
pub struct Keeping {
    stop: Sender<()>,
    /// Closed when the thread is at its end.
    done: Receiver<()>,
}

impl Keeping {
    /// Returns when everything asked for so far is on disk, or could not be put
    /// there in time.
    pub fn finish(self) {
        drop(self.stop);
        let _ = self.done.recv_timeout(PATIENCE);
    }
}

/// The ends of the channels that the window gets.
pub struct Ends {
    pub ask: Sender<SettingsCmd>,
    pub heard: Receiver<SettingsEvent>,
    pub themes: Receiver<ThemeResult>,
}

impl Keeper {
    /// Reads the files, and makes the config if there is none. The theme is the
    /// one to start with: the second value says what is wrong with the one that
    /// should be on.
    pub fn open(files: Files) -> (Keeper, Arc<Theme>, Option<ThemeError>) {
        let mut keeper = Keeper {
            files,
            state: FileState::default(),
            bytes: None,
            unread: None,
            theme: None,
            stopped: never(),
            end: None,
        };
        let missing = matches!(read_file(&keeper.files.config), Ok(None)) && !keeper.files.config.is_symlink();
        if keeper.files.writes && missing {
            keeper.know();
            let new = keeper.template(&keeper.state.saved);
            if let Err(e) = keeper.write(&None, &new) {
                eprintln!("phlow: {}: could not create the settings: {e}", keeper.files.config.display());
            }
        }
        keeper.read_config();
        keeper.state.themes = keeper.choices();
        let said = keeper.read_theme().unwrap_or_else(|| Ok(Arc::new(phlow_theme::builtin_glass())));
        match said {
            Ok(theme) => (keeper, theme, None),
            Err(e) => (keeper, Arc::new(phlow_theme::builtin_glass()), Some(e)),
        }
    }

    pub fn state(&self) -> &FileState {
        &self.state
    }

    /// From here on the files are watched, and the window is answered. It hears
    /// what is `wrong` with the theme first.
    pub fn start(mut self, wrong: Option<ThemeError>) -> (Keeping, Ends) {
        let (ask, asked) = unbounded();
        let (say, heard) = unbounded();
        let (say_theme, themes) = unbounded();
        let (stop, stopped) = bounded(0);
        self.stopped = stopped;
        let (at_end, done) = bounded(0);
        if let Some(wrong) = wrong {
            let _ = say_theme.send(Err(wrong));
        }
        std::thread::Builder::new()
            .name("phlow-settings".into())
            .spawn(move || {
                let _at_end: Sender<()> = at_end;
                Running::new(self, say, say_theme).run(asked);
            })
            .expect("spawn the keeper of the settings");
        (Keeping { stop, done }, Ends { ask, heard, themes })
    }

    /// Reads the config again.
    fn read_config(&mut self) {
        self.take_in(read_file(&self.files.config));
    }

    fn take_in(&mut self, read: io::Result<Option<Vec<u8>>>) {
        match read {
            // What is in use stays in use, and is written out with the next change.
            // An editor can leave a file empty for a moment.
            Ok(bytes) if bytes.as_ref().is_none_or(Vec::is_empty) => {
                (self.bytes, self.unread) = (bytes, None);
                self.state.problems.clear();
                // A link to a file that is not there.
                if self.bytes.is_none() && self.files.config.is_symlink() {
                    self.state.problems.push(Problem { at: None, words: NO_TARGET.into() });
                } else {
                    self.know();
                }
            }
            Ok(bytes) if self.unread.is_none() && self.bytes == bytes => {}
            Ok(bytes) => {
                self.unread = None;
                match std::str::from_utf8(bytes.as_deref().unwrap_or_default()) {
                    Ok(text) => {
                        let read = config::read(text, &self.state.saved);
                        self.state.saved = read.saved;
                        self.state.problems = read.problems;
                        match read.folders {
                            Folders::Named => self.state.folders = Some(self.expanded()),
                            Folders::NotNamed => self.know(),
                            Folders::Unclear => {}
                        }
                    }
                    Err(_) => self.state.problems = vec![Problem { at: None, words: "this file is not text".into() }],
                }
                self.bytes = bytes;
            }
            Err(e) => {
                let words = format!("this file cannot be read: {}", plain(&e));
                self.state.problems = vec![Problem { at: None, words: words.clone() }];
                self.unread = Some(words);
            }
        }
    }

    /// Takes the folders from the library where no file has said which they are.
    /// The usual one is for a library that has none: with another it would lose
    /// songs. What is in use stays.
    fn know(&mut self) {
        if self.state.folders.is_some() {
            return;
        }
        let home = &self.files.home;
        let known = phlow_library::known_folders(&self.files.library, &home.join("Music"));
        let names = known.and_then(|dirs| dirs.iter().map(|dir| config::written(dir, home)).collect::<Option<Vec<_>>>());
        let is_known = names.is_some();
        self.state.saved.folders = names.unwrap_or_default();
        self.state.folders = is_known.then(|| self.expanded());
    }

    /// A new file with `saved`.
    fn template(&self, saved: &Saved) -> String {
        // Where they are not known, the first one that is added names them.
        config::template(saved, self.state.folders.is_some() || !saved.folders.is_empty())
    }

    /// Reads the config. One that is empty may be so because an editor has emptied
    /// it and is about to write.
    fn read_settled(&mut self) {
        let mut read = read_file(&self.files.config);
        for _ in 0..LOOKS {
            if !matches!(&read, Ok(Some(bytes)) if bytes.is_empty()) {
                break;
            }
            std::thread::sleep(FILLING / LOOKS);
            read = read_file(&self.files.config);
        }
        self.take_in(read);
    }

    fn expanded(&self) -> Vec<PathBuf> {
        self.state.saved.folders.iter().map(|d| config::expand(d, &self.files.home)).collect()
    }

    fn theme_path(&self) -> PathBuf {
        self.files.themes.join(format!("{}.toml", self.state.saved.theme))
    }

    /// Reads the theme that is on, if it is another now. `None` if it is not.
    fn read_theme(&mut self) -> Option<ThemeResult> {
        let (name, path) = (self.state.saved.theme.clone(), self.theme_path());
        let broken = |message: String| ThemeError { file: path.clone(), line: 1, column: 1, message };
        let (file, error) = match read_file(&path) {
            Ok(Some(bytes)) if !bytes.is_empty() => (ThemeFile::Has(bytes), None),
            // An editor has emptied it and is about to write.
            Ok(Some(_)) if self.theme.as_ref().is_some_and(|(on, _)| *on == name) => return None,
            Ok(_) if name == GLASS => (ThemeFile::BuiltIn, None),
            Ok(_) => (ThemeFile::Gone, Some(broken(format!("there is no theme {name:?}")))),
            Err(e) => (ThemeFile::Gone, Some(broken(format!("cannot read theme: {}", plain(&e))))),
        };
        let now = Some((name, file));
        if self.theme == now {
            return None;
        }
        self.theme = now;
        Some(match (error, &self.theme) {
            (Some(e), _) => Err(e),
            (None, Some((_, ThemeFile::BuiltIn))) => Ok(Arc::new(phlow_theme::builtin_glass())),
            _ => phlow_theme::load(&path).map(Arc::new),
        })
    }

    /// The themes that can be chosen: Glass, and each file there that is one, by
    /// its name.
    fn choices(&self) -> Vec<ThemeChoice> {
        let choice = |name: String, theme: &Theme| {
            let t = &theme.tokens;
            ThemeChoice { name, colours: [t.surface_base, t.text_primary, t.accent] }
        };
        let files = fs::read_dir(&self.files.themes).into_iter().flatten().flatten().map(|e| e.path());
        let mut found: Vec<ThemeChoice> = files
            .filter(|path| path.extension().is_some_and(|e| e == "toml") && path.is_file())
            .filter_map(|path| {
                // What the config could not name, or a system hides, is none.
                let name = path.file_stem()?.to_str().filter(|n| !n.starts_with('.') && n.trim() == *n)?;
                if fs::metadata(&path).is_ok_and(|m| m.len() == 0) {
                    // An editor is about to write it.
                    return self.state.themes.iter().find(|t| t.name == name).cloned();
                }
                Some(choice(name.into(), &phlow_theme::load(&path).ok()?))
            })
            .collect();
        // A file of that name is on in place of the one that is built in.
        if !found.iter().any(|t| t.name == GLASS) {
            found.push(choice(GLASS.into(), &phlow_theme::builtin_glass()));
        }
        found.sort_by_cached_key(|t| (t.name != GLASS, t.name.to_lowercase(), t.name.clone()));
        found
    }

    /// Puts `change` into the file as it is now, or leaves it if somebody else
    /// has changed the same thing.
    fn change(&mut self, seen: &Saved, change: &Change) -> Result<(), Refused> {
        let not_now = |words: String| Refused { words, again: true };
        for _ in 0..8 {
            self.read_settled();
            if !self.files.writes {
                return Err(not_now("Not saved: this run writes nothing.".into()));
            }
            if let Some(problem) = self.state.problems.first() {
                return Err(not_now(format!("Not saved. {problem}")));
            }
            if !change.same(seen, &self.state.saved) {
                return Ok(());
            }
            let change = &match change {
                Change::AddFolder(dir) => {
                    Change::AddFolder(self.new_folder(dir).map_err(|words| Refused { words, again: false })?)
                }
                other => other.clone(),
            };
            let text = match &self.bytes {
                Some(bytes) if !bytes.is_empty() => {
                    let text = String::from_utf8_lossy(bytes);
                    document::edit(&text, change, &self.state.saved).map_err(|e| not_now(format!("Not saved: {e}.")))?
                }
                _ => {
                    let mut saved = self.state.saved.clone();
                    change.apply(&mut saved);
                    self.template(&saved)
                }
            };
            if self.bytes.as_deref() == Some(text.as_bytes()) {
                return Ok(());
            }
            match self.write(&self.bytes, &text) {
                Ok(true) => {
                    self.read_config();
                    return Ok(());
                }
                // It was saved by somebody just now: once more, from that.
                Ok(false) => {}
                Err(e) => return Err(not_now(format!("Not saved: {}.", plain(&e)))),
            }
        }
        Err(not_now("Not saved: something else keeps writing this file.".into()))
    }

    /// Puts `text` where the config is, if that is still `before`.
    fn write(&self, before: &Option<Vec<u8>>, text: &str) -> io::Result<bool> {
        let (target, _) = follow(&self.files.config)?;
        let dir = target.parent().ok_or(ErrorKind::InvalidInput)?;
        if target == self.files.config {
            fs::create_dir_all(dir)?;
        }
        // A file that may not be written is not replaced either, though its folder
        // would let us.
        let mode = match fs::OpenOptions::new().write(true).open(&target) {
            Ok(file) => Some(file.metadata()?.permissions()),
            Err(e) if e.kind() == ErrorKind::NotFound && target == self.files.config => None,
            Err(e) if e.kind() == ErrorKind::NotFound => return Err(io::Error::other(NO_TARGET)),
            Err(e) => return Err(e),
        };
        let mut temp = tempfile::Builder::new().prefix(".phlow-").suffix(".toml").tempfile_in(dir)?;
        temp.write_all(text.as_bytes())?;
        let exists = mode.is_some();
        temp.as_file().set_permissions(mode.unwrap_or_else(|| std::os::unix::fs::PermissionsExt::from_mode(0o644)))?;
        temp.as_file().sync_all()?;
        if read_file(&target)? != *before {
            return Ok(false);
        }
        if exists {
            temp.persist(&target)?;
        } else if let Err(e) = temp.persist_noclobber(&target) {
            return if e.error.kind() == ErrorKind::AlreadyExists { Ok(false) } else { Err(e.error) };
        }
        // It is in its place. This is only for a power cut right now.
        let _ = fs::File::open(dir).and_then(|dir| dir.sync_all());
        Ok(true)
    }

    /// Why `dir` is not one to add, or how it is written.
    fn new_folder(&mut self, dir: &str) -> Result<String, String> {
        // Another folder each time, depending on where Phlow was started.
        if dir != "~" && !dir.starts_with("~/") && !dir.starts_with('/') {
            return Err("A music folder must start with ~/ or /.".into());
        }
        let path: PathBuf = config::expand(dir, &self.files.home).components().collect();
        let name = config::written(&path, &self.files.home).unwrap_or_else(|| dir.into());
        // All are asked at once, each by a thread that nobody waits for: one on a server that is
        // gone never answers.
        let olds = self.expanded().into_iter().map(|old| (aside(old.clone(), real), old));
        let olds: Vec<_> = olds.collect();
        let new = aside(path, |path| fs::read_dir(path).map(|_| real(path)));
        let until = Instant::now() + FOLDER_PATIENCE;
        let new = match self.answer(&new, until) {
            Some(Ok(new)) => new,
            Some(Err(e)) => return Err(format!("{name} cannot be read: {}.", plain(&e))),
            None => return Err(format!("{name} does not answer.")),
        };
        for (old, (asked, old_path)) in self.state.saved.folders.clone().iter().zip(olds) {
            let old_path = self.answer(&asked, until).unwrap_or(old_path);
            if new == old_path {
                return Err(format!("{old} is there already."));
            }
            if new.starts_with(&old_path) {
                return Err(format!("{name} is in {old}, which is there already."));
            }
            if old_path.starts_with(&new) {
                return Err(format!("{old} is in {name}. Remove it first."));
            }
        }
        Ok(name)
    }

    /// What is said by `until`, also if that is over already. It is sooner once Phlow ends.
    fn answer<T>(&mut self, asked: &Receiver<T>, until: Instant) -> Option<T> {
        if let Ok(said) = asked.try_recv() {
            return Some(said);
        }
        if self.end.is_none() {
            select! {
                recv(asked) -> said => return said.ok(),
                recv(self.stopped) -> _ => self.end = Some(Instant::now() + LAST_PATIENCE),
                default(until.saturating_duration_since(Instant::now())) => return None,
            }
        }
        // One that is there says so at once, also after others have used up the time.
        let until = self.end.map_or(until, |end| until.min(end.max(Instant::now() + LAST_PATIENCE / 10)));
        asked.recv_deadline(until).ok()
    }
}

/// Why a change is not in the file.
struct Refused {
    words: String,
    /// Whether the same may well work later.
    again: bool,
}

/// Has `look` look at `path` on a thread of its own.
fn aside<T: Send + 'static>(path: PathBuf, look: impl FnOnce(&Path) -> T + Send + 'static) -> Receiver<T> {
    let (say, heard) = bounded(1);
    let _ = std::thread::Builder::new().name("phlow-folder".into()).spawn(move || drop(say.send(look(&path))));
    heard
}

/// `path` without links, also where the end of it is not there right now.
fn real(path: &Path) -> PathBuf {
    let there = path.ancestors().find_map(|a| Some((a, fs::canonicalize(a).ok()?)));
    match there {
        Some((a, real)) => real.join(path.strip_prefix(a).unwrap_or(Path::new(""))).components().collect(),
        None => path.to_path_buf(),
    }
}

/// What is in a file. `None` if there is none.
fn read_file(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// The file behind the links of `path`, which need not be there, and the links.
fn follow(path: &Path) -> io::Result<(PathBuf, Vec<PathBuf>)> {
    let (mut at, mut links) = (path.to_path_buf(), Vec::new());
    while let Ok(to) = fs::read_link(&at) {
        if links.len() == 40 {
            return Err(io::Error::other("its links go round in circles"));
        }
        let next = at.parent().unwrap_or(Path::new("/")).join(to);
        links.push(std::mem::replace(&mut at, next));
    }
    Ok((at, links))
}

/// An error in words for the page.
fn plain(e: &io::Error) -> String {
    match e.kind() {
        ErrorKind::PermissionDenied => "you may not do that".into(),
        ErrorKind::NotFound => "it is not there".into(),
        ErrorKind::ReadOnlyFilesystem => "it is on a disk that can only be read".into(),
        ErrorKind::StorageFull => "the disk is full".into(),
        _ => {
            let text = e.to_string();
            text.split(" (os error").next().unwrap_or(&text).to_string()
        }
    }
}

/// Where the watcher looks. Another folder with the same name is another one.
type Watched = BTreeMap<PathBuf, (u64, u64)>;

struct Running {
    keeper: Keeper,
    say: Sender<SettingsEvent>,
    say_theme: Sender<ThemeResult>,
    watcher: Option<Debouncer<RecommendedWatcher, RecommendedCache>>,
    watched: Watched,
    changed: Receiver<()>,
}

impl Running {
    fn new(keeper: Keeper, say: Sender<SettingsEvent>, say_theme: Sender<ThemeResult>) -> Self {
        let (tell, changed) = unbounded();
        let handler = move |heard: DebounceEventResult| {
            let matters = match heard {
                // Reading a file is an event as well.
                Ok(events) => events.iter().any(|e| !e.kind.is_access()),
                Err(_) => true,
            };
            if matters {
                let _ = tell.send(());
            }
        };
        // It looks every 5 ms whether the 75 are over, and only while something has
        // changed. By itself it would look every 18: too late for new colours to
        // show within 100 ms.
        let watcher = new_debouncer(Duration::from_millis(75), Some(Duration::from_millis(5)), handler)
            .inspect_err(|e| eprintln!("phlow: the settings are not watched: {e}"))
            .ok();
        let watched = Watched::new();
        Running { keeper, say, say_theme, watcher, watched, changed }
    }

    fn run(mut self, mut asked: Receiver<SettingsCmd>) {
        // Something can have changed since they were read.
        self.look();
        let (changed, stopped) = (self.changed.clone(), self.keeper.stopped.clone());
        loop {
            select! {
                recv(changed) -> _ => {
                    let _ = changed.try_iter().count();
                    self.look();
                }
                recv(asked) -> cmd => match cmd {
                    Ok(cmd) => self.answer(cmd),
                    // Nobody asks any more. The files are still looked after.
                    Err(_) => asked = never(),
                },
                recv(stopped) -> _ => break,
            }
        }
        for cmd in asked.try_iter() {
            if matches!(cmd, SettingsCmd::Edit { .. }) {
                self.answer(cmd);
            }
        }
    }

    /// Looks at all the files, and says what is new.
    fn look(&mut self) {
        self.watch();
        let file = self.keeper.state.clone();
        if self.keeper.bytes.as_ref().is_some_and(Vec::is_empty) {
            self.keeper.read_config();
        } else {
            self.keeper.read_settled();
        }
        self.keeper.state.themes = self.keeper.choices();
        self.told(file);
        // The theme that is on now may be behind a link.
        self.watch();
    }

    /// Says what is in the files, if it is not what they were in `before`.
    fn told(&mut self, before: FileState) {
        if let Some(theme) = self.keeper.read_theme() {
            let _ = self.say_theme.send(theme);
        }
        if self.keeper.state != before {
            let _ = self.say.send(SettingsEvent::File(self.keeper.state.clone()));
        }
    }

    /// Watches the folders that the files are in, and those behind links.
    fn watch(&mut self) {
        let files = &self.keeper.files;
        let mut dirs = vec![files.themes.clone()];
        for path in [&files.config, &self.keeper.theme_path()] {
            if let Ok((target, links)) = follow(path) {
                dirs.extend(links.iter().chain([&target]).filter_map(|p| p.parent()).map(Path::to_path_buf));
            }
        }
        let wanted: Watched = dirs
            .into_iter()
            .filter_map(|dir| fs::metadata(&dir).ok().filter(|m| m.is_dir()).map(|m| (dir, (m.dev(), m.ino()))))
            .collect();
        let Some(watcher) = self.watcher.as_mut().filter(|_| wanted != self.watched) else { return };
        for (dir, id) in &self.watched {
            if wanted.get(dir) != Some(id) {
                let _ = watcher.unwatch(dir);
            }
        }
        let mut watched = Watched::new();
        for (dir, id) in wanted {
            if self.watched.get(&dir) == Some(&id) {
                watched.insert(dir, id);
                continue;
            }
            match watcher.watch(&dir, RecursiveMode::NonRecursive) {
                Ok(()) => _ = watched.insert(dir, id),
                Err(e) => eprintln!("phlow: {} is not watched: {e}", dir.display()),
            }
        }
        self.watched = watched;
    }

    fn answer(&mut self, cmd: SettingsCmd) {
        match cmd {
            SettingsCmd::Edit { id, seen, change } => {
                let before = self.keeper.state.clone();
                self.keeper.state.answers = id;
                if let Err(Refused { words, again }) = self.keeper.change(&seen, &change) {
                    let _ = self.say.send(SettingsEvent::Said { at: change.at(), words, again: again.then_some(change) });
                }
                self.told(before);
            }
            SettingsCmd::Look => self.look(),
        }
    }
}
