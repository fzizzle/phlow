//! Substring search over folded text blobs.
//!
//! Each list (tracks, albums, artists) has one blob: every entry is its
//! folded fields joined by `\n`, entries also separated by `\n`. Query tokens
//! come from `fold` split on spaces, so a token never contains `\n` and a hit
//! never spans two fields or two entries. The title (or name) is each entry's
//! first field, which makes the prefix test a `starts_with` on the entry.

use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;

use std::ops::Range;

use memchr::memmem::Finder;
use rayon::prelude::*;

use crate::find::{Found, Index};
use crate::snapshot::{AlbumRow, ArtistRow, Snapshot, TrackRow};
use crate::text::{fold, fold_into};

/// Entries one search task scans; larger blobs split across threads.
const CHUNK: usize = 16_384;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchHits {
    pub albums: Vec<u32>,
    pub artists: Vec<u32>,
    pub tracks: Vec<u32>,
    /// All of them in one order, from [`crate::find`]. [`search`] has none.
    pub best: Option<Vec<Found>>,
}

/// One field of a blob entry.
enum Field<'a> {
    /// Folded when written.
    Raw(&'a str),
    /// Already folded: copied as is.
    Folded(&'a str),
}

impl Field<'_> {
    fn write(&self, out: &mut String) {
        match self {
            Field::Raw(s) => fold_into(s, out),
            Field::Folded(s) => out.push_str(s),
        }
    }
}

#[derive(Debug, Default)]
struct Blob {
    text: String,
    /// Entry `i` is `text[starts[i]..starts[i + 1] - 1]`; the last start is `text.len() + 1`.
    starts: Vec<u32>,
    /// Length of each entry's first field.
    first_len: Vec<u32>,
}

impl Blob {
    fn with_capacity(entries: usize, bytes: usize) -> Blob {
        let mut starts = Vec::with_capacity(entries + 1);
        starts.push(0);
        Blob {
            text: String::with_capacity(bytes),
            starts,
            first_len: Vec::with_capacity(entries),
        }
    }

    /// Appends one entry: `first` and each of `rest` folded, or copied when
    /// already folded.
    fn push<'a>(&mut self, first: Field<'a>, rest: impl IntoIterator<Item = Field<'a>>) {
        let start = self.text.len();
        first.write(&mut self.text);
        self.first_len.push((self.text.len() - start) as u32);
        for field in rest {
            self.text.push('\n');
            field.write(&mut self.text);
        }
        self.text.push('\n');
        self.starts.push(self.text.len() as u32);
    }

    fn len(&self) -> usize {
        self.first_len.len()
    }

    fn entry(&self, i: usize) -> &[u8] {
        &self.text.as_bytes()[self.starts[i] as usize..self.starts[i + 1] as usize - 1]
    }

    fn first_field(&self, i: usize) -> &[u8] {
        let s = self.starts[i] as usize;
        &self.text.as_bytes()[s..s + self.first_len[i] as usize]
    }

    /// Entries containing every token, ascending.
    fn matching(&self, tokens: &[&str]) -> Vec<u32> {
        // The longest token drives the scan; the others are checked per entry.
        let Some((d, driver)) = tokens.iter().enumerate().max_by_key(|(_, t)| t.len()) else {
            return Vec::new();
        };
        let finder = Finder::new(driver.as_bytes());
        let others: Vec<Finder> = tokens
            .iter()
            .enumerate()
            .filter(|&(i, _)| i != d)
            .map(|(_, t)| Finder::new(t.as_bytes()))
            .collect();
        if self.len() <= CHUNK {
            return self.matching_in(0..self.len(), &finder, &others);
        }
        let chunks: Vec<_> = (0..self.len()).step_by(CHUNK).collect();
        chunks
            .into_par_iter()
            .map(|lo| self.matching_in(lo..(lo + CHUNK).min(self.len()), &finder, &others))
            .flatten_iter()
            .collect()
    }

    /// `matching` over the entries in `range`.
    fn matching_in(&self, range: Range<usize>, finder: &Finder, others: &[Finder]) -> Vec<u32> {
        let text = self.text.as_bytes();
        let end = self.starts[range.end] as usize;
        let starts = &self.starts[range.start..=range.end];
        let mut hits = Vec::new();
        let mut from = starts[0] as usize;
        while from < end {
            let Some(off) = finder.find(&text[from..end]) else {
                break;
            };
            let pos = (from + off) as u32;
            let e = range.start + starts.partition_point(|&s| s <= pos) - 1;
            if others.iter().all(|f| f.find(self.entry(e)).is_some()) {
                hits.push(e as u32);
            }
            // Skip the rest of this entry.
            from = self.starts[e + 1] as usize;
        }
        hits
    }

    /// Prefix hits first, then by `pos`; at most `limit`.
    fn ranked(
        &self,
        hits: Vec<u32>,
        query: &str,
        limit: usize,
        pos: impl Fn(u32) -> u32,
    ) -> Vec<u32> {
        let q = query.as_bytes();
        let mut keyed: Vec<u64> = hits
            .into_iter()
            .map(|e| {
                let substring_only = !self.first_field(e as usize).starts_with(q);
                (u64::from(substring_only) << 63) | (u64::from(pos(e)) << 32) | u64::from(e)
            })
            .collect();
        if keyed.len() > limit {
            if limit == 0 {
                return Vec::new();
            }
            keyed.select_nth_unstable(limit - 1);
            keyed.truncate(limit);
        }
        keyed.sort_unstable();
        keyed.into_iter().map(|k| k as u32).collect()
    }
}

/// Folded blobs for one snapshot, built once with it.
#[derive(Debug, Default)]
pub(crate) struct SearchIndex {
    tracks: Blob,
    albums: Blob,
    artists: Blob,
    /// Each track's position in the default Songs order.
    track_pos: Vec<u32>,
    /// For the forgiving search, from when it is first needed.
    names: OnceLock<Index>,
}

impl SearchIndex {
    /// The names of `s`, which this belongs to, taken apart.
    pub(crate) fn names(&self, s: &Snapshot) -> &Index {
        self.names.get_or_init(|| {
            let mut order = vec![0u32; self.track_pos.len()];
            for (t, &p) in self.track_pos.iter().enumerate() {
                order[p as usize] = t as u32;
            }
            Index::build(s, &order)
        })
    }

    /// Folds the blobs. Track ranking needs `set_track_order` afterwards.
    pub(crate) fn build(
        tracks_in: &[TrackRow],
        albums_in: &[AlbumRow],
        artists_in: &[ArtistRow],
    ) -> SearchIndex {
        // Album titles, artist names and genres repeat across tracks: fold each once.
        let mut folded: HashMap<&str, String> = HashMap::new();
        let mut albums = Blob::with_capacity(albums_in.len(), albums_in.len() * 40);
        let mut album_fields: Vec<(String, String)> = Vec::with_capacity(albums_in.len());
        for a in albums_in {
            let title = fold(&a.title);
            let artist = folded
                .entry(&*a.artist)
                .or_insert_with(|| fold(&a.artist))
                .clone();
            albums.push(Field::Folded(&title), [Field::Folded(&artist)]);
            album_fields.push((title, artist));
        }
        let mut artists = Blob::with_capacity(artists_in.len(), artists_in.len() * 20);
        for a in artists_in {
            artists.push(Field::Raw(&a.name), []);
        }
        let mut tracks = Blob::with_capacity(tracks_in.len(), tracks_in.len() * 96);
        let mut year = String::new();
        for t in tracks_in {
            for x in [Some(&*t.artist), t.genre.as_deref()].into_iter().flatten() {
                if !folded.contains_key(x) {
                    folded.insert(x, fold(x));
                }
            }
            let (album_title, album_artist) = &album_fields[t.album as usize];
            year.clear();
            if let Some(y) = t.year {
                use std::fmt::Write;
                let _ = write!(year, "{y}");
            }
            let stem = Path::new(&*t.path)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("");
            let genre = t.genre.as_deref().map_or("", |g| folded[g].as_str());
            tracks.push(
                Field::Raw(&t.title),
                [
                    Field::Folded(&folded[&*t.artist]),
                    Field::Folded(album_title),
                    Field::Folded(album_artist),
                    Field::Folded(genre),
                    Field::Folded(&year),
                    Field::Raw(stem),
                ],
            );
        }
        SearchIndex {
            tracks,
            albums,
            artists,
            track_pos: Vec::new(),
            names: OnceLock::new(),
        }
    }

    /// Ranks track hits by their position in `order` (the default Songs order).
    pub(crate) fn set_track_order(&mut self, order: &[u32]) {
        self.track_pos = vec![0u32; order.len()];
        for (p, &t) in order.iter().enumerate() {
            self.track_pos[t as usize] = p as u32;
        }
    }
}

/// The folded query; `None` when it is blank.
fn folded_query(query: &str) -> Option<String> {
    Some(fold(query)).filter(|q| !q.is_empty())
}

/// Albums, artists and tracks containing every whitespace-separated token of
/// `query` (folded). Each list puts title or name prefix hits first, then
/// display order (the default Songs order for tracks), and holds at most
/// `limit_each`. An empty query has no hits.
pub fn search(s: &Snapshot, query: &str, limit_each: usize) -> SearchHits {
    let Some(folded) = folded_query(query) else {
        return SearchHits::default();
    };
    let toks: Vec<&str> = folded.split(' ').collect();
    let ix = &s.search;
    let albums = ix
        .albums
        .ranked(ix.albums.matching(&toks), &folded, limit_each, |e| e);
    let artists = ix
        .artists
        .ranked(ix.artists.matching(&toks), &folded, limit_each, |e| e);
    let tracks = ix
        .tracks
        .ranked(ix.tracks.matching(&toks), &folded, limit_each, |e| {
            ix.track_pos[e as usize]
        });
    SearchHits {
        albums,
        artists,
        tracks,
        best: None,
    }
}

/// Albums whose title and artist contain every token, plus every album of
/// an artist whose name does, without duplicates, in display order.
/// An empty query gives no albums.
pub fn matching_album_order(s: &Snapshot, query: &str) -> Vec<u32> {
    let Some(folded) = folded_query(query) else {
        return Vec::new();
    };
    let toks: Vec<&str> = folded.split(' ').collect();
    let ix = &s.search;
    let mut wanted = vec![false; ix.albums.len()];
    for a in ix.albums.matching(&toks) {
        wanted[a as usize] = true;
    }
    for ar in ix.artists.matching(&toks) {
        for &a in &s.artists[ar as usize].albums {
            wanted[a as usize] = true;
        }
    }
    (0..wanted.len() as u32)
        .filter(|&a| wanted[a as usize])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blob(entries: &[&[&str]]) -> Blob {
        let mut b = Blob::with_capacity(entries.len(), 64);
        for e in entries {
            b.push(Field::Raw(e[0]), e[1..].iter().map(|f| Field::Raw(f)));
        }
        b
    }

    #[test]
    fn tokens_never_span_fields_or_entries() {
        let b = blob(&[&["ab", "cd"], &["ef"]]);
        assert!(b.matching(&["bc"]).is_empty());
        assert!(b.matching(&["de"]).is_empty());
        assert_eq!(b.matching(&["cd"]), [0]);
        assert_eq!(b.matching(&["ef"]), [1]);
    }

    #[test]
    fn every_token_must_appear() {
        let b = blob(&[&["Love Song", "Zed"], &["Song", "Love"], &["Love"]]);
        assert_eq!(b.matching(&["love", "song"]), [0, 1]);
        assert_eq!(b.matching(&["love"]), [0, 1, 2]);
    }

    #[test]
    fn chunked_scan_finds_every_entry_in_order() {
        let names: Vec<String> = (0..CHUNK * 3 + 5)
            .map(|i| format!("x{i} {}", i % 3))
            .collect();
        let mut b = Blob::with_capacity(names.len(), names.len() * 10);
        for n in &names {
            b.push(Field::Raw(n), []);
        }
        let hits = b.matching(&["2"]);
        let expected: Vec<u32> = (0..names.len() as u32)
            .filter(|&i| names[i as usize].contains('2'))
            .collect();
        assert_eq!(hits, expected);
        assert_eq!(b.matching(&["x"]).len(), names.len());
    }

    #[test]
    fn prefix_hits_rank_first_then_position() {
        let b = blob(&[&["Zebra love"], &["Love song"], &["Glove"], &["love"]]);
        let hits = b.matching(&["love"]);
        assert_eq!(b.ranked(hits.clone(), "love", 10, |e| e), [1, 3, 0, 2]);
        assert_eq!(b.ranked(hits.clone(), "love", 2, |e| e), [1, 3]);
        // Position reorders within each class.
        assert_eq!(b.ranked(hits.clone(), "love", 10, |e| 10 - e), [3, 1, 2, 0]);
        assert!(b.ranked(hits, "love", 0, |e| e).is_empty());
    }
}
