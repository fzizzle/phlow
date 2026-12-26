//! Cover store (`art.db`): content-keyed variants and palettes.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use fast_image_resize::images::{Image, ImageRef};
use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};
use image::{DynamicImage, ImageDecoder, ImageReader, RgbImage, RgbaImage};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use xxhash_rust::xxh3::{xxh3_128, xxh3_128_with_seed};

use crate::db::DbError;
use crate::ids::CoverKey;
use crate::palette::{CoverPalette, pick_palette};

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum VariantSize {
    S64,
    S128,
    S256,
    S512,
    /// Made when it is first asked for, from the original.
    S1024,
}

impl VariantSize {
    pub const ALL: [VariantSize; 5] = [Self::S64, Self::S128, Self::S256, Self::S512, Self::S1024];

    pub fn px(self) -> u32 {
        match self {
            VariantSize::S64 => 64,
            VariantSize::S128 => 128,
            VariantSize::S256 => 256,
            VariantSize::S512 => 512,
            VariantSize::S1024 => 1024,
        }
    }
}

#[derive(Debug)]
pub enum ArtError {
    Db(DbError),
    Image(image::ImageError),
    Resize(fast_image_resize::ResizeError),
    /// Stored data could not be read back.
    Corrupt(&'static str),
}

impl std::fmt::Display for ArtError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ArtError::Db(e) => write!(f, "{e}"),
            ArtError::Image(e) => write!(f, "cover image error: {e}"),
            ArtError::Resize(e) => write!(f, "cover resize error: {e}"),
            ArtError::Corrupt(m) => write!(f, "cover store corrupt: {m}"),
        }
    }
}

impl std::error::Error for ArtError {}

impl From<DbError> for ArtError {
    fn from(e: DbError) -> Self {
        ArtError::Db(e)
    }
}
impl From<rusqlite::Error> for ArtError {
    fn from(e: rusqlite::Error) -> Self {
        ArtError::Db(e.into())
    }
}
impl From<image::ImageError> for ArtError {
    fn from(e: image::ImageError) -> Self {
        ArtError::Image(e)
    }
}
impl From<fast_image_resize::ResizeError> for ArtError {
    fn from(e: fast_image_resize::ResizeError) -> Self {
        ArtError::Resize(e)
    }
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS cover(
  key BLOB PRIMARY KEY,
  src_w INTEGER NOT NULL, src_h INTEGER NOT NULL,
  bg BLOB NOT NULL, primary_c BLOB NOT NULL, secondary BLOB NOT NULL, accent BLOB NOT NULL,
  light INTEGER NOT NULL,
  thumbhash BLOB NOT NULL
);
CREATE TABLE IF NOT EXISTS variant(
  key BLOB NOT NULL, side INTEGER NOT NULL, w INTEGER NOT NULL, h INTEGER NOT NULL,
  format TEXT NOT NULL CHECK(format IN ('rgba','jpeg')),
  bytes BLOB NOT NULL,
  PRIMARY KEY(key, side)
);
CREATE TABLE IF NOT EXISTS artist_photo(
  artist TEXT NOT NULL,
  source TEXT NOT NULL CHECK(source IN ('folder','web')),
  cover BLOB,
  author TEXT, licence TEXT, page TEXT,
  path TEXT, size INTEGER, mtime_ns INTEGER,
  looked INTEGER NOT NULL,
  PRIMARY KEY(artist, source)
) WITHOUT ROWID;
";

pub struct ArtStore {
    dir: PathBuf,
    pub(crate) conn: Connection,
}

pub(crate) fn key_bytes(k: CoverKey) -> [u8; 16] {
    k.0.to_be_bytes()
}

/// Crops a tightly packed `w x h` pixel buffer (`bpp` bytes per pixel) to its
/// centred `n x n` square in place, allocating nothing.
fn crop_center_square_in_place(raw: &mut Vec<u8>, w: u32, h: u32, bpp: usize) -> u32 {
    crop_square_in_place(raw, w, h, bpp, h.saturating_sub(w) / 2)
}

/// The same with the square of a tall picture `top` pixels from its upper edge.
fn crop_square_in_place(raw: &mut Vec<u8>, w: u32, h: u32, bpp: usize, top: u32) -> u32 {
    let n = w.min(h);
    if w == h {
        return n;
    }
    let dst_stride = n as usize * bpp;
    if h > w {
        let start = top as usize * dst_stride;
        let len = n as usize * dst_stride;
        raw.copy_within(start..start + len, 0);
        raw.truncate(len);
    } else {
        let left = ((w - n) / 2) as usize;
        let src_stride = w as usize * bpp;
        let left_bytes = left * bpp;
        for y in 0..n as usize {
            let src_start = y * src_stride + left_bytes;
            raw.copy_within(src_start..src_start + dst_stride, y * dst_stride);
        }
        raw.truncate(n as usize * dst_stride);
    }
    n
}

/// The middle square of a picture, and the width and height it had.
fn decode_square(bytes: &[u8]) -> Result<(RgbaImage, (u32, u32)), ArtError> {
    let img = ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(image::ImageError::IoError)?
        .decode()?
        .into_rgba8();
    let (w, h) = img.dimensions();
    let mut raw = img.into_raw();
    let n = crop_center_square_in_place(&mut raw, w, h, 4);
    let square = RgbaImage::from_raw(n, n, raw).expect("square buffer size matches");
    Ok((square, (w, h)))
}

/// A portrait or a whole cover with more than this is not decoded: 40 megapixels.
const PORTRAIT_PIXELS: u64 = 40_000_000;

/// Sets the key of a portrait apart from that of the same file as a cover, which
/// is cut differently.
const PORTRAIT_SEED: u64 = 0x0070_6f72_7472_6169;

/// Whether a picture of this size is shown as its square everywhere: its sides differ by a
/// hundredth at most, or it is a strip, of which nothing could be seen as a whole.
fn stays_square(w: u32, h: u32) -> bool {
    let (short, long) = (u64::from(w.min(h)), u64::from(w.max(h)));
    long * 100 <= short * 101 || long > short * 4
}

/// The square of a portrait: the middle of its width, and near the top of its
/// height, where the face is. Not larger than the largest variant.
fn decode_portrait(bytes: &[u8]) -> Result<RgbaImage, ArtError> {
    let mut decoder = ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(image::ImageError::IoError)?
        .into_decoder()?;
    let (w, h) = decoder.dimensions();
    if u64::from(w) * u64::from(h) > PORTRAIT_PIXELS {
        return Err(ArtError::Corrupt("portrait too large"));
    }
    let turned = decoder.orientation()?;
    let mut img = DynamicImage::from_decoder(decoder)?;
    img.apply_orientation(turned);
    let img = img.into_rgba8();
    let (w, h) = img.dimensions();
    let mut raw = img.into_raw();
    let top = (u64::from(h.saturating_sub(w)) * 8 / 100) as u32;
    let n = crop_square_in_place(&mut raw, w, h, 4, top);
    let square = RgbaImage::from_raw(n, n, raw).expect("square buffer size matches");
    let side = n.min(VariantSize::S1024.px());
    let has_alpha = square.pixels().any(|p| p[3] != 255);
    resize_rgba_ref(&mut Resizer::new(), &square, side, has_alpha)
}

fn composite_over_black(rgba: [u8; 4]) -> [u8; 3] {
    let a = u16::from(rgba[3]);
    if a == 255 {
        [rgba[0], rgba[1], rgba[2]]
    } else if a == 0 {
        [0, 0, 0]
    } else {
        [
            ((u16::from(rgba[0]) * a + 127) / 255) as u8,
            ((u16::from(rgba[1]) * a + 127) / 255) as u8,
            ((u16::from(rgba[2]) * a + 127) / 255) as u8,
        ]
    }
}

fn flatten_rgba(img: &mut RgbaImage) {
    for px in img.as_mut().as_chunks_mut::<4>().0 {
        let [r, g, b] = composite_over_black(*px);
        *px = [r, g, b, 255];
    }
}

fn rgb_to_rgba(rgb: &RgbImage) -> RgbaImage {
    let (w, h) = rgb.dimensions();
    let mut raw = Vec::with_capacity(w as usize * h as usize * 4);
    for &[r, g, b] in rgb.as_raw().as_chunks::<3>().0 {
        raw.extend_from_slice(&[r, g, b, 255]);
    }
    RgbaImage::from_raw(w, h, raw).expect("rgba buffer size matches")
}

fn resize_rgba_ref(
    resizer: &mut Resizer,
    img: &RgbaImage,
    side: u32,
    use_alpha: bool,
) -> Result<RgbaImage, ArtError> {
    let (w, h) = img.dimensions();
    if w == side && h == side {
        return Ok(img.clone());
    }
    let src = ImageRef::new(w, h, img.as_raw(), PixelType::U8x4)
        .map_err(|_| fast_image_resize::ResizeError::PixelTypesAreDifferent)?;
    let mut dst = Image::new(side, side, PixelType::U8x4);
    let opts = ResizeOptions::new().resize_alg(SCALING).use_alpha(use_alpha);
    resizer.resize(&src, &mut dst, &opts)?;
    Ok(RgbaImage::from_raw(side, side, dst.into_vec()).expect("buffer size matches"))
}

fn resize_square_rgb(rgb: RgbImage, max_side: u32) -> Result<RgbImage, ArtError> {
    let (w, h) = rgb.dimensions();
    let mut raw = rgb.into_raw();
    let n = crop_center_square_in_place(&mut raw, w, h, 3);
    let side = n.min(max_side);
    if side == n {
        return Ok(RgbImage::from_raw(n, n, raw).expect("rgb square buffer size matches"));
    }
    let src = ImageRef::new(n, n, &raw, PixelType::U8x3)
        .map_err(|_| fast_image_resize::ResizeError::PixelTypesAreDifferent)?;
    let mut dst = Image::new(side, side, PixelType::U8x3);
    let opts = ResizeOptions::new().resize_alg(SCALING);
    Resizer::new().resize(&src, &mut dst, &opts)?;
    drop(raw);
    Ok(RgbImage::from_raw(side, side, dst.into_vec()).expect("buffer size matches"))
}

fn resize_square_opaque_rgba(rgba: RgbaImage, max_side: u32) -> Result<RgbaImage, ArtError> {
    let (w, h) = rgba.dimensions();
    let mut raw = rgba.into_raw();
    let n = crop_center_square_in_place(&mut raw, w, h, 4);
    let side = n.min(max_side);
    if side == n {
        return Ok(RgbaImage::from_raw(n, n, raw).expect("rgba square buffer size matches"));
    }
    let src = ImageRef::new(n, n, &raw, PixelType::U8x4)
        .map_err(|_| fast_image_resize::ResizeError::PixelTypesAreDifferent)?;
    let mut dst = Image::new(side, side, PixelType::U8x4);
    let opts = ResizeOptions::new().resize_alg(SCALING).use_alpha(false);
    Resizer::new().resize(&src, &mut dst, &opts)?;
    drop(raw);
    Ok(RgbaImage::from_raw(side, side, dst.into_vec()).expect("buffer size matches"))
}

fn jpeg(image: &RgbaImage) -> Result<Vec<u8>, ArtError> {
    let (w, h) = image.dimensions();
    let mut raw = Vec::with_capacity(w as usize * h as usize * 3);
    for &px in image.as_raw().as_chunks::<4>().0 {
        raw.extend_from_slice(&composite_over_black(px));
    }
    let rgb = RgbImage::from_raw(w, h, raw).expect("rgb buffer size matches");
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90).encode_image(&rgb)?;
    Ok(out)
}

const SCALING: ResizeAlg = ResizeAlg::Convolution(FilterType::Lanczos3);

fn rgb3(b: Vec<u8>) -> Result<[u8; 3], ArtError> {
    b.try_into().map_err(|_| ArtError::Corrupt("palette colour"))
}

impl ArtStore {
    pub fn open(dir: &Path) -> Result<ArtStore, DbError> {
        std::fs::create_dir_all(dir)?;
        let conn = Connection::open(dir.join("art.db"))?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.execute_batch(SCHEMA)?;
        Ok(ArtStore { dir: dir.to_path_buf(), conn })
    }

    /// Directory containing `art.db`.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Decode once, store the variants and palette, and return the content key.
    /// Ingesting the same bytes again does no work.
    pub fn ingest(&self, bytes: &[u8]) -> Result<CoverKey, ArtError> {
        let key = CoverKey(xxh3_128(bytes));
        if !self.has(key)? {
            let (square, src) = decode_square(bytes)?;
            self.store(key, &square, src, VariantSize::S512)?;
        }
        Ok(key)
    }

    /// Like [`Self::ingest`], for the picture of an artist: cut below its top, and
    /// with the large variant at once, since no music file has its original.
    pub(crate) fn ingest_portrait(&self, bytes: &[u8]) -> Result<CoverKey, ArtError> {
        let key = CoverKey(xxh3_128_with_seed(bytes, PORTRAIT_SEED));
        if !self.has(key)? {
            let square = decode_portrait(bytes)?;
            self.store(key, &square, square.dimensions(), VariantSize::S1024)?;
        }
        Ok(key)
    }

    fn has(&self, key: CoverKey) -> Result<bool, ArtError> {
        let row = self.conn.query_row("SELECT 1 FROM cover WHERE key=?1", [&key_bytes(key)[..]], |_| Ok(()));
        Ok(row.optional()?.is_some())
    }

    /// Stores a square with its palette and its variants up to `largest`.
    fn store(
        &self,
        key: CoverKey,
        square: &RgbaImage,
        (src_w, src_h): (u32, u32),
        largest: VariantSize,
    ) -> Result<(), ArtError> {
        let kb = key_bytes(key);
        let top = square.width().min(largest.px());
        let palette = pick_palette(square);
        let mut sides: Vec<u32> = [64u32, 128, 256, 512].into_iter().filter(|&r| r < top).collect();
        sides.push(top);

        let has_alpha = square.as_raw().as_chunks::<4>().0.iter().any(|p| p[3] != 255);
        let mut resizer = Resizer::new();
        let mut rows = Vec::new();
        for side in sides {
            let v = resize_rgba_ref(&mut resizer, square, side, has_alpha)?;
            let (format, data) = if side <= 128 { ("rgba", v.into_raw()) } else { ("jpeg", jpeg(&v)?) };
            rows.push((side, format, data));
        }

        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT OR IGNORE INTO cover(key,src_w,src_h,bg,primary_c,secondary,accent,light,thumbhash)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![
                &kb[..],
                src_w,
                src_h,
                &palette.background[..],
                &palette.primary[..],
                &palette.secondary[..],
                &palette.accent[..],
                palette.light,
                &palette.thumbhash[..]
            ],
        )?;
        for (side, format, data) in rows {
            tx.execute(
                "INSERT OR REPLACE INTO variant(key,side,w,h,format,bytes) VALUES(?1,?2,?2,?2,?3,?4)",
                params![&kb[..], side, format, data],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Whether the original of `key` has more to show than what is stored of it.
    pub fn can_grow(&self, key: CoverKey) -> Result<bool, ArtError> {
        let more = self.conn.query_row(
            "SELECT min(src_w,src_h)>?2 AND NOT EXISTS(SELECT 1 FROM variant WHERE key=?1 AND side>?2)
             FROM cover WHERE key=?1",
            params![&key_bytes(key)[..], VariantSize::S512.px()],
            |r| r.get(0),
        );
        Ok(more.optional()?.unwrap_or(false))
    }

    /// The large variant of an `original`, which is not enlarged for it.
    /// Any alpha channel is composited over black so the first showing matches
    /// the stored JPEG variants in opacity.
    pub fn large(original: &[u8]) -> Result<RgbaImage, ArtError> {
        let stop = AtomicBool::new(false);
        Ok(Self::large_until(original, &stop)?.expect("unstopped large decode returns image"))
    }

    /// Like [`Self::large`], stopping early between decode, flatten and resize if `stop` is set.
    pub(crate) fn large_until(original: &[u8], stop: &AtomicBool) -> Result<Option<RgbaImage>, ArtError> {
        if stop.load(Ordering::Acquire) {
            return Ok(None);
        }
        let img = ImageReader::new(std::io::Cursor::new(original))
            .with_guessed_format()
            .map_err(image::ImageError::IoError)?
            .decode()?;
        if stop.load(Ordering::Acquire) {
            return Ok(None);
        }
        let max_side = VariantSize::S1024.px();
        match img {
            DynamicImage::ImageRgb8(rgb) => {
                let resized = resize_square_rgb(rgb, max_side)?;
                if stop.load(Ordering::Acquire) {
                    return Ok(None);
                }
                Ok(Some(rgb_to_rgba(&resized)))
            }
            other => {
                let mut rgba = other.into_rgba8();
                if stop.load(Ordering::Acquire) {
                    return Ok(None);
                }
                flatten_rgba(&mut rgba);
                if stop.load(Ordering::Acquire) {
                    return Ok(None);
                }
                Ok(Some(resize_square_opaque_rgba(rgba, max_side)?))
            }
        }
    }

    /// Whether the original of `key` has sides that its stored square does not show.
    pub(crate) fn has_sides(&self, key: CoverKey) -> Result<bool, ArtError> {
        let size = self.conn.query_row("SELECT src_w,src_h FROM cover WHERE key=?1", [&key_bytes(key)[..]], |r| {
            Ok((r.get::<_, u32>(0)?, r.get::<_, u32>(1)?))
        });
        Ok(size.optional()?.is_some_and(|(w, h)| !stays_square(w, h) && u64::from(w) * u64::from(h) <= PORTRAIT_PIXELS))
    }

    /// An `original` in its own shape, with 1024 pixels on its longer side at most, and opaque
    /// like the stored variants. `None` once `stop` is set.
    pub(crate) fn whole_until(original: &[u8], stop: &AtomicBool) -> Result<Option<RgbaImage>, ArtError> {
        let stopped = || stop.load(Ordering::Acquire);
        if stopped() {
            return Ok(None);
        }
        let img = ImageReader::new(std::io::Cursor::new(original))
            .with_guessed_format()
            .map_err(image::ImageError::IoError)?
            .decode()?;
        if stopped() {
            return Ok(None);
        }
        let mut rgba = img.into_rgba8();
        flatten_rgba(&mut rgba);
        let (w, h) = rgba.dimensions();
        let most = VariantSize::S1024.px();
        if stopped() {
            return Ok(None);
        }
        if w.max(h) <= most {
            return Ok(Some(rgba));
        }
        let fit = |side: u32| ((u64::from(side) * u64::from(most) + u64::from(w.max(h)) / 2) / u64::from(w.max(h))).max(1) as u32;
        let src = ImageRef::new(w, h, rgba.as_raw(), PixelType::U8x4)
            .map_err(|_| fast_image_resize::ResizeError::PixelTypesAreDifferent)?;
        let mut dst = Image::new(fit(w), fit(h), PixelType::U8x4);
        let opts = ResizeOptions::new().resize_alg(SCALING).use_alpha(false);
        Resizer::new().resize(&src, &mut dst, &opts)?;
        Ok(Some(RgbaImage::from_raw(fit(w), fit(h), dst.into_vec()).expect("buffer size matches")))
    }

    /// Stores the large variant of `key`.
    pub fn keep_large(&self, key: CoverKey, image: &RgbaImage) -> Result<(), ArtError> {
        let data = jpeg(image)?;
        self.conn.execute(
            "INSERT OR REPLACE INTO variant(key,side,w,h,format,bytes) VALUES(?1,?2,?2,?2,'jpeg',?3)",
            params![&key_bytes(key)[..], image.width(), data],
        )?;
        Ok(())
    }

    /// The stored variant whose side is the largest not above the rung, or the
    /// smallest stored one when the source is smaller than the rung. Never upscales.
    pub fn variant(&self, key: CoverKey, size: VariantSize) -> Result<Option<RgbaImage>, ArtError> {
        let kb = key_bytes(key);
        let want = size.px();
        let row = self
            .conn
            .query_row(
                "SELECT w,h,format,bytes FROM variant WHERE key=?1 AND side<=?2
                 ORDER BY side DESC LIMIT 1",
                params![&kb[..], want],
                |r| Ok((r.get::<_, u32>(0)?, r.get::<_, u32>(1)?, r.get::<_, String>(2)?, r.get::<_, Vec<u8>>(3)?)),
            )
            .optional()?;
        let row = match row {
            Some(r) => Some(r),
            None => self
                .conn
                .query_row(
                    "SELECT w,h,format,bytes FROM variant WHERE key=?1 ORDER BY side ASC LIMIT 1",
                    params![&kb[..]],
                    |r| Ok((r.get::<_, u32>(0)?, r.get::<_, u32>(1)?, r.get::<_, String>(2)?, r.get::<_, Vec<u8>>(3)?)),
                )
                .optional()?,
        };
        let Some((w, h, format, data)) = row else { return Ok(None) };
        if format == "rgba" {
            RgbaImage::from_raw(w, h, data).map(Some).ok_or(ArtError::Corrupt("rgba variant size"))
        } else {
            Ok(Some(image::load_from_memory_with_format(&data, image::ImageFormat::Jpeg)?.to_rgba8()))
        }
    }

    /// Every stored palette in one query. Rows that cannot be read back are skipped.
    pub fn palettes(&self) -> Result<HashMap<CoverKey, CoverPalette>, DbError> {
        let mut stmt = self
            .conn
            .prepare("SELECT key,bg,primary_c,secondary,accent,light,thumbhash FROM cover")?;
        let mut rows = stmt.query([])?;
        let mut out = HashMap::new();
        while let Some(r) = rows.next()? {
            let Ok(key) = <[u8; 16]>::try_from(r.get::<_, Vec<u8>>(0)?) else { continue };
            let (Ok(background), Ok(primary), Ok(secondary), Ok(accent)) =
                (rgb3(r.get(1)?), rgb3(r.get(2)?), rgb3(r.get(3)?), rgb3(r.get(4)?))
            else {
                continue;
            };
            out.insert(
                CoverKey(u128::from_be_bytes(key)),
                CoverPalette {
                    background,
                    primary,
                    secondary,
                    accent,
                    light: r.get(5)?,
                    thumbhash: r.get(6)?,
                },
            );
        }
        Ok(out)
    }

    pub fn palette(&self, key: CoverKey) -> Result<Option<CoverPalette>, ArtError> {
        let kb = key_bytes(key);
        let row = self
            .conn
            .query_row(
                "SELECT bg,primary_c,secondary,accent,light,thumbhash FROM cover WHERE key=?1",
                [&kb[..]],
                |r| {
                    Ok((
                        r.get::<_, Vec<u8>>(0)?,
                        r.get::<_, Vec<u8>>(1)?,
                        r.get::<_, Vec<u8>>(2)?,
                        r.get::<_, Vec<u8>>(3)?,
                        r.get::<_, bool>(4)?,
                        r.get::<_, Vec<u8>>(5)?,
                    ))
                },
            )
            .optional()?;
        let Some((bg, p, s, a, light, thumbhash)) = row else { return Ok(None) };
        Ok(Some(CoverPalette {
            background: rgb3(bg)?,
            primary: rgb3(p)?,
            secondary: rgb3(s)?,
            accent: rgb3(a)?,
            light,
            thumbhash,
        }))
    }
}

/// Like [`folder_cover`], returning an error when `dir` cannot be read.
pub(crate) fn try_folder_cover(dir: &Path) -> Result<Option<PathBuf>, std::io::Error> {
    let mut entries: Vec<(String, PathBuf)> = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let p = entry?.path();
        if p.is_file()
            && let Some(name) = p.file_name().and_then(|n| n.to_str())
        {
            entries.push((name.to_lowercase(), p));
        }
    }
    for stem in ["cover", "folder", "front", "album"] {
        for ext in ["jpg", "jpeg", "png", "webp"] {
            let name = format!("{stem}.{ext}");
            if let Some((_, p)) = entries.iter().find(|(n, _)| *n == name) {
                return Ok(Some(p.clone()));
            }
        }
    }
    Ok(None)
}

/// First of `cover`, `folder`, `front`, `album` (in that order) with extension
/// jpg, jpeg, png or webp, matched case-insensitively.
pub fn folder_cover(dir: &Path) -> Option<PathBuf> {
    try_folder_cover(dir).ok().flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Red above, green in the middle, blue below, with yellow edges at the sides.
    fn striped(w: u32, h: u32) -> Vec<u8> {
        let img = RgbaImage::from_fn(w, h, |x, y| {
            let n = w.min(h);
            let left = (w - n) / 2;
            image::Rgba(match (x < left || x >= left + n, y * 25 / h) {
                (true, _) => [255, 255, 0, 255],
                (_, 0) => [255, 0, 0, 255],
                (_, 1..=16) => [0, 255, 0, 255],
                _ => [0, 0, 255, 255],
            })
        });
        let mut png = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        png
    }

    #[test]
    fn a_portrait_is_cut_near_its_top_and_in_the_middle_of_its_width() {
        // 200 x 400: 200 rows are left over, so the square has rows 16 to 215.
        let tall = decode_portrait(&striped(200, 400)).unwrap();
        assert_eq!(tall.dimensions(), (200, 200));
        assert_eq!(tall.get_pixel(100, 0).0, [0, 255, 0, 255], "the first 16 rows are cut off");
        assert_eq!(tall.get_pixel(100, 199).0, [0, 255, 0, 255], "and what is below the shoulders");
        let wide = decode_portrait(&striped(400, 200)).unwrap();
        assert_eq!(wide.dimensions(), (200, 200));
        assert!(wide.pixels().all(|p| p.0 != [255, 255, 0, 255]));
        assert_eq!(wide.get_pixel(0, 0).0, [255, 0, 0, 255], "nothing of its height is cut");
    }

    #[test]
    fn a_portrait_loads_like_a_cover_and_is_whole_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let store = ArtStore::open(dir.path()).unwrap();
        let bytes = striped(1500, 2000);
        let key = store.ingest_portrait(&bytes).unwrap();
        assert_eq!(store.ingest_portrait(&bytes).unwrap(), key);
        assert_ne!(store.ingest(&bytes).unwrap(), key, "the same file as a cover is cut differently");
        for size in VariantSize::ALL {
            assert_eq!(store.variant(key, size).unwrap().unwrap().width(), size.px());
        }
        assert!(store.palette(key).unwrap().is_some());
        assert!(!store.can_grow(key).unwrap(), "nobody looks for its original in the music");
    }

    #[test]
    fn what_is_too_large_for_a_portrait_is_not_decoded() {
        // Only the head of a PNG that says it has 100 megapixels.
        let mut png = striped(8, 8);
        png[16..24].copy_from_slice(&[0, 0, 0x27, 0x10, 0, 0, 0x27, 0x10]);
        let mut crc = 0xffff_ffffu32;
        for &b in &png[12..29] {
            crc ^= u32::from(b);
            for _ in 0..8 {
                crc = if crc & 1 == 1 { (crc >> 1) ^ 0xedb8_8320 } else { crc >> 1 };
            }
        }
        png[29..33].copy_from_slice(&(!crc).to_be_bytes());
        assert!(matches!(decode_portrait(&png), Err(ArtError::Corrupt(_))));
    }

    #[test]
    fn a_whole_cover_keeps_its_shape_and_the_square_stays_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let store = ArtStore::open(dir.path()).unwrap();
        let go = AtomicBool::new(false);
        for ((w, h), whole) in [((500, 447), (500, 447)), ((700, 1309), (548, 1024)), ((2000, 1000), (1024, 512))] {
            let bytes = striped(w, h);
            let key = store.ingest(&bytes).unwrap();
            let square = store.variant(key, VariantSize::S512).unwrap().unwrap();
            assert!(store.has_sides(key).unwrap());
            assert_eq!(ArtStore::whole_until(&bytes, &go).unwrap().unwrap().dimensions(), whole);
            assert_eq!(store.variant(key, VariantSize::S512).unwrap().unwrap(), square);
            assert_eq!(square.width(), square.height());
        }
        // Nothing to gain: as good as square, a strip, too large, or nobody knows it.
        for (w, h) in [(500, 500), (500, 496), (900, 200)] {
            let key = store.ingest(&striped(w, h)).unwrap();
            assert!(!store.has_sides(key).unwrap(), "{w} x {h}");
        }
        let key = store.ingest(&striped(300, 200)).unwrap();
        store.conn.execute("UPDATE cover SET src_w=9000, src_h=6000 WHERE key=?1", [&key_bytes(key)[..]]).unwrap();
        assert!(!store.has_sides(key).unwrap());
        assert!(!store.has_sides(CoverKey(1)).unwrap());
    }

    #[test]
    fn a_whole_cover_is_opaque_and_can_be_stopped() {
        let mut png = Vec::new();
        let clear = RgbaImage::from_pixel(60, 40, image::Rgba([200, 100, 0, 0]));
        clear.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let whole = ArtStore::whole_until(&png, &AtomicBool::new(false)).unwrap().unwrap();
        assert!(whole.pixels().all(|p| p.0 == [0, 0, 0, 255]));
        assert!(ArtStore::whole_until(b"not an image", &AtomicBool::new(true)).unwrap().is_none());
        assert!(ArtStore::whole_until(b"not an image", &AtomicBool::new(false)).is_err());
    }

    #[test]
    fn large_until_stops_immediately_when_stop_is_set() {
        let stop = AtomicBool::new(true);
        // Does not even decode when already stopped (invalid bytes would error if decoded).
        assert!(ArtStore::large_until(b"not an image", &stop).unwrap().is_none());

        let img = RgbaImage::from_pixel(1200, 1200, image::Rgba([10, 20, 30, 255]));
        let mut png = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        assert!(ArtStore::large_until(&png, &stop).unwrap().is_none());
    }
}
