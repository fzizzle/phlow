use crate::common;

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use phlow_library::{
    ArtStore, Column, Db, Snapshot, SortKey, bucket_of, matching_album_order, scan, search,
};

fn copy_dir_recursive(src: &Path, dst: &Path) {
    std::fs::create_dir_all(dst).unwrap();
    for entry in std::fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        let target = dst.join(entry.file_name());
        if path.is_dir() {
            copy_dir_recursive(&path, &target);
        } else {
            std::fs::copy(&path, &target).unwrap();
        }
    }
}

struct Lib {
    _dir: tempfile::TempDir,
    lib: PathBuf,
    db: Db,
    art: ArtStore,
}

impl Lib {
    fn scanned() -> Lib {
        let dir = tempfile::tempdir().unwrap();
        let lib = dir.path().join("lib");
        copy_dir_recursive(&common::fixture_root(), &lib);
        let db = Db::open(&dir.path().join("data")).unwrap();
        let art = ArtStore::open(&dir.path().join("data")).unwrap();
        let mut l = Lib {
            _dir: dir,
            lib,
            db,
            art,
        };
        l.rescan();
        l
    }

    fn rescan(&mut self) {
        scan(
            &mut self.db,
            &self.art,
            std::slice::from_ref(&self.lib),
            &AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();
    }

    fn build(&self, generation: u64) -> Snapshot {
        Snapshot::build(&self.db, &self.art, generation).unwrap()
    }
}

fn built() -> Snapshot {
    Lib::scanned().build(1)
}

fn built_twice_with_extra_album() -> (Snapshot, Snapshot) {
    let mut l = Lib::scanned();
    let s1 = l.build(1);
    // An untagged file in folder "Aardvark" becomes album "Aardvark", which sorts first.
    let extra = l.lib.join("Aardvark");
    std::fs::create_dir_all(&extra).unwrap();
    std::fs::copy(
        common::fixture_path("Loose/untagged.mp3"),
        extra.join("01.mp3"),
    )
    .unwrap();
    l.rescan();
    let s2 = l.build(2);
    (s1, s2)
}

fn titles(s: &Snapshot) -> Vec<&str> {
    s.albums.iter().map(|a| &*a.title).collect()
}

#[test]
fn albums_in_display_order() {
    let s = built();
    assert_eq!(
        titles(&s),
        ["Café", "Fixture One", "Fixture Two", "Loose", "Mix"]
    );
}

#[test]
fn album_tracks_in_disc_order() {
    let s = built();
    let two = s
        .albums
        .iter()
        .find(|a| &*a.title == "Fixture Two")
        .unwrap();
    let discs: Vec<_> = two
        .tracks
        .iter()
        .map(|&t| s.tracks[t as usize].disc_no)
        .collect();
    assert_eq!(discs, [Some(1), Some(2)]);
    let one = s
        .albums
        .iter()
        .find(|a| &*a.title == "Fixture One")
        .unwrap();
    let names: Vec<_> = one
        .tracks
        .iter()
        .map(|&t| &*s.tracks[t as usize].title)
        .collect();
    assert_eq!(names, ["Fixture One 1", "Fixture One 2", "Fixture One 3"]);
    assert_eq!(
        one.length_ms,
        one.tracks
            .iter()
            .map(|&t| s.tracks[t as usize].duration_ms)
            .sum::<u64>()
    );
    assert!(
        one.cover.is_some() && one.palette.is_some(),
        "covered album carries its palette"
    );
    let cafe = &s.albums[0];
    assert!(cafe.cover.is_none() && cafe.palette.is_none());
}

#[test]
fn search_folds_diacritics_and_ands_tokens() {
    let s = built();
    let h = search(&s, "naive", 10);
    assert_eq!(h.tracks.len(), 1);
    assert_eq!(&*s.tracks[h.tracks[0] as usize].title, "Naïve Song");
    assert_eq!(search(&s, "fixture two", 10).albums.len(), 1);
    assert!(search(&s, "fixture zzz", 10).tracks.is_empty());
    assert!(search(&s, "", 10).tracks.is_empty());
    assert!(search(&s, "   ", 10).albums.is_empty());
    // Artists match on their name, folded.
    let elan = search(&s, "ELAN", 10);
    assert_eq!(elan.artists.len(), 1);
    assert_eq!(&*s.artists[elan.artists[0] as usize].name, "Élan");
    // limit_each caps each list.
    assert_eq!(search(&s, "fixture", 2).tracks.len(), 2);
}

#[test]
fn search_matches_file_stem_and_year() {
    let s = built();
    // "untagged" is only the file stem of the untagged track (its title is also the stem).
    assert_eq!(search(&s, "untagged", 10).tracks.len(), 1);
    // Fixture One is dated 2001.
    assert_eq!(search(&s, "2001", 10).tracks.len(), 3);
}

#[test]
fn matching_album_order_includes_artist_albums() {
    let s = built();
    // "alpha" is not in any album title; it names the artist of Fixture One.
    let rows = matching_album_order(&s, "alpha");
    let names: Vec<_> = rows.iter().map(|&a| &*s.albums[a as usize].title).collect();
    assert_eq!(names, ["Fixture One"]);
    let rows = matching_album_order(&s, "fixture");
    assert_eq!(rows, [1, 2]);
    assert!(matching_album_order(&s, "").is_empty());
}

#[test]
fn ids_survive_rebuild() {
    let (s1, s2) = built_twice_with_extra_album();
    let id = s1.albums[0].id;
    assert_eq!(&*s2.albums[0].title, "Aardvark");
    assert_eq!(s2.album_by_id(id), Some(1));
    assert_eq!(s2.albums[s2.album_by_id(id).unwrap() as usize].id, id);
    for t in &s1.tracks {
        let i = s2.track_by_id(t.id).unwrap() as usize;
        assert_eq!(s2.tracks[i].path, t.path);
    }
    for a in &s1.artists {
        let i = s2.artist_by_id(a.id).unwrap() as usize;
        assert_eq!(s2.artists[i].name, a.name);
    }
    assert_eq!((s1.generation, s2.generation), (1, 2));
}

#[test]
fn bucket_jump() {
    let s = built();
    assert_eq!(s.first_in_bucket_albums(bucket_of("F")), Some(1));
    assert_eq!(s.first_in_bucket_albums(bucket_of("C")), Some(0));
    assert_eq!(s.first_in_bucket_albums(bucket_of("Z")), None);
    let a = s.first_in_bucket_artists(bucket_of("E")).unwrap();
    assert_eq!(&*s.artists[a as usize].name, "Élan");
}

#[test]
fn order_round_trip_and_bucket_starts() {
    let s = built();
    let o = &s.album_order;
    assert_eq!(o.len(), s.albums.len());
    assert_eq!(o.rows(), &[0, 1, 2, 3, 4]);
    for slot in 0..o.len() {
        let album = o.album(slot).unwrap();
        assert_eq!(o.slot(album), Some(slot));
    }
    assert_eq!(o.album(o.len()), None);
    assert_eq!(o.first(bucket_of("F")), Some(1));
    assert_eq!(o.first(bucket_of("M")), Some(4));
    assert_eq!(o.first(bucket_of("Q")), None);

    // An artist order holds only that artist's albums; the rest have no slot.
    let alpha = s.artists.iter().position(|a| &*a.name == "Alpha").unwrap() as u32;
    let ao = s.artist_order(alpha);
    assert_eq!(ao.len(), 1);
    assert_eq!(ao.album(0), Some(1));
    assert_eq!(ao.slot(1), Some(0));
    assert_eq!(ao.slot(0), None);
    assert_eq!(ao.first(bucket_of("F")), Some(0));
    assert_eq!(ao.first(bucket_of("C")), None);
}

#[test]
fn default_songs_order_and_single_column() {
    let s = built();
    let default = [
        SortKey {
            column: Column::AlbumArtist,
            descending: false,
        },
        SortKey {
            column: Column::Year,
            descending: false,
        },
        SortKey {
            column: Column::Album,
            descending: false,
        },
        SortKey {
            column: Column::TrackNo,
            descending: false,
        },
    ];
    let order = s.sorted_tracks(&default);
    assert_eq!(order.len(), s.tracks.len());
    let names: Vec<_> = order
        .iter()
        .map(|&t| &*s.tracks[t as usize].title)
        .collect();
    // Alpha (2001), Beta, Élan, Loose's "Unknown artist", Various Artists (Mix).
    assert_eq!(
        &names[..5],
        [
            "Fixture One 1",
            "Fixture One 2",
            "Fixture One 3",
            "Fixture Two 1",
            "Fixture Two 2"
        ]
    );
    assert_eq!(names[5], "Naïve Song");

    let by_title = s.sorted_tracks(&[SortKey {
        column: Column::Title,
        descending: false,
    }]);
    let t: Vec<_> = by_title
        .iter()
        .map(|&t| &*s.tracks[t as usize].title)
        .collect();
    let mut expected = t.clone();
    let c = phlow_library::Collator::new();
    expected.sort_by(|a, b| c.cmp(a, b));
    assert_eq!(t, expected);

    let desc = s.sorted_tracks(&[SortKey {
        column: Column::Title,
        descending: true,
    }]);
    let mut rev = by_title.clone();
    rev.reverse();
    assert_eq!(
        desc, rev,
        "titles are distinct, so descending is the exact reverse"
    );

    // Years: only Fixture One is dated; undated tracks sort last both ways.
    let up = s.sorted_tracks(&[SortKey {
        column: Column::Year,
        descending: false,
    }]);
    let down = s.sorted_tracks(&[SortKey {
        column: Column::Year,
        descending: true,
    }]);
    assert_eq!(s.tracks[up[0] as usize].year, Some(2001));
    assert_eq!(s.tracks[down[0] as usize].year, Some(2001));
    assert_eq!(s.tracks[*down.last().unwrap() as usize].year, None);
    // Ties break by track ID ascending in both directions.
    let undated_down: Vec<_> = down[3..].iter().map(|&t| s.tracks[t as usize].id).collect();
    let mut sorted = undated_down.clone();
    sorted.sort();
    assert_eq!(undated_down, sorted);

    assert!(
        s.sorted_tracks(&[])
            .iter()
            .copied()
            .eq(0..s.tracks.len() as u32)
    );
}

#[test]
fn missing_files_and_emptied_albums_excluded() {
    let mut l = Lib::scanned();
    std::fs::remove_file(l.lib.join("Various/Mix/01.mp3")).unwrap();
    std::fs::remove_file(l.lib.join("Various/Mix/02.mp3")).unwrap();
    std::fs::remove_file(l.lib.join("Alpha/Fixture One/02.mp3")).unwrap();
    l.rescan();
    let missing: i64 =
        l.db.conn()
            .query_row(
                "select count(*) from file where status='missing'",
                [],
                |r| r.get(0),
            )
            .unwrap();
    assert_eq!(missing, 3, "rows stay, marked missing");
    let s = l.build(3);
    assert_eq!(titles(&s), ["Café", "Fixture One", "Fixture Two", "Loose"]);
    assert_eq!(s.tracks.len(), 9 - 3);
    assert!(s.tracks.iter().all(|t| t.path.exists()));
    assert_eq!(s.albums[1].tracks.len(), 2);
    assert!(s.artists.iter().all(|a| !a.albums.is_empty()));
    assert!(!s.artists.iter().any(|a| a.name.contains("Various")));
    assert!(search(&s, "mix", 10).tracks.is_empty());
}

/// Raw rows for the artist-order test: one artist, four albums.
fn insert_album(
    db: &Db,
    artist: i64,
    id: i64,
    title: &str,
    year: Option<i32>,
    tracks: &[(Option<i32>, Option<i32>)],
) {
    let c = db.conn();
    c.execute(
        "insert into album(id, key, title, artist_id, year) values (?1, ?2, ?3, ?4, ?5)",
        (id, format!("k{id}"), title, artist, year),
    )
    .unwrap();
    for (n, (y, oy)) in tracks.iter().enumerate() {
        let fid = id * 100 + n as i64;
        c.execute(
            "insert into file(id, path, size, mtime_ns) values (?1, ?2, 1, 1)",
            (fid, format!("/nowhere/{title}/{n}.mp3")),
        )
        .unwrap();
        c.execute(
            "insert into track(id, file_id, title, artist, album_id, artist_id, track_no, year, original_year, duration_ms, format, added_ns)
             values (?1, ?1, ?2, 'Zed', ?3, ?4, ?5, ?6, ?7, 1000, 'mp3', 0)",
            (fid, format!("{title} {n}"), id, artist, n as i64 + 1, *y, *oy),
        )
        .unwrap();
    }
}

#[test]
fn artist_albums_by_original_year_then_title_undated_last() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path()).unwrap();
    let art = ArtStore::open(dir.path()).unwrap();
    db.conn()
        .execute(
            "insert into artist(id, key, name, sort_name) values (7, 'zed', 'Zed', 'Zed')",
            [],
        )
        .unwrap();
    insert_album(&db, 7, 1, "A Album", Some(1995), &[(Some(1995), None)]);
    // Reissued in 2005, first released 1990: original year wins.
    insert_album(
        &db,
        7,
        2,
        "B Album",
        Some(2005),
        &[(Some(2005), Some(1990)), (Some(2005), None)],
    );
    insert_album(&db, 7, 3, "D Album", None, &[(None, None)]);
    insert_album(&db, 7, 4, "C Album", None, &[(None, None)]);
    insert_album(&db, 7, 5, "a album", Some(1995), &[(Some(1995), None)]);
    let s = Snapshot::build(&db, &art, 9).unwrap();
    assert_eq!(s.artists.len(), 1);
    let names: Vec<_> = s.artists[0]
        .albums
        .iter()
        .map(|&a| &*s.albums[a as usize].title)
        .collect();
    // "A Album" and "a album" tie on year and collate equal at secondary strength: ID breaks it.
    assert_eq!(
        names,
        ["B Album", "A Album", "a album", "C Album", "D Album"]
    );
    let o = s.artist_order(0);
    assert_eq!(o.rows(), &s.artists[0].albums[..]);
    assert_eq!(s.albums[0].artist_idx, 0);
    assert_eq!(&*s.albums[0].artist, "Zed");
}

#[test]
fn artists_sort_and_bucket_by_sort_name() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path()).unwrap();
    let art = ArtStore::open(dir.path()).unwrap();
    let c = db.conn();
    c.execute(
        "insert into artist(id, key, name, sort_name) values (1, 'alpha', 'Alpha', 'Alpha')",
        [],
    )
    .unwrap();
    c.execute(
        "insert into artist(id, key, name, sort_name) values (2, 'beatles', 'The Beatles', 'Beatles, The')",
        [],
    )
    .unwrap();
    c.execute(
        "insert into artist(id, key, name, sort_name) values (3, 'charlie', 'Charlie', 'Charlie')",
        [],
    )
    .unwrap();
    c.execute(
        "insert into artist(id, key, name, sort_name) values (4, 'animals', 'The Animals', 'Animals, The')",
        [],
    )
    .unwrap();
    insert_album(&db, 1, 10, "Alpha One", Some(2000), &[(Some(2000), None)]);
    insert_album(&db, 2, 20, "Abbey Road", Some(1969), &[(Some(1969), None)]);
    insert_album(&db, 3, 30, "Charlie One", Some(2001), &[(Some(2001), None)]);
    insert_album(&db, 4, 40, "Animalism", Some(1966), &[(Some(1966), None)]);

    let s = Snapshot::build(&db, &art, 1).unwrap();
    let names: Vec<&str> = s.artists.iter().map(|a| &*a.name).collect();
    // Display names stay unchanged, ordered by sort_name: Alpha, Animals, The, Beatles, The, Charlie.
    assert_eq!(names, ["Alpha", "The Animals", "The Beatles", "Charlie"]);
    let beatles = s.artists.iter().find(|a| &*a.name == "The Beatles").unwrap();
    assert_eq!(beatles.bucket, bucket_of("B"));
    assert_eq!(s.first_in_bucket_artists(bucket_of("B")), Some(2));
    assert_eq!(s.first_in_bucket_artists(bucket_of("T")), None);
}

#[test]
#[ignore = "performance benchmark: run in release with --ignored --nocapture"]
fn bench_build_from_3150_scanned_files() {
    let dir = tempfile::tempdir().unwrap();
    let lib = dir.path().join("lib");
    for i in 0..350 {
        copy_dir_recursive(&common::fixture_root(), &lib.join(format!("copy_{i:03}")));
    }
    let mut db = Db::open(&dir.path().join("data")).unwrap();
    let art = ArtStore::open(&dir.path().join("data")).unwrap();
    scan(&mut db, &art, &[lib], &AtomicBool::new(false), &mut |_| {}).unwrap();
    let _ = Snapshot::build(&db, &art, 0).unwrap();
    let runs = 20;
    let mut best = std::time::Duration::MAX;
    let t0 = Instant::now();
    for g in 0..runs {
        let t = Instant::now();
        let s = Snapshot::build(&db, &art, g).unwrap();
        best = best.min(t.elapsed());
        assert_eq!(s.tracks.len(), 350 * 9);
    }
    eprintln!(
        "Snapshot::build from 3,150 scanned files: mean={:?} best={best:?}",
        t0.elapsed() / runs as u32
    );
}
