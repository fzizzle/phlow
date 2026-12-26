
use phlow_library::{Db, SCHEMA_VERSION};

#[test]
fn open_creates_schema_and_pragmas() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path()).unwrap();
    let c = db.conn();
    let v: i64 = c.query_row("select value from meta where key='schema_version'", [], |r| r.get(0)).unwrap();
    assert_eq!(v, SCHEMA_VERSION);
    let mode: String = c.query_row("pragma journal_mode", [], |r| r.get(0)).unwrap();
    assert_eq!(mode, "wal");
    let fk: i64 = c.query_row("pragma foreign_keys", [], |r| r.get(0)).unwrap();
    assert_eq!(fk, 1);
    for t in ["file", "track", "album", "artist", "track_stats", "play_event", "playlist", "playlist_item", "meta", "track_artist", "album_artist", "device", "device_file"] {
        let n: i64 = c.query_row("select count(*) from sqlite_master where type='table' and name=?1", [t], |r| r.get(0)).unwrap();
        assert_eq!(n, 1, "{t}");
    }
}

#[test]
fn reopen_keeps_data() {
    let dir = tempfile::tempdir().unwrap();
    {
        let db = Db::open(dir.path()).unwrap();
        db.conn().execute("insert into artist(key,name,sort_name) values('k','A','A')", []).unwrap();
    }
    let db = Db::open(dir.path()).unwrap();
    let n: i64 = db.conn().query_row("select count(*) from artist", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 1);
}
