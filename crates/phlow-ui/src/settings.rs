//! What the settings page and the keeper of `config.toml` say to each other. The
//! page asks and shows. It reads and writes no file: that is the keeper's, which
//! is in the app crate.
//!
//! The finish, the listening artwork and the experiments are not in here. They
//! stand in the state file, as before, and the page changes them the same way
//! their keys do.

use std::path::PathBuf;
use std::sync::Arc;

use crossbeam_channel::{Receiver, Sender, never, unbounded};
use phlow_theme::{Rgba, Theme, ThemeError};

use crate::shell::MotionPref;

/// The settings, as the file has them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Saved {
    /// The music folders as they are written there, with `~`.
    pub folders: Vec<String>,
    pub theme: String,
    pub motion: MotionPref,
    /// Whether pictures of the artists may be looked for on the web.
    pub artist_photos: bool,
}

impl Default for Saved {
    fn default() -> Self {
        Self { folders: vec!["~/Music".into()], theme: "glass".into(), motion: MotionPref::System, artist_photos: false }
    }
}

/// One thing to change in the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Theme(String),
    Motion(MotionPref),
    ArtistPhotos(bool),
    AddFolder(String),
    RemoveFolder(String),
}

impl Change {
    /// `saved` with this in it.
    pub fn apply(&self, saved: &mut Saved) {
        match self {
            Change::Theme(name) => saved.theme = name.clone(),
            Change::Motion(v) => saved.motion = *v,
            Change::ArtistPhotos(v) => saved.artist_photos = *v,
            Change::AddFolder(dir) if saved.folders.contains(dir) => {}
            Change::AddFolder(dir) => saved.folders.push(dir.clone()),
            Change::RemoveFolder(dir) => saved.folders.retain(|d| d != dir),
        }
    }

    /// Whether what this changes is the same in both. Each folder counts by
    /// itself, so that one that was added elsewhere stays.
    pub fn same(&self, a: &Saved, b: &Saved) -> bool {
        match self {
            Change::Theme(_) => a.theme == b.theme,
            Change::Motion(_) => a.motion == b.motion,
            Change::ArtistPhotos(_) => a.artist_photos == b.artist_photos,
            Change::AddFolder(_) | Change::RemoveFolder(_) => true,
        }
    }

    /// Where on the page it is.
    pub fn at(&self) -> Spot {
        match self {
            Change::Theme(_) => Spot::Theme,
            Change::Motion(_) => Spot::Motion,
            Change::ArtistPhotos(_) => Spot::Photos,
            Change::AddFolder(_) | Change::RemoveFolder(_) => Spot::Folders,
        }
    }
}

/// A place on the page for a message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spot {
    Theme,
    Motion,
    Photos,
    Folders,
    Files,
}

/// What the page asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettingsCmd {
    /// `seen` is what the page took to be in the file before. If that was
    /// changed outside meanwhile, the file wins. `id` counts up.
    Edit { id: u64, seen: Saved, change: Change },
    /// Look at the files again, where nobody may have said that they changed.
    Look,
}

/// A mistake in the file. Nothing is written to it until it is gone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// Line and column, from 1 on. A file that cannot be read has none.
    pub at: Option<(usize, usize)>,
    pub words: String,
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.at {
            Some((line, column)) => write!(f, "config.toml, line {line}, column {column}: {}", self.words),
            None => write!(f, "config.toml: {}", self.words),
        }
    }
}

/// A theme to choose, with the three colours that say what it is like: its
/// ground, its words and its accent.
#[derive(Clone, Debug, PartialEq)]
pub struct ThemeChoice {
    pub name: String,
    pub colours: [Rgba; 3],
}

/// What is in the file, with the last good value where it makes no sense.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FileState {
    /// The newest edit that it knows of.
    pub answers: u64,
    pub saved: Saved,
    /// The folders of `saved`, without `~`. `None` before any file said which
    /// they are: that is no reason to forget music.
    pub folders: Option<Vec<PathBuf>>,
    pub problems: Vec<Problem>,
    /// Glass, and every theme in the themes folder that can be read, by name.
    pub themes: Vec<ThemeChoice>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SettingsEvent {
    File(FileState),
    /// Something to say on the page, with the change to try once more if it
    /// could not be stored.
    Said { at: Spot, words: String, again: Option<Change> },
}

/// What the window gets to begin with, and the ends of the channels.
pub struct SettingsInputs {
    pub file: FileState,
    /// The folders of this run only, from the command line. Those of the file
    /// wait then.
    pub given: Option<Vec<PathBuf>>,
    /// The file and the folder of the themes, to open them.
    pub config: PathBuf,
    pub themes_dir: PathBuf,
    pub ask: Sender<SettingsCmd>,
    pub heard: Receiver<SettingsEvent>,
    /// The theme that is on, whenever its file changes or another one is on, and
    /// what is wrong with it.
    pub themes: Receiver<Result<Arc<Theme>, ThemeError>>,
}

impl SettingsInputs {
    /// Without a keeper behind them: what is asked goes nowhere.
    pub fn alone(saved: Saved) -> Self {
        let file = FileState { saved, folders: Some(Vec::new()), ..FileState::default() };
        Self {
            file,
            given: None,
            config: PathBuf::new(),
            themes_dir: PathBuf::new(),
            ask: unbounded().0,
            heard: never(),
            themes: never(),
        }
    }
}
