//! The wall over the Songs table without a window: every song of the table is
//! one slice of its record's cover, in the order of the table. Songs of one
//! record that stand together join into the cover again.
//!
//! The wall is the map of the table and the way to narrow it. Here is what it
//! is divided into, where every slice stands, and the one picture that all of
//! it is painted as.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use image::{Rgba, RgbaImage};
use phlow_library::{AlbumRow, Column, CoverKey, SortKey, VariantSize, bucket_of};

use crate::header::Rect;
use crate::songs::{Sheet, SongsTable};

// ---------------------------------------------------------------- parts

/// A stretch of the table that has a name: a letter, a decade, a colour.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub label: Arc<str>,
    /// Its rows. More than one range where the order comes back to it.
    pub ranges: Vec<Range<usize>>,
    pub count: usize,
}

/// What the table is divided by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum By {
    Letter(Column),
    Name(Column),
    Decade,
    Year,
    Minutes,
    Colour,
}

impl By {
    fn label(self, table: &SongsTable, row: usize) -> String {
        let (song, album) = (table.song(row), table.album(row));
        let word = |column| match column {
            Column::Title => &song.title,
            Column::Artist => &song.artist,
            Column::Album => &album.title,
            _ => &album.artist,
        };
        match self {
            By::Letter(column) => bucket_of(word(column)).glyph().to_string(),
            By::Name(column) => word(column).to_string(),
            By::Decade => song.year.map_or_else(|| "No year".into(), |y| format!("{}s", y.div_euclid(10) * 10)),
            By::Year => song.year.map_or_else(|| "No year".into(), |y| y.to_string()),
            By::Minutes => match song.duration_ms / 60_000 {
                0 => "Under 1 min".into(),
                m @ 1..=9 => format!("{m} min"),
                _ => "10 min and more".into(),
            },
            By::Colour => Hue::of(album).name().into(),
        }
    }
}

/// The parts of `table`, which is sorted by `keys` or by `colour`. When all of
/// it is in one part, it is divided more finely, as far as that says anything.
pub fn parts(table: &SongsTable, keys: &[SortKey], colour: bool) -> Vec<Part> {
    let column = keys.first().map_or(Column::AlbumArtist, |k| k.column);
    let ways: &[By] = match column {
        _ if colour => &[By::Colour],
        Column::Year => &[By::Decade, By::Year],
        Column::Duration => &[By::Minutes],
        Column::Title => &[By::Letter(Column::Title)],
        Column::Artist => &[By::Letter(Column::Artist), By::Name(Column::Artist)],
        Column::Album => &[By::Letter(Column::Album), By::Name(Column::Album)],
        _ => &[By::Letter(Column::AlbumArtist), By::Name(Column::AlbumArtist)],
    };
    ways.iter().map(|by| divide(table, *by)).find(|parts| parts.len() > 1).unwrap_or_default()
}

fn divide(table: &SongsTable, by: By) -> Vec<Part> {
    let mut parts: Vec<Part> = Vec::new();
    let mut known: HashMap<String, usize> = HashMap::new();
    for row in 0..table.len() {
        let label = by.label(table, row);
        let at = *known.entry(label).or_insert_with_key(|label| {
            parts.push(Part { label: label.as_str().into(), ranges: Vec::new(), count: 0 });
            parts.len() - 1
        });
        let part = &mut parts[at];
        part.count += 1;
        match part.ranges.last_mut() {
            Some(last) if last.end == row => last.end += 1,
            _ => part.ranges.push(row..row + 1),
        }
    }
    parts
}

/// The part that `row` is in.
pub fn part_at(parts: &[Part], row: usize) -> Option<usize> {
    parts.iter().position(|p| p.ranges.iter().any(|r| r.contains(&row)))
}

/// What the rows of `range` are called: their part, or the first and the last.
pub fn name_of(parts: &[Part], range: &Range<usize>) -> Option<String> {
    let label = |row| part_at(parts, row).map(|p| parts[p].label.clone());
    let (from, to) = (label(range.start)?, label(range.end.checked_sub(1)?)?);
    Some(if from == to { from.to_string() } else { format!("{from} – {to}") })
}

/// What a stretch of the table is called, which is sorted by `keys` or by
/// `colour`: the song, the record or the artist that all of it is of, the parts
/// that it has as a whole, or where it begins and ends.
pub fn stretch_name(table: &SongsTable, keys: &[SortKey], colour: bool, range: &Range<usize>) -> String {
    let (first, last) = (range.start, range.end - 1);
    if first == last {
        return table.song(first).title.to_string();
    }
    let column = keys.first().map_or(Column::AlbumArtist, |k| k.column);
    let titles = column == Column::Title && !colour;
    if !titles && range.clone().all(|row| table.song(row).album == table.song(first).album) {
        return table.album(first).title.to_string();
    }
    let parts = table.parts();
    let whole = parts.iter().flat_map(|p| &p.ranges).any(|r| r.start == range.start)
        && parts.iter().flat_map(|p| &p.ranges).any(|r| r.end == range.end);
    let of_colours = |row| By::Colour.label(table, row);
    let by = match column {
        // Some of the records of a colour are not called by it.
        _ if colour && (whole || of_colours(first) != of_colours(last)) => By::Colour,
        _ if colour => By::Name(Column::AlbumArtist),
        Column::Year => By::Year,
        Column::Duration => By::Minutes,
        Column::Title | Column::Artist | Column::Album => By::Name(column),
        _ => By::Name(Column::AlbumArtist),
    };
    let (from, to) = (by.label(table, first), by.label(table, last));
    if from == to {
        return from;
    }
    whole.then(|| name_of(parts, range)).flatten().unwrap_or_else(|| format!("{from} – {to}"))
}

/// Which labels of these `widths` stand in `room`, `gap` apart: all, or those
/// with the most songs.
pub fn labels_that_fit(widths: &[f32], counts: &[usize], gap: f32, room: f32) -> Vec<usize> {
    let mut by_count: Vec<usize> = (0..widths.len()).collect();
    by_count.sort_by_key(|i| std::cmp::Reverse(counts[*i]));
    let mut left = room + gap;
    let mut fit: Vec<usize> = by_count
        .into_iter()
        .filter(|i| {
            let fits = widths[*i] + gap <= left;
            if fits {
                left -= widths[*i] + gap;
            }
            fits
        })
        .collect();
    fit.sort_unstable();
    fit
}

/// `n` with its thousands apart.
pub fn grouped(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// "1 song", "3,104 songs".
pub fn songs(n: usize) -> String {
    format!("{} song{}", grouped(n), if n == 1 { "" } else { "s" })
}

// ---------------------------------------------------------------- colour

/// The colour a record is remembered by, in the order of the rainbow, then
/// without colour from dark to light.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Hue {
    Red,
    Orange,
    Yellow,
    Green,
    Teal,
    Blue,
    Purple,
    Pink,
    Black,
    Grey,
    White,
    NoCover,
}

/// Less colour than this is none.
const LEAST_CHROMA: f32 = 0.035;
/// The hue that the rainbow starts at, in degrees of OKLCh: between pink and red.
const FIRST_HUE: f32 = 15.0;

impl Hue {
    pub fn name(self) -> &'static str {
        match self {
            Self::Red => "Red",
            Self::Orange => "Orange",
            Self::Yellow => "Yellow",
            Self::Green => "Green",
            Self::Teal => "Teal",
            Self::Blue => "Blue",
            Self::Purple => "Purple",
            Self::Pink => "Pink",
            Self::Black => "Black",
            Self::Grey => "Grey",
            Self::White => "White",
            Self::NoCover => "No cover",
        }
    }

    pub fn of(album: &AlbumRow) -> Self {
        colour_key(album).0
    }
}

/// Where a record stands among the colours.
pub fn colour_key(album: &AlbumRow) -> (Hue, i32) {
    let Some(palette) = album.palette.as_ref().filter(|_| album.cover.is_some()) else { return (Hue::NoCover, 0) };
    let (l, c, h) = oklch(palette.background);
    if c < LEAST_CHROMA {
        let hue = match l {
            l if l < 0.32 => Hue::Black,
            l if l < 0.72 => Hue::Grey,
            _ => Hue::White,
        };
        return (hue, (l * 1000.0) as i32);
    }
    let along = (h - FIRST_HUE).rem_euclid(360.0);
    let hue = match along + FIRST_HUE {
        h if h < 42.0 => Hue::Red,
        h if h < 80.0 => Hue::Orange,
        h if h < 118.0 => Hue::Yellow,
        h if h < 170.0 => Hue::Green,
        h if h < 225.0 => Hue::Teal,
        h if h < 285.0 => Hue::Blue,
        h if h < 345.0 => Hue::Purple,
        _ => Hue::Pink,
    };
    (hue, (along * 10.0) as i32)
}

/// Lightness, chroma and hue in degrees of an sRGB colour, in Oklab.
fn oklch(rgb: [u8; 3]) -> (f32, f32, f32) {
    let [r, g, b] = rgb.map(|c| {
        let c = f32::from(c) / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    });
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    let light = 0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s;
    let a = 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s;
    let b = 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s;
    (light, a.hypot(b), b.atan2(a).to_degrees().rem_euclid(360.0))
}

// ---------------------------------------------------------------- places

/// Height of the row with the words and the buttons, and of a button in it.
pub const HEAD: f32 = 40.0;
pub const BUTTON: f32 = 32.0;
/// From the surface's edges to the covers, and under the words where there are
/// none.
const SIDE: f32 = 14.0;
const UNDER: f32 = 9.0;
/// Between the wall and the table.
const APART: f32 = 10.0;
/// The covers as a strip.
const STRIP: f32 = 48.0;
/// The covers in full: their part of the view, their least and most height.
const OPEN: (f32, f32, f32) = (0.32, 84.0, 360.0);
/// Clear space over the strip, and what is under it, for the lens.
const STRIP_OVER: f32 = 4.0;
const STRIP_UNDER: f32 = 10.0;
/// The row of the labels under them.
const LABELS: f32 = 32.0;

/// Where the wall stands in a window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub panel: Rect,
    /// None in a window with room for the words only.
    pub art: Option<Rect>,
    /// Only while it is open.
    pub labels: Option<Rect>,
    /// Whether it is open, or could be.
    pub opens: bool,
}

impl Place {
    /// The wall over `sheet`, which has the whole view, and `open` if there is
    /// room for that. The table keeps the most: at least five rows, or three of
    /// two lines. None where not even the words fit over it.
    pub fn over(sheet: &Sheet, open: bool) -> Option<Self> {
        let rows = if sheet.two_lines { 3.0 } else { 5.0 };
        let free = sheet.panel.h - (sheet.head + rows * sheet.row + 12.0) - APART;
        let most = free - HEAD - LABELS;
        let opens = most >= OPEN.1;
        let at = |over: f32, art: f32, under: f32, labels: f32| {
            let Rect { x, y, w, .. } = sheet.panel;
            let row = |top: f32, h: f32| Rect { x: x + SIDE, y: y + top, w: (w - 2.0 * SIDE).max(1.0), h };
            Self {
                panel: Rect { x, y, w, h: HEAD + over + art + under + labels },
                art: (art > 0.0).then(|| row(HEAD + over, art)),
                labels: (labels > 0.0).then(|| row(HEAD + art, labels)),
                opens,
            }
        };
        match () {
            _ if open && opens => {
                Some(at(0.0, (sheet.panel.h * OPEN.0).clamp(OPEN.1, OPEN.2).min(most).round(), 0.0, LABELS))
            }
            _ if free >= HEAD + STRIP_OVER + STRIP + STRIP_UNDER => Some(at(STRIP_OVER, STRIP, STRIP_UNDER, 0.0)),
            _ if free >= HEAD + UNDER => Some(at(0.0, 0.0, UNDER, 0.0)),
            _ => None,
        }
    }

    /// What it takes from the top of the table.
    pub fn room(&self) -> f32 {
        self.panel.h + APART
    }

    /// The button at the left end, or the `n`th from the right end.
    pub fn button(&self, right: Option<usize>) -> Rect {
        let Rect { x, y, w, .. } = self.panel;
        let x = match right {
            None => x + 6.0,
            Some(n) => x + w - 6.0 - BUTTON - n as f32 * (BUTTON + 2.0),
        };
        Rect { x, y: y + (HEAD - BUTTON) / 2.0, w: BUTTON, h: BUTTON }
    }
}

/// Clear space under every shelf, for the mark of what the table shows.
const SHELF_GAP: f32 = 5.0;
/// The least height of a shelf that is not the only one.
const LEAST_SHELF: f32 = 20.0;

/// The slices: shelves from the top, songs along them from the left. All
/// slices are equally wide.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    pub n: usize,
    /// Songs on a full shelf, and shelves.
    pub per: usize,
    pub shelves: usize,
    /// A slice, and what is under each shelf.
    pub w: f32,
    pub h: f32,
    pub gap: f32,
}

impl Grid {
    /// `n` songs of `records` records in `width` by `height`. There are as many
    /// shelves as make the covers largest, and a cover that is whole is at most
    /// a square: with few songs the wall ends before the edge.
    pub fn new(n: usize, records: usize, width: f32, height: f32) -> Self {
        let each = (n as f32 / records.max(1) as f32).max(1.0);
        let most = ((height / (LEAST_SHELF + SHELF_GAP)) as usize).max(1);
        let with = |shelves: usize| {
            let h = height / shelves as f32 - SHELF_GAP;
            let per = n.div_ceil(shelves).max(1);
            Self { n, per, shelves, w: (width / per as f32).min(h / each), h, gap: SHELF_GAP }
        };
        let size = |g: &Self| (g.w * each).min(g.h);
        (2..=most).map(with).fold(with(1), |best, g| if size(&g) > size(&best) * 1.001 { g } else { best })
    }

    /// The slice at `x`, `y` of the wall. With `near` it is the nearest one.
    pub fn at(&self, x: f32, y: f32, near: bool) -> Option<usize> {
        if self.n == 0 || self.w <= 0.0 {
            return None;
        }
        let (along, shelf) = ((x / self.w).floor(), (y / (self.h + self.gap)).floor());
        if near {
            let shelf = (shelf.max(0.0) as usize).min((self.n - 1) / self.per);
            return Some((shelf * self.per + (along.max(0.0) as usize).min(self.per - 1)).min(self.n - 1));
        }
        if along < 0.0 || shelf < 0.0 || along >= self.per as f32 {
            return None;
        }
        let i = shelf as usize * self.per + along as usize;
        (i < self.n).then_some(i)
    }

    /// Where slice `i` stands.
    pub fn slice(&self, i: usize) -> Rect {
        let (shelf, along) = (i / self.per, i % self.per);
        Rect { x: along as f32 * self.w, y: shelf as f32 * (self.h + self.gap), w: self.w, h: self.h }
    }

    /// Where the slices of `range` stand, one piece for each shelf.
    pub fn pieces(&self, range: &Range<usize>) -> Vec<Rect> {
        let (mut from, end) = (range.start, range.end.min(self.n));
        let mut out = Vec::new();
        while from < end {
            let to = ((from / self.per + 1) * self.per).min(end);
            let first = self.slice(from);
            out.push(Rect { w: (to - from) as f32 * self.w, ..first });
            from = to;
        }
        out
    }

    /// The same in device pixels.
    pub fn scaled(&self, by: f32) -> Self {
        Self { w: self.w * by, h: self.h * by, gap: self.gap * by, ..*self }
    }

    /// Side of the square that a cover fills behind the slices of a record of
    /// `tracks` songs. Slices of a long record overlap in it, those of a short
    /// one stand in its middle, and a wide slice shows all of it.
    fn cover(&self, tracks: usize) -> f32 {
        let least = self.w.max(self.h);
        if self.w >= 0.5 * self.h { least } else { least.max((tracks as f32 * self.w).min(MOST_CROPPED * self.h)) }
    }
}

// ---------------------------------------------------------------- the lens

/// The part of the strip that opens under the pointer: at most so wide, so high,
/// and how far it stands over the covers.
const LENS_WIDTH: f32 = 280.0;
pub const LENS_HEIGHT: f32 = 56.0;
pub const LENS_OVER: f32 = 6.0;
/// The pointer comes no closer to an edge of it than one cover, so that the hand
/// sees what comes next. In a narrow one it is this part of its width.
const LENS_EDGE: (f32, f32) = (LENS_HEIGHT, 0.22);
/// On less than this it would show hardly more than one record.
const LEAST_LENS: f32 = 100.0;
/// The least and the most width of a song in it, and what a record of the usual
/// length should have: that of its whole cover.
const FINE: (f32, f32) = (3.0, 12.0);
const FINE_RECORD: f32 = LENS_HEIGHT;
/// An end of what is kept holds on to the edge of a record from so far.
const SNAP: f32 = 5.0;

/// A magnifier in the strip. In it the hand is fine, and close to its edge it
/// takes the lens along the strip.
///
/// It has a place on the strip, its `centre`, and shows what stands there as it
/// stands there. From there to both sides songs are `fine` wide. All places are
/// from the left end of the strip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lens {
    pub centre: f32,
    /// How wide a song is in it.
    pub fine: f32,
    width: f32,
    /// The strip: its length, and that of a song.
    strip: f32,
    song: f32,
}

impl Lens {
    /// A lens for the strip `grid`, on which `runs` records stand beside each
    /// other. None where every song can be hit without it.
    pub fn new(grid: &Grid, runs: usize) -> Option<Self> {
        let strip = grid.n as f32 * grid.w;
        let width = LENS_WIDTH.min((strip / 2.0).floor());
        if grid.n == 0 || grid.shelves != 1 || grid.w >= FINE.0 || width < LEAST_LENS {
            return None;
        }
        // Wider only as far as the hand reaches all that a pixel of the strip stands for.
        let fine = FINE_RECORD * runs.max(1) as f32 / grid.n as f32;
        let lens = Self { centre: 0.0, fine, width, strip, song: grid.w };
        Some(Self { fine: fine.min(FINE.1).min(lens.reach() * grid.w).max(FINE.0), ..lens })
    }

    /// Whether it is still one for this strip.
    pub fn suits(&self, grid: &Grid) -> bool {
        grid.shelves == 1 && self.song == grid.w && self.strip == grid.n as f32 * grid.w
    }

    /// The pointer comes in at `x`.
    pub fn enter(&mut self, x: f32) {
        self.centre = x.clamp(0.0, self.strip);
    }

    /// How far from the centre the pointer goes before the lens comes along. It is
    /// farther where a pixel of the strip stands for so many songs that some would
    /// be out of reach.
    pub fn reach(&self) -> f32 {
        let half = self.width / 2.0;
        (half - LENS_EDGE.0.min(LENS_EDGE.1 * self.width)).max(FINE.0 / self.song).min(half)
    }

    /// The pointer is at `x`. The centre stays while the pointer is within reach.
    /// Towards an end of the strip the reach becomes less, so that both arrive
    /// there together.
    pub fn follow(&mut self, x: f32) {
        let x = x.clamp(0.0, self.strip);
        let reach = self.reach();
        let most = (x + reach).min(2.0 * x);
        let least = (x - reach).max(2.0 * x - self.strip);
        self.centre = self.centre.max(least).min(most);
    }

    /// How many songs are before `x`, with the part of the one that is there.
    pub fn song(&self, x: f32) -> f32 {
        let x = x.clamp(0.0, self.strip);
        self.centre / self.song + (x - self.centre) / self.fine
    }

    /// The row under `x`.
    pub fn row(&self, grid: &Grid, x: f32) -> usize {
        (self.song(x).max(0.0) as usize).min(grid.n.saturating_sub(1))
    }

    /// Where the song after `songs` others begins.
    pub fn place(&self, songs: f32) -> f32 {
        self.centre + (songs - self.centre / self.song) * self.fine
    }

    /// From where to where it stands. It ends with the strip.
    pub fn span(&self) -> (f32, f32) {
        let left = (self.centre - self.width / 2.0).clamp(0.0, self.strip - self.width);
        (left, left + self.width)
    }

    /// The rows between the ends `a` and `b` of a drag, in songs. `runs` is where
    /// the records of the `n` songs begin, and an end near one of them is there.
    pub fn keep(&self, runs: &[usize], n: usize, a: f32, b: f32) -> Range<usize> {
        let (from, to) = (a.min(b).max(0.0), a.max(b).min(n as f32));
        let record = |at: f32| {
            let next = runs.partition_point(|run| (*run as f32) < at);
            let around = [next.checked_sub(1).map(|i| runs[i]), Some(runs.get(next).copied().unwrap_or(n))];
            let far = |edge: usize| (edge as f32 - at).abs() * self.fine;
            around.into_iter().flatten().min_by(|a, b| far(*a).total_cmp(&far(*b))).filter(|edge| far(*edge) <= SNAP)
        };
        let kept = record(from).unwrap_or(from as usize)..record(to).unwrap_or(to.ceil() as usize);
        if kept.is_empty() {
            let first = (from as usize).min(n.saturating_sub(1));
            return first..(to.ceil() as usize).clamp(first + 1, n.max(first + 1));
        }
        kept
    }
}

/// Where the records of `table` begin that stand beside each other.
pub fn runs(table: &SongsTable) -> Vec<usize> {
    (0..table.len()).filter(|row| *row == 0 || table.song(*row).album != table.song(*row - 1).album).collect()
}

/// Where the cover of a record begins that stands `from..to` in the lens. There is
/// one, `side` wide, in the middle of its record. Where the lens, `seen`, ends
/// before that, the cover moves to what is seen of the record, but never off it.
pub fn cover_at((from, to): (f32, f32), seen: (f32, f32), side: f32) -> f32 {
    let middle = (from + to - side) / 2.0;
    if to - from <= side {
        return middle;
    }
    middle.min(seen.1 - side).max(seen.0).min(to - side).max(from)
}

/// Where a mark of the width `least` or more stands that is to be seen whole on
/// `from..to`, of which only what is `within` can be.
pub fn mark_in((from, to): (f32, f32), within: (f32, f32), least: f32) -> (f32, f32) {
    let w = (to.min(within.1) - from.max(within.0)).max(least);
    let from = from.max(within.0).min(within.1 - w).max(within.0);
    (from, from + w)
}

/// A line of black or white at the rim of a cover is at most this part of its side,
/// and so far, in one channel, from what it goes round.
const RIM: f32 = 0.06;
const RIM_STEP: f32 = 48.0;
/// The ground beside a cover, in parts of the brightness of its edges.
const GROUND: f32 = 0.6;
/// Two edges are one colour, and that all the way down, up to this difference.
const SAME: f32 = 8.0;

/// What a record that is wider than its cover has beside it: one colour, that of
/// the cover's two edges, but darker, so that the cover stands on it. If the edges
/// are one even colour the cover goes on in that. For a worker.
pub fn ground(cover: &RgbaImage) -> [u8; 3] {
    let (w, h) = cover.dimensions();
    if w == 0 || h == 0 {
        return NO_ART;
    }
    let mean = |x: u32| {
        let sum = (0..h).fold([0.0; 3], |sum: [f32; 3], y| {
            let p = cover.get_pixel(x, y).0;
            [0, 1, 2].map(|i| sum[i] + f32::from(p[i]))
        });
        sum.map(|c| c / h as f32)
    };
    let apart = |a: [f32; 3], b: [f32; 3]| (0..3).map(|i| (a[i] - b[i]).abs()).fold(0.0, f32::max);
    let rim = ((w as f32 * RIM).ceil() as u32).min((w - 1) / 2);
    // Its colour, and whether the edge is that and nothing else.
    let edge = |at: &dyn Fn(u32) -> u32| {
        let first = mean(at(0));
        let framed = first.iter().all(|c| *c < 40.0) || first.iter().all(|c| *c > 215.0);
        // The first line after the rim may still have some of it.
        let inner = (1..=rim).find(|x| framed && apart(mean(at(*x)), first) > RIM_STEP);
        if let Some(x) = inner {
            return (mean(at((x + 1).min(w - 1))), false);
        }
        let off = (0..h).map(|y| {
            let p = cover.get_pixel(at(0), y).0;
            apart([0, 1, 2].map(|i| f32::from(p[i])), first)
        });
        (first, off.sum::<f32>() / h as f32 <= SAME)
    };
    let ((left, even), (right, also)) = (edge(&|x| x), edge(&|x| w - 1 - x));
    let by = if even && also && apart(left, right) <= SAME { 1.0 } else { GROUND };
    [0, 1, 2].map(|i| ((left[i] + right[i]) / 2.0 * by).round() as u8)
}

/// How much larger than a shelf a cover is at most, which cuts its top and end.
const MOST_CROPPED: f32 = 1.8;

/// The size of the covers to ask for: a slice needs no more than it shows.
pub fn variant(grid: &Grid, scale: f32, records: usize) -> VariantSize {
    let side = grid.h.max(grid.w) * scale;
    match side {
        s if s > 288.0 && records <= 12 => VariantSize::S512,
        s if s > 144.0 && records <= 80 => VariantSize::S256,
        s if s > 72.0 && records <= 600 => VariantSize::S128,
        _ => VariantSize::S64,
    }
}

// ---------------------------------------------------------------- picture

/// Covers, each with the side that was asked for: a small original is smaller.
pub type Tiles = HashMap<CoverKey, (u32, Arc<RgbaImage>)>;

/// A record without art, or whose art has no colours yet.
pub(crate) const NO_ART: [u8; 3] = [0x35, 0x43, 0x4B];
/// How dark the first pixel of a cover is, and that of every song in it: the
/// edges of sleeves that stand beside each other.
pub(crate) const EDGES: (f32, f32) = (0.45, 0.78);
/// Slices narrower than this, in pixels, have no edges of their own.
const EDGED: f32 = 6.0;

/// Paints the wall: `grid` in device pixels, on a picture `width` by `height`.
/// Covers that are not in `tiles` are the colour of the record. For a worker.
pub fn paint(table: &SongsTable, grid: &Grid, (width, height): (u32, u32), tiles: &Tiles) -> RgbaImage {
    let mut out = RgbaImage::new(width.max(1), height.max(1));
    if table.is_empty() {
        return out;
    }
    let places = table.places();
    // For the cover at hand: what it has beside each pixel downwards, and its
    // colours along one pixel's width.
    let mut rows: Vec<(u32, u32, f32)> = Vec::new();
    let mut line: Vec<[f32; 3]> = Vec::new();
    for shelf in 0..table.len().div_ceil(grid.per) {
        let top = (shelf as f32 * (grid.h + grid.gap)).round() as u32;
        let bottom = ((shelf as f32 * (grid.h + grid.gap) + grid.h).round() as u32).min(out.height());
        let first = shelf * grid.per;
        let songs = grid.per.min(table.len() - first);
        let end = ((songs as f32 * grid.w).round().max(1.0) as u32).min(out.width());
        let mut before: Option<usize> = None;
        let mut rows_of = None;
        // By the pixel and not by the song: there may be more songs than pixels.
        for x in 0..end {
            let along = (x as f32 + 0.5) / grid.w;
            let k = (along as usize).min(songs - 1);
            let row = first + k;
            let album = table.album(row);
            let tracks = album.tracks.len().max(1);
            let edge = match before.filter(|b| *b != row) {
                Some(b) if grid.w >= 2.0 && table.song(b).album != table.song(row).album => EDGES.0,
                Some(_) if grid.w >= EDGED => EDGES.1,
                _ => 1.0,
            };
            before = Some(row);
            let shade = |c: [u8; 3]| c.map(|c| (f32::from(c) * edge) as u8);
            let Some(tile) = album
                .cover
                .and_then(|key| tiles.get(&key))
                .map(|(_, tile)| tile)
                .filter(|t| t.width() > 0 && t.height() > 0)
            else {
                let [r, g, b] = shade(album.palette.as_ref().map_or(NO_ART, |p| p.background));
                (top..bottom).for_each(|y| out.put_pixel(x, y, Rgba([r, g, b, 255])));
                continue;
            };
            // How far the pixel is into the cover, in parts of it.
            let side = grid.cover(tracks);
            let place = places[row] as f32;
            let all = tracks as f32 * grid.w;
            let left = match () {
                _ if grid.w >= 0.5 * grid.h => (side - grid.w) / 2.0,
                _ if all <= side => (side - all) / 2.0 + place * grid.w,
                _ => place / (tracks - 1).max(1) as f32 * (side - grid.w),
            };
            let u = (left + (along - k as f32) * grid.w) / side;
            // Which rows of the cover are beside each pixel is the same for the
            // next pixel, and for all covers that stand as large.
            if rows_of != Some((side, tile.height())) {
                rows_of = Some((side, tile.height()));
                let above = (side - grid.h) / 2.0;
                let v = |y: u32| (above + (y - top) as f32 + 0.5) / side;
                rows.clear();
                rows.extend((top..bottom).map(|y| beside(v(y), tile.height())));
            }
            let (Some(first), Some(last)) = (rows.first(), rows.last()) else { continue };
            let from = first.0;
            // Between the two columns first, and then down between its rows.
            let (left, right, part) = beside(u, tile.width());
            line.clear();
            line.extend((from..=last.1).map(|y| {
                let (a, b) = (tile.get_pixel(left, y).0, tile.get_pixel(right, y).0);
                [0, 1, 2].map(|i| between(f32::from(a[i]), f32::from(b[i]), part))
            }));
            for (y, &(over, under, part)) in (top..bottom).zip(&rows) {
                let (over, under) = (line[(over - from) as usize], line[(under - from) as usize]);
                let [r, g, b] = shade([0, 1, 2].map(|i| (between(over[i], under[i], part) + 0.5) as u8));
                out.put_pixel(x, y, Rgba([r, g, b, 255]));
            }
        }
    }
    out
}

fn between(a: f32, b: f32, part: f32) -> f32 {
    a + (b - a) * part
}

/// The two of `n` pixels that `t`, in parts of a side, is between, and how far
/// it is from the first to the other.
fn beside(t: f32, n: u32) -> (u32, u32, f32) {
    let at = (t * n as f32 - 0.5).clamp(0.0, (n - 1) as f32);
    (at as u32, (at as u32 + 1).min(n - 1), at.fract())
}
