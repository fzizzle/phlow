//! What is known about the pictures of the artists, in `art.db`.

use std::collections::HashMap;

use rusqlite::params;

use super::PhotoCredit;
use crate::art::{ArtStore, key_bytes};
use crate::ids::CoverKey;

/// The file in a music folder, and what it was when it was read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FolderFile {
    pub path: String,
    pub size: i64,
    pub mtime_ns: i64,
}

#[derive(Clone, Debug)]
pub(crate) struct FromFolder {
    pub file: FolderFile,
    /// `None` for a file that is no picture.
    pub cover: Option<CoverKey>,
}

#[derive(Clone, Debug)]
pub(crate) struct FromWeb {
    /// `None` if there was nothing.
    pub photo: Option<(CoverKey, PhotoCredit)>,
    /// When it was looked for, in seconds since 1970.
    pub looked: i64,
}

/// What is known about one artist.
#[derive(Clone, Debug, Default)]
pub(crate) struct Kept {
    pub folder: Option<FromFolder>,
    pub web: Option<FromWeb>,
}

fn cover_key(bytes: Option<Vec<u8>>) -> Option<CoverKey> {
    bytes.and_then(|b| <[u8; 16]>::try_from(b).ok()).map(|b| CoverKey(u128::from_be_bytes(b)))
}

impl ArtStore {
    /// By the key of the artist in the library.
    pub(crate) fn artist_photos(&self) -> Result<HashMap<String, Kept>, rusqlite::Error> {
        let mut stmt = self.conn.prepare(
            "SELECT artist, source, cover, author, licence, page, path, size, mtime_ns, looked FROM artist_photo",
        )?;
        let mut rows = stmt.query([])?;
        let mut all: HashMap<String, Kept> = HashMap::new();
        while let Some(r) = rows.next()? {
            let kept = all.entry(r.get(0)?).or_default();
            let cover = cover_key(r.get(2)?);
            if r.get_ref(1)?.as_str()? == "folder" {
                let file = FolderFile { path: r.get(6)?, size: r.get(7)?, mtime_ns: r.get(8)? };
                kept.folder = Some(FromFolder { file, cover });
            } else {
                let text = |i| Ok::<_, rusqlite::Error>(r.get::<_, Option<String>>(i)?.unwrap_or_default().into());
                let credit = PhotoCredit { author: text(3)?, licence: text(4)?, page: text(5)? };
                kept.web = Some(FromWeb { photo: cover.map(|c| (c, credit)), looked: r.get(9)? });
            }
        }
        Ok(all)
    }

    pub(crate) fn keep_from_folder(&self, artist: &str, it: &FromFolder, now: i64) -> Result<(), rusqlite::Error> {
        self.conn.execute(
            "INSERT OR REPLACE INTO artist_photo(artist, source, cover, path, size, mtime_ns, looked)
             VALUES(?1, 'folder', ?2, ?3, ?4, ?5, ?6)",
            params![artist, it.cover.map(key_bytes), it.file.path, it.file.size, it.file.mtime_ns, now],
        )?;
        Ok(())
    }

    pub(crate) fn forget_folder(&self, artist: &str) -> Result<(), rusqlite::Error> {
        self.conn.execute("DELETE FROM artist_photo WHERE artist = ?1 AND source = 'folder'", [artist])?;
        Ok(())
    }

    pub(crate) fn keep_from_web(&self, artist: &str, it: &FromWeb) -> Result<(), rusqlite::Error> {
        let (cover, credit) = it.photo.as_ref().map(|(c, credit)| (key_bytes(*c), credit)).unzip();
        self.conn.execute(
            "INSERT OR REPLACE INTO artist_photo(artist, source, cover, author, licence, page, looked)
             VALUES(?1, 'web', ?2, ?3, ?4, ?5, ?6)",
            params![
                artist,
                cover,
                credit.map(|c| &*c.author),
                credit.map(|c| &*c.licence),
                credit.map(|c| &*c.page),
                it.looked
            ],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_found_and_what_was_not_is_there_again() {
        let dir = tempfile::tempdir().unwrap();
        let credit = PhotoCredit { author: "A. Maker".into(), licence: "CC BY 4.0".into(), page: "https://x".into() };
        let file = FolderFile { path: "/m/a/artist.jpg".into(), size: 12, mtime_ns: 34 };
        {
            let store = ArtStore::open(dir.path()).unwrap();
            let web = FromWeb { photo: Some((CoverKey(7), credit.clone())), looked: 100 };
            store.keep_from_web("mbid:a", &web).unwrap();
            store.keep_from_web("name:b", &FromWeb { photo: None, looked: 200 }).unwrap();
            store.keep_from_folder("mbid:a", &FromFolder { file: file.clone(), cover: Some(CoverKey(9)) }, 1).unwrap();
        }
        let store = ArtStore::open(dir.path()).unwrap();
        let all = store.artist_photos().unwrap();
        assert_eq!(all["mbid:a"].web.as_ref().unwrap().photo, Some((CoverKey(7), credit)));
        let folder = all["mbid:a"].folder.as_ref().unwrap();
        assert_eq!((&folder.file, folder.cover), (&file, Some(CoverKey(9))));
        let none = all["name:b"].web.as_ref().unwrap();
        assert!(none.photo.is_none() && none.looked == 200 && all["name:b"].folder.is_none());

        store.forget_folder("mbid:a").unwrap();
        let all = store.artist_photos().unwrap();
        assert!(all["mbid:a"].folder.is_none() && all["mbid:a"].web.is_some());
    }
}
