use std::path::Path;

use rusqlite::Connection;

pub const SCHEMA_VERSION: i64 = 1;

#[derive(Debug)]
pub enum DbError {
    Sqlite(rusqlite::Error),
    Io(std::io::Error),
    /// The database was written by a newer schema than this build knows.
    TooNew { found: i64, supported: i64 },
}

impl std::fmt::Display for DbError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DbError::Sqlite(e) => write!(f, "library database error: {e}"),
            DbError::Io(e) => write!(f, "library database I/O error: {e}"),
            DbError::TooNew { found, supported } => {
                write!(f, "library schema {found} is newer than supported {supported}")
            }
        }
    }
}

impl std::error::Error for DbError {}

impl DbError {
    /// What went wrong, without saying that it was in the library: the covers have a file of
    /// their own.
    pub(crate) fn reason(&self) -> String {
        match self {
            DbError::Sqlite(e) => e.to_string(),
            DbError::Io(e) => e.to_string(),
            DbError::TooNew { .. } => self.to_string(),
        }
    }
}

impl From<rusqlite::Error> for DbError {
    fn from(e: rusqlite::Error) -> Self {
        DbError::Sqlite(e)
    }
}

impl From<std::io::Error> for DbError {
    fn from(e: std::io::Error) -> Self {
        DbError::Io(e)
    }
}

pub struct Db {
    conn: Connection,
}

impl Db {
    /// Opens (creating if needed) `library.db` inside `dir`.
    pub fn open(dir: &Path) -> Result<Db, DbError> {
        std::fs::create_dir_all(dir)?;
        let conn = Connection::open(dir.join("library.db"))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "cache_size", -32768)?;
        conn.pragma_update(None, "mmap_size", 268_435_456_i64)?;
        let mut db = Db { conn };
        db.migrate()?;
        Ok(db)
    }

    pub fn conn(&self) -> &Connection {
        &self.conn
    }

    pub fn conn_mut(&mut self) -> &mut Connection {
        &mut self.conn
    }

    fn migrate(&mut self) -> Result<(), DbError> {
        let has_meta: i64 = self.conn.query_row(
            "select count(*) from sqlite_master where type='table' and name='meta'",
            [],
            |r| r.get(0),
        )?;
        let current: Option<i64> = if has_meta == 1 {
            self.conn
                .query_row(
                    "select value from meta where key='schema_version'",
                    [],
                    |r| r.get(0),
                )
                .map(Some)
                .or_else(|e| match e {
                    rusqlite::Error::QueryReturnedNoRows => Ok(None),
                    e => Err(e),
                })?
        } else {
            None
        };
        match current {
            None => {
                let tx = self.conn.transaction()?;
                tx.execute_batch(SCHEMA_V1)?;
                tx.execute(
                    "insert into meta(key, value) values('schema_version', ?1)",
                    [SCHEMA_VERSION],
                )?;
                tx.commit()?;
                Ok(())
            }
            Some(v) if v <= SCHEMA_VERSION => Ok(()),
            Some(found) => Err(DbError::TooNew { found, supported: SCHEMA_VERSION }),
        }
    }
}

const SCHEMA_V1: &str = "
create table meta (
    key   text primary key,
    value
) without rowid;

create table artist (
    id        integer primary key,
    key       text not null unique,
    name      text not null,
    sort_name text not null,
    mbid      text
);

create table album (
    id        integer primary key,
    key       text not null unique,
    title     text not null,
    artist_id integer references artist(id),
    year      integer,
    cover_key blob,
    mbid      text
);

create table file (
    id       integer primary key,
    path     text not null unique,
    size     integer not null,
    mtime_ns integer not null,
    dev      integer not null default 0,
    inode    integer not null default 0,
    audio_hash blob,
    status   text not null default 'present' check (status in ('present', 'missing'))
);

create table track (
    id              integer primary key,
    file_id         integer not null unique references file(id) on delete cascade,
    title           text not null,
    artist          text not null,
    album_id        integer references album(id),
    artist_id       integer references artist(id),
    track_no        integer,
    disc_no         integer,
    year            integer,
    original_year   integer,
    genre           text,
    composer        text,
    mb_recording_id text,
    mb_release_track_id text,
    rg_track_gain   real,
    rg_track_peak   real,
    rg_album_gain   real,
    rg_album_peak   real,
    encoder_delay   integer,
    encoder_padding integer,
    duration_ms     integer,
    sample_rate     integer,
    bitrate_kbps    integer,
    format          text,
    added_ns        integer not null,
    cover_key       blob
);
create index track_by_album on track(album_id);
create index track_by_artist on track(artist_id);

create table track_stats (
    track_id       integer primary key references track(id) on delete cascade,
    play_count     integer not null default 0,
    skip_count     integer not null default 0,
    last_played_ns integer,
    rating         integer,
    loved          integer not null default 0 check (loved in (0, 1))
);

create table play_event (
    id         integer primary key,
    track_id   integer not null references track(id) on delete cascade,
    started_ns integer not null,
    played_ms  integer not null default 0,
    completed  integer not null default 0
);
create index play_event_track on play_event(track_id);

create table playlist (
    id       integer primary key,
    name     text not null,
    created_ns integer not null default 0,
    kind     text not null default 'static' check (kind in ('static', 'smart', 'folder')),
    rules    text,
    parent_id integer references playlist(id) on delete cascade
);

create table playlist_item (
    playlist_id integer not null references playlist(id) on delete cascade,
    position    integer not null,
    track_id    integer not null references track(id) on delete cascade,
    primary key (playlist_id, position)
);

create table track_artist (
    track_id  integer not null references track(id) on delete cascade,
    artist_id integer not null references artist(id),
    role      text not null check (role in ('artist', 'composer')),
    position  integer not null,
    primary key (track_id, artist_id, role)
);

create table album_artist (
    album_id  integer not null references album(id) on delete cascade,
    artist_id integer not null references artist(id),
    position  integer not null,
    primary key (album_id, artist_id)
);

create table device (
    id             integer primary key,
    uuid           text not null unique,
    label          text,
    model          text,
    capacity_bytes integer,
    last_seen_ns   integer
);

create table device_file (
    id        integer primary key,
    device_id integer not null references device(id) on delete cascade,
    path      text not null,
    size      integer,
    mtime_ns  integer,
    track_id  integer references track(id) on delete set null,
    managed   integer not null default 0 check (managed in (0, 1)),
    unique (device_id, path)
);
";
