//! Deterministic synthetic libraries for benches and engine tests. No files.
//!
//! Shape: about 11 tracks an album (6 to 16), about 1.8 albums an artist,
//! mixed-case and accented names, about 8% undated albums, 10% two-disc
//! albums and some tracks with no genre.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::db::{Db, DbError};
use crate::ids::{AlbumId, ArtistId, TrackId};
use crate::snapshot::{RawAlbum, RawArtist, RawTrack, Snapshot};
use crate::tags::AudioFormat;

const SYLLABLES: &[&str] = &[
    "ka", "lo", "mi", "ra", "ve", "to", "su", "ne", "li", "an", "el", "or", "ys", "bri", "dan",
    "gor", "hal", "jun", "mar", "pel", "quin", "sol", "tem", "vor", "wen", "zé", "lø", "mü", "ña",
    "çi", "år",
];
const GENRES: &[&str] = &[
    "Rock",
    "Pop",
    "Jazz",
    "Electronic",
    "Hip-Hop",
    "Classical",
    "Folk",
    "Soul",
    "Ambient",
    "Metal",
    "Blues",
    "Reggae",
    "Country",
    "Funk",
    "Indie",
    "Punk",
    "Disco",
    "House",
    "Techno",
    "Chanson",
];
const SMALL_WORDS: &[&str] = &["the", "of", "and", "in", "a", "my", "to", "for"];

/// xorshift64*: tiny, deterministic, good enough for shaped test data.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }

    fn pick<'a>(&mut self, xs: &[&'a str]) -> &'a str {
        xs[self.below(xs.len() as u64) as usize]
    }
}

fn word(rng: &mut Rng) -> String {
    let n = 1 + rng.below(3);
    let mut w: String = (0..n).map(|_| rng.pick(SYLLABLES)).collect();
    match rng.below(10) {
        0 => w = w.to_uppercase(),
        1..=2 => {}
        _ => {
            let mut c = w.chars();
            w = c
                .next()
                .map(|f| f.to_uppercase().chain(c).collect())
                .unwrap_or_default();
        }
    }
    w
}

fn phrase(rng: &mut Rng, max_words: u64) -> String {
    let n = 1 + rng.below(max_words);
    let mut parts = Vec::with_capacity(n as usize + 1);
    if rng.chance(12) {
        parts.push("The".to_string());
    }
    for i in 0..n {
        if i > 0 && rng.chance(20) {
            parts.push(rng.pick(SMALL_WORDS).to_string());
        }
        parts.push(word(rng));
    }
    if rng.chance(4) {
        parts.push(format!("{}", 1 + rng.below(20)));
    }
    parts.join(" ")
}

struct Generated {
    tracks: Vec<RawTrack>,
    albums: Vec<RawAlbum>,
    artists: Vec<RawArtist>,
}

fn generate(n_tracks: usize, seed: u64) -> Generated {
    let mut rng = Rng::new(seed);
    let mut tracks = Vec::with_capacity(n_tracks);
    let mut albums = Vec::with_capacity(n_tracks / 11 + 1);
    let mut artists: Vec<RawArtist> = Vec::with_capacity(n_tracks / 20 + 1);
    while tracks.len() < n_tracks {
        // A new artist for about 1 album in 1.8.
        let artist = if artists.is_empty() || rng.chance(56) {
            let id = ArtistId(artists.len() as i64 + 1);
            let name: Arc<str> = Arc::from(phrase(&mut rng, 3));
            artists.push(RawArtist {
                id,
                sort_name: name.clone(),
                name,
            });
            artists.len() - 1
        } else {
            rng.below(artists.len() as u64) as usize
        };
        let album_id = AlbumId(albums.len() as i64 + 1);
        let title: Arc<str> = Arc::from(phrase(&mut rng, 4));
        let year = (!rng.chance(8)).then(|| 1960 + rng.below(66) as i32);
        let original_year = year
            .filter(|_| rng.chance(10))
            .map(|y| y - rng.below(20) as i32);
        let discs = if rng.chance(10) { 2 } else { 1 };
        let genre: Option<Arc<str>> = (!rng.chance(10)).then(|| Arc::from(rng.pick(GENRES)));
        let count = (6 + rng.below(11) as usize).min(n_tracks - tracks.len());
        let artist_name = artists[artist].name.clone();
        for n in 0..count {
            let id = TrackId(tracks.len() as i64 + 1);
            let disc = if discs == 2 {
                Some(1 + (n * 2 / count) as u32)
            } else {
                None
            };
            let song = phrase(&mut rng, 4);
            let track_artist = if rng.chance(8) {
                Arc::from(phrase(&mut rng, 2))
            } else {
                artist_name.clone()
            };
            let path: PathBuf =
                format!("/synthetic/{artist_name}/{title}/{:02} {song}.flac", n + 1).into();
            tracks.push(RawTrack {
                id,
                path: Arc::from(path),
                title: Arc::from(song),
                artist: track_artist,
                album: album_id,
                track_no: Some(n as u32 + 1),
                disc_no: disc,
                year,
                original_year,
                genre: genre.clone(),
                duration_ms: 90_000 + rng.below(510_000),
                format: AudioFormat::Flac,
            });
        }
        albums.push(RawAlbum {
            id: album_id,
            title,
            artist: artists[artist].id,
            year,
            cover: None,
            palette: None,
        });
    }
    Generated {
        tracks,
        albums,
        artists,
    }
}

/// A snapshot of `n_tracks` generated tracks, the same for the same seed.
pub fn synthetic(n_tracks: usize, seed: u64) -> Snapshot {
    let g = generate(n_tracks, seed);
    Snapshot::assemble(g.tracks, g.albums, g.artists, seed)
}

/// Writes the same library `synthetic(n_tracks, seed)` holds into an empty
/// `db`, in one transaction, so `Snapshot::build` can be timed against it.
pub fn write_synthetic(db: &mut Db, n_tracks: usize, seed: u64) -> Result<(), DbError> {
    let g = generate(n_tracks, seed);
    let tx = db.conn_mut().transaction()?;
    {
        let mut ins =
            tx.prepare("INSERT INTO artist (id, key, name, sort_name) VALUES (?1, ?2, ?3, ?3)")?;
        for a in &g.artists {
            ins.execute((a.id.0, format!("synthetic:{}", a.id.0), &*a.name))?;
        }
        let mut ins = tx.prepare(
            "INSERT INTO album (id, key, title, artist_id, year) VALUES (?1, ?2, ?3, ?4, ?5)",
        )?;
        for a in &g.albums {
            ins.execute((
                a.id.0,
                format!("synthetic:{}", a.id.0),
                &*a.title,
                a.artist.0,
                a.year,
            ))?;
        }
        let mut file =
            tx.prepare("INSERT INTO file (id, path, size, mtime_ns) VALUES (?1, ?2, 1, 0)")?;
        let mut track = tx.prepare(
            "INSERT INTO track (id, file_id, title, artist, album_id, artist_id, track_no, disc_no,
                                year, original_year, genre, duration_ms, format, added_ns)
             VALUES (?1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 'flac', 0)",
        )?;
        let album_artist: Vec<i64> = g.albums.iter().map(|a| a.artist.0).collect();
        for t in &g.tracks {
            let path: &Path = &t.path;
            file.execute((t.id.0, path.to_string_lossy()))?;
            track.execute((
                t.id.0,
                &*t.title,
                &*t.artist,
                t.album.0,
                album_artist[t.album.0 as usize - 1],
                t.track_no,
                t.disc_no,
                t.year,
                t.original_year,
                t.genre.as_deref(),
                t.duration_ms as i64,
            ))?;
        }
    }
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deterministic_and_shaped() {
        let a = synthetic(5_000, 3);
        let b = synthetic(5_000, 3);
        assert_eq!(a.tracks.len(), 5_000);
        let titles = |s: &Snapshot| s.tracks.iter().map(|t| t.title.clone()).collect::<Vec<_>>();
        assert_eq!(titles(&a), titles(&b));
        assert_ne!(titles(&a), titles(&synthetic(5_000, 4)));
        let per_album = 5_000.0 / a.albums.len() as f64;
        assert!(
            (9.0..13.0).contains(&per_album),
            "{per_album} tracks an album"
        );
        let per_artist = a.albums.len() as f64 / a.artists.len() as f64;
        assert!(
            (1.5..2.2).contains(&per_artist),
            "{per_artist} albums an artist"
        );
        assert!(a.albums.iter().any(|x| x.year.is_none()));
        assert!(a.tracks.iter().any(|t| !t.title.is_ascii()));
    }

    #[test]
    fn database_copy_builds_the_same_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Db::open(dir.path()).unwrap();
        let art = crate::ArtStore::open(dir.path()).unwrap();
        write_synthetic(&mut db, 800, 5).unwrap();
        let from_db = Snapshot::build(&db, &art, 5).unwrap();
        let direct = synthetic(800, 5);
        let ids = |s: &Snapshot| {
            s.albums
                .iter()
                .map(|a| (a.id, a.tracks.clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(&from_db), ids(&direct));
        assert_eq!(from_db.artists.len(), direct.artists.len());
    }
}
