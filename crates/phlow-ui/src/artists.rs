//! The artist directory without a window: where its rows stand, the colours
//! beside a name, and the record that lights the room for an artist.

use std::ops::Range;

use phlow_library::{ArtistPhotos, ArtistRow, CoverKey, PhotoCredit, Snapshot};

use crate::header::Rect;
use crate::layout::{Frame, SizeClass};
use crate::ruler::FALLBACK_CELL_COLOR;

/// Margin above the first name and under the last.
const MARGIN: f32 = 8.0;
/// Clear space between the list and the letters' block.
const GAP_BELOW: f32 = 16.0;

/// Under this width the pictures are smaller.
const NARROW: f32 = 360.0;
/// How much smaller a sleeve is than the round pictures it stands among: a square
/// of the same side would look larger than they do.
const SLEEVE: f32 = 4.0;
/// Space between a picture and its name.
const BEFORE_NAME: f32 = 14.0;
/// Screens of rows kept ready on each side of the one in view.
const READY_SCREENS: f32 = 1.0;

/// No name has its records under it.
const NO_GAPS: [(usize, f32); 2] = [(usize::MAX, 0.0); 2];

/// Where the directory's parts go in a window, in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Directory {
    pub class: SizeClass,
    /// The list, in the window.
    pub list: Rect,
    /// Height of a row.
    pub row: f32,
    /// Space left of the picture, and right of the colours.
    pub inset: (f32, f32),
    /// Side of the picture of an artist, and the left edge of the name after it.
    pub photo: f32,
    pub text: f32,
    /// Width and height of one colour, and the gap between two.
    pub swatch: (f32, f32),
    pub gap: f32,
    /// The most colours beside one name.
    pub most: usize,
    /// Gaps between the names: the row that each is under, and its height. One
    /// may open while another closes.
    gaps: [(usize, f32); 2],
}

impl Directory {
    pub fn new(f: &Frame) -> Self {
        let (top, row, inset, swatch, gap, most) = match f.class {
            SizeClass::Wide => (104.0, 76.0, (28.0, 20.0), (8.0, 28.0), 3.0, 12),
            SizeClass::Compact => (76.0, 64.0, (20.0, 12.0), (5.0, 22.0), 2.0, 7),
        };
        let top = f32::max(top, f.header_top() + f.header_button() + 14.0);
        let h = (f.index_top - GAP_BELOW - top).max(row);
        let photo = match f.class {
            _ if f.w < NARROW => 36.0,
            SizeClass::Wide => 52.0,
            SizeClass::Compact => 44.0,
        };
        let text = inset.0 + photo + BEFORE_NAME;
        Self { class: f.class, list: Rect { x: (f.w - f.reading) / 2.0, y: top, w: f.reading, h }, row, inset, photo, text, swatch, gap, most, gaps: NO_GAPS }
    }

    /// The same names with gaps under up to two of them.
    pub fn parted(self, gaps: impl IntoIterator<Item = (usize, f32)>) -> Self {
        let mut out = Self { gaps: NO_GAPS, ..self };
        for (to, from) in out.gaps.iter_mut().zip(gaps) {
            *to = from;
        }
        out.gaps.sort_by_key(|(row, _)| *row);
        out
    }

    /// The gap under row `i`.
    pub fn gap_under(&self, i: usize) -> f32 {
        self.gaps.iter().filter(|(row, _)| *row == i).map(|(_, h)| h).sum()
    }

    /// Height of `n` rows with the margins around them.
    pub fn height(&self, n: usize) -> f32 {
        let gaps: f32 = self.gaps.iter().filter(|(row, _)| *row < n).map(|(_, h)| h).sum();
        2.0 * MARGIN + n as f32 * self.row + gaps
    }

    /// Top of row `i` in the list's own coordinates.
    pub fn top(&self, i: usize) -> f64 {
        let above: f64 = self.gaps.iter().filter(|(row, _)| *row < i).map(|(_, h)| f64::from(*h)).sum();
        f64::from(MARGIN) + i as f64 * f64::from(self.row) + above
    }

    /// Top and bottom of row `i`, without a gap under it.
    pub fn span(&self, i: usize) -> (f32, f32) {
        let top = self.top(i) as f32;
        (top, top + self.row)
    }

    /// The place at `y` in rows, of which each is one with the gap under it.
    /// [`Self::at`] leads back, also in a list of another size.
    pub fn rows_to(&self, y: f64) -> f64 {
        let (y, row, mut above) = (y - f64::from(MARGIN), f64::from(self.row), 0.0);
        for (i, gap) in self.gaps.into_iter().filter(|(_, h)| *h > 0.0) {
            let (top, whole) = (i as f64 * row + above, row + f64::from(gap));
            if y < top {
                break;
            }
            if y < top + whole {
                return i as f64 + (y - top) / whole;
            }
            above += f64::from(gap);
        }
        (y - above) / row
    }

    /// Where the place `rows` down the list is; see [`Self::rows_to`].
    pub fn at(&self, rows: f64) -> f64 {
        let i = rows.max(0.0).floor() as usize;
        self.top(i) + (rows - i as f64) * f64::from(self.row + self.gap_under(i))
    }

    /// The scroll position that has row `i` in the middle of the list.
    pub fn centre(&self, i: usize) -> f32 {
        self.span(i).0 + self.row / 2.0 - self.list.h / 2.0
    }

    /// The rows of `n` within a screen of what shows at `pos`: those whose
    /// pictures are fetched before they are needed.
    pub fn near(&self, pos: f32, n: usize) -> Range<usize> {
        let by = self.list.h * READY_SCREENS;
        let (from, to) = (self.visible(pos - by, n), self.visible(pos + by, n));
        from.start..to.end
    }

    /// Where the picture of a row stands, in the coordinates of the row.
    pub fn picture(&self) -> Rect {
        Rect { x: self.inset.0, y: (self.row - self.photo) / 2.0, w: self.photo, h: self.photo }
    }

    /// Where a record's sleeve stands there, in the middle of the same place.
    pub fn sleeve(&self) -> Rect {
        let (at, by) = (self.picture(), SLEEVE / 2.0);
        Rect { x: at.x + by, y: at.y + by, w: at.w - SLEEVE, h: at.h - SLEEVE }
    }

    /// The rows of `n` that show at scroll position `pos`.
    pub fn visible(&self, pos: f32, n: usize) -> Range<usize> {
        let at = |y: f32| self.rows_to(f64::from(y));
        let from = (at(pos).floor().max(0.0) as usize).min(n);
        let to = (at(pos + self.list.h).ceil().max(0.0) as usize).clamp(from, n);
        from..to
    }
}

/// What stands in the picture of an artist.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Picture {
    /// Their photo, by its key.
    Photo(CoverKey),
    /// The cover of their newest record that has one.
    Record(CoverKey),
    /// Neither: the colour of a missing cover with the artist's sign.
    Sign,
}

/// The picture of the artist at `row`: the photo, else the newest cover. What is
/// `missing` could not be read, and the next one takes its place.
pub fn picture_of(s: &Snapshot, row: usize, photos: &ArtistPhotos, missing: impl Fn(CoverKey) -> bool) -> Picture {
    let Some(artist) = s.artists.get(row) else { return Picture::Sign };
    if let Some(photo) = photos.of(artist.id).filter(|p| !missing(p.cover)) {
        return Picture::Photo(photo.cover);
    }
    newest_cover(s, artist, missing).map_or(Picture::Sign, Picture::Record)
}

/// The cover of the newest record of `artist` that has one to show.
pub fn newest_cover(s: &Snapshot, artist: &ArtistRow, missing: impl Fn(CoverKey) -> bool) -> Option<CoverKey> {
    // Their records stand by year with the undated last: those count least.
    let covered = artist.albums.iter().filter_map(|a| {
        let album = &s.albums[*a as usize];
        Some((album.original_year.or(album.year).unwrap_or(i32::MIN), album.cover.filter(|key| !missing(*key))?))
    });
    let newest = covered.fold(None, |best: Option<(i32, CoverKey)>, c| if best.is_none_or(|b| c.0 >= b.0) { Some(c) } else { best });
    newest.map(|(_, key)| key)
}

/// What the credit of a photo from the web says.
pub fn credit_text(c: &PhotoCredit) -> String {
    format!("Photo: {}, {}", c.author, c.licence)
}

/// The colour of every record of `artist`, in the artist's order: the background
/// of its cover's palette, or grey without one.
pub fn swatches(s: &Snapshot, artist: u32) -> Vec<[u8; 3]> {
    let albums = s.artists.get(artist as usize).map_or(&[][..], |a| &a.albums);
    let color = |a: &u32| s.albums[*a as usize].palette.as_ref().map_or(FALLBACK_CELL_COLOR, |p| p.background);
    albums.iter().map(color).collect()
}

/// At most `most` of `colours`, evenly spaced, with the first and the last.
pub fn sample(colours: &[[u8; 3]], most: usize) -> Vec<[u8; 3]> {
    let n = colours.len();
    if n <= most {
        return colours.to_vec();
    }
    let last = most.saturating_sub(1).max(1);
    (0..most).map(|k| colours[(k * (n - 1) + last / 2) / last]).collect()
}

/// The first record of `artist` that has a cover: its field lights the room.
pub fn first_with_art(s: &Snapshot, artist: u32) -> Option<u32> {
    let albums = &s.artists.get(artist as usize)?.albums;
    albums.iter().copied().find(|a| s.albums[*a as usize].cover.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::frame;

    #[test]
    fn names_part_for_what_is_under_one_of_them() {
        let d = Directory::new(&frame(1280.0, 800.0));
        let p = d.parted([(9, 50.0), (4, 200.0)]);
        assert_eq!((p.span(4), p.gap_under(4)), (d.span(4), 200.0));
        assert_eq!(p.span(5).0, d.span(5).0 + 200.0);
        assert_eq!(p.span(10).0, d.span(10).0 + 250.0);
        assert_eq!(p.height(100), d.height(100) + 250.0);
        assert_eq!(p.height(5), d.height(5) + 200.0);
        // In the gap it is still the name over it that shows.
        let inside = p.span(4).1 + 100.0;
        assert_eq!(p.visible(inside, 100).start, 4);
        assert_eq!(p.visible(p.span(5).0 + 1.0, 100).start, 5);
        assert_eq!(p.parted([]), d);
    }

    #[test]
    fn names_keep_one_left_edge_clear_of_pictures_and_colours() {
        for (w, h) in [(320.0, 700.0), (390.0, 800.0), (840.0, 1400.0), (1440.0, 900.0)] {
            let d = Directory::new(&frame(w, h));
            let at = d.picture();
            assert!(at.x >= 12.0 && at.x + at.w + 14.0 <= d.text + 0.01, "{w}: the picture is clear of the name");
            assert!(at.y >= 8.0 && at.y + at.h <= d.row - 8.0, "{w}: the picture is centred in its row");
            assert!((at.y * 2.0 + at.h - d.row).abs() < 0.01);
            let sleeve = d.sleeve();
            assert_eq!((sleeve.w, sleeve.x + sleeve.w / 2.0, sleeve.y + sleeve.h / 2.0), (at.w - 4.0, at.x + at.w / 2.0, d.row / 2.0));
            // The name has room beside the colours, as it did before.
            let colours = d.most as f32 * d.swatch.0 + (d.most as f32 - 1.0) * d.gap;
            assert!(d.list.w - d.text - d.inset.1 - colours > 100.0, "{w}");
            assert!(at.w >= if w < 360.0 { 36.0 } else { 44.0 } && at.w <= 52.0);
        }
        assert_eq!(Directory::new(&frame(420.0, 800.0)).photo, 44.0);
        assert_eq!(Directory::new(&frame(1440.0, 900.0)).photo, 52.0);
    }

    #[test]
    fn only_rows_near_the_screen_are_fetched() {
        let d = Directory::new(&frame(840.0, 1400.0));
        let (n, pos) = (1000, 40.0 * d.row);
        let (shown, near) = (d.visible(pos, n), d.near(pos, n));
        assert!(near.start <= shown.start && near.end >= shown.end);
        // A screen each way, and no more.
        let screen = (d.list.h / d.row).ceil() as usize + 1;
        assert!(near.len() <= shown.len() + 2 * screen, "{near:?} for {shown:?}");
        assert!(near.len() < 3 * screen + 3);
        assert_eq!(d.near(0.0, n).start, 0);
        assert_eq!(d.near(1.0e7, n).end, n);
        assert_eq!(d.near(0.0, 0), 0..0);
    }

    #[test]
    fn a_place_in_the_list_is_found_again() {
        let d = Directory::new(&frame(1280.0, 800.0)).parted([(4, 200.0), (9, 50.0)]);
        for y in [-3.0, 8.0, 300.0, 312.0, 420.0, 700.0, 1100.0, 9000.0, 3.0e6] {
            assert!((d.at(d.rows_to(y)) - y).abs() < 0.001, "{y}");
        }
    }
}
