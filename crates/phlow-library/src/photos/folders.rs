//! `artist.jpg` and its like in the music folders.

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use super::store::FolderFile;
use crate::scan::absolutize;
use crate::snapshot::Snapshot;

const NAMES: [&str; 4] = ["artist.jpg", "artist.jpeg", "artist.png", "artist.webp"];

/// Whether a file of this name is taken for the picture of an artist.
pub(crate) fn is_picture_name(name: &str) -> bool {
    NAMES.iter().any(|wanted| name.eq_ignore_ascii_case(wanted))
}

/// A larger file is no picture of an artist.
const LARGEST: u64 = 64 * 1024 * 1024;

/// For each artist (an index into `snap.artists`) the folders in which every
/// record is theirs, the one that holds the most first. None is above the music
/// folders in `roots`.
pub(super) fn folders_of(snap: &Snapshot, roots: &[PathBuf]) -> HashMap<u32, Vec<PathBuf>> {
    let roots: Vec<PathBuf> = roots.iter().filter_map(|r| absolutize(r).ok()).collect();
    // `None` where the records of several artists are.
    let mut whose: HashMap<&Path, Option<u32>> = HashMap::new();
    let mut seen: HashSet<(&Path, u32)> = HashSet::new();
    for t in &snap.tracks {
        let Some(dir) = t.path.parent() else { continue };
        let artist = snap.albums[t.album as usize].artist_idx;
        if !seen.insert((dir, artist)) {
            continue;
        }
        for d in dir.ancestors().take_while(|d| roots.iter().any(|r| d.starts_with(r))) {
            // What is above has heard of this artist already, or is of several too.
            match whose.get_mut(d) {
                Some(owner) if owner.is_none() || *owner == Some(artist) => break,
                Some(owner) => *owner = None,
                None => {
                    whose.insert(d, Some(artist));
                }
            }
        }
    }
    let mut folders: HashMap<u32, Vec<PathBuf>> = HashMap::new();
    for (dir, owner) in whose {
        if let Some(artist) = owner {
            folders.entry(artist).or_default().push(dir.to_path_buf());
        }
    }
    for dirs in folders.values_mut() {
        dirs.sort_by_cached_key(|d| (d.components().count(), d.clone()));
    }
    folders
}

/// The picture in the first of `dirs` that has one. An error if a folder could not
/// be read and none of the others has one: then nobody knows.
pub(super) fn picture_in(dirs: &[PathBuf]) -> io::Result<Option<FolderFile>> {
    let mut unread = None;
    for dir in dirs {
        match picture(dir) {
            Ok(Some(file)) => return Ok(Some(file)),
            Ok(None) => {}
            Err(e) => unread = Some(e),
        }
    }
    unread.map_or(Ok(None), Err)
}

fn picture(dir: &Path) -> io::Result<Option<FolderFile>> {
    let mut best: Option<(usize, PathBuf)> = None;
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(rank) = name.to_str().and_then(|n| NAMES.iter().position(|w| n.eq_ignore_ascii_case(w))) else {
            continue;
        };
        if best.as_ref().is_none_or(|(r, _)| rank < *r) {
            best = Some((rank, entry.path()));
        }
    }
    let Some((_, path)) = best else { return Ok(None) };
    let meta = std::fs::metadata(&path)?;
    if !meta.is_file() || meta.len() > LARGEST {
        return Ok(None);
    }
    let mtime_ns = meta.modified()?.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos() as i64);
    Ok(Some(FolderFile { path: path.to_string_lossy().into_owned(), size: meta.len() as i64, mtime_ns }))
}
