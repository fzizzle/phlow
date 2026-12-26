//! Shared test builders for `phlow-ui` integration tests.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use phlow_audio::{PlaybackStatus, QueueKey};
use phlow_library::{
    AlbumId, ArtStore, ArtistId, AudioFormat, CoverKey, CoverPalette, Db, RawAlbum, RawArtist,
    RawTrack, Snapshot, TrackId, scan,
};

fn fixture_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../phlow-library/tests/fixtures/lib")
}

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

/// The status of a valid occurrence: key 1, of track 1, at `position_ms` since `at`.
#[allow(dead_code)]
pub fn status(playing: bool, position_ms: u64, at: Instant, duration_ms: u64) -> PlaybackStatus {
    PlaybackStatus {
        key: Some(QueueKey(1)),
        track: Some(TrackId(1)),
        playing,
        position_ms,
        at,
        duration_ms,
        end_ms: None,
        volume: 0.68,
        muted: false,
        delay: Duration::ZERO,
    }
}

/// Builds a snapshot by scanning the fixture tree into a temporary directory.
#[allow(dead_code)]
pub fn built() -> Snapshot {
    let dir = tempfile::tempdir().unwrap();
    let lib = dir.path().join("lib");
    copy_dir_recursive(&fixture_root(), &lib);
    let data = dir.path().join("data");
    let mut db = Db::open(&data).unwrap();
    let art = ArtStore::open(&data).unwrap();
    scan(
        &mut db,
        &art,
        std::slice::from_ref(&lib),
        &AtomicBool::new(false),
        &mut |_| {},
    )
    .unwrap();
    Snapshot::build(&db, &art, 1).unwrap()
}

/// Helper to create a palette with a given background RGB colour.
#[allow(dead_code)]
pub fn palette_with_bg(bg: [u8; 3]) -> CoverPalette {
    CoverPalette {
        background: bg,
        primary: [246, 246, 246],
        secondary: [198, 207, 209],
        accent: bg,
        light: false,
        thumbhash: Vec::new(),
    }
}

/// Builds an in-memory snapshot with 8 playable albums in display order.
/// Artist A owns rows 1 and 6 in increasing release year order; every album has >= 2 songs.
#[allow(dead_code)]
pub fn catalogue() -> Snapshot {
    let artists = vec![
        RawArtist {
            id: ArtistId(1),
            name: Arc::from("Artist A"),
            sort_name: Arc::from("Artist A"),
        },
        RawArtist {
            id: ArtistId(2),
            name: Arc::from("Artist B"),
            sort_name: Arc::from("Artist B"),
        },
        RawArtist {
            id: ArtistId(3),
            name: Arc::from("Artist C"),
            sort_name: Arc::from("Artist C"),
        },
        RawArtist {
            id: ArtistId(4),
            name: Arc::from("Artist D"),
            sort_name: Arc::from("Artist D"),
        },
        RawArtist {
            id: ArtistId(5),
            name: Arc::from("Artist E"),
            sort_name: Arc::from("Artist E"),
        },
        RawArtist {
            id: ArtistId(6),
            name: Arc::from("Artist F"),
            sort_name: Arc::from("Artist F"),
        },
        RawArtist {
            id: ArtistId(7),
            name: Arc::from("Artist G"),
            sort_name: Arc::from("Artist G"),
        },
    ];

    // 8 albums in alphabetical display order:
    // 0: Amber (Artist B, 2000, 2 tracks)
    // 1: Blue (Artist A, 2001, 6 tracks, cover+palette)
    // 2: Coral (Artist C, 2002, 2 tracks)
    // 3: Deep Sea (Artist D, 2003, 6 tracks, deep cool blue palette)
    // 4: Echo (Artist E, 2004, 6 tracks, warm palette)
    // 5: Fjord (Artist F, 2005, 6 tracks, muted cool palette)
    // 6: Glass (Artist A, 2008, 3 tracks)
    // 7: Harbor (Artist G, 2010, 2 tracks)
    struct Spec {
        id: i64,
        title: &'static str,
        artist: i64,
        artist_name: &'static str,
        year: i32,
        track_count: usize,
        bg: Option<[u8; 3]>,
    }

    let specs = [
        Spec {
            id: 10,
            title: "Amber",
            artist: 2,
            artist_name: "Artist B",
            year: 2000,
            track_count: 2,
            bg: None,
        },
        Spec {
            id: 11,
            title: "Blue",
            artist: 1,
            artist_name: "Artist A",
            year: 2001,
            track_count: 6,
            bg: Some([20, 40, 120]),
        },
        Spec {
            id: 12,
            title: "Coral",
            artist: 3,
            artist_name: "Artist C",
            year: 2002,
            track_count: 2,
            bg: Some([180, 90, 60]),
        },
        Spec {
            id: 13,
            title: "Deep Sea",
            artist: 4,
            artist_name: "Artist D",
            year: 2003,
            track_count: 6,
            bg: Some([18, 52, 130]),
        },
        Spec {
            id: 14,
            title: "Echo",
            artist: 5,
            artist_name: "Artist E",
            year: 2004,
            track_count: 6,
            bg: Some([170, 80, 30]),
        },
        Spec {
            id: 15,
            title: "Fjord",
            artist: 6,
            artist_name: "Artist F",
            year: 2005,
            track_count: 6,
            bg: Some([50, 70, 95]),
        },
        Spec {
            id: 16,
            title: "Glass",
            artist: 1,
            artist_name: "Artist A",
            year: 2008,
            track_count: 3,
            bg: None,
        },
        Spec {
            id: 17,
            title: "Harbor",
            artist: 7,
            artist_name: "Artist G",
            year: 2010,
            track_count: 2,
            bg: None,
        },
    ];

    let mut albums = Vec::new();
    let mut tracks = Vec::new();
    let mut next_track_id = 100i64;

    for s in &specs {
        albums.push(RawAlbum {
            id: AlbumId(s.id),
            title: Arc::from(s.title),
            artist: ArtistId(s.artist),
            year: Some(s.year),
            cover: s.bg.map(|_| CoverKey(s.id as u128)),
            palette: s.bg.map(palette_with_bg),
        });
        for t in 1..=s.track_count {
            let tid = TrackId(next_track_id);
            next_track_id += 1;
            let title = format!("{} Song {}", s.title, t);
            let path: PathBuf = format!("/catalogue/{}/{:02}.flac", s.title, t).into();
            tracks.push(RawTrack {
                id: tid,
                path: Arc::from(path),
                title: Arc::from(title),
                artist: Arc::from(s.artist_name),
                album: AlbumId(s.id),
                track_no: Some(t as u32),
                disc_no: None,
                year: Some(s.year),
                original_year: Some(s.year),
                genre: Some(Arc::from("Electronic")),
                duration_ms: 180_000,
                format: AudioFormat::Flac,
            });
        }
    }

    Snapshot::from_parts(tracks, albums, artists, 1)
}

/// The same library, scanned again.
#[allow(dead_code)]
pub fn snapshot_with_generation(base: &Snapshot, generation: u64) -> Snapshot {
    let artists: Vec<RawArtist> = base
        .artists
        .iter()
        .map(|a| RawArtist {
            id: a.id,
            name: Arc::clone(&a.name),
            sort_name: Arc::clone(&a.name),
        })
        .collect();
    let albums: Vec<RawAlbum> = base
        .albums
        .iter()
        .map(|a| RawAlbum {
            id: a.id,
            title: Arc::clone(&a.title),
            artist: base.artists[a.artist_idx as usize].id,
            year: a.year,
            cover: a.cover,
            palette: a.palette.clone(),
        })
        .collect();
    let tracks: Vec<RawTrack> = base
        .tracks
        .iter()
        .map(|t| RawTrack {
            id: t.id,
            path: Arc::clone(&t.path),
            title: Arc::clone(&t.title),
            artist: Arc::clone(&t.artist),
            album: base.albums[t.album as usize].id,
            track_no: t.track_no,
            disc_no: t.disc_no,
            year: t.year,
            original_year: t.year,
            genre: t.genre.clone(),
            duration_ms: t.duration_ms,
            format: t.format,
        })
        .collect();
    Snapshot::from_parts(tracks, albums, artists, generation)
}

/// The library with a record before all others, which moves every index by one.
#[allow(dead_code)]
pub fn snapshot_with_prepended_album(base: &Snapshot, generation: u64) -> Snapshot {
    let mut artists: Vec<RawArtist> = base
        .artists
        .iter()
        .map(|a| RawArtist {
            id: a.id,
            name: Arc::clone(&a.name),
            sort_name: Arc::clone(&a.name),
        })
        .collect();
    let mut albums: Vec<RawAlbum> = base
        .albums
        .iter()
        .map(|a| RawAlbum {
            id: a.id,
            title: Arc::clone(&a.title),
            artist: base.artists[a.artist_idx as usize].id,
            year: a.year,
            cover: a.cover,
            palette: a.palette.clone(),
        })
        .collect();
    let mut tracks: Vec<RawTrack> = base
        .tracks
        .iter()
        .map(|t| RawTrack {
            id: t.id,
            path: Arc::clone(&t.path),
            title: Arc::clone(&t.title),
            artist: Arc::clone(&t.artist),
            album: base.albums[t.album as usize].id,
            track_no: t.track_no,
            disc_no: t.disc_no,
            year: t.year,
            original_year: t.year,
            genre: t.genre.clone(),
            duration_ms: t.duration_ms,
            format: t.format,
        })
        .collect();

    artists.push(RawArtist {
        id: ArtistId(99),
        name: Arc::from("Aardvark Band"),
        sort_name: Arc::from("Aardvark Band"),
    });
    albums.push(RawAlbum {
        id: AlbumId(99),
        title: Arc::from("Aardvark"),
        artist: ArtistId(99),
        year: Some(1999),
        cover: None,
        palette: None,
    });
    tracks.push(RawTrack {
        id: TrackId(999),
        path: Arc::from(PathBuf::from("/catalogue/Aardvark/01.flac")),
        title: Arc::from("Aardvark Intro"),
        artist: Arc::from("Aardvark Band"),
        album: AlbumId(99),
        track_no: Some(1),
        disc_no: None,
        year: Some(1999),
        original_year: Some(1999),
        genre: Some(Arc::from("Electronic")),
        duration_ms: 120_000,
        format: AudioFormat::Flac,
    });
    Snapshot::from_parts(tracks, albums, artists, generation)
}
