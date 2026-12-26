use crate::common;

use std::path::{Path, PathBuf};

use phlow_library::{
    AlbumKey, TagRecord, album_artist, album_artist_key, album_key, artist_key, display_album,
    display_title, read_tags, sort_name,
};

fn fx(p: &str) -> PathBuf {
    common::fixture_path(p)
}

fn tags(p: &str) -> TagRecord {
    read_tags(&fx(p)).unwrap()
}

fn mem(artist: &str, mbid: Option<&str>, album: &str) -> TagRecord {
    let mut t = tags("Loose/untagged.mp3");
    t.artists = vec![artist.into()];
    t.album_artist = Some(artist.into());
    t.album_artist_mbids = mbid.map(|m| vec![m.to_string()]).unwrap_or_default();
    t.album = Some(album.into());
    t.mb_release_id = None;
    t
}

#[test]
fn release_id_wins() {
    assert_eq!(
        album_key(&tags("Alpha/Fixture One/01.mp3"), &fx("Alpha/Fixture One/01.mp3")),
        AlbumKey::Release("11111111-1111-1111-1111-111111111111".into())
    );
}

#[test]
fn disc_folders_merge() {
    let a = album_key(&tags("Beta/Two CD1/01.flac"), &fx("Beta/Two CD1/01.flac"));
    let b = album_key(&tags("Beta/Two CD2/01.flac"), &fx("Beta/Two CD2/01.flac"));
    assert_eq!(a, b);
}

#[test]
fn compilation_without_album_artist_is_various() {
    assert_eq!(album_artist(&tags("Various/Mix/01.mp3")), "Various Artists");
    assert_eq!(
        album_key(&tags("Various/Mix/01.mp3"), &fx("Various/Mix/01.mp3")),
        album_key(&tags("Various/Mix/02.mp3"), &fx("Various/Mix/02.mp3"))
    );
}

#[test]
fn untagged_falls_back_to_file_and_folder() {
    let p = fx("Loose/untagged.mp3");
    let t = tags("Loose/untagged.mp3");
    assert_eq!(display_title(&t, &p), "untagged");
    assert_eq!(display_album(&t, &p), "Loose");
    assert_eq!(album_artist(&t), "Unknown artist");
    assert!(matches!(album_key(&t, &p), AlbumKey::Folder(_)));
}

#[test]
fn same_name_artists_with_different_mbids_stay_distinct() {
    assert_ne!(artist_key("Sam", Some("a")), artist_key("Sam", Some("b")));
    assert_eq!(artist_key("Sam", None), artist_key(" SAM ", None));
    assert_eq!(artist_key("Sam", Some("a")), "mbid:a");
    assert_eq!(artist_key("Sam", None), "name:sam");
    let p = Path::new("/x/y/1.mp3");
    let a = album_key(&mem("Sam", Some("a"), "Hits"), p);
    let b = album_key(&mem("Sam", Some("b"), "Hits"), p);
    assert_ne!(a, b);
    assert_ne!(a.as_db_key(), b.as_db_key());
    assert_eq!(
        album_key(&mem("Sam", None, "Hits"), p),
        album_key(&mem("sam", None, "Hits"), p)
    );
}

#[test]
fn fixture_two_displays_merged_title() {
    for f in ["Beta/Two CD1/01.flac", "Beta/Two CD2/01.flac"] {
        assert_eq!(display_album(&tags(f), &fx(f)), "Fixture Two");
    }
    let mut t = mem("A", None, "Disc 1");
    assert_eq!(display_album(&t, Path::new("/m/Folder/1.mp3")), "Disc 1");
    t.album = None;
    assert_eq!(display_album(&t, Path::new("/m/Folder/1.mp3")), "Folder");
}

#[test]
fn compilation_keys_under_various_artists() {
    let mut t = mem("X", Some("m"), "Mix");
    t.album_artist = None;
    t.album_artist_mbids.clear();
    t.compilation = true;
    assert_eq!(album_artist(&t), "Various Artists");
    assert_eq!(
        album_key(&t, Path::new("/a/b.mp3")),
        AlbumKey::Named { artist: "name:various artists".into(), title: "mix".into() }
    );
}

#[test]
fn sort_name_rules() {
    let mut t = mem("The Band", None, "A");
    t.album_artist_sort = Some("Band, The".into());
    assert_eq!(sort_name(&t), "Band, The");
    t.album_artist_sort = None;
    t.artist_sort = Some("Band, The (artist)".into());
    assert_eq!(sort_name(&t), "Band, The (artist)");
    t.artists = vec!["Other".into()];
    assert_eq!(sort_name(&t), "The Band");
}

#[test]
fn various_artists_mbid_maps_to_name_key() {
    const VA_MBID: &str = "89ad4ac3-39f7-470e-963a-56509c546377";
    assert_eq!(artist_key("Various Artists", Some(VA_MBID)), "name:various artists");
    assert_eq!(artist_key("VA", Some(&VA_MBID.to_uppercase())), "name:various artists");

    let t = mem("Various Artists", Some(VA_MBID), "Mix");
    assert_eq!(album_artist_key(&t), "name:various artists");
    assert_eq!(
        album_key(&t, Path::new("Various/Mix/01.mp3")),
        AlbumKey::Named { artist: "name:various artists".into(), title: "mix".into() }
    );
}
