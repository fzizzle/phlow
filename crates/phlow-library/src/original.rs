//! Finds the picture that a stored cover was made from.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use xxhash_rust::xxh3::xxh3_128;

use crate::art::try_folder_cover;
use crate::ids::CoverKey;
use crate::snapshot::Snapshot;
use crate::tags::read_front_cover;

/// Remembers missing originals per snapshot generation so evicted covers do not
/// re-read every song's tags until a newer snapshot arrives.
pub(crate) struct MissingOriginals {
    state: Mutex<(u64, HashSet<CoverKey>)>,
}

impl MissingOriginals {
    pub(crate) fn new() -> Self {
        Self { state: Mutex::new((0, HashSet::new())) }
    }

    pub(crate) fn find(&self, snap: &Snapshot, key: CoverKey, stop: &AtomicBool) -> Option<Vec<u8>> {
        self.find_with(
            snap,
            key,
            stop,
            |song| read_front_cover(song).map_err(|_| ()),
            |dir| match try_folder_cover(dir) {
                Ok(Some(path)) => std::fs::read(path).map(Some).map_err(|_| ()),
                Ok(None) => Ok(None),
                Err(_) => Err(()),
            },
        )
    }

    fn find_with(
        &self,
        snap: &Snapshot,
        key: CoverKey,
        stop: &AtomicBool,
        mut read_song: impl FnMut(&Path) -> Result<Option<Vec<u8>>, ()>,
        mut read_folder: impl FnMut(&Path) -> Result<Option<Vec<u8>>, ()>,
    ) -> Option<Vec<u8>> {
        if stop.load(Ordering::Acquire) {
            return None;
        }
        {
            let mut g = self.state.lock().unwrap();
            if snap.generation > g.0 {
                g.0 = snap.generation;
                g.1.clear();
            } else if snap.generation == g.0 && g.1.contains(&key) {
                return None;
            }
        }
        match search_original(snap, key, stop, &mut read_song, &mut read_folder) {
            SearchOutcome::Found(bytes) => Some(bytes),
            SearchOutcome::Absent => {
                if !stop.load(Ordering::Acquire) {
                    let mut g = self.state.lock().unwrap();
                    if snap.generation > g.0 {
                        g.0 = snap.generation;
                        g.1.clear();
                        g.1.insert(key);
                    } else if snap.generation == g.0 {
                        g.1.insert(key);
                    }
                }
                None
            }
            SearchOutcome::Incomplete => None,
        }
    }
}

enum SearchOutcome {
    Found(Vec<u8>),
    /// Every song and folder was read cleanly and none held the original.
    Absent,
    /// Stopped early or at least one song or folder could not be read.
    Incomplete,
}

fn search_original(
    snap: &Snapshot,
    key: CoverKey,
    stop: &AtomicBool,
    read_song: &mut impl FnMut(&Path) -> Result<Option<Vec<u8>>, ()>,
    read_folder: &mut impl FnMut(&Path) -> Result<Option<Vec<u8>>, ()>,
) -> SearchOutcome {
    let matches = |bytes: Vec<u8>| (CoverKey(xxh3_128(&bytes)) == key).then_some(bytes);
    let mut unreadable = false;
    for album in snap.albums.iter().filter(|a| a.cover == Some(key)) {
        let songs: Vec<&Path> = album.tracks.iter().map(|&t| &*snap.tracks[t as usize].path).collect();
        let Some((first, others)) = songs.split_first() else { continue };
        if stop.load(Ordering::Acquire) {
            return SearchOutcome::Incomplete;
        }
        match read_song(first) {
            Ok(Some(bytes)) => {
                if let Some(bytes) = matches(bytes) {
                    return SearchOutcome::Found(bytes);
                }
            }
            Ok(None) => {}
            Err(()) => unreadable = true,
        }
        let mut seen = HashSet::new();
        for dir in songs.iter().filter_map(|s| s.parent()).filter(|d| seen.insert(*d)) {
            if stop.load(Ordering::Acquire) {
                return SearchOutcome::Incomplete;
            }
            match read_folder(dir) {
                Ok(Some(bytes)) => {
                    if let Some(bytes) = matches(bytes) {
                        return SearchOutcome::Found(bytes);
                    }
                }
                Ok(None) => {}
                Err(()) => unreadable = true,
            }
        }
        for song in others {
            if stop.load(Ordering::Acquire) {
                return SearchOutcome::Incomplete;
            }
            match read_song(song) {
                Ok(Some(bytes)) => {
                    if let Some(bytes) = matches(bytes) {
                        return SearchOutcome::Found(bytes);
                    }
                }
                Ok(None) => {}
                Err(()) => unreadable = true,
            }
        }
    }
    if unreadable {
        SearchOutcome::Incomplete
    } else {
        SearchOutcome::Absent
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::AtomicUsize;

    use crate::ids::{AlbumId, ArtistId, TrackId};
    use crate::snapshot::{RawAlbum, RawArtist, RawTrack};
    use crate::tags::AudioFormat;

    fn snapshot_with_album(generation: u64, key: CoverKey) -> Snapshot {
        let artist = RawArtist {
            id: ArtistId(1),
            name: Arc::from("Artist"),
            sort_name: Arc::from("artist"),
        };
        let album = RawAlbum {
            id: AlbumId(1),
            title: Arc::from("Album"),
            artist: ArtistId(1),
            year: Some(2024),
            cover: Some(key),
            palette: None,
        };
        let tracks = (1..=3)
            .map(|i| RawTrack {
                id: TrackId(i),
                path: PathBuf::from(format!("/music/Album/0{i}.flac")).into(),
                title: Arc::from(format!("Track {i}")),
                artist: Arc::from("Artist"),
                album: AlbumId(1),
                track_no: Some(i as u32),
                disc_no: Some(1),
                year: Some(2024),
                original_year: None,
                genre: None,
                duration_ms: 180_000,
                format: AudioFormat::Flac,
            })
            .collect();
        Snapshot::from_parts(tracks, vec![album], vec![artist], generation)
    }

    #[test]
    fn missing_original_is_not_reread_until_next_snapshot() {
        let key = CoverKey(xxh3_128(b"original-bytes"));
        let misses = MissingOriginals::new();
        let stop = AtomicBool::new(false);
        let song_reads = AtomicUsize::new(0);
        let folder_reads = AtomicUsize::new(0);

        let snap1 = snapshot_with_album(1, key);
        assert!(misses
            .find_with(
                &snap1,
                key,
                &stop,
                |_| {
                    song_reads.fetch_add(1, Ordering::Relaxed);
                    Ok(None)
                },
                |_| {
                    folder_reads.fetch_add(1, Ordering::Relaxed);
                    Ok(None)
                },
            )
            .is_none());
        assert_eq!(song_reads.load(Ordering::Relaxed), 3);
        assert_eq!(folder_reads.load(Ordering::Relaxed), 1);

        // Same snapshot generation: miss is remembered, so zero reads occur.
        assert!(misses
            .find_with(
                &snap1,
                key,
                &stop,
                |_| {
                    song_reads.fetch_add(1, Ordering::Relaxed);
                    Ok(None)
                },
                |_| {
                    folder_reads.fetch_add(1, Ordering::Relaxed);
                    Ok(None)
                },
            )
            .is_none());
        assert_eq!(song_reads.load(Ordering::Relaxed), 3, "must not re-read songs in same snapshot");
        assert_eq!(folder_reads.load(Ordering::Relaxed), 1, "must not re-read folder in same snapshot");

        // Next snapshot generation: miss is cleared and the cover is searched again.
        let snap2 = snapshot_with_album(2, key);
        let found = misses.find_with(
            &snap2,
            key,
            &stop,
            |_| {
                song_reads.fetch_add(1, Ordering::Relaxed);
                Ok(Some(b"original-bytes".to_vec()))
            },
            |_| {
                folder_reads.fetch_add(1, Ordering::Relaxed);
                Ok(None)
            },
        );
        assert_eq!(found.as_deref(), Some(&b"original-bytes"[..]));
        assert_eq!(song_reads.load(Ordering::Relaxed), 4);
    }

    #[test]
    fn stopped_search_does_not_cache_a_miss() {
        let key = CoverKey(xxh3_128(b"original-bytes"));
        let misses = MissingOriginals::new();
        let snap = snapshot_with_album(1, key);
        let stop = AtomicBool::new(true);
        let reads = AtomicUsize::new(0);

        assert!(misses
            .find_with(
                &snap,
                key,
                &stop,
                |_| {
                    reads.fetch_add(1, Ordering::Relaxed);
                    Ok(None)
                },
                |_| {
                    reads.fetch_add(1, Ordering::Relaxed);
                    Ok(None)
                },
            )
            .is_none());
        assert_eq!(reads.load(Ordering::Relaxed), 0, "stop flag must prevent any read");

        // Clearing stop on the same snapshot still searches (stopped lookup was not cached as a miss).
        stop.store(false, Ordering::Release);
        let found = misses.find_with(
            &snap,
            key,
            &stop,
            |_| {
                reads.fetch_add(1, Ordering::Relaxed);
                Ok(Some(b"original-bytes".to_vec()))
            },
            |_| Ok(None),
        );
        assert_eq!(found.as_deref(), Some(&b"original-bytes"[..]));
        assert_eq!(reads.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn unreadable_song_or_folder_is_not_cached_as_a_miss() {
        let key = CoverKey(xxh3_128(b"original-bytes"));
        let snap = snapshot_with_album(1, key);
        let stop = AtomicBool::new(false);

        // 1. One song cannot be read (e.g. unmounted disk); when it becomes readable in the same
        // snapshot, it is found.
        let misses = MissingOriginals::new();
        assert!(misses
            .find_with(&snap, key, &stop, |_| Err(()), |_| Ok(None))
            .is_none());
        let found = misses.find_with(
            &snap,
            key,
            &stop,
            |_| Ok(Some(b"original-bytes".to_vec())),
            |_| Ok(None),
        );
        assert_eq!(found.as_deref(), Some(&b"original-bytes"[..]));

        // 2. Folder cannot be read; when it becomes readable in the same snapshot, it is found.
        let misses = MissingOriginals::new();
        assert!(misses
            .find_with(&snap, key, &stop, |_| Ok(None), |_| Err(()))
            .is_none());
        let found = misses.find_with(
            &snap,
            key,
            &stop,
            |_| Ok(None),
            |_| Ok(Some(b"original-bytes".to_vec())),
        );
        assert_eq!(found.as_deref(), Some(&b"original-bytes"[..]));
    }
}
