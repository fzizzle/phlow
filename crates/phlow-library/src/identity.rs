//! Album and artist identity.

use std::path::Path;

use crate::tags::TagRecord;
use crate::text::{album_title_key, fold, strip_disc_suffix};

pub(crate) const VARIOUS: &str = "Various Artists";
const VARIOUS_ARTISTS_MBID: &str = "89ad4ac3-39f7-470e-963a-56509c546377";
const UNKNOWN: &str = "Unknown artist";

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum AlbumKey {
    /// MusicBrainz release ID.
    Release(String),
    /// Album artist key plus folded, disc-stripped title.
    Named { artist: String, title: String },
    /// Parent folder path, for files with no album tag.
    Folder(String),
}

impl AlbumKey {
    pub fn as_db_key(&self) -> String {
        match self {
            AlbumKey::Release(id) => format!("mb:{id}"),
            AlbumKey::Named { artist, title } => format!("named:{artist}\u{1f}{title}"),
            AlbumKey::Folder(path) => format!("folder:{path}"),
        }
    }
}

/// Artist identity: the MusicBrainz ID when present, else the folded name.
/// The MusicBrainz "Various Artists" special-purpose ID always maps to
/// `"name:various artists"` so compilations merge regardless of MBID tagging.
pub fn artist_key(name: &str, mbid: Option<&str>) -> String {
    match mbid.map(str::trim).filter(|m| !m.is_empty()) {
        Some(m) if m.eq_ignore_ascii_case(VARIOUS_ARTISTS_MBID) => {
            "name:various artists".to_string()
        }
        Some(m) => format!("mbid:{m}"),
        None => format!("name:{}", fold(name)),
    }
}

/// The ID that goes with the first of so many `names`. Where there are more IDs than names, a
/// name stands for several artists ("Hale & Bell"), and none of the IDs is that of all.
pub(crate) fn id_of_first(ids: &[String], names: usize) -> Option<&str> {
    ids.first().filter(|_| ids.len() <= names).map(String::as_str)
}

/// Whether a folded name is that of an artist, and not one that stands for many or none.
pub(crate) fn names_someone(folded: &str) -> bool {
    !matches!(folded, "" | "various artists" | "various" | "unknown artist" | "unknown")
}

fn non_empty(s: &Option<String>) -> Option<&str> {
    s.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

/// ALBUMARTIST, then "Various Artists" for compilations, then the first
/// ARTIST, then "Unknown artist".
pub fn album_artist(t: &TagRecord) -> String {
    if let Some(a) = non_empty(&t.album_artist) {
        return a.to_string();
    }
    if t.compilation {
        return VARIOUS.to_string();
    }
    first_artist(t).unwrap_or(UNKNOWN).to_string()
}

fn first_artist(t: &TagRecord) -> Option<&str> {
    t.artists.iter().map(|a| a.trim()).find(|a| !a.is_empty())
}

pub fn album_artist_key(t: &TagRecord) -> String {
    let name = album_artist(t);
    if non_empty(&t.album_artist).is_some() {
        artist_key(&name, id_of_first(&t.album_artist_mbids, 1))
    } else if t.compilation {
        artist_key(VARIOUS, None)
    } else if first_artist(t).is_some() {
        // Without an album artist, the first artist's ID is the only one we have.
        artist_key(&name, id_of_first(&t.artist_mbids, t.artists.len()))
    } else {
        artist_key(&name, None)
    }
}

pub fn album_key(t: &TagRecord, path: &Path) -> AlbumKey {
    if let Some(id) = non_empty(&t.mb_release_id) {
        return AlbumKey::Release(id.to_string());
    }
    match non_empty(&t.album) {
        Some(album) => AlbumKey::Named {
            artist: album_artist_key(t),
            title: album_title_key(album),
        },
        None => AlbumKey::Folder(
            path.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
        ),
    }
}

pub fn display_title(t: &TagRecord, path: &Path) -> String {
    match non_empty(&t.title) {
        Some(s) => s.to_string(),
        None => path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default(),
    }
}

/// The album tag with any disc marker removed, else the folder name.
pub fn display_album(t: &TagRecord, path: &Path) -> String {
    match non_empty(&t.album) {
        Some(a) => {
            let stripped = strip_disc_suffix(a).trim();
            if stripped.is_empty() { a.to_string() } else { stripped.to_string() }
        }
        None => path
            .parent()
            .and_then(|p| p.file_name())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default(),
    }
}

/// Sort name for the album artist.
pub fn sort_name(t: &TagRecord) -> String {
    if let Some(s) = non_empty(&t.album_artist_sort) {
        return s.to_string();
    }
    let name = album_artist(t);
    if first_artist(t) == Some(name.as_str())
        && let Some(s) = non_empty(&t.artist_sort)
    {
        return s.to_string();
    }
    name
}
