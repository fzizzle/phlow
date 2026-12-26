use crate::common;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use image::{Rgba, RgbaImage};
use lofty::config::WriteOptions;
use lofty::picture::{MimeType, Picture, PictureType};
use lofty::prelude::*;
use lofty::probe::Probe;
use lofty::tag::{ItemKey, Tag, TagType};
use phlow_library::{ArtStore, CoverKey, Db, ScanProgress, VariantSize, scan};

fn setup() -> (tempfile::TempDir, Db, ArtStore) {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("data")).unwrap();
    let art = ArtStore::open(&dir.path().join("data")).unwrap();
    (dir, db, art)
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

fn copy_fixtures(dir: &tempfile::TempDir) -> PathBuf {
    let dst = dir.path().join("lib");
    copy_dir_recursive(&common::fixture_root(), &dst);
    dst
}

fn count(db: &Db, clause: &str) -> i64 {
    db.conn()
        .query_row(&format!("select count(*) from {clause}"), [], |r| r.get(0))
        .unwrap()
}

fn touch_later(path: &Path) {
    let meta = std::fs::metadata(path).unwrap();
    let next = meta.modified().unwrap() + Duration::from_secs(2);
    let f = std::fs::OpenOptions::new().write(true).open(path).unwrap();
    f.set_modified(next).unwrap();
}

fn encode_png(rgb: [u8; 3]) -> Vec<u8> {
    let img = RgbaImage::from_pixel(64, 64, Rgba([rgb[0], rgb[1], rgb[2], 255]));
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .unwrap();
    out
}

fn encode_jpeg(rgb: [u8; 3]) -> Vec<u8> {
    let img = RgbaImage::from_pixel(64, 64, Rgba([rgb[0], rgb[1], rgb[2], 255]));
    let rgb_img = image::DynamicImage::ImageRgba8(img).to_rgb8();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90)
        .encode_image(&rgb_img)
        .unwrap();
    out
}

fn album_cover_key(db: &Db, title: &str) -> Option<CoverKey> {
    let blob: Option<Vec<u8>> = db
        .conn()
        .query_row("select cover_key from album where title=?1", [title], |r| r.get(0))
        .unwrap();
    blob.map(|b| CoverKey(u128::from_be_bytes(b.try_into().unwrap())))
}

#[test]
fn first_scan_then_noop_rescan() {
    let (dir, mut db, art) = setup();
    let lib = copy_fixtures(&dir);

    let mut progress_events: Vec<ScanProgress> = Vec::new();
    let start = Instant::now();
    let r = scan(
        &mut db,
        &art,
        std::slice::from_ref(&lib),
        &AtomicBool::new(false),
        &mut |p| progress_events.push(p),
    )
    .unwrap();
    let elapsed = start.elapsed();
    eprintln!("first fixture scan wall time: {elapsed:?}");

    assert_eq!(r.added, 9);
    assert_eq!(r.updated, 0);
    assert_eq!(r.missing, 0);
    assert_eq!(r.unchanged, 0);
    assert_eq!(r.failed.len(), 1);
    assert!(r.failed[0].0.ends_with("Loose/broken.mp3"));
    assert!(r.offline_roots.is_empty());

    assert_eq!(count(&db, "album"), 5);
    assert_eq!(count(&db, "album where cover_key is not null"), 2);
    assert_eq!(count(&db, "file where status = 'present'"), 9);
    assert_eq!(count(&db, "track"), 9);

    // Progress was called at least once, monotonic within each phase, ending with done == total.
    assert!(!progress_events.is_empty());
    let last = progress_events.last().unwrap();
    assert_eq!(last.done, last.total);
    assert!(last.total >= 9);
    for pair in progress_events.windows(2) {
        if pair[0].total > 0 {
            assert!(pair[0].done <= pair[0].total);
            assert!(pair[1].total > 0);
            assert!(pair[0].done <= pair[1].done);
        }
    }

    // Root-relative folder key for untagged album, absolute path in file.path.
    let loose_key: String = db
        .conn()
        .query_row("select key from album where title='Loose'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(loose_key, "folder:Loose");
    let sample_path: String = db
        .conn()
        .query_row("select path from file limit 1", [], |r| r.get(0))
        .unwrap();
    assert!(Path::new(&sample_path).is_absolute());

    // Album metadata: Fixture One year & mbid.
    let (year, mbid): (Option<i64>, Option<String>) = db
        .conn()
        .query_row(
            "select year, mbid from album where title='Fixture One'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(year, Some(2001));
    assert_eq!(mbid.as_deref(), Some("11111111-1111-1111-1111-111111111111"));

    // Both album covers exist in ArtStore with variants & palettes.
    for title in ["Fixture One", "Fixture Two"] {
        let key = album_cover_key(&db, title).expect("expected cover_key");
        assert!(art.palette(key).unwrap().is_some());
        assert!(art.variant(key, VariantSize::S64).unwrap().is_some());
    }

    // track_artist (artist + composer) and album_artist rows.
    let composer_count: i64 = db
        .conn()
        .query_row(
            "select count(*) from track_artist ta join artist a on a.id = ta.artist_id
             where ta.role = 'composer' and a.name = 'Composer A'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(composer_count, 1);
    assert_eq!(count(&db, "album_artist where position = 0"), 5);
    assert_eq!(count(&db, "track_artist where role = 'artist'"), 9);

    // No-op rescan.
    let r2 = scan(&mut db, &art, &[lib], &AtomicBool::new(false), &mut |_| {}).unwrap();
    assert_eq!((r2.added, r2.updated, r2.missing, r2.unchanged), (0, 0, 0, 9));
    assert_eq!(r2.failed.len(), 1);
}

#[test]
fn changed_and_deleted_files() {
    let (dir, mut db, art) = setup();
    let lib = copy_fixtures(&dir);
    scan(&mut db, &art, std::slice::from_ref(&lib), &AtomicBool::new(false), &mut |_| {}).unwrap();

    touch_later(&lib.join("Alpha/Fixture One/01.mp3"));
    std::fs::remove_file(lib.join("Various/Mix/02.mp3")).unwrap();

    let r = scan(&mut db, &art, &[lib], &AtomicBool::new(false), &mut |_| {}).unwrap();
    assert_eq!((r.updated, r.missing), (1, 1));
    assert_eq!(r.unchanged, 7);
    assert_eq!(r.added, 0);
    assert_eq!(count(&db, "file where status = 'missing'"), 1);
    assert_eq!(count(&db, "track"), 9);
}

#[test]
fn a_song_carries_the_stamp_of_its_file() {
    let (dir, mut db, art) = setup();
    let lib = copy_fixtures(&dir);
    let path = lib.join("Alpha/Fixture One/01.mp3");
    let mut stamps = Vec::new();
    for changed in [false, false, true] {
        if changed {
            touch_later(&path);
        }
        run(&mut db, &art, &lib);
        let snap = phlow_library::Snapshot::build(&db, &art, 1).unwrap();
        let song = snap.tracks.iter().find(|t| *t.path == *path).unwrap();
        assert_eq!(song.file.size as u64, std::fs::metadata(&path).unwrap().len());
        stamps.push((song.id, song.file));
    }
    assert_eq!(stamps[0], stamps[1]);
    assert_eq!(stamps[0].0, stamps[2].0, "it stays the same song");
    assert_eq!(stamps[2].1.mtime_ns - stamps[0].1.mtime_ns, 2_000_000_000);
}

#[test]
fn changed_embedded_art_picked_up_on_rescan() {
    let (dir, mut db, art) = setup();
    let lib = copy_fixtures(&dir);
    scan(&mut db, &art, std::slice::from_ref(&lib), &AtomicBool::new(false), &mut |_| {}).unwrap();

    let old_key = album_cover_key(&db, "Fixture One").unwrap();

    let track1 = lib.join("Alpha/Fixture One/01.mp3");
    let mut tagged = Probe::open(&track1).unwrap().guess_file_type().unwrap().read().unwrap();
    let tag = tagged.primary_tag_mut().unwrap();
    tag.remove_picture_type(PictureType::CoverFront);
    tag.push_picture(
        Picture::unchecked(encode_png([220, 30, 30]))
            .pic_type(PictureType::CoverFront)
            .mime_type(MimeType::Png)
            .build(),
    );
    tagged.save_to_path(&track1, WriteOptions::default()).unwrap();
    touch_later(&track1);

    let r = scan(&mut db, &art, &[lib], &AtomicBool::new(false), &mut |_| {}).unwrap();
    assert_eq!(r.updated, 1);

    let new_key = album_cover_key(&db, "Fixture One").unwrap();
    assert_ne!(old_key, new_key);
    let pal = art.palette(new_key).unwrap().unwrap();
    assert_eq!(pal.background, [220, 30, 30]);
}

#[test]
fn changed_folder_cover_picked_up_on_rescan() {
    let (dir, mut db, art) = setup();
    let lib = copy_fixtures(&dir);
    scan(&mut db, &art, std::slice::from_ref(&lib), &AtomicBool::new(false), &mut |_| {}).unwrap();

    let old_key = album_cover_key(&db, "Fixture Two").unwrap();

    let cover = lib.join("Beta/Two CD1/folder.jpg");
    std::fs::write(&cover, encode_jpeg([30, 180, 60])).unwrap();
    touch_later(&cover);

    let r = scan(&mut db, &art, &[lib], &AtomicBool::new(false), &mut |_| {}).unwrap();
    assert_eq!((r.added, r.updated, r.unchanged), (0, 0, 9));

    let new_key = album_cover_key(&db, "Fixture Two").unwrap();
    assert_ne!(old_key, new_key);
    assert!(art.palette(new_key).unwrap().is_some());
}

#[test]
fn vanished_then_restored_file() {
    let (dir, mut db, art) = setup();
    let lib = copy_fixtures(&dir);
    scan(&mut db, &art, std::slice::from_ref(&lib), &AtomicBool::new(false), &mut |_| {}).unwrap();

    let target = lib.join("Various/Mix/02.mp3");
    let target_str = target.to_string_lossy().into_owned();
    let orig_track_id: i64 = db
        .conn()
        .query_row(
            "select t.id from track t join file f on f.id = t.file_id where f.path = ?1",
            [&target_str],
            |r| r.get(0),
        )
        .unwrap();

    let backup = dir.path().join("02.mp3.bak");
    std::fs::rename(&target, &backup).unwrap();

    let r_miss = scan(&mut db, &art, std::slice::from_ref(&lib), &AtomicBool::new(false), &mut |_| {}).unwrap();
    assert_eq!(r_miss.missing, 1);
    assert_eq!(r_miss.unchanged, 8);
    let status: String = db
        .conn()
        .query_row("select status from file where path = ?1", [&target_str], |r| r.get(0))
        .unwrap();
    assert_eq!(status, "missing");

    // Move back verbatim (same size, mtime, inode).
    std::fs::rename(&backup, &target).unwrap();

    let r_back = scan(&mut db, &art, &[lib], &AtomicBool::new(false), &mut |_| {}).unwrap();
    assert_eq!(r_back.updated, 1);
    assert_eq!(r_back.missing, 0);
    assert_eq!(r_back.unchanged, 8);

    let (status_after, track_id_after): (String, i64) = db
        .conn()
        .query_row(
            "select f.status, t.id from track t join file f on f.id = t.file_id where f.path = ?1",
            [&target_str],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(status_after, "present");
    assert_eq!(track_id_after, orig_track_id);
}

#[test]
fn offline_root_leaves_rows_untouched() {
    let (dir, mut db, art) = setup();
    let root_a = dir.path().join("root_a");
    let root_b = dir.path().join("root_b");
    copy_dir_recursive(&common::fixture_path("Alpha"), &root_a.join("Alpha"));
    copy_dir_recursive(&common::fixture_path("Beta"), &root_b.join("Beta"));

    let r1 = scan(&mut db, &art, &[root_a.clone(), root_b.clone()], &AtomicBool::new(false), &mut |_| {}).unwrap();
    assert_eq!(r1.added, 5);
    assert!(r1.offline_roots.is_empty());
    let beta_cover = album_cover_key(&db, "Fixture Two").expect("Fixture Two cover");

    // Take root_b offline, and pass a regular file as another offline root.
    std::fs::remove_dir_all(&root_b).unwrap();
    let not_a_dir = dir.path().join("not_a_dir");
    std::fs::write(&not_a_dir, b"x").unwrap();

    let r2 = scan(&mut db, &art, &[root_a.clone(), root_b.clone(), not_a_dir.clone()], &AtomicBool::new(false), &mut |_| {}).unwrap();
    assert_eq!(r2.offline_roots, vec![root_b, not_a_dir]);
    assert_eq!(r2.missing, 0);
    assert_eq!(r2.unchanged, 3);
    assert_eq!(count(&db, "file where status = 'present'"), 5);
    assert_eq!(count(&db, "file where status = 'missing'"), 0);
    assert_eq!(album_cover_key(&db, "Fixture Two"), Some(beta_cover));
}

#[test]
fn rescan_keeps_ids_stable() {
    let (dir, mut db, art) = setup();
    let lib = copy_fixtures(&dir);
    scan(&mut db, &art, std::slice::from_ref(&lib), &AtomicBool::new(false), &mut |_| {}).unwrap();

    let snapshot_ids = |db: &Db| -> (HashMap<String, i64>, HashMap<String, i64>, HashMap<String, i64>) {
        let mut tracks = HashMap::new();
        let mut stmt = db
            .conn()
            .prepare("select f.path, t.id from track t join file f on f.id = t.file_id")
            .unwrap();
        for row in stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))).unwrap() {
            let (k, v) = row.unwrap();
            tracks.insert(k, v);
        }

        let mut albums = HashMap::new();
        let mut stmt = db.conn().prepare("select key, id from album").unwrap();
        for row in stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))).unwrap() {
            let (k, v) = row.unwrap();
            albums.insert(k, v);
        }

        let mut artists = HashMap::new();
        let mut stmt = db.conn().prepare("select key, id from artist").unwrap();
        for row in stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))).unwrap() {
            let (k, v) = row.unwrap();
            artists.insert(k, v);
        }

        (tracks, albums, artists)
    };

    let (tracks1, albums1, artists1) = snapshot_ids(&db);

    for path in tracks1.keys() {
        touch_later(Path::new(path));
    }

    let r2 = scan(&mut db, &art, &[lib], &AtomicBool::new(false), &mut |_| {}).unwrap();
    assert_eq!(r2.updated, 9);

    let (tracks2, albums2, artists2) = snapshot_ids(&db);
    assert_eq!(tracks1, tracks2);
    assert_eq!(albums1, albums2);
    assert_eq!(artists1, artists2);
}

#[test]
fn embedded_art_in_disc_order_beats_folder_and_album_year_is_min() {
    let (dir, mut db, art) = setup();
    let lib = dir.path().join("lib");
    let d1 = lib.join("Multi/Disc 1");
    let d2 = lib.join("Multi/Disc 2");
    std::fs::create_dir_all(&d1).unwrap();
    std::fs::create_dir_all(&d2).unwrap();

    let t1 = d1.join("01.mp3");
    let t2 = d2.join("01.mp3");
    std::fs::copy(common::fixture_path("Loose/untagged.mp3"), &t1).unwrap();
    std::fs::copy(common::fixture_path("Loose/untagged.mp3"), &t2).unwrap();

    // Folder cover in Disc 1 (blue), embedded cover on Disc 2 (green).
    std::fs::write(d1.join("folder.jpg"), encode_jpeg([20, 40, 200])).unwrap();

    let mut tag1 = Tag::new(TagType::Id3v2);
    tag1.insert_text(ItemKey::TrackTitle, "Part 1".into());
    tag1.insert_text(ItemKey::TrackArtist, "Multi Artist".into());
    tag1.insert_text(ItemKey::AlbumTitle, "Dual (Disc 1)".into());
    tag1.insert_text(ItemKey::DiscNumber, "1".into());
    tag1.insert_text(ItemKey::TrackNumber, "1".into());
    tag1.insert_text(ItemKey::RecordingDate, "2005".into());
    tag1.save_to_path(&t1, WriteOptions::default()).unwrap();

    let mut tag2 = Tag::new(TagType::Id3v2);
    tag2.insert_text(ItemKey::TrackTitle, "Part 2".into());
    tag2.insert_text(ItemKey::TrackArtist, "Multi Artist".into());
    tag2.insert_text(ItemKey::AlbumTitle, "Dual (Disc 2)".into());
    tag2.insert_text(ItemKey::DiscNumber, "2".into());
    tag2.insert_text(ItemKey::TrackNumber, "1".into());
    tag2.insert_text(ItemKey::RecordingDate, "2001".into());
    tag2.push_picture(
        Picture::unchecked(encode_png([20, 200, 50]))
            .pic_type(PictureType::CoverFront)
            .mime_type(MimeType::Png)
            .build(),
    );
    tag2.save_to_path(&t2, WriteOptions::default()).unwrap();

    let r = scan(&mut db, &art, &[lib], &AtomicBool::new(false), &mut |_| {}).unwrap();
    assert_eq!(r.added, 2);
    assert_eq!(count(&db, "album"), 1);

    let year: Option<i64> = db
        .conn()
        .query_row("select year from album where title='Dual'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(year, Some(2001));

    let key = album_cover_key(&db, "Dual").unwrap();
    let pal = art.palette(key).unwrap().unwrap();
    assert_eq!(pal.background, [20, 200, 50]);
}

#[test]
fn dev_change_alone_counts_as_unchanged() {
    let (dir, mut db, art) = setup();
    let lib = copy_fixtures(&dir);
    let r1 = scan(&mut db, &art, std::slice::from_ref(&lib), &AtomicBool::new(false), &mut |_| {}).unwrap();
    assert_eq!(r1.added, 9);

    // Simulate a btrfs reboot changing st_dev without altering size, mtime_ns or inode.
    db.conn_mut()
        .execute("update file set dev = dev + 99999", [])
        .unwrap();

    let r2 = scan(&mut db, &art, &[lib], &AtomicBool::new(false), &mut |_| {}).unwrap();
    assert_eq!((r2.added, r2.updated, r2.missing, r2.unchanged), (0, 0, 0, 9));
}

#[cfg(unix)]
#[test]
fn walk_error_subtree_keeps_files_present() {
    use std::os::unix::fs::PermissionsExt;

    struct RestorePerms(PathBuf);
    impl Drop for RestorePerms {
        fn drop(&mut self) {
            let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
        }
    }

    let (dir, mut db, art) = setup();
    let lib = copy_fixtures(&dir);
    scan(&mut db, &art, std::slice::from_ref(&lib), &AtomicBool::new(false), &mut |_| {}).unwrap();
    let alpha_cover = album_cover_key(&db, "Fixture One").expect("Fixture One cover");

    let locked = lib.join("Alpha/Fixture One");
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    let guard = RestorePerms(locked.clone());

    let r = scan(&mut db, &art, std::slice::from_ref(&lib), &AtomicBool::new(false), &mut |_| {}).unwrap();
    assert_eq!(r.missing, 0);
    assert_eq!(r.unchanged, 6);
    assert!(
        r.failed.iter().any(|(p, _)| p == &locked),
        "expected failed entry for unreadable dir, got {:?}",
        r.failed
    );
    assert_eq!(count(&db, "file where status = 'present'"), 9);
    assert_eq!(count(&db, "file where status = 'missing'"), 0);
    assert_eq!(album_cover_key(&db, "Fixture One"), Some(alpha_cover));

    drop(guard);
    let r_after = scan(&mut db, &art, &[lib], &AtomicBool::new(false), &mut |_| {}).unwrap();
    assert_eq!((r_after.added, r_after.updated, r_after.missing, r_after.unchanged), (0, 0, 0, 9));
}

#[test]
fn empty_existing_root_treated_as_offline() {
    let (dir, mut db, art) = setup();
    let root_a = dir.path().join("root_a");
    let root_b = dir.path().join("root_b");
    copy_dir_recursive(&common::fixture_path("Alpha"), &root_a.join("Alpha"));
    copy_dir_recursive(&common::fixture_path("Beta"), &root_b.join("Beta"));

    let r1 = scan(&mut db, &art, &[root_a.clone(), root_b.clone()], &AtomicBool::new(false), &mut |_| {}).unwrap();
    assert_eq!(r1.added, 5);
    let beta_cover = album_cover_key(&db, "Fixture Two").expect("Fixture Two cover");

    // Simulate an unmounted mountpoint: root_b still exists as an empty directory.
    std::fs::remove_dir_all(root_b.join("Beta")).unwrap();
    assert!(root_b.is_dir());

    let r2 = scan(&mut db, &art, &[root_a, root_b.clone()], &AtomicBool::new(false), &mut |_| {}).unwrap();
    assert_eq!(r2.offline_roots, vec![root_b]);
    assert_eq!(r2.missing, 0);
    assert_eq!(r2.unchanged, 3);
    assert_eq!(count(&db, "file where status = 'present'"), 5);
    assert_eq!(count(&db, "file where status = 'missing'"), 0);
    assert_eq!(album_cover_key(&db, "Fixture Two"), Some(beta_cover));
}

#[test]
fn folder_fallback_tries_next_directory_when_first_is_corrupt() {
    let (dir, mut db, art) = setup();
    let lib = dir.path().join("lib");
    let d1 = lib.join("Multi/Disc 1");
    let d2 = lib.join("Multi/Disc 2");
    std::fs::create_dir_all(&d1).unwrap();
    std::fs::create_dir_all(&d2).unwrap();

    let t1 = d1.join("01.mp3");
    let t2 = d2.join("01.mp3");
    std::fs::copy(common::fixture_path("Loose/untagged.mp3"), &t1).unwrap();
    std::fs::copy(common::fixture_path("Loose/untagged.mp3"), &t2).unwrap();

    // Corrupt folder cover in Disc 1, valid green cover in Disc 2.
    std::fs::write(d1.join("folder.jpg"), b"not a valid jpeg").unwrap();
    std::fs::write(d2.join("cover.png"), encode_png([20, 200, 50])).unwrap();

    for (disc, path) in [(1, &t1), (2, &t2)] {
        let mut tag = Tag::new(TagType::Id3v2);
        tag.insert_text(ItemKey::TrackTitle, format!("Part {disc}"));
        tag.insert_text(ItemKey::TrackArtist, "Fallback Artist".into());
        tag.insert_text(ItemKey::AlbumTitle, format!("Fallback Album (Disc {disc})"));
        tag.insert_text(ItemKey::DiscNumber, disc.to_string());
        tag.insert_text(ItemKey::TrackNumber, "1".into());
        tag.save_to_path(path, WriteOptions::default()).unwrap();
    }

    let r = scan(&mut db, &art, &[lib], &AtomicBool::new(false), &mut |_| {}).unwrap();
    assert_eq!(r.added, 2);
    assert_eq!(count(&db, "album"), 1);

    let key = album_cover_key(&db, "Fallback Album")
        .expect("should fall back to Disc 2 cover when Disc 1 cover is corrupt");
    let pal = art.palette(key).unwrap().unwrap();
    assert_eq!(pal.background, [20, 200, 50]);
}

#[test]
fn cancelled_scan_marks_report_and_reconciles_on_next_scan() {
    use std::sync::atomic::Ordering;

    let (dir, mut db, art) = setup();
    let lib = copy_fixtures(&dir);

    let cancel = AtomicBool::new(false);
    let r_cancel = scan(&mut db, &art, std::slice::from_ref(&lib), &cancel, &mut |p| {
        if p.total > 0 {
            cancel.store(true, Ordering::Release);
        }
    })
    .unwrap();
    assert!(r_cancel.cancelled, "expected cancelled scan report");

    let r_full = scan(
        &mut db,
        &art,
        &[lib],
        &AtomicBool::new(false),
        &mut |_| {},
    )
    .unwrap();
    assert!(!r_full.cancelled);
    assert_eq!(count(&db, "file where status = 'present'"), 9);
    assert_eq!(count(&db, "album"), 5);
    assert_eq!(count(&db, "album where cover_key is not null"), 2);
}

#[test]
fn cancel_after_write_batch_recomputes_covers_on_rescan() {
    use std::sync::atomic::Ordering;

    let (dir, mut db, art) = setup();
    let lib = copy_fixtures(&dir);
    let no_cancel = AtomicBool::new(false);
    scan(&mut db, &art, std::slice::from_ref(&lib), &no_cancel, &mut |_| {}).unwrap();

    // Baseline: Café has no cover; Fixture One has its initial embedded cover.
    assert_eq!(album_cover_key(&db, "Café"), None);
    let old_fixture_one_key = album_cover_key(&db, "Fixture One").expect("Fixture One cover");

    // 1. Café gains embedded art (blue).
    let cafe_track = lib.join("Élan/Café/01.mp3");
    let mut cafe_tagged = Probe::open(&cafe_track)
        .unwrap()
        .guess_file_type()
        .unwrap()
        .read()
        .unwrap();
    cafe_tagged.primary_tag_mut().unwrap().push_picture(
        Picture::unchecked(encode_png([30, 60, 220]))
            .pic_type(PictureType::CoverFront)
            .mime_type(MimeType::Png)
            .build(),
    );
    cafe_tagged
        .save_to_path(&cafe_track, WriteOptions::default())
        .unwrap();
    touch_later(&cafe_track);

    // 2. Fixture One changes its embedded art (red).
    let f1_track = lib.join("Alpha/Fixture One/01.mp3");
    let mut f1_tagged = Probe::open(&f1_track)
        .unwrap()
        .guess_file_type()
        .unwrap()
        .read()
        .unwrap();
    let f1_tag = f1_tagged.primary_tag_mut().unwrap();
    f1_tag.remove_picture_type(PictureType::CoverFront);
    f1_tag.push_picture(
        Picture::unchecked(encode_png([220, 30, 30]))
            .pic_type(PictureType::CoverFront)
            .mime_type(MimeType::Png)
            .build(),
    );
    f1_tagged
        .save_to_path(&f1_track, WriteOptions::default())
        .unwrap();
    touch_later(&f1_track);

    // Cancel immediately after the first committed track write batch, before Phase 5 runs.
    let cancel = AtomicBool::new(false);
    let r_cancel = phlow_library::scan::scan_with_batch_hook(
        &mut db,
        &art,
        std::slice::from_ref(&lib),
        &cancel,
        &mut |_| {},
        &mut || {
            cancel.store(true, Ordering::Release);
        },
    )
    .unwrap();
    assert!(r_cancel.cancelled, "scan must cancel after write batch");
    assert_eq!(r_cancel.updated, 2);

    // Phase 5 did not run yet: old cover state is still on album rows.
    assert_eq!(album_cover_key(&db, "Café"), None);
    assert_eq!(album_cover_key(&db, "Fixture One"), Some(old_fixture_one_key));

    // Rescan without cancelling: all 9 files look unchanged, yet both covers must recompute.
    let r_next = scan(&mut db, &art, &[lib], &no_cancel, &mut |_| {}).unwrap();
    assert!(!r_next.cancelled);
    assert_eq!((r_next.added, r_next.updated, r_next.unchanged), (0, 0, 9));

    let cafe_key = album_cover_key(&db, "Café").expect("Café should gain its new embedded cover");
    assert_eq!(art.palette(cafe_key).unwrap().unwrap().background, [30, 60, 220]);

    let new_f1_key = album_cover_key(&db, "Fixture One").expect("Fixture One cover");
    assert_ne!(new_f1_key, old_fixture_one_key, "Fixture One should get updated cover");
    assert_eq!(art.palette(new_f1_key).unwrap().unwrap().background, [220, 30, 30]);
}

#[test]
#[ignore = "performance benchmark: run in release with --ignored --nocapture"]
fn bench_3150_files_first_and_noop_rescan() {
    let (dir, mut db, art) = setup();
    let lib = dir.path().join("lib");
    let src = common::fixture_root();
    // Copy the 9 playable + 1 broken fixture tree 350 times (~3,150 playable files).
    for i in 0..350 {
        copy_dir_recursive(&src, &lib.join(format!("copy_{i:03}")));
    }

    let t0 = Instant::now();
    let r1 = scan(&mut db, &art, std::slice::from_ref(&lib), &AtomicBool::new(false), &mut |_| {}).unwrap();
    let first_elapsed = t0.elapsed();
    assert_eq!(r1.added, 350 * 9);
    assert_eq!(r1.failed.len(), 350);

    // Warm no-change rescan (remove broken files? No, keep exact same tree; also measure with broken removed).
    let t1 = Instant::now();
    let r2 = scan(&mut db, &art, std::slice::from_ref(&lib), &AtomicBool::new(false), &mut |_| {}).unwrap();
    let noop_with_broken = t1.elapsed();
    assert_eq!((r2.added, r2.updated, r2.missing, r2.unchanged), (0, 0, 0, 350 * 9));

    // Remove the 350 broken.mp3 files so we also measure a pure 3,150-file clean no-change rescan.
    for i in 0..350 {
        let _ = std::fs::remove_file(lib.join(format!("copy_{i:03}/Loose/broken.mp3")));
    }
    let t2 = Instant::now();
    let r3 = scan(&mut db, &art, &[lib], &AtomicBool::new(false), &mut |_| {}).unwrap();
    let noop_clean = t2.elapsed();
    assert_eq!((r3.added, r3.updated, r3.missing, r3.unchanged), (0, 0, 0, 350 * 9));
    assert!(r3.failed.is_empty());

    eprintln!(
        "3,150-track benchmark: first_scan={first_elapsed:?}, noop_rescan_with_350_broken={noop_with_broken:?}, noop_rescan_clean={noop_clean:?}"
    );
}

fn run(db: &mut Db, art: &ArtStore, root: &Path) -> phlow_library::ScanReport {
    scan(db, art, &[root.to_path_buf()], &AtomicBool::new(false), &mut |_| {}).unwrap()
}

fn copy_to(from: &str, to: &Path) {
    std::fs::create_dir_all(to.parent().unwrap()).unwrap();
    std::fs::copy(common::fixture_path(from), to).unwrap();
}

/// Names the row of `from` after `to`, and moves the file there: a song that an older Phlow
/// imported from a place that is passed over now.
fn as_if_imported(db: &Db, from: &Path, to: &Path, format: &str) {
    std::fs::create_dir_all(to.parent().unwrap()).unwrap();
    std::fs::rename(from, to).unwrap();
    let (from, to) = (from.to_str().unwrap(), to.to_str().unwrap());
    let n = db
        .conn()
        .execute("UPDATE track SET format = ?1 WHERE file_id = (SELECT id FROM file WHERE path = ?2)", [format, from])
        .unwrap();
    assert_eq!(n, 1);
    db.conn().execute("UPDATE file SET path = ?1 WHERE path = ?2", [to, from]).unwrap();
}

/// The file names that are in the library, in order.
fn present(db: &Db) -> Vec<String> {
    let mut stmt = db.conn().prepare("SELECT path FROM file WHERE status = 'present' ORDER BY path").unwrap();
    let names = stmt.query_map([], |r| r.get::<_, String>(0)).unwrap();
    names.map(|p| Path::new(&p.unwrap()).file_name().unwrap().to_str().unwrap().to_owned()).collect()
}

#[test]
fn opus_is_not_imported_and_vorbis_is() {
    let (dir, mut db, art) = setup();
    let lib = dir.path().join("lib");
    copy_to("../ogg/vorbis.ogg", &lib.join("a/vorbis.ogg"));
    copy_to("../ogg/opus.ogg", &lib.join("a/opus.ogg"));
    copy_to("../ogg/opus.ogg", &lib.join("a/song.opus"));
    for _ in 0..2 {
        let r = run(&mut db, &art, &lib);
        assert_eq!(present(&db), ["vorbis.ogg"]);
        assert_eq!((r.missing, r.offline_roots.len()), (0, 0));
        // What has the name of a song and cannot be played is told of.
        assert_eq!(r.failed.len(), 1, "{:?}", r.failed);
        assert!(r.failed[0].0.ends_with("a/opus.ogg") && r.failed[0].1.contains("Opus"), "{:?}", r.failed);
    }
}

#[test]
fn opus_songs_that_were_imported_go_at_the_next_scan() {
    for others in [true, false] {
        let (dir, mut db, art) = setup();
        let lib = dir.path().join("lib");
        copy_to("Alpha/Fixture One/01.mp3", &lib.join("a/01.mp3"));
        copy_to("Alpha/Fixture One/02.mp3", &lib.join("b/02.mp3"));
        if others {
            copy_to("Élan/Café/01.mp3", &lib.join("c/03.mp3"));
        }
        run(&mut db, &art, &lib);
        as_if_imported(&db, &lib.join("a/01.mp3"), &lib.join("a/01.opus"), "opus");
        as_if_imported(&db, &lib.join("b/02.mp3"), &lib.join("b/02.ogg"), "opus");
        // The second is Opus in .ogg, and stands in the library as it is on the disk.
        let ogg = lib.join("b/02.ogg");
        std::fs::copy(common::fixture_path("../ogg/opus.ogg"), &ogg).unwrap();
        stat_as_on_disk(&db, &ogg);

        let r = run(&mut db, &art, &lib);
        assert_eq!((r.missing, r.offline_roots.len()), (2, 0), "others: {others}");
        assert_eq!(present(&db), if others { vec!["03.mp3"] } else { vec![] });
        let r = run(&mut db, &art, &lib);
        assert_eq!((r.missing, r.updated, r.offline_roots.len()), (0, 0, 0), "others: {others}");
        let snap = phlow_library::Snapshot::build(&db, &art, 1).unwrap();
        assert_eq!((snap.tracks.len(), snap.albums.len()), (others as usize, others as usize));
    }
}

fn stat_as_on_disk(db: &Db, path: &Path) {
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::metadata(path).unwrap();
    let n = db
        .conn()
        .execute(
            "UPDATE file SET size = ?1, mtime_ns = ?2, inode = ?3 WHERE path = ?4",
            (m.len() as i64, m.mtime() * 1_000_000_000 + m.mtime_nsec(), m.ino() as i64, path.to_str().unwrap()),
        )
        .unwrap();
    assert_eq!(n, 1);
}

#[test]
fn a_song_that_became_opus_goes_and_comes_back_as_vorbis() {
    let (dir, mut db, art) = setup();
    let lib = dir.path().join("lib");
    let song = lib.join("a/song.ogg");
    copy_to("../ogg/vorbis.ogg", &song);
    copy_to("Élan/Café/01.mp3", &lib.join("c/03.mp3"));
    run(&mut db, &art, &lib);
    copy_to("../ogg/opus.ogg", &song);
    assert_eq!(run(&mut db, &art, &lib).missing, 1);
    assert_eq!(present(&db), ["03.mp3"]);
    copy_to("../ogg/vorbis.ogg", &song);
    run(&mut db, &art, &lib);
    assert_eq!(present(&db), ["song.ogg", "03.mp3"]);
}

#[test]
fn hidden_names_below_a_music_folder_are_passed_over() {
    let (dir, mut db, art) = setup();
    // The folder itself, and what is above it, may be hidden.
    let lib = dir.path().join(".share/.music");
    let song = "Alpha/Fixture One/01.mp3";
    for at in ["a/01.mp3", ".Trash-1000/files/02.mp3", "a/.stversions/03.mp3", "a/._01.mp3", ".04.mp3"] {
        copy_to(song, &lib.join(at));
    }
    let r = run(&mut db, &art, &lib);
    assert_eq!((r.added, r.failed.len()), (1, 0));
    assert_eq!(present(&db), ["01.mp3"]);
}

#[test]
fn songs_that_were_imported_from_hidden_folders_go_at_the_next_scan() {
    for others in [true, false] {
        let (dir, mut db, art) = setup();
        let lib = dir.path().join("lib");
        copy_to("Alpha/Fixture One/01.mp3", &lib.join("a/01.mp3"));
        if others {
            copy_to("Alpha/Fixture One/02.mp3", &lib.join("a/02.mp3"));
        }
        run(&mut db, &art, &lib);
        as_if_imported(&db, &lib.join("a/01.mp3"), &lib.join(".Trash-1000/01.mp3"), "mp3");
        let r = run(&mut db, &art, &lib);
        assert_eq!((r.missing, r.offline_roots.len()), (1, 0), "others: {others}");
        assert_eq!(present(&db), if others { vec!["02.mp3"] } else { vec![] });
    }
}

/// One song of an album "Night Drive", tagged with nothing but this.
fn guest(path: &Path, artist: &str, track: u32, album_artist: Option<&str>) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::copy(common::fixture_root().join("Loose/untagged.mp3"), path).unwrap();
    let mut tag = Tag::new(TagType::Id3v2);
    tag.set_artist(artist.into());
    tag.set_album("Night Drive".into());
    tag.set_track(track);
    if let Some(name) = album_artist {
        tag.insert_text(ItemKey::AlbumArtist, name.into());
    }
    tag.save_to_path(path, WriteOptions::default()).unwrap();
}

/// The albums that show: artist, and how many songs.
fn shown(db: &Db) -> Vec<(String, i64)> {
    let mut stmt = db
        .conn()
        .prepare(
            "select r.name, count(*) from track t join file f on f.id = t.file_id join album a on a.id = t.album_id
             join artist r on r.id = a.artist_id where f.status = 'present' group by a.id order by r.name",
        )
        .unwrap();
    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect()
}

#[test]
fn a_soundtrack_without_an_album_artist_is_one_album() {
    let (dir, mut db, art) = setup();
    let lib = dir.path().join("lib");
    for (i, artist) in ["Ada", "Bo", "Cleo", "Dov"].iter().enumerate() {
        guest(&lib.join(format!("Night Drive/{i}.mp3")), artist, i as u32 + 1, None);
    }
    run(&mut db, &art, &lib);
    assert_eq!(shown(&db), [("Various Artists".to_owned(), 4)]);
    let id = |db: &Db| -> i64 { db.conn().query_row("select distinct album_id from track", [], |r| r.get(0)).unwrap() };
    let before = id(&db);

    // It stays one when a song changes, and when another comes.
    touch_later(&lib.join("Night Drive/1.mp3"));
    guest(&lib.join("Night Drive/4.mp3"), "Eli", 5, None);
    run(&mut db, &art, &lib);
    assert_eq!(shown(&db), [("Various Artists".to_owned(), 5)]);
    assert_eq!(id(&db), before);

    // One that has an album artist by now goes to that.
    guest(&lib.join("Night Drive/4.mp3"), "Eli", 5, Some("Eli"));
    touch_later(&lib.join("Night Drive/4.mp3"));
    run(&mut db, &art, &lib);
    assert_eq!(shown(&db), [("Eli".to_owned(), 1), ("Various Artists".to_owned(), 4)]);
}

#[test]
fn an_album_with_guests_belongs_to_who_made_most_of_it() {
    let (dir, mut db, art) = setup();
    let lib = dir.path().join("lib");
    for (i, artist) in ["Ada", "Ada & Bo", "Ada"].iter().enumerate() {
        guest(&lib.join(format!("Night Drive/{i}.mp3")), artist, i as u32 + 1, None);
    }
    run(&mut db, &art, &lib);
    assert_eq!(shown(&db), [("Ada".to_owned(), 3)]);
}

#[test]
fn albums_that_only_share_a_title_stay_apart() {
    let (dir, mut db, art) = setup();
    let lib = dir.path().join("lib");
    // Two in one folder with the same numbers, two that say whose they are, and two folders.
    guest(&lib.join("loose/a.mp3"), "Ada", 1, None);
    guest(&lib.join("loose/b.mp3"), "Bo", 1, None);
    guest(&lib.join("told/c.mp3"), "Cleo", 1, Some("Cleo"));
    guest(&lib.join("told/d.mp3"), "Dov", 2, Some("Dov"));
    guest(&lib.join("e/e.mp3"), "Eli", 1, None);
    guest(&lib.join("f/f.mp3"), "Fay", 2, None);
    run(&mut db, &art, &lib);
    assert_eq!(shown(&db).len(), 6, "{:?}", shown(&db));
}

#[test]
fn a_library_from_before_is_put_together_though_no_file_changed() {
    let (dir, mut db, art) = setup();
    let lib = dir.path().join("lib");
    guest(&lib.join("Night Drive/1.mp3"), "Ada", 1, None);
    guest(&lib.join("Night Drive/2.mp3"), "Bo", 2, None);
    run(&mut db, &art, &lib);
    // As an older Phlow left it.
    db.conn()
        .execute_batch(
            "update track set album_id = (select id from album where key like 'named:name:bo%') where track_no = 2;
             delete from meta where key = 'albums_parted';",
        )
        .unwrap();
    assert_eq!(shown(&db).len(), 2);
    let report = run(&mut db, &art, &lib);
    assert_eq!((report.unchanged, shown(&db)), (2, vec![("Various Artists".to_owned(), 2)]));
}

#[test]
fn an_album_of_two_artists_leaves_the_first_one_in_a_library_from_before() {
    let (dir, mut db, art) = setup();
    let lib = dir.path().join("lib");
    for i in 1..=3 {
        let song = lib.join(format!("Together/{i}.mp3"));
        guest(&song, "Hale & Bell", i, Some("Hale & Bell"));
        let mut tag = lofty::read_from_path(&song).unwrap().remove(TagType::Id3v2).unwrap();
        for key in [ItemKey::MusicBrainzArtistId, ItemKey::MusicBrainzReleaseArtistId] {
            tag.insert_text(key, "id-of-hale; id-of-bell".into());
        }
        tag.save_to_path(&song, WriteOptions::default()).unwrap();
    }
    run(&mut db, &art, &lib);
    // As an older Phlow left it.
    db.conn()
        .execute_batch(
            "insert into artist (key, name, sort_name, mbid) values ('mbid:id-of-hale', 'Hale & Bell', 'Hale & Bell', 'id-of-hale');
             update track set artist_id = last_insert_rowid();
             update album set artist_id = last_insert_rowid(), key = 'named:mbid:id-of-hale' || char(31) || 'night drive';
             delete from meta where key = 'artist_ids_checked';",
        )
        .unwrap();
    let whose = |db: &Db| -> Vec<(String, i64)> {
        let mut stmt = db
            .conn()
            .prepare("select r.key, count(*) from track t join album a on a.id = t.album_id join artist r on r.id = a.artist_id group by a.id")
            .unwrap();
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect()
    };
    assert_eq!(whose(&db), [("mbid:id-of-hale".to_owned(), 3)]);
    touch_later(&lib.join("Together/1.mp3"));
    run(&mut db, &art, &lib);
    assert_eq!(whose(&db), [("name:hale & bell".to_owned(), 3)]);
    assert_eq!(run(&mut db, &art, &lib).unchanged, 3, "once");
}
