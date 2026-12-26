//! `~/.config/phlow/config.toml` (or `$XDG_CONFIG_HOME/phlow/config.toml`): what
//! is in it, and what a new one says.
//!
//! A mistake is left alone. Where there is one, what was good before stays in
//! use, and a [`Problem`] says which line it is in.

use std::path::{Path, PathBuf};

use phlow_ui::MotionPref;
use phlow_ui::settings::{Problem, Saved};
use toml_edit::{Document, Item};

pub const FOLDERS: &str = "music_dirs";
pub const THEME: &str = "theme";
pub const MOTION: &str = "motion";
pub const PHOTOS: &str = "artist_photos";

/// A new file with `saved` in it. If it is not `known` which the folders are, it
/// names none.
pub fn template(saved: &Saved, known: bool) -> String {
    let folders: Vec<_> = saved.folders.iter().map(|d| quoted(d)).collect();
    let folders = match known {
        true => format!("{FOLDERS} = [{}]", folders.join(", ")),
        false => format!("# {FOLDERS} = [\"~/Music\"]"),
    };
    format!(
        "\
# Phlow settings. Phlow reads this file as soon as you save it.

# Folders with your music. `~` is your home folder.
{folders}

# \"glass\", or the name of a file in the folder `themes` beside this one.
{THEME} = {}

# Motion: \"system\" follows the desktop setting, or \"full\" or \"reduced\".
{MOTION} = \"{}\"

# Look for pictures of the artists on the web. This sends the names of your
# artists and records to MusicBrainz and Wikimedia.
{PHOTOS} = {}
",
        quoted(&saved.theme),
        motion(saved.motion),
        saved.artist_photos,
    )
}

/// `text` as a TOML string.
pub fn quoted(text: &str) -> String {
    toml_edit::Value::from(text).to_string()
}

pub fn motion(pref: MotionPref) -> &'static str {
    match pref {
        MotionPref::System => "system",
        MotionPref::Full => "full",
        MotionPref::Reduced => "reduced",
    }
}

/// What a file says about the folders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Folders {
    Named,
    /// Nothing. That is no reason to forget any.
    NotNamed,
    /// There is a mistake, there or before it.
    Unclear,
}

/// What a file says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Read {
    pub saved: Saved,
    /// If they are not named, those of `saved` are from before.
    pub folders: Folders,
    pub problems: Vec<Problem>,
}

/// Reads `text`. What is wrong in it stays as it is in `before`.
pub fn read(text: &str, before: &Saved) -> Read {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let doc = match Document::parse(text) {
        Ok(doc) => doc,
        Err(e) => {
            let at = line_col(text, e.span().map_or(0, |s| s.start));
            // What it says can go over several lines, for a terminal.
            let words = e.message().lines().collect::<Vec<_>>().join(", ");
            return Read {
                saved: before.clone(),
                folders: Folders::Unclear,
                problems: vec![Problem { at: Some(at), words }],
            };
        }
    };
    let mut saved = Saved { folders: before.folders.clone(), ..Saved::default() };
    let mut problems = Vec::new();
    let mut wrong = |item: &Item, words: &str| {
        let at = item.span().map(|s| line_col(text, s.start));
        problems.push(Problem { at, words: words.into() });
    };
    let mut folders = Folders::NotNamed;
    if let Some(item) = doc.get(FOLDERS) {
        match folder_list(item) {
            Ok(list) => (saved.folders, folders) = (list, Folders::Named),
            Err(words) => {
                wrong(item, words);
                folders = Folders::Unclear;
            }
        }
    }
    if let Some(item) = doc.get(THEME) {
        match item.as_str().map(str::trim) {
            Some(name) if !name.is_empty() && !name.contains('/') => saved.theme = name.into(),
            _ => {
                wrong(item, "theme must be a name, like \"glass\"");
                saved.theme = before.theme.clone();
            }
        }
    }
    if let Some(item) = doc.get(MOTION) {
        saved.motion = match item.as_str() {
            Some("system") => MotionPref::System,
            Some("full") => MotionPref::Full,
            Some("reduced") => MotionPref::Reduced,
            _ => {
                wrong(item, "motion must be \"system\", \"full\" or \"reduced\"");
                before.motion
            }
        };
    }
    if let Some(item) = doc.get(PHOTOS) {
        saved.artist_photos = item.as_bool().unwrap_or_else(|| {
            wrong(item, "artist_photos must be true or false");
            before.artist_photos
        });
    }
    Read { saved, folders, problems }
}

fn folder_list(item: &Item) -> Result<Vec<String>, &'static str> {
    let names = item.as_array().and_then(|a| a.iter().map(|d| d.as_str()).collect::<Option<Vec<_>>>());
    let names = names.ok_or("music_dirs must be a list of folders, like [\"~/Music\"]")?;
    // Another folder each time, depending on where Phlow was started.
    if names.iter().any(|d| *d != "~" && !d.starts_with("~/") && !d.starts_with('/')) {
        return Err("a music folder must start with ~/ or /");
    }
    Ok(names.into_iter().map(str::to_string).collect())
}

/// The config file: `$XDG_CONFIG_HOME/phlow/config.toml`, else
/// `~/.config/phlow/config.toml`.
pub fn path(home: &Path) -> PathBuf {
    config_dir(home).join("config.toml")
}

/// `$XDG_CONFIG_HOME/phlow`, else `~/.config/phlow`.
pub fn config_dir(home: &Path) -> PathBuf {
    match std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        Some(dir) => PathBuf::from(dir).join("phlow"),
        None => home.join(".config/phlow"),
    }
}

/// `$XDG_DATA_HOME/phlow`, else `~/.local/share/phlow`.
pub fn data_dir(home: &Path) -> PathBuf {
    match std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        Some(dir) => PathBuf::from(dir).join("phlow"),
        None => home.join(".local/share/phlow"),
    }
}

/// Expands a leading `~` to `home`.
pub fn expand(path: &str, home: &Path) -> PathBuf {
    if path == "~" {
        home.to_path_buf()
    } else if let Some(rest) = path.strip_prefix("~/") {
        // What begins with a slash would not be joined, but taken by itself.
        home.join(rest.trim_start_matches('/'))
    } else {
        PathBuf::from(path)
    }
}

/// `path` as it is written in the file: short, where it is in `home`. `None` if
/// its name is not text.
pub fn written(path: &Path, home: &Path) -> Option<String> {
    match path.strip_prefix(home) {
        Ok(rest) if rest.as_os_str().is_empty() => Some("~".into()),
        Ok(rest) => Some(format!("~/{}", rest.to_str()?)),
        Err(_) => path.to_str().map(str::to_string),
    }
}

fn line_col(text: &str, offset: usize) -> (usize, usize) {
    let before = &text[..text.floor_char_boundary(offset)];
    let line = before.matches('\n').count() + 1;
    let col = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
    (line, col)
}
