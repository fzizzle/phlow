//! Snapshot, sort and search budgets:
//! search at most 5 ms and one-column sort at most 1 ms at 200,000 tracks,
//! four keys at most 15 ms, and a 3,100-track build under 10 ms.

use std::hint::black_box;

use criterion::{Criterion, criterion_group, criterion_main};
use phlow_library::{
    ArtStore, Column, DEFAULT_SONGS_ORDER, Db, Snapshot, SortKey, search, synthetic,
    write_synthetic,
};

fn library(c: &mut Criterion) {
    let big = synthetic(200_000, 1);
    // A token that is in many titles and names, but not in most.
    let token = "mar";
    let hits = search(&big, token, usize::MAX);
    eprintln!(
        "synthetic(200_000, 1): {} albums, {} artists; \"{token}\" hits {} tracks, {} albums, {} artists",
        big.albums.len(),
        big.artists.len(),
        hits.tracks.len(),
        hits.albums.len(),
        hits.artists.len()
    );

    c.bench_function("search_one_token", |b| {
        b.iter(|| search(&big, black_box(token), 200))
    });
    c.bench_function("search_two_tokens", |b| {
        b.iter(|| search(&big, black_box("mar ka"), 200))
    });
    c.bench_function("sort_single_column", |b| {
        b.iter(|| {
            big.sorted_tracks(black_box(&[SortKey {
                column: Column::Title,
                descending: false,
            }]))
        })
    });
    c.bench_function("sort_single_column_descending", |b| {
        b.iter(|| {
            big.sorted_tracks(black_box(&[SortKey {
                column: Column::Title,
                descending: true,
            }]))
        })
    });
    c.bench_function("sort_four_keys", |b| {
        b.iter(|| big.sorted_tracks(black_box(&DEFAULT_SONGS_ORDER)))
    });

    let dir = tempfile::tempdir().unwrap();
    let mut db = Db::open(dir.path()).unwrap();
    let art = ArtStore::open(dir.path()).unwrap();
    write_synthetic(&mut db, 3_100, 1).unwrap();
    c.bench_function("snapshot_build_3100", |b| {
        b.iter(|| Snapshot::build(&db, &art, black_box(1)).unwrap())
    });
}

criterion_group!(benches, library);
criterion_main!(benches);
