use phlow_library::{Bucket, Collator, album_title_key, bucket_of, fold, strip_disc_suffix};
use std::cmp::Ordering;

#[test]
fn fold_strips_marks_and_case() {
    assert_eq!(fold("  Élan  Café "), "elan cafe");
}

#[test]
fn disc_markers_merge() {
    assert_eq!(album_title_key("Fixture Two (Disc 1)"), album_title_key("Fixture Two [CD 2]"));
    assert_eq!(album_title_key("Fixture Two (Disc 1)"), "fixture two");
    assert_eq!(album_title_key("Fixture Two disc 12"), "fixture two");
    assert_eq!(album_title_key("Fixture Two CD 1"), "fixture two");
}

#[test]
fn strip_keeps_case_and_accents() {
    assert_eq!(strip_disc_suffix("Fixture Two (Disc 1)"), "Fixture Two");
    assert_eq!(strip_disc_suffix("Élan [cd 2]"), "Élan");
    assert_eq!(strip_disc_suffix("Élan DISC 3"), "Élan");
    assert_eq!(strip_disc_suffix("Disc 1 Blues"), "Disc 1 Blues");
    assert_eq!(strip_disc_suffix("Plain"), "Plain");
}

#[test]
fn buckets() {
    assert_eq!(bucket_of("élan").glyph(), 'E');
    assert_eq!(bucket_of("The Beatles").glyph(), 'T');
    assert_eq!(bucket_of("1989").glyph(), '#');
    assert_eq!(bucket_of("").glyph(), '#');
    assert_eq!(bucket_of("  zed").0, 26);
    assert_eq!(bucket_of("日本").glyph(), '#');
    assert!(Bucket(0) < Bucket(1));
}

#[test]
fn numeric_collation() {
    let c = Collator::new();
    assert_eq!(c.cmp("Album 2", "Album 10"), Ordering::Less);
    assert_eq!(c.cmp("abc", "ABC"), Ordering::Equal);
    assert_ne!(c.cmp("cafe", "café"), Ordering::Equal);
}

#[test]
fn non_decomposing_latin_letters_fold() {
    assert_eq!(bucket_of("Øye").glyph(), 'O');
    assert_eq!(fold("Łódź"), "lodz");
    assert_eq!(fold("Straße Æon Œuvre Đa Þor ı"), "strasse aeon oeuvre da thor i");
    assert_eq!(strip_disc_suffix("Disc 1"), "Disc 1");
    assert_eq!(strip_disc_suffix("CD 10"), "CD 10");
}

#[test]
fn sort_keys_order_like_cmp() {
    let c = Collator::new();
    let words = [
        "Album 10", "Album 2", "abc", "ABC", "café", "cafe", "Cafe", "Élan", "elan", "Zed", "zed ",
        "The Beatles", "1989", "日本", "Øye", "Oye", "", " ", "a-b", "ab", "Straße", "strasse",
    ];
    let key = |s: &str| {
        let mut k = Vec::new();
        c.sort_key(s, &mut k);
        k
    };
    for a in words {
        for b in words {
            assert_eq!(key(a).cmp(&key(b)), c.cmp(a, b), "{a:?} vs {b:?}");
        }
    }
}

#[test]
fn ascii_fold_matches_unicode_fold() {
    use phlow_library::text::fold_into;
    for s in ["  Hello\tWorld\x0b ", "ABC  def", "", "   ", "a\x1fb", "Mix 1", "\r\nX\x0cY"] {
        let mut out = String::from("keep:");
        fold_into(s, &mut out);
        let slow: String = s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
        assert_eq!(out, format!("keep:{slow}"), "{s:?}");
        assert_eq!(fold(s), slow);
    }
    let mut out = String::new();
    fold_into(" Élan  Café ", &mut out);
    assert_eq!(out, "elan cafe");
}
