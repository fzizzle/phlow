//! The immutable library snapshot the UI reads every frame.
//!
//! Everything the UI needs per frame is precomputed here, off the UI thread:
//! albums and artists in display order, inverse ID maps, A to Z bucket starts,
//! one dense rank per track for every sortable column, and the folded search
//! blobs. Sorting compares only integer ranks; nothing collates at sort time.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rayon::prelude::*;

use crate::art::ArtStore;
use crate::db::{Db, DbError};
use crate::identity::names_someone;
use crate::ids::{AlbumId, ArtistId, CoverKey, TrackId};
use crate::palette::CoverPalette;
use crate::search::SearchIndex;
use crate::tags::AudioFormat;
use crate::text::{Bucket, Collator, bucket_of, fold, same_name};

/// Number of A to Z buckets: `#` plus 26 letters.
const BUCKETS: usize = 27;

/// A file as the last scan found it. The song of another file at the same path has another one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FileStamp {
    pub size: i64,
    pub mtime_ns: i64,
}

#[derive(Clone, Debug)]
pub struct TrackRow {
    pub id: TrackId,
    pub path: Arc<Path>,
    pub title: Arc<str>,
    pub artist: Arc<str>,
    /// Index into `Snapshot::albums`.
    pub album: u32,
    pub track_no: Option<u32>,
    pub disc_no: Option<u32>,
    pub year: Option<i32>,
    pub genre: Option<Arc<str>>,
    pub duration_ms: u64,
    pub format: AudioFormat,
    pub file: FileStamp,
}

#[derive(Clone, Debug)]
pub struct AlbumRow {
    pub id: AlbumId,
    pub title: Arc<str>,
    pub artist: Arc<str>,
    /// Index into `Snapshot::artists`.
    pub artist_idx: u32,
    pub year: Option<i32>,
    /// When it first came out, if a tag says so, or else `year`.
    pub original_year: Option<i32>,
    /// Track indices by disc, then track number, then title (missing numbers last).
    pub tracks: Vec<u32>,
    pub cover: Option<CoverKey>,
    pub palette: Option<CoverPalette>,
    pub bucket: Bucket,
    pub length_ms: u64,
}

#[derive(Clone, Debug)]
pub struct ArtistRow {
    pub id: ArtistId,
    pub name: Arc<str>,
    /// Album indices by original year (undated last), then title, then album ID.
    pub albums: Vec<u32>,
    pub bucket: Bucket,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Column {
    Title,
    Artist,
    Album,
    AlbumArtist,
    Year,
    Genre,
    Duration,
    /// Disc number, then track number.
    TrackNo,
}

impl Column {
    pub const ALL: [Column; 8] = [
        Column::Title,
        Column::Artist,
        Column::Album,
        Column::AlbumArtist,
        Column::Year,
        Column::Genre,
        Column::Duration,
        Column::TrackNo,
    ];

    fn index(self) -> usize {
        self as usize
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct SortKey {
    pub column: Column,
    pub descending: bool,
}

/// The Songs view's default order: album artist, year, album, disc and track.
pub const DEFAULT_SONGS_ORDER: [SortKey; 4] = [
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

/// A sequence of albums (slots) with its inverse map and A to Z bucket starts.
#[derive(Clone, Debug)]
pub struct Order {
    rows: Arc<[u32]>,
    /// Album index to slot; `u32::MAX` when the album is not in this order.
    slots: Arc<[u32]>,
    bucket_starts: [Option<u32>; BUCKETS],
}

impl Order {
    pub fn from_rows(rows: Vec<u32>, s: &Snapshot) -> Order {
        Order::over(rows, &s.albums)
    }

    fn over(rows: Vec<u32>, albums: &[AlbumRow]) -> Order {
        let mut slots = vec![u32::MAX; albums.len()];
        let mut bucket_starts = [None; BUCKETS];
        for (slot, &album) in rows.iter().enumerate() {
            let a = album as usize;
            if slots[a] == u32::MAX {
                slots[a] = slot as u32;
            }
            let b = &mut bucket_starts[albums[a].bucket.0 as usize % BUCKETS];
            if b.is_none() {
                *b = Some(slot as u32);
            }
        }
        Order {
            rows: rows.into(),
            slots: slots.into(),
            bucket_starts,
        }
    }

    pub fn rows(&self) -> &[u32] {
        &self.rows
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// The album index at `slot`.
    pub fn album(&self, slot: usize) -> Option<u32> {
        self.rows.get(slot).copied()
    }

    /// The slot holding `album`, if it is in this order.
    pub fn slot(&self, album: u32) -> Option<usize> {
        match self.slots.get(album as usize) {
            Some(&s) if s != u32::MAX => Some(s as usize),
            _ => None,
        }
    }

    /// The first slot whose album title is in bucket `b`.
    pub fn first(&self, b: Bucket) -> Option<usize> {
        self.bucket_starts.get(b.0 as usize)?.map(|s| s as usize)
    }
}

/// Dense ranks of one sortable column.
///
/// Present values rank `0..none` in ascending order (collator-equal strings
/// share a rank); a missing value ranks `none`, so it sorts last.
#[derive(Debug, Default)]
struct ColumnRanks {
    ranks: Vec<u32>,
    none: u32,
    /// Track indices by (rank, index): the single-key ascending order.
    ascending: Vec<u32>,
    /// Groups of equal rank in reverse, each still by index, missing values
    /// last: the single-key descending order.
    descending: Vec<u32>,
}

impl ColumnRanks {
    fn from_ranks(ranks: Vec<u32>, none: u32) -> ColumnRanks {
        let mut keyed: Vec<u64> = ranks
            .iter()
            .enumerate()
            .map(|(i, &r)| (u64::from(r) << 32) | i as u64)
            .collect();
        keyed.par_sort_unstable();
        let rank = |k: u64| (k >> 32) as u32;
        let present = keyed.partition_point(|&k| rank(k) != none);
        let mut descending = Vec::with_capacity(keyed.len());
        let mut end = present;
        while end > 0 {
            let r = rank(keyed[end - 1]);
            let start = keyed[..end].partition_point(|&k| rank(k) < r);
            descending.extend(keyed[start..end].iter().map(|&k| k as u32));
            end = start;
        }
        descending.extend(keyed[present..].iter().map(|&k| k as u32));
        let ascending = keyed.into_iter().map(|k| k as u32).collect();
        ColumnRanks {
            ranks,
            none,
            ascending,
            descending,
        }
    }

    /// Bits needed to hold every rank including `none`.
    fn bits(&self) -> u32 {
        u32::BITS - self.none.leading_zeros()
    }

    /// The rank as a sort key: reversed for descending, missing values still last.
    #[inline]
    fn key(&self, track: usize, descending: bool) -> u32 {
        let r = self.ranks[track];
        if descending && r != self.none {
            self.none - 1 - r
        } else {
            r
        }
    }
}

pub struct Snapshot {
    /// The stamp this snapshot was built for.
    pub generation: u64,
    /// Ascending by track ID.
    pub tracks: Vec<TrackRow>,
    /// In display order: bucket, then title by collator, then album ID.
    pub albums: Vec<AlbumRow>,
    /// In display order: bucket, then sort_name by collator, then artist ID.
    pub artists: Vec<ArtistRow>,
    /// The full album display order (the identity, since albums are stored in it).
    pub album_order: Arc<Order>,
    /// Precomputed opening album index (`choose_opening`).
    pub opening: Option<u32>,
    album_ids: HashMap<AlbumId, u32>,
    artist_ids: HashMap<ArtistId, u32>,
    /// What names each artist in the database, for who looks for their pictures.
    pub(crate) artist_keys: HashMap<ArtistId, Arc<str>>,
    /// The albums that no tag names. They are called like their folder.
    pub(crate) called_by_folder: HashSet<AlbumId>,
    artist_bucket_starts: [Option<u32>; BUCKETS],
    columns: Vec<ColumnRanks>,
    pub(crate) search: SearchIndex,
}

impl std::fmt::Debug for Snapshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Snapshot")
            .field("generation", &self.generation)
            .field("tracks", &self.tracks.len())
            .field("albums", &self.albums.len())
            .field("artists", &self.artists.len())
            .finish_non_exhaustive()
    }
}

/// Rows as read from the database (or generated), before ordering.
#[doc(hidden)]
#[derive(Clone, Debug)]
pub struct RawTrack {
    pub id: TrackId,
    pub path: Arc<Path>,
    pub title: Arc<str>,
    pub artist: Arc<str>,
    pub album: AlbumId,
    pub track_no: Option<u32>,
    pub disc_no: Option<u32>,
    pub year: Option<i32>,
    pub original_year: Option<i32>,
    pub genre: Option<Arc<str>>,
    pub duration_ms: u64,
    pub format: AudioFormat,
}

#[doc(hidden)]
#[derive(Clone, Debug)]
pub struct RawAlbum {
    pub id: AlbumId,
    pub title: Arc<str>,
    pub artist: ArtistId,
    pub year: Option<i32>,
    pub cover: Option<CoverKey>,
    pub palette: Option<CoverPalette>,
}

#[doc(hidden)]
#[derive(Clone, Debug)]
pub struct RawArtist {
    pub id: ArtistId,
    pub name: Arc<str>,
    pub sort_name: Arc<str>,
}

fn parse_format(s: Option<&str>) -> AudioFormat {
    match s {
        Some("mp3") => AudioFormat::Mp3,
        Some("flac") => AudioFormat::Flac,
        Some("ogg") => AudioFormat::Ogg,
        Some("opus") => AudioFormat::Opus,
        Some("m4a") => AudioFormat::M4a,
        Some("wav") => AudioFormat::Wav,
        _ => AudioFormat::Other,
    }
}

fn to_u32(v: Option<i64>) -> Option<u32> {
    v.and_then(|n| u32::try_from(n).ok())
}

fn to_i32(v: Option<i64>) -> Option<i32> {
    v.and_then(|n| i32::try_from(n).ok())
}

/// Shares one `Arc<str>` among equal strings.
#[derive(Default)]
struct Interner(HashMap<String, Arc<str>>);

impl Interner {
    fn get(&mut self, s: String) -> Arc<str> {
        if let Some(a) = self.0.get(&s) {
            return a.clone();
        }
        let a: Arc<str> = Arc::from(s.as_str());
        self.0.insert(s, a.clone());
        a
    }
}

/// `None` after every `Some`.
fn none_last<T: Ord>(a: &Option<T>, b: &Option<T>) -> Ordering {
    match (a, b) {
        (Some(x), Some(y)) => x.cmp(y),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

/// An artist of whom only some files have a MusicBrainz ID is there once with it
/// and once by name. The records of the second go to the first, if there is just
/// one with this name: two IDs are two people, and then nobody can say whose they are.
///
/// Returns who is somebody else now. That holds also for one who has no records left, since the
/// last of them got the ID.
fn join_listed_twice(
    tracks: &[RawTrack],
    albums: &mut [RawAlbum],
    artists: &[RawArtist],
    keys: &HashMap<ArtistId, Arc<str>>,
) -> HashMap<ArtistId, ArtistId> {
    let played: HashSet<AlbumId> = tracks.iter().map(|t| t.album).collect();
    let listed: HashSet<ArtistId> = albums.iter().filter(|a| played.contains(&a.id)).map(|a| a.artist).collect();
    // The key of an artist without an ID is the folded name.
    let mut named: HashMap<&str, &RawArtist> = HashMap::new();
    for a in artists {
        if let Some(name) = keys.get(&a.id).and_then(|k| k.strip_prefix("name:"))
            && names_someone(name)
        {
            named.insert(name, a);
        }
    }
    let mut joins: HashMap<ArtistId, Option<ArtistId>> = HashMap::new();
    let with_id = |a: &&RawArtist| listed.contains(&a.id) && keys.get(&a.id).is_some_and(|k| k.starts_with("mbid:"));
    for a in artists.iter().filter(with_id) {
        if let Some(twin) = named.get(fold(&a.name).as_str()).filter(|twin| same_name(&twin.name, &a.name)) {
            joins.entry(twin.id).and_modify(|to| *to = None).or_insert(Some(a.id));
        }
    }
    let joins: HashMap<ArtistId, ArtistId> = joins.into_iter().filter_map(|(from, to)| Some((from, to?))).collect();
    for album in albums {
        if let Some(to) = joins.get(&album.artist) {
            album.artist = *to;
        }
    }
    joins
}

impl Snapshot {
    /// Reads present tracks and their albums and artists in one read
    /// transaction, plus every album's palette in one query.
    pub fn build(db: &Db, art: &ArtStore, generation: u64) -> Result<Snapshot, DbError> {
        Self::build_with(db, &art.palettes()?, generation)
    }

    /// Like [`Self::build`], with the colours of the covers as far as they are known.
    pub(crate) fn build_with(
        db: &Db,
        palettes: &HashMap<CoverKey, CoverPalette>,
        generation: u64,
    ) -> Result<Snapshot, DbError> {
        let tx = db.conn().unchecked_transaction()?;
        let mut strings = Interner::default();

        let mut tracks = Vec::new();
        let mut files = Vec::new();
        {
            let mut stmt = tx.prepare(
                "SELECT t.id, f.path, t.title, t.artist, t.album_id, t.track_no, t.disc_no,
                        t.year, t.original_year, t.genre, t.duration_ms, t.format,
                        f.size, f.mtime_ns
                 FROM track t JOIN file f ON f.id = t.file_id
                 WHERE f.status = 'present' AND t.album_id IS NOT NULL",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(r) = rows.next()? {
                let path: String = r.get(1)?;
                let format: Option<String> = r.get(11)?;
                let id = TrackId(r.get(0)?);
                files.push((id, FileStamp { size: r.get(12)?, mtime_ns: r.get(13)? }));
                tracks.push(RawTrack {
                    id,
                    path: Arc::from(PathBuf::from(path)),
                    title: Arc::from(r.get::<_, String>(2)?),
                    artist: strings.get(r.get(3)?),
                    album: AlbumId(r.get(4)?),
                    track_no: to_u32(r.get(5)?),
                    disc_no: to_u32(r.get(6)?),
                    year: to_i32(r.get(7)?),
                    original_year: to_i32(r.get(8)?),
                    genre: r.get::<_, Option<String>>(9)?.map(|g| strings.get(g)),
                    duration_ms: r.get::<_, Option<i64>>(10)?.unwrap_or(0).max(0) as u64,
                    format: parse_format(format.as_deref()),
                });
            }
        }

        let mut albums = Vec::new();
        let mut called_by_folder = HashSet::new();
        // Those with the ID of a release may have a title or not. If it is that of the folder,
        // nobody knows.
        let mut releases: HashMap<AlbumId, Arc<str>> = HashMap::new();
        {
            let mut stmt = tx.prepare(
                "SELECT id, title, artist_id, year, cover_key, key FROM album WHERE artist_id IS NOT NULL",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(r) = rows.next()? {
                let cover: Option<Vec<u8>> = r.get(4)?;
                let (id, title) = (AlbumId(r.get(0)?), Arc::from(r.get::<_, String>(1)?));
                let key: String = r.get(5)?;
                if key.starts_with("folder:") {
                    called_by_folder.insert(id);
                } else if key.starts_with("mb:") {
                    releases.insert(id, Arc::clone(&title));
                }
                albums.push(RawAlbum {
                    id,
                    title,
                    artist: ArtistId(r.get(2)?),
                    year: to_i32(r.get(3)?),
                    cover: cover
                        .and_then(|b| <[u8; 16]>::try_from(b).ok())
                        .map(|b| CoverKey(u128::from_be_bytes(b))),
                    palette: None,
                });
            }
        }

        for t in &tracks {
            let folder = t.path.parent().and_then(Path::file_name);
            if releases.get(&t.album).is_some_and(|title| folder.is_some_and(|f| f.to_string_lossy() == **title)) {
                called_by_folder.insert(t.album);
            }
        }

        let mut artists = Vec::new();
        let mut artist_keys: HashMap<ArtistId, Arc<str>> = HashMap::new();
        {
            let mut stmt = tx.prepare("SELECT id, name, sort_name, key FROM artist")?;
            let mut rows = stmt.query([])?;
            while let Some(r) = rows.next()? {
                let name = strings.get(r.get(1)?);
                let raw_sort: String = r.get(2)?;
                let sort_name = if raw_sort.trim().is_empty() {
                    name.clone()
                } else {
                    strings.get(raw_sort)
                };
                let id = ArtistId(r.get(0)?);
                artist_keys.insert(id, Arc::from(r.get::<_, String>(3)?));
                artists.push(RawArtist {
                    id,
                    name,
                    sort_name,
                });
            }
        }
        tx.finish()?;

        for a in &mut albums {
            a.palette = a.cover.and_then(|k| palettes.get(&k).cloned());
        }

        let joins = join_listed_twice(&tracks, &mut albums, &artists, &artist_keys);
        let mut s = Snapshot::assemble(tracks, albums, artists, generation);
        for (id, file) in files {
            if let Some(row) = s.track_by_id(id) {
                s.tracks[row as usize].file = file;
            }
        }
        artist_keys.retain(|id, _| s.artist_ids.contains_key(id));
        s.artist_keys = artist_keys;
        s.called_by_folder = called_by_folder;
        for (old, now) in joins {
            if let Some(&row) = s.artist_ids.get(&now) {
                s.artist_ids.insert(old, row);
            }
        }
        Ok(s)
    }

    /// Test helper: assembles an in-memory snapshot from raw rows.
    #[doc(hidden)]
    pub fn from_parts(
        raw_tracks: Vec<RawTrack>,
        raw_albums: Vec<RawAlbum>,
        raw_artists: Vec<RawArtist>,
        generation: u64,
    ) -> Snapshot {
        Snapshot::assemble(raw_tracks, raw_albums, raw_artists, generation)
    }

    /// Orders rows, drops empty albums and artists, and precomputes ranks,
    /// bucket starts and search blobs.
    pub(crate) fn assemble(
        mut raw_tracks: Vec<RawTrack>,
        raw_albums: Vec<RawAlbum>,
        raw_artists: Vec<RawArtist>,
        generation: u64,
    ) -> Snapshot {
        let collator = Collator::new();
        let artist_pos: HashMap<ArtistId, usize> = raw_artists
            .iter()
            .enumerate()
            .map(|(i, a)| (a.id, i))
            .collect();

        // Albums whose artist exists, then tracks whose album exists, then albums with tracks.
        let mut album_pos: HashMap<AlbumId, usize> = raw_albums
            .iter()
            .enumerate()
            .filter(|(_, a)| artist_pos.contains_key(&a.artist))
            .map(|(i, a)| (a.id, i))
            .collect();
        raw_tracks.retain(|t| album_pos.contains_key(&t.album));
        raw_tracks.sort_unstable_by_key(|t| t.id);
        let mut has_tracks = vec![false; raw_albums.len()];
        for t in &raw_tracks {
            has_tracks[album_pos[&t.album]] = true;
        }
        album_pos.retain(|_, &mut i| has_tracks[i]);

        // Album display order.
        let mut album_list: Vec<usize> = album_pos.values().copied().collect();
        let album_bucket: Vec<Bucket> = raw_albums.iter().map(|a| bucket_of(&a.title)).collect();
        album_list.sort_by(|&x, &y| {
            let (a, b) = (&raw_albums[x], &raw_albums[y]);
            album_bucket[x]
                .cmp(&album_bucket[y])
                .then_with(|| collator.cmp(&a.title, &b.title))
                .then(a.id.cmp(&b.id))
        });
        let album_idx: HashMap<AlbumId, u32> = album_list
            .iter()
            .enumerate()
            .map(|(i, &p)| (raw_albums[p].id, i as u32))
            .collect();

        // Artist display order: artists with at least one album.
        let mut artist_used = vec![false; raw_artists.len()];
        for &p in &album_list {
            artist_used[artist_pos[&raw_albums[p].artist]] = true;
        }
        let mut artist_list: Vec<usize> =
            (0..raw_artists.len()).filter(|&i| artist_used[i]).collect();
        fn artist_sort_key(a: &RawArtist) -> &str {
            if a.sort_name.trim().is_empty() {
                &a.name
            } else {
                &a.sort_name
            }
        }
        let artist_bucket: Vec<Bucket> = raw_artists
            .iter()
            .map(|a| bucket_of(artist_sort_key(a)))
            .collect();
        artist_list.sort_by(|&x, &y| {
            let (a, b) = (&raw_artists[x], &raw_artists[y]);
            artist_bucket[x]
                .cmp(&artist_bucket[y])
                .then_with(|| collator.cmp(artist_sort_key(a), artist_sort_key(b)))
                .then(a.id.cmp(&b.id))
        });
        let artist_ids: HashMap<ArtistId, u32> = artist_list
            .iter()
            .enumerate()
            .map(|(i, &p)| (raw_artists[p].id, i as u32))
            .collect();

        // Albums, with per-album track lists and year facts.
        let mut albums: Vec<AlbumRow> = album_list
            .iter()
            .map(|&p| {
                let a = &raw_albums[p];
                let artist_idx = artist_ids[&a.artist];
                AlbumRow {
                    id: a.id,
                    title: a.title.clone(),
                    artist: raw_artists[artist_pos[&a.artist]].name.clone(),
                    artist_idx,
                    year: a.year,
                    original_year: None,
                    tracks: Vec::new(),
                    cover: a.cover,
                    palette: a.palette.clone(),
                    bucket: album_bucket[p],
                    length_ms: 0,
                }
            })
            .collect();
        let mut min_year: Vec<Option<i32>> = vec![None; albums.len()];
        let mut min_original: Vec<Option<i32>> = vec![None; albums.len()];
        let tracks: Vec<TrackRow> = raw_tracks
            .into_iter()
            .enumerate()
            .map(|(i, t)| {
                let ai = album_idx[&t.album];
                let a = &mut albums[ai as usize];
                a.tracks.push(i as u32);
                a.length_ms += t.duration_ms;
                let m = &mut min_year[ai as usize];
                *m = match (*m, t.year) {
                    (Some(x), Some(y)) => Some(x.min(y)),
                    (x, y) => x.or(y),
                };
                let m = &mut min_original[ai as usize];
                *m = match (*m, t.original_year) {
                    (Some(x), Some(y)) => Some(x.min(y)),
                    (x, y) => x.or(y),
                };
                TrackRow {
                    id: t.id,
                    path: t.path,
                    title: t.title,
                    artist: t.artist,
                    album: ai,
                    track_no: t.track_no,
                    disc_no: t.disc_no,
                    year: t.year,
                    genre: t.genre,
                    duration_ms: t.duration_ms,
                    format: t.format,
                    // Whoever reads the database fills it in.
                    file: FileStamp::default(),
                }
            })
            .collect();
        for (i, a) in albums.iter_mut().enumerate() {
            a.year = a.year.or(min_year[i]);
            a.tracks.sort_by(|&x, &y| {
                let (p, q) = (&tracks[x as usize], &tracks[y as usize]);
                none_last(&p.disc_no, &q.disc_no)
                    .then(none_last(&p.track_no, &q.track_no))
                    .then_with(|| collator.cmp(&p.title, &q.title))
                    .then(p.id.cmp(&q.id))
            });
        }

        // Artists, with albums by original year, then title, then ID.
        let original_year: Vec<Option<i32>> = (0..albums.len())
            .map(|i| min_original[i].or(albums[i].year))
            .collect();
        for (a, year) in albums.iter_mut().zip(&original_year) {
            a.original_year = *year;
        }
        let mut artists: Vec<ArtistRow> = artist_list
            .iter()
            .map(|&p| ArtistRow {
                id: raw_artists[p].id,
                name: raw_artists[p].name.clone(),
                albums: Vec::new(),
                bucket: artist_bucket[p],
            })
            .collect();
        for (i, a) in albums.iter().enumerate() {
            artists[a.artist_idx as usize].albums.push(i as u32);
        }
        for ar in &mut artists {
            ar.albums.sort_by(|&x, &y| {
                let (a, b) = (&albums[x as usize], &albums[y as usize]);
                none_last(&original_year[x as usize], &original_year[y as usize])
                    .then_with(|| collator.cmp(&a.title, &b.title))
                    .then(a.id.cmp(&b.id))
            });
        }

        let mut artist_bucket_starts = [None; BUCKETS];
        for (i, a) in artists.iter().enumerate() {
            let b = &mut artist_bucket_starts[a.bucket.0 as usize % BUCKETS];
            if b.is_none() {
                *b = Some(i as u32);
            }
        }

        let album_order = Arc::new(Order::over((0..albums.len() as u32).collect(), &albums));
        let opening = choose_opening_from_albums(&albums);
        let album_ids = albums
            .iter()
            .enumerate()
            .map(|(i, a)| (a.id, i as u32))
            .collect();
        let (columns, search) = rayon::join(
            || column_ranks(&tracks, &albums),
            || SearchIndex::build(&tracks, &albums, &artists),
        );

        let mut s = Snapshot {
            generation,
            tracks,
            albums,
            artists,
            album_order,
            opening,
            album_ids,
            artist_ids,
            artist_keys: HashMap::new(),
            called_by_folder: HashSet::new(),
            artist_bucket_starts,
            columns,
            search,
        };
        let default_order = s.sorted_tracks(&DEFAULT_SONGS_ORDER);
        s.search.set_track_order(&default_order);
        s
    }

    pub fn album_by_id(&self, id: AlbumId) -> Option<u32> {
        self.album_ids.get(&id).copied()
    }

    pub fn track_by_id(&self, id: TrackId) -> Option<u32> {
        self.tracks
            .binary_search_by_key(&id, |t| t.id)
            .ok()
            .map(|i| i as u32)
    }

    /// The row of an artist. Who was listed without a MusicBrainz ID before is found under the
    /// one that has it now, whose `id` is another.
    pub fn artist_by_id(&self, id: ArtistId) -> Option<u32> {
        self.artist_ids.get(&id).copied()
    }

    /// The albums of `artist` (an index into `artists`) in its own order.
    pub fn artist_order(&self, artist: u32) -> Order {
        Order::over(self.artists[artist as usize].albums.clone(), &self.albums)
    }

    pub fn first_in_bucket_albums(&self, b: Bucket) -> Option<u32> {
        self.album_order.first(b).map(|s| s as u32)
    }

    pub fn first_in_bucket_artists(&self, b: Bucket) -> Option<u32> {
        *self.artist_bucket_starts.get(b.0 as usize)?
    }

    /// Track indices sorted by `keys` (missing values last in either
    /// direction), ties broken by track ID. An empty key list gives ID order.
    pub fn sorted_tracks(&self, keys: &[SortKey]) -> Vec<u32> {
        let n = self.tracks.len();
        match keys {
            [] => (0..n as u32).collect(),
            [k] => self.sorted_single(*k),
            _ => {
                let cols: Vec<(&ColumnRanks, bool)> = keys
                    .iter()
                    .map(|k| (&self.columns[k.column.index()], k.descending))
                    .collect();
                let index_bits = u32::BITS - (n.max(1) as u32 - 1).leading_zeros();
                let key_bits: u32 = cols.iter().map(|(c, _)| c.bits()).sum();
                if key_bits + index_bits <= 64 {
                    sort_packed::<u64>(n, &cols, index_bits)
                } else if key_bits + index_bits <= 128 {
                    sort_packed::<u128>(n, &cols, index_bits)
                } else {
                    sort_by_comparator(n, &cols)
                }
            }
        }
    }

    fn sorted_single(&self, k: SortKey) -> Vec<u32> {
        let c = &self.columns[k.column.index()];
        if k.descending {
            c.descending.clone()
        } else {
            c.ascending.clone()
        }
    }
}

/// Selects the opening album index following the design draft's `chooseOpening()` rule.
///
/// Uses `AlbumRow.palette`'s `background` RGB colour as the album colour:
/// 1. Among indices in `floor(0.3n)..ceil(0.7n)` with cover art, palette and at least six
///    songs, pick the highest normalised RGB chroma (`max - min`) with hue in `180..=300` deg
///    and lightness `(max + min) / 2` in `0.12..=0.45` inclusive (first tie wins).
/// 2. Fall back to the largest RGB spread (`max - min`) among eligible albums in that
///    interval, breaking ties closest to `(n - 1) / 2` (first tie wins).
/// 3. Fall back to the first playable album in that interval, then the first playable album
///    anywhere, then the first album, or `None` when the snapshot has no albums.
pub fn choose_opening(s: &Snapshot) -> Option<u32> {
    choose_opening_from_albums(&s.albums)
}

fn choose_opening_from_albums(albums: &[AlbumRow]) -> Option<u32> {
    let n = albums.len();
    if n == 0 {
        return None;
    }
    let lo = ((n as f64) * 0.3).floor() as usize;
    let hi = (((n as f64) * 0.7).ceil() as usize).min(n);
    let mid = (n as f64 - 1.0) / 2.0;

    let mut deep: Option<u32> = None;
    let mut deep_c: f64 = -1.0;
    let mut best: Option<u32> = None;
    let mut best_spread: i32 = -1;
    let mut best_d: f64 = f64::INFINITY;

    for (i, a) in albums.iter().enumerate().take(hi).skip(lo) {
        if a.cover.is_none() || a.tracks.len() < 6 {
            continue;
        }
        let Some(pal) = &a.palette else {
            continue;
        };
        let [r8, g8, b8] = pal.background;
        let max_u8 = r8.max(g8).max(b8);
        let min_u8 = r8.min(g8).min(b8);
        let spread = i32::from(max_u8 - min_u8);
        let c = f64::from(spread) / 255.0;
        let l = (f64::from(max_u8) + f64::from(min_u8)) / 510.0;
        let hue = if spread == 0 {
            0.0
        } else {
            let r = f64::from(r8);
            let g = f64::from(g8);
            let b = f64::from(b8);
            let s = f64::from(spread);
            let raw = if max_u8 == r8 {
                ((g - b) / s).rem_euclid(6.0)
            } else if max_u8 == g8 {
                (b - r) / s + 2.0
            } else {
                (r - g) / s + 4.0
            };
            raw * 60.0
        };
        if (180.0..=300.0).contains(&hue) && (0.12..=0.45).contains(&l) && c > deep_c {
            deep = Some(i as u32);
            deep_c = c;
        }
        let d = (i as f64 - mid).abs();
        if spread > best_spread || (spread == best_spread && d < best_d) {
            best = Some(i as u32);
            best_spread = spread;
            best_d = d;
        }
    }

    if let Some(i) = deep {
        return Some(i);
    }
    if let Some(i) = best {
        return Some(i);
    }
    if let Some(i) = (lo..hi).find(|&i| !albums[i].tracks.is_empty()) {
        return Some(i as u32);
    }
    if let Some(i) = (0..n).find(|&i| !albums[i].tracks.is_empty()) {
        return Some(i as u32);
    }
    Some(0)
}

trait Packed: Copy + Ord + Send {
    fn from_u32(v: u32) -> Self;
    fn push(self, bits: u32, v: u32) -> Self;
    fn low_u32(self) -> u32;
}

impl Packed for u64 {
    fn from_u32(v: u32) -> Self {
        v as u64
    }
    fn push(self, bits: u32, v: u32) -> Self {
        if bits == 0 {
            self
        } else {
            (self << bits) | v as u64
        }
    }
    fn low_u32(self) -> u32 {
        self as u32
    }
}

impl Packed for u128 {
    fn from_u32(v: u32) -> Self {
        v as u128
    }
    fn push(self, bits: u32, v: u32) -> Self {
        if bits == 0 {
            self
        } else {
            (self << bits) | v as u128
        }
    }
    fn low_u32(self) -> u32 {
        self as u32
    }
}

/// The general path, for key lists too wide to pack.
fn sort_by_comparator(n: usize, cols: &[(&ColumnRanks, bool)]) -> Vec<u32> {
    let mut out: Vec<u32> = (0..n as u32).collect();
    out.par_sort_unstable_by(|&a, &b| {
        cols.iter()
            .map(|(c, d)| c.key(a as usize, *d).cmp(&c.key(b as usize, *d)))
            .find(|o| o.is_ne())
            .unwrap_or(Ordering::Equal)
            .then(a.cmp(&b))
    });
    out
}

/// Packs each track's rank tuple and index into one integer and sorts those:
/// the index makes the order total, so ties fall back to track ID.
fn sort_packed<K: Packed>(n: usize, cols: &[(&ColumnRanks, bool)], index_bits: u32) -> Vec<u32> {
    let mask = if index_bits >= 32 {
        u32::MAX
    } else {
        (1u32 << index_bits) - 1
    };
    let mut keyed: Vec<K> = (0..n)
        .into_par_iter()
        .map(|i| {
            let mut k = K::from_u32(0);
            for (c, d) in cols {
                k = k.push(c.bits(), c.key(i, *d));
            }
            k.push(index_bits, i as u32)
        })
        .collect();
    keyed.par_sort_unstable();
    keyed.into_iter().map(|k| k.low_u32() & mask).collect()
}

/// Dense collator ranks for optional strings, via sort keys: one key per
/// distinct string, then bytewise comparisons only.
fn string_ranks<'a>(values: impl Iterator<Item = Option<&'a str>>) -> (Vec<u32>, u32) {
    let collator = Collator::new();
    let mut ids: HashMap<&'a str, u32> = HashMap::new();
    let mut keys: Vec<u8> = Vec::new();
    let mut ends: Vec<usize> = Vec::new();
    let per_track: Vec<u32> = values
        .map(|v| match v {
            None => u32::MAX,
            Some(s) => *ids.entry(s).or_insert_with(|| {
                collator.sort_key(s, &mut keys);
                ends.push(keys.len());
                ends.len() as u32 - 1
            }),
        })
        .collect();
    let key = |d: u32| {
        let d = d as usize;
        &keys[if d == 0 { 0 } else { ends[d - 1] }..ends[d]]
    };
    let mut order: Vec<u32> = (0..ends.len() as u32).collect();
    order.sort_unstable_by(|&a, &b| key(a).cmp(key(b)));
    let mut dense = vec![0u32; ends.len()];
    let mut rank = 0u32;
    for (pos, &d) in order.iter().enumerate() {
        if pos > 0 && key(order[pos - 1]) != key(d) {
            rank += 1;
        }
        dense[d as usize] = rank;
    }
    let none = if ends.is_empty() { 0 } else { rank + 1 };
    (
        per_track
            .into_iter()
            .map(|d| {
                if d == u32::MAX {
                    none
                } else {
                    dense[d as usize]
                }
            })
            .collect(),
        none,
    )
}

/// Dense ranks for optional numbers.
fn numeric_ranks(values: Vec<Option<u64>>) -> (Vec<u32>, u32) {
    let mut distinct: Vec<u64> = values.iter().flatten().copied().collect();
    distinct.sort_unstable();
    distinct.dedup();
    let none = distinct.len() as u32;
    let ranks = values
        .into_iter()
        .map(|v| match v {
            Some(x) => distinct.binary_search(&x).expect("value is distinct") as u32,
            None => none,
        })
        .collect();
    (ranks, none)
}

fn column_ranks(tracks: &[TrackRow], albums: &[AlbumRow]) -> Vec<ColumnRanks> {
    Column::ALL
        .par_iter()
        .map(|&col| {
            let (ranks, none) = match col {
                Column::Title => string_ranks(tracks.iter().map(|t| Some(&*t.title))),
                Column::Artist => string_ranks(tracks.iter().map(|t| Some(&*t.artist))),
                Column::Album => string_ranks(
                    tracks
                        .iter()
                        .map(|t| Some(&*albums[t.album as usize].title)),
                ),
                Column::AlbumArtist => string_ranks(
                    tracks
                        .iter()
                        .map(|t| Some(&*albums[t.album as usize].artist)),
                ),
                Column::Genre => string_ranks(tracks.iter().map(|t| t.genre.as_deref())),
                Column::Year => numeric_ranks(
                    tracks
                        .iter()
                        .map(|t| t.year.map(|y| (i64::from(y) - i64::from(i32::MIN)) as u64))
                        .collect(),
                ),
                Column::Duration => {
                    numeric_ranks(tracks.iter().map(|t| Some(t.duration_ms)).collect())
                }
                Column::TrackNo => numeric_ranks(
                    tracks
                        .iter()
                        .map(|t| match (t.disc_no, t.track_no) {
                            (None, None) => None,
                            (d, n) => Some(
                                (u64::from(d.unwrap_or(u32::MAX)) << 32)
                                    | u64::from(n.unwrap_or(u32::MAX)),
                            ),
                        })
                        .collect(),
                ),
            };
            ColumnRanks::from_ranks(ranks, none)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::synthetic::synthetic;

    fn naive(s: &Snapshot, keys: &[SortKey]) -> Vec<u32> {
        let mut out: Vec<u32> = (0..s.tracks.len() as u32).collect();
        out.sort_by(|&a, &b| {
            keys.iter()
                .map(|k| {
                    let c = &s.columns[k.column.index()];
                    c.key(a as usize, k.descending)
                        .cmp(&c.key(b as usize, k.descending))
                })
                .find(|o| o.is_ne())
                .unwrap_or(Ordering::Equal)
                .then(s.tracks[a as usize].id.cmp(&s.tracks[b as usize].id))
        });
        out
    }

    #[test]
    fn fast_paths_match_a_plain_comparator_sort() {
        let s = synthetic(3_000, 7);
        let mut seed = 1u64;
        for len in 1..=6 {
            for _ in 0..12 {
                let keys: Vec<SortKey> = (0..len)
                    .map(|_| {
                        seed ^= seed << 13;
                        seed ^= seed >> 7;
                        seed ^= seed << 17;
                        SortKey {
                            column: Column::ALL[(seed % 8) as usize],
                            descending: seed & 256 != 0,
                        }
                    })
                    .collect();
                let expected = naive(&s, &keys);
                assert_eq!(s.sorted_tracks(&keys), expected, "keys {keys:?}");
                let cols: Vec<_> = keys
                    .iter()
                    .map(|k| (&s.columns[k.column.index()], k.descending))
                    .collect();
                assert_eq!(sort_by_comparator(s.tracks.len(), &cols), expected);
                assert_eq!(sort_packed::<u128>(s.tracks.len(), &cols, 32), expected);
            }
        }
    }

    #[test]
    fn string_ranks_share_collator_equal_values_and_put_none_last() {
        let (r, none) = string_ranks(["b", "A", "a", "B"].into_iter().map(Some).chain([None]));
        assert_eq!(r, [1, 0, 0, 1, 2]);
        assert_eq!(none, 2);
    }

    #[test]
    fn missing_values_sort_last_both_ways() {
        let c = ColumnRanks::from_ranks(vec![2, 0, 1, 2, 0], 2);
        assert_eq!(c.ascending, [1, 4, 2, 0, 3]);
        assert_eq!(c.descending, [2, 1, 4, 0, 3]);
        assert_eq!(c.key(0, true), 2);
        assert_eq!(c.key(1, true), 1);
    }

    #[test]
    fn choose_opening_fallbacks_and_ties() {
        // Empty snapshot -> None.
        let empty = synthetic(0, 1);
        assert_eq!(empty.opening, None);
        assert_eq!(choose_opening(&empty), None);

        // Synthetic snapshot has no covers -> falls back to first playable in floor(.3n)..ceil(.7n).
        let mut s = synthetic(120, 7);
        let lo = ((s.albums.len() as f64) * 0.3).floor() as usize;
        assert_eq!(s.opening, Some(lo as u32));

        // Clear tracks in central interval -> falls back to first playable anywhere (0).
        let hi = (((s.albums.len() as f64) * 0.7).ceil() as usize).min(s.albums.len());
        for a in &mut s.albums[lo..hi] {
            a.tracks.clear();
        }
        assert_eq!(choose_opening(&s), Some(0));

        // Clear all tracks -> falls back to first album (Some(0)).
        for a in &mut s.albums {
            a.tracks.clear();
        }
        assert_eq!(choose_opening(&s), Some(0));
    }

    #[test]
    fn choose_opening_first_tie_wins_for_deep_cool() {
        let mut s = synthetic(120, 11);
        let n = s.albums.len();
        let lo = ((n as f64) * 0.3).floor() as usize;
        let hi = (((n as f64) * 0.7).ceil() as usize).min(n);
        assert!(hi - lo >= 2);
        let pal = CoverPalette {
            background: [20, 60, 140], // hue 220, lightness 80/255 = 0.314, chroma 120/255
            primary: [246; 3],
            secondary: [198; 3],
            accent: [20, 60, 140],
            light: false,
            thumbhash: Vec::new(),
        };
        for (i, album) in s.albums.iter_mut().enumerate().skip(lo).take(2) {
            while album.tracks.len() < 6 {
                album.tracks.push(0);
            }
            album.cover = Some(CoverKey(i as u128 + 1));
            album.palette = Some(pal.clone());
        }
        assert_eq!(choose_opening(&s), Some(lo as u32));
    }
}
