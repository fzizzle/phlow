//! The music folders, as the library remembers them. The config says which they
//! are. Where it does not, they are those of the last time.

use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags, params};

use crate::db::{Db, DbError};

const KEY: &str = "folder:";

fn remembered(conn: &Connection) -> Result<Vec<PathBuf>, rusqlite::Error> {
    let mut stmt = conn.prepare("SELECT value FROM meta WHERE key GLOB ?1 ORDER BY key")?;
    let rows = stmt.query_map([format!("{KEY}*")], |r| r.get::<_, String>(0).map(PathBuf::from))?;
    rows.collect()
}

/// Writes down that `roots` are the folders, if others are written there.
pub(crate) fn remember(db: &mut Db, roots: &[PathBuf]) -> Result<(), DbError> {
    // One that is not text cannot stand in the config either.
    let roots: Vec<&str> = roots.iter().filter_map(|r| r.to_str()).collect();
    if remembered(db.conn())?.iter().map(|p| p.to_str().unwrap_or_default()).eq(roots.iter().copied()) {
        return Ok(());
    }
    let tx = db.conn_mut().transaction()?;
    tx.execute("DELETE FROM meta WHERE key GLOB ?1", [format!("{KEY}*")])?;
    for (i, root) in roots.iter().enumerate() {
        tx.execute("INSERT INTO meta (key, value) VALUES (?1, ?2)", params![format!("{KEY}{i:06}"), root])?;
    }
    Ok(tx.commit()?)
}

/// The music folders of the library in `data_dir`, for when nothing else says
/// which they are: those of the last time, or `usual` if it has none yet.
/// `None` if it has songs from elsewhere and does not know their folders, as one
/// from before they were remembered.
pub fn known_folders(data_dir: &Path, usual: &Path) -> Option<Vec<PathBuf>> {
    let file = data_dir.join("library.db");
    match file.try_exists() {
        Ok(true) => {}
        Ok(false) => return Some(vec![usual.to_path_buf()]),
        Err(_) => return None,
    }
    let look = || -> Result<Option<Vec<PathBuf>>, rusqlite::Error> {
        let conn = Connection::open_with_flags(&file, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
        let known = remembered(&conn)?;
        if !known.is_empty() {
            return Ok(Some(known));
        }
        let mut songs = conn.prepare("SELECT path FROM file WHERE status = 'present'")?;
        let mut songs = songs.query([])?;
        while let Some(song) = songs.next()? {
            if !Path::new(&song.get::<_, String>(0)?).starts_with(usual) {
                return Ok(None);
            }
        }
        Ok(Some(vec![usual.to_path_buf()]))
    };
    look().unwrap_or_else(|e| {
        eprintln!("phlow: {}: the music folders cannot be read: {e}", file.display());
        None
    })
}
