use crate::common;

use std::path::PathBuf;

use image::{Rgba, RgbaImage};
use phlow_library::{ArtStore, VariantSize, folder_cover, pick_palette};

fn fx(p: &str) -> PathBuf {
    common::fixture_path(p)
}

fn png(img: &RgbaImage) -> Vec<u8> {
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
    out
}

fn store() -> (tempfile::TempDir, ArtStore) {
    let dir = tempfile::tempdir().unwrap();
    let s = ArtStore::open(dir.path()).unwrap();
    (dir, s)
}

#[test]
fn ingest_is_idempotent_and_never_upscales() {
    let (_d, s) = store();
    let bytes = std::fs::read(fx("Beta/Two CD1/folder.jpg")).unwrap(); // 300 px
    let k1 = s.ingest(&bytes).unwrap();
    let k2 = s.ingest(&bytes).unwrap();
    assert_eq!(k1, k2);
    assert_eq!(s.variant(k1, VariantSize::S64).unwrap().unwrap().width(), 64);
    assert_eq!(s.variant(k1, VariantSize::S256).unwrap().unwrap().width(), 256);
    assert_eq!(s.variant(k1, VariantSize::S512).unwrap().unwrap().width(), 300);
    assert!(s.palette(k1).unwrap().is_some());
}

#[test]
fn non_square_crops_to_shorter_side() {
    let (_d, s) = store();
    let img = RgbaImage::from_fn(400, 200, |x, _| Rgba([(x % 256) as u8, 10, 10, 255]));
    let k = s.ingest(&png(&img)).unwrap();
    let v = s.variant(k, VariantSize::S512).unwrap().unwrap();
    assert_eq!((v.width(), v.height()), (200, 200));
}

#[test]
fn non_square_large_variant_does_not_bleed_cropped_margins() {
    let (_d, s) = store();
    for (w, h) in [(2400u32, 1800u32), (1800u32, 2400u32)] {
        let n = w.min(h);
        let (x0, y0) = ((w - n) / 2, (h - n) / 2);
        let img = RgbaImage::from_fn(w, h, |x, y| {
            if x >= x0 && x < x0 + n && y >= y0 && y < y0 + n {
                Rgba([0, 0, 220, 255])
            } else {
                Rgba([255, 0, 0, 255])
            }
        });
        let png_bytes = png(&img);
        let mut jpg_bytes = Vec::new();
        let rgb = image::DynamicImage::ImageRgba8(img).to_rgb8();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg_bytes, 95)
            .encode_image(&rgb)
            .unwrap();

        for (kind, bytes) in [("png", png_bytes), ("jpg", jpg_bytes)] {
            let k = s.ingest(&bytes).unwrap();
            let v512 = s.variant(k, VariantSize::S512).unwrap().unwrap();
            let large = ArtStore::large(&bytes).unwrap();
            assert_eq!(large.dimensions(), (1024, 1024));
            for (lx, ly, sx, sy) in [
                (0u32, 512u32, 0u32, 256u32),
                (1023, 512, 511, 256),
                (512, 0, 256, 0),
                (512, 1023, 256, 511),
            ] {
                let pl = large.get_pixel(lx, ly).0;
                let p5 = v512.get_pixel(sx, sy).0;
                let tol = if kind == "png" { 1 } else { 4 };
                assert!(
                    pl[0].abs_diff(p5[0]) <= tol && pl[2].abs_diff(p5[2]) <= tol,
                    "{w}x{h} {kind} at ({lx},{ly}): large={pl:?} bled outside crop vs v512={p5:?}"
                );
            }
        }
    }
}

#[test]
fn tiny_source_stored_once_at_native_size() {
    let (_d, s) = store();
    let img = RgbaImage::from_pixel(40, 40, Rgba([200, 30, 30, 255]));
    let k = s.ingest(&png(&img)).unwrap();
    for size in [VariantSize::S64, VariantSize::S128, VariantSize::S256, VariantSize::S512] {
        assert_eq!(s.variant(k, size).unwrap().unwrap().width(), 40);
    }
}

/// Something with edges in it, so that a scaled picture is not just a colour.
fn patterned(w: u32, h: u32) -> RgbaImage {
    RgbaImage::from_fn(w, h, |x, y| Rgba([(x * 7 % 256) as u8, (y * 5 % 256) as u8, ((x ^ y) % 256) as u8, 255]))
}

#[test]
fn the_large_variant_is_made_from_the_original_when_it_is_first_wanted() {
    let (_d, s) = store();
    let original = png(&patterned(1500, 1400));
    let k = s.ingest(&original).unwrap();
    let side = |size| s.variant(k, size).unwrap().unwrap().width();
    assert_eq!((side(VariantSize::S512), side(VariantSize::S1024)), (512, 512), "importing makes none");
    assert!(s.can_grow(k).unwrap());

    let large = ArtStore::large(&original).unwrap();
    assert_eq!(large.dimensions(), (1024, 1024));
    s.keep_large(k, &large).unwrap();
    assert_eq!((side(VariantSize::S512), side(VariantSize::S1024)), (512, 1024));
    assert!(!s.can_grow(k).unwrap(), "once is enough");
}

#[test]
fn a_large_variant_is_never_enlarged() {
    let (_d, s) = store();
    let between = png(&patterned(700, 700));
    let k = s.ingest(&between).unwrap();
    assert!(s.can_grow(k).unwrap());
    s.keep_large(k, &ArtStore::large(&between).unwrap()).unwrap();
    assert_eq!(s.variant(k, VariantSize::S1024).unwrap().unwrap().width(), 700);
    assert_eq!(s.variant(k, VariantSize::S512).unwrap().unwrap().width(), 512);
    for n in [300, 512] {
        let k = s.ingest(&png(&patterned(n, n))).unwrap();
        assert!(!s.can_grow(k).unwrap(), "{n} has nothing more to show");
    }
    assert!(!s.can_grow(phlow_library::CoverKey(7)).unwrap());
    assert!(ArtStore::large(b"not an image").is_err());
}

#[test]
fn a_large_variant_from_a_transparent_png_is_opaque_and_matches_the_stored_variant() {
    let (_d, s) = store();
    for side in [1200u32, 700u32] {
        let img = RgbaImage::from_fn(side, side, |_, y| {
            if y < side / 3 {
                Rgba([200, 100, 50, 0])
            } else if y < 2 * side / 3 {
                Rgba([200, 100, 50, 128])
            } else {
                Rgba([200, 100, 50, 255])
            }
        });
        let bytes = png(&img);
        let k = s.ingest(&bytes).unwrap();
        let v512 = s.variant(k, VariantSize::S512).unwrap().unwrap();
        let fresh = ArtStore::large(&bytes).unwrap();
        assert!(
            fresh.pixels().all(|p| p[3] == 255),
            "side={side}: fresh large variant kept alpha < 255"
        );
        s.keep_large(k, &fresh).unwrap();
        let stored = s.variant(k, VariantSize::S1024).unwrap().unwrap();
        assert!(stored.pixels().all(|p| p[3] == 255));

        let out_side = fresh.width();
        for frac in [1u32, 3, 5] {
            let p_fresh = fresh.get_pixel(out_side / 2, out_side * frac / 6).0;
            let p_stored = stored.get_pixel(out_side / 2, out_side * frac / 6).0;
            let p_512 = v512.get_pixel(512 / 2, 512 * frac / 6).0;
            for c in 0..4 {
                assert!(
                    p_fresh[c].abs_diff(p_stored[c]) <= 4,
                    "side={side} band={frac} ch={c}: fresh={p_fresh:?} stored={p_stored:?}"
                );
                assert!(
                    p_fresh[c].abs_diff(p_512[c]) <= 4,
                    "side={side} band={frac} ch={c}: fresh={p_fresh:?} v512={p_512:?}"
                );
            }
        }
    }
}

#[test]
fn unknown_key_and_bad_bytes() {
    let (_d, s) = store();
    assert!(s.variant(phlow_library::CoverKey(7), VariantSize::S64).unwrap().is_none());
    assert!(s.palette(phlow_library::CoverKey(7)).unwrap().is_none());
    assert!(s.ingest(b"not an image").is_err());
}

#[test]
fn reopen_keeps_data() {
    let dir = tempfile::tempdir().unwrap();
    let img = RgbaImage::from_pixel(100, 100, Rgba([20, 90, 40, 255]));
    let k = ArtStore::open(dir.path()).unwrap().ingest(&png(&img)).unwrap();
    let s = ArtStore::open(dir.path()).unwrap();
    assert!(s.variant(k, VariantSize::S64).unwrap().is_some());
    let p = s.palette(k).unwrap().unwrap();
    assert_eq!(p.background, [20, 90, 40]);
    assert!(!p.thumbhash.is_empty());
}

#[test]
fn palette_of_flat_cover() {
    let img = RgbaImage::from_pixel(64, 64, Rgba([0x30, 0x50, 0xa0, 255]));
    let p = pick_palette(&img);
    assert_eq!(p.background, [0x30, 0x50, 0xa0]);
    assert!(!p.light);
    assert_eq!(p.primary, [0xF6, 0xF6, 0xF6]);
    assert!(!p.thumbhash.is_empty());
}

#[test]
fn palette_of_light_flat_cover() {
    let img = RgbaImage::from_pixel(64, 64, Rgba([0xF0, 0xF0, 0xF0, 255]));
    let p = pick_palette(&img);
    assert!(p.light);
    assert_eq!(p.primary, [0x12, 0x12, 0x12]);
}

#[test]
fn palette_picks_distinct_centre_colour() {
    let img = RgbaImage::from_fn(64, 64, |x, y| {
        if (16..48).contains(&x) && (16..48).contains(&y) {
            Rgba([0xF0, 0xE0, 0x20, 255])
        } else {
            Rgba([0x10, 0x20, 0x60, 255])
        }
    });
    let p = pick_palette(&img);
    assert_eq!(p.background, [0x10, 0x20, 0x60]);
    assert_eq!(p.primary, [0xF0, 0xE0, 0x20]);
    assert_eq!(p.accent, [0xF0, 0xE0, 0x20]);
}

#[test]
fn folder_cover_found() {
    assert!(folder_cover(&fx("Beta/Two CD1")).is_some());
    assert!(folder_cover(&fx("Beta/Two CD2")).is_none());
}

#[test]
fn folder_cover_is_case_insensitive_and_ordered() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("Front.PNG"), b"x").unwrap();
    std::fs::write(d.path().join("Folder.jpg"), b"x").unwrap();
    std::fs::write(d.path().join("other.jpg"), b"x").unwrap();
    assert_eq!(folder_cover(d.path()).unwrap().file_name().unwrap(), "Folder.jpg");
}

#[test]
fn art_store_is_send() {
    fn is_send<T: Send>() {}
    is_send::<ArtStore>();
}
