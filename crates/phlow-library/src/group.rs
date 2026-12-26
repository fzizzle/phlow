//! Puts an album back together that its tags take apart.
//!
//! Without an album artist a song belongs to an album of its own artist, so a
//! soundtrack of thirty artists would be thirty albums. Songs that share a
//! folder and an album title are one album all the same, if nothing speaks
//! against it: none has an album artist, and no two have the same number. A
//! folder of loose songs from several "Greatest Hits" stays as it is.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, Transaction, params};

use crate::identity::{VARIOUS, artist_key};
use crate::tags::TagRecord;

/// In `meta`, once a library has been looked through as a whole. It has another name whenever
/// there is more to look for.
pub(crate) const DONE: &str = "albums_parted";

struct Song {
    track: i64,
    album: i64,
    artist: i64,
    artist_key: String,
    path: String,
    number: Option<(i64, i64)>,
}

/// Songs of one folder and one album title that are several albums.
pub(crate) struct Split {
    title: String,
    songs: Vec<Song>,
}

impl Split {
    pub(crate) fn songs(&self) -> impl Iterator<Item = &Path> {
        self.songs.iter().map(|s| Path::new(&s.path))
    }
}

/// All that may be such albums. A folder that is in `unread`, because not all its songs are known
/// yet, is left for later: what is decided here is decided on the whole folder.
pub(crate) fn split_albums(db: &Connection, unread: &HashSet<&Path>) -> Result<Vec<Split>, rusqlite::Error> {
    // By folder and folded title, which the key of an album ends with.
    let mut groups: HashMap<(String, String), Vec<Song>> = HashMap::new();
    {
        let mut stmt = db.prepare(
            "SELECT t.id, t.album_id, t.artist_id, a.key, f.path, t.disc_no, t.track_no, b.key
             FROM track t
             JOIN file f ON f.id = t.file_id
             JOIN album b ON b.id = t.album_id
             JOIN artist a ON a.id = t.artist_id
             WHERE f.status = 'present' AND b.key LIKE 'named:%'",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let (path, key): (String, String) = (r.get(4)?, r.get(7)?);
            let Some((_, title)) = key.rsplit_once('\u{1f}') else { continue };
            let Some(folder) = Path::new(&path).parent().filter(|p| !unread.contains(p)) else { continue };
            let folder = folder.to_string_lossy().into_owned();
            let (disc, number): (Option<i64>, Option<i64>) = (r.get(5)?, r.get(6)?);
            groups.entry((folder, title.to_owned())).or_default().push(Song {
                track: r.get(0)?,
                album: r.get(1)?,
                artist: r.get(2)?,
                artist_key: r.get(3)?,
                path,
                number: number.map(|n| (disc.unwrap_or(1), n)),
            });
        }
    }
    let split = groups.into_iter().filter(|(_, songs)| several(songs));
    Ok(split.map(|((_, title), songs)| Split { title, songs }).collect())
}

fn several(songs: &[Song]) -> bool {
    songs.iter().any(|s| s.album != songs[0].album)
}

/// Whether the album artist of a song is a guess, and not a tag. Only its file says so.
pub(crate) fn is_guess(tag: &TagRecord) -> bool {
    !tag.compilation && tag.album_artist.as_ref().is_none_or(|a| a.trim().is_empty())
}

/// Joins such albums, of the songs whose album artist is a guess. Returns those that gained or
/// lost a song.
pub(crate) fn join(tx: &Transaction<'_>, split: Vec<Split>, guesses: &HashSet<PathBuf>) -> Result<HashSet<i64>, rusqlite::Error> {
    let mut changed = HashSet::new();
    for Split { title, mut songs } in split {
        songs.retain(|s| guesses.contains(Path::new(&s.path)));
        let mut numbers = HashSet::new();
        if songs.is_empty() || !several(&songs) || !songs.iter().all(|s| s.number.is_some_and(|n| numbers.insert(n))) {
            continue;
        }
        // Whoever made more than half of it has the album, and the others are guests.
        let mut by: HashMap<i64, usize> = HashMap::new();
        for s in &songs {
            *by.entry(s.artist).or_default() += 1;
        }
        let main = songs.iter().find(|s| by[&s.artist] * 2 > songs.len());
        let (artist, artist_key) = match main {
            Some(s) => (s.artist, s.artist_key.clone()),
            None => {
                let key = artist_key(VARIOUS, None);
                let id = tx.query_row(
                    "INSERT INTO artist (key, name, sort_name) VALUES (?1, ?2, ?2)
                     ON CONFLICT(key) DO UPDATE SET key = excluded.key RETURNING id",
                    [key.as_str(), VARIOUS],
                    |r| r.get(0),
                )?;
                (id, key)
            }
        };
        let album: i64 = tx.query_row(
            "INSERT INTO album (key, title, artist_id) SELECT ?1, title, ?2 FROM album WHERE id = ?3
             ON CONFLICT(key) DO UPDATE SET artist_id = excluded.artist_id RETURNING id",
            params![format!("named:{artist_key}\u{1f}{title}"), artist, songs[0].album],
            |r| r.get(0),
        )?;
        tx.execute("DELETE FROM album_artist WHERE album_id = ?1", [album])?;
        tx.execute("INSERT INTO album_artist (album_id, artist_id, position) VALUES (?1, ?2, 0)", [album, artist])?;
        for s in songs.iter().filter(|s| s.album != album) {
            tx.execute("UPDATE track SET album_id = ?1 WHERE id = ?2", [album, s.track])?;
            changed.extend([album, s.album]);
        }
    }
    Ok(changed)
}

/// Songs without an album are one by their folder, as it is called seen from the music folder it
/// is in. Two music folders can both have one of that name, and those are two albums: whichever
/// was there first keeps the row, and the other gets one of its own, for good. Returns the albums
/// that gained or lost a song.
pub(crate) fn part_folders(tx: &Transaction<'_>) -> Result<HashSet<i64>, rusqlite::Error> {
    struct Loose {
        track: i64,
        album: i64,
        artist: Option<i64>,
    }
    let mut folders: Vec<(PathBuf, Vec<Loose>)> = Vec::new();
    {
        let mut stmt = tx.prepare(
            "SELECT t.id, t.album_id, t.artist_id, f.path
             FROM track t
             JOIN file f ON f.id = t.file_id
             JOIN album b ON b.id = t.album_id
             WHERE f.status = 'present' AND b.key GLOB 'folder:*'
             ORDER BY t.id",
        )?;
        let mut rows = stmt.query([])?;
        let mut at: HashMap<PathBuf, usize> = HashMap::new();
        while let Some(r) = rows.next()? {
            let path: String = r.get(3)?;
            let Some(dir) = Path::new(&path).parent() else { continue };
            let i = *at.entry(dir.to_path_buf()).or_insert_with(|| {
                folders.push((dir.to_path_buf(), Vec::new()));
                folders.len() - 1
            });
            folders[i].1.push(Loose { track: r.get(0)?, album: r.get(1)?, artist: r.get(2)? });
        }
    }
    // How many folders have songs in each.
    let mut shared: HashMap<i64, usize> = HashMap::new();
    for (_, songs) in &folders {
        for album in songs.iter().map(|s| s.album).collect::<HashSet<_>>() {
            *shared.entry(album).or_default() += 1;
        }
    }
    let mut changed = HashSet::new();
    let mut taken: HashSet<i64> = HashSet::new();
    for (dir, songs) in folders {
        // No path seen from a music folder begins with a slash, and this one does.
        let key = format!("folder:{}", dir.to_string_lossy());
        let given: Option<i64> =
            tx.query_row("SELECT id FROM album WHERE key = ?1", [&key], |r| r.get(0)).optional()?;
        let own = given.into_iter().chain(songs.iter().map(|s| s.album)).find(|a| !taken.contains(a));
        if let Some(own) = own.filter(|own| shared.get(own) == Some(&1) && songs.iter().all(|s| s.album == *own)) {
            taken.insert(own);
            continue;
        }
        let title = dir.file_name().unwrap_or_default().to_string_lossy();
        let artist = songs[0].artist;
        let own = match own {
            Some(own) => {
                // It may be called after the other one.
                tx.execute("UPDATE album SET title = ?1, artist_id = ?2 WHERE id = ?3", params![title, artist, own])?;
                own
            }
            None => tx.query_row(
                "INSERT INTO album (key, title, artist_id) VALUES (?1, ?2, ?3)
                 ON CONFLICT(key) DO UPDATE SET title = excluded.title, artist_id = excluded.artist_id RETURNING id",
                params![key, title, artist],
                |r| r.get(0),
            )?,
        };
        taken.insert(own);
        changed.insert(own);
        tx.execute("DELETE FROM album_artist WHERE album_id = ?1", [own])?;
        tx.execute("INSERT INTO album_artist (album_id, artist_id, position) VALUES (?1, ?2, 0)", params![own, artist])?;
        for s in songs.iter().filter(|s| s.album != own) {
            tx.execute("UPDATE track SET album_id = ?1 WHERE id = ?2", [own, s.track])?;
            changed.insert(s.album);
        }
    }
    Ok(changed)
}
