use crate::common;

use std::path::PathBuf;

use lofty::config::WriteOptions;
use lofty::id3::v2::{Frame, Id3v2Tag, UniqueFileIdentifierFrame};
use lofty::prelude::*;
use lofty::tag::{ItemKey, ItemValue, Tag, TagItem, TagType};
use phlow_library::{AudioFormat, read_front_cover, read_tags};

fn fx(p: &str) -> PathBuf {
    common::fixture_path(p)
}

#[test]
fn reads_mp3_tags_and_release_id() {
    let t = read_tags(&fx("Alpha/Fixture One/02.mp3")).unwrap();
    assert_eq!(t.title.as_deref(), Some("Fixture One 2")); // make.sh titles tracks "<album> <n>"
    assert_eq!(t.album_artist.as_deref(), Some("Alpha"));
    assert_eq!(t.artists, vec!["Alpha"]);
    assert_eq!(t.album.as_deref(), Some("Fixture One"));
    assert_eq!(t.track_no, Some(2));
    assert_eq!(t.year, Some(2001));
    assert_eq!(
        t.mb_release_id.as_deref(),
        Some("11111111-1111-1111-1111-111111111111")
    );
    assert_eq!(t.format, AudioFormat::Mp3);
    assert_eq!(t.sample_rate, 44_100);
    // 44,100 samples + LAME delay (576) + padding (1404) = 40 MPEG frames = 46,080 samples (1045 ms).
    // Lofty computes MP3 duration from the Xing frame count without subtracting LAME delay/padding,
    // and encoder delay/padding handling is left to Symphonia at decode time.
    assert!(
        (1040..=1050).contains(&t.duration_ms),
        "expected ~1045 ms (44,100 samples + LAME delay/padding), got {} ms",
        t.duration_ms
    );
}

#[test]
fn reads_artist_mbids_and_composer() {
    let t1 = read_tags(&fx("Alpha/Fixture One/01.mp3")).unwrap();
    assert_eq!(
        t1.artist_mbids,
        vec!["22222222-2222-2222-2222-222222222222"]
    );
    assert_eq!(
        t1.album_artist_mbids,
        vec!["22222222-2222-2222-2222-222222222222"]
    );
    assert_eq!(t1.composer.as_deref(), Some("Composer A"));

    let t2 = read_tags(&fx("Alpha/Fixture One/02.mp3")).unwrap();
    assert_eq!(
        t2.artist_mbids,
        vec!["22222222-2222-2222-2222-222222222222"]
    );
    assert_eq!(
        t2.album_artist_mbids,
        vec!["22222222-2222-2222-2222-222222222222"]
    );
    assert_eq!(t2.composer, None);
}

#[test]
fn reads_flac_discs_and_properties() {
    let d1 = read_tags(&fx("Beta/Two CD1/01.flac")).unwrap();
    assert_eq!(d1.album.as_deref(), Some("Fixture Two (Disc 1)"));
    assert_eq!(d1.disc_no, Some(1));
    assert_eq!(d1.artists, vec!["Beta"]);
    assert_eq!(d1.mb_release_id, None);
    assert!(d1.artist_mbids.is_empty());
    assert_eq!(d1.format, AudioFormat::Flac);
    assert_eq!(d1.sample_rate, 48_000);
    assert!((990..=1010).contains(&d1.duration_ms));

    let d2 = read_tags(&fx("Beta/Two CD2/01.flac")).unwrap();
    assert_eq!(d2.album.as_deref(), Some("Fixture Two (Disc 2)"));
    assert_eq!(d2.disc_no, Some(2));
    assert_eq!(d2.artists, vec!["Beta"]);
    assert_eq!(d2.format, AudioFormat::Flac);
    assert_eq!(d2.sample_rate, 48_000);
}

#[test]
fn reads_compilation_flag_and_diacritics() {
    let mix1 = read_tags(&fx("Various/Mix/01.mp3")).unwrap();
    assert!(mix1.compilation);
    assert_eq!(mix1.album.as_deref(), Some("Mix"));
    assert_eq!(mix1.artists, vec!["Gamma"]);
    assert!(mix1.album_artist.is_none());

    let mix2 = read_tags(&fx("Various/Mix/02.mp3")).unwrap();
    assert!(mix2.compilation);
    assert_eq!(mix2.artists, vec!["Delta"]);
    assert!(mix2.album_artist.is_none());

    let elan = read_tags(&fx("Élan/Café/01.mp3")).unwrap();
    assert_eq!(elan.title.as_deref(), Some("Naïve Song"));
    assert_eq!(elan.album.as_deref(), Some("Café"));
    assert_eq!(elan.artists, vec!["Élan"]);
}

#[test]
fn untagged_file_reads_with_empty_fields() {
    let t = read_tags(&fx("Loose/untagged.mp3")).unwrap();
    assert!(t.title.is_none() && t.album.is_none() && t.artists.is_empty());
    assert_eq!(t.format, AudioFormat::Mp3);
    assert_eq!(t.sample_rate, 44_100);
    assert!(
        (1040..=1050).contains(&t.duration_ms),
        "expected ~1045 ms (44,100 samples + LAME delay/padding), got {} ms",
        t.duration_ms
    );
}

#[test]
fn broken_file_is_an_error() {
    assert!(read_tags(&fx("Loose/broken.mp3")).is_err());
}

#[test]
fn embedded_cover_is_found_only_where_present() {
    let cover = read_front_cover(&fx("Alpha/Fixture One/01.mp3"))
        .unwrap()
        .expect("Alpha track should have embedded front cover");
    assert!(cover.starts_with(b"\x89PNG\r\n\x1a\n"));
    assert!(read_front_cover(&fx("Beta/Two CD1/01.flac")).unwrap().is_none());
}

#[test]
fn reads_ufid_recording_id_sort_names_original_year_multi_artists_and_replaygain() {
    let dir = tempfile::tempdir().unwrap();
    let dst = dir.path().join("extended.mp3");
    std::fs::copy(fx("Loose/untagged.mp3"), &dst).unwrap();

    let mut tag = Tag::new(TagType::Id3v2);
    tag.insert_text(ItemKey::TrackTitle, "Extended".into());
    tag.push(TagItem::new(
        ItemKey::TrackArtist,
        ItemValue::Text("First Artist".into()),
    ));
    tag.push(TagItem::new(
        ItemKey::TrackArtist,
        ItemValue::Text("Second Artist".into()),
    ));
    tag.push(TagItem::new(
        ItemKey::MusicBrainzArtistId,
        ItemValue::Text("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa".into()),
    ));
    tag.push(TagItem::new(
        ItemKey::MusicBrainzArtistId,
        ItemValue::Text("bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb".into()),
    ));
    tag.insert_text(ItemKey::TrackArtistSortOrder, "Artist, First".into());
    tag.insert_text(ItemKey::AlbumArtistSortOrder, "Various, Sort".into());
    tag.insert_text(ItemKey::OriginalReleaseDate, "1997-04-15".into());
    tag.insert_text(
        ItemKey::MusicBrainzTrackId,
        "33333333-3333-3333-3333-333333333333".into(),
    );
    tag.insert_text(ItemKey::ReplayGainTrackGain, "-6.25 dB".into());
    tag.insert_text(ItemKey::ReplayGainTrackPeak, "0.987654".into());
    tag.insert_text(ItemKey::ReplayGainAlbumGain, "-5.50 dB".into());
    tag.insert_text(ItemKey::ReplayGainAlbumPeak, "1.000000".into());

    let mut id3: Id3v2Tag = tag.into();
    id3.insert(Frame::UniqueFileIdentifier(
        UniqueFileIdentifierFrame::new(
            "http://musicbrainz.org",
            b"44444444-4444-4444-4444-444444444444".to_vec(),
        ),
    ));
    id3.save_to_path(&dst, WriteOptions::default()).unwrap();

    let rec = read_tags(&dst).unwrap();
    assert_eq!(rec.artists, vec!["First Artist", "Second Artist"]);
    assert_eq!(
        rec.artist_mbids,
        vec![
            "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa",
            "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb",
        ]
    );
    assert_eq!(rec.artist_sort.as_deref(), Some("Artist, First"));
    assert_eq!(rec.album_artist_sort.as_deref(), Some("Various, Sort"));
    assert_eq!(rec.original_year, Some(1997));
    assert_eq!(
        rec.mb_recording_id.as_deref(),
        Some("44444444-4444-4444-4444-444444444444")
    );
    assert_eq!(
        rec.mb_release_track_id.as_deref(),
        Some("33333333-3333-3333-3333-333333333333")
    );
    assert_eq!(rec.rg_track_gain, Some(-6.25));
    assert_eq!(rec.rg_track_peak, Some(0.987654));
    assert_eq!(rec.rg_album_gain, Some(-5.5));
    assert_eq!(rec.rg_album_peak, Some(1.0));
}

#[test]
fn splits_semicolon_artists_and_guesses_format_from_content() {
    let dir = tempfile::tempdir().unwrap();
    // Deliberately non-audio extension so Probe must guess from file contents.
    let dst = dir.path().join("renamed.bin");
    std::fs::copy(fx("Loose/untagged.mp3"), &dst).unwrap();

    let mut tag = Tag::new(TagType::Id3v2);
    tag.insert_text(ItemKey::TrackArtist, "Alice; Bob".into());
    tag.save_to_path(&dst, WriteOptions::default()).unwrap();

    let rec = read_tags(&dst).unwrap();
    assert_eq!(rec.format, AudioFormat::Mp3);
    assert_eq!(rec.artists, vec!["Alice", "Bob"]);
}

#[test]
fn keeps_slashes_in_artist_name() {
    let dir = tempfile::tempdir().unwrap();
    let dst = dir.path().join("acdc.mp3");
    std::fs::copy(fx("Loose/untagged.mp3"), &dst).unwrap();

    let mut tag = Tag::new(TagType::Id3v2);
    tag.insert_text(ItemKey::TrackArtist, "AC/DC".into());
    tag.save_to_path(&dst, WriteOptions::default()).unwrap();

    let rec = read_tags(&dst).unwrap();
    assert_eq!(rec.artists, vec!["AC/DC"]);
}

#[test]
fn front_cover_prefers_cover_front_else_first_picture() {
    use lofty::picture::{MimeType, Picture, PictureType};

    let dir = tempfile::tempdir().unwrap();
    let dst = dir.path().join("covers.mp3");
    std::fs::copy(fx("Loose/untagged.mp3"), &dst).unwrap();

    // Only a non-front picture -> falls back to first picture.
    let mut tag = Tag::new(TagType::Id3v2);
    tag.push_picture(
        Picture::unchecked(b"BACK-BYTES".to_vec())
            .pic_type(PictureType::CoverBack)
            .mime_type(MimeType::Png)
            .build(),
    );
    tag.save_to_path(&dst, WriteOptions::default()).unwrap();
    assert_eq!(
        read_front_cover(&dst).unwrap().as_deref(),
        Some(b"BACK-BYTES".as_slice())
    );

    // Add a CoverFront after CoverBack -> prefers CoverFront.
    tag.push_picture(
        Picture::unchecked(b"FRONT-BYTES".to_vec())
            .pic_type(PictureType::CoverFront)
            .mime_type(MimeType::Png)
            .build(),
    );
    tag.save_to_path(&dst, WriteOptions::default()).unwrap();
    assert_eq!(
        read_front_cover(&dst).unwrap().as_deref(),
        Some(b"FRONT-BYTES".as_slice())
    );
}

