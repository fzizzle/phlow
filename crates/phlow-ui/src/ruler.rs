//! Pure colour-strip and A–Z alphabet mathematics.
//!
//! Computes physical pixel intervals, pointer hit mapping, playhead position,
//! compact seven-letter alphabet windows, and zero-gap colour runs without any
//! GPUI dependency.

use std::ops::Range;

use phlow_library::{AlbumId, Bucket, Order, Snapshot};

use crate::header::Rect;
use crate::layout::SizeClass;
use crate::stack::snap;

/// Total number of A–Z navigation buckets: `#` (0) plus `A`–`Z` (1..=26).
pub const BUCKET_COUNT: u8 = 27;

/// Number of letters shown at once in the compact alphabet pager.
pub const COMPACT_WINDOW_LEN: u8 = 7;

/// Largest valid start index for a compact 7-letter window (`27 - 7 = 20`).
pub const MAX_WINDOW_START: u8 = BUCKET_COUNT - COMPACT_WINDOW_LEN;

/// Width of the arrows either side of the compact letters.
pub const PAGE_WIDTH: f32 = 40.0;

/// Laid over every cell so that bright covers do not outshine the playhead:
/// `#080614` at .16.
const SHADE: ([u8; 3], f32) = ([0x08, 0x06, 0x14], 0.16);

/// Fallback cell RGB colour (`#64727A`) when an album has no extracted palette.
pub const FALLBACK_CELL_COLOR: [u8; 3] = [0x64, 0x72, 0x7A];

/// A single contiguous horizontal colour run in physical strip pixels (`x..right`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StripRun {
    pub x: u32,
    pub right: u32,
    pub color: [u8; 3],
}

/// Whether the album ruler should be shown for an order of length `order_len`.
///
/// Empty and single-record album orders omit the ruler.
#[inline]
pub fn show_ruler(order_len: usize) -> bool {
    order_len > 1
}

/// Physical pixel span `[x, right)` for slot `i` of `n` across `phys_width` pixels.
///
/// Uses widened integer products `floor(i * W / n)..floor((i + 1) * W / n)` so
/// adjacent cells share exact edges with no gaps or overflow.
pub fn strip_cell(i: usize, n: usize, phys_width: u32) -> (u32, u32) {
    if n == 0 || phys_width == 0 {
        return (0, 0);
    }
    let n128 = n as u128;
    let w128 = u128::from(phys_width);
    let i0 = i.min(n) as u128;
    let i1 = i.saturating_add(1).min(n) as u128;
    let start = (i0 * w128 / n128) as u32;
    let end = (i1 * w128 / n128) as u32;
    (start, end)
}

/// Maps a normalised horizontal strip pointer position `fraction` in `[0, 1]`
/// to a local slot index in `0..n`.
///
/// Returns `None` when `n == 0` or `fraction` is `NaN`. Out-of-range finite
/// fractions clamp to the first or last slot (`floor(clamp(f) * n)`, capped at `n - 1`).
pub fn strip_hit(fraction: f64, n: usize) -> Option<usize> {
    if n == 0 || fraction.is_nan() {
        return None;
    }
    let clamped = fraction.clamp(0.0, 1.0);
    let idx = (clamped * n as f64).floor() as usize;
    Some(idx.min(n - 1))
}

/// Playhead centre `x` coordinate in logical pixels for continuous stack
/// position `pos` across `n` records in a strip of `width` logical pixels.
///
/// Uses `f64` position math `(pos + 0.5) * width / n` until the final `f32`
/// conversion.
pub fn playhead_x(pos: f64, n: usize, width: f32) -> f32 {
    if n == 0 || !pos.is_finite() || !width.is_finite() || width <= 0.0 {
        return 0.0;
    }
    let w = f64::from(width);
    (((pos + 0.5) * w) / n as f64).clamp(0.0, w) as f32
}

/// Compact 7-letter alphabet window centred on `current` where possible,
/// clamped to `0..=20` (yielding `start..start + 7` within `0..27`).
pub fn alphabet_window(current: Bucket) -> Range<u8> {
    let start = current
        .0
        .saturating_sub(COMPACT_WINDOW_LEN / 2)
        .min(MAX_WINDOW_START);
    start..start + COMPACT_WINDOW_LEN
}

/// Steps the compact alphabet window `start` by `direction` pages of 7 buckets,
/// clamped to `0..=20`.
pub fn page(start: u8, direction: i8) -> u8 {
    let base = i16::from(start.min(MAX_WINDOW_START));
    let delta = i16::from(direction) * i16::from(COMPACT_WINDOW_LEN);
    (base + delta).clamp(0, i16::from(MAX_WINDOW_START)) as u8
}

/// Updates a compact alphabet window start when the active bucket changes.
///
/// Keeps the current window stable while `current` stays inside it, and
/// recenters via [`alphabet_window`] only once selection leaves the window.
pub fn follow_alphabet_window(window_start: u8, current: Bucket) -> u8 {
    let start = window_start.min(MAX_WINDOW_START);
    if current.0 >= start && current.0 < start + COMPACT_WINDOW_LEN {
        start
    } else {
        alphabet_window(current).start
    }
}

/// Computes merged physical colour runs covering `0..phys_width` for `order`.
///
/// When `order.len() > phys_width`, skips zero-width cells directly in
/// `O(phys_width)` time and computes only the final visible colour per pixel.
pub fn strip_runs(order: &Order, snapshot: &Snapshot, phys_width: u32) -> Vec<StripRun> {
    let n = order.len();
    if n == 0 || phys_width == 0 {
        return Vec::new();
    }

    strip_runs_of(n, phys_width, |slot| {
        order
            .album(slot)
            .and_then(|idx| snapshot.albums.get(idx as usize))
            .and_then(|album| album.palette.as_ref())
            .map(|palette| palette.background)
            .unwrap_or(FALLBACK_CELL_COLOR)
    })
}

/// The same for `n` records of which `color_at` gives the colours.
pub fn strip_runs_of(n: usize, phys_width: u32, color_at: impl Fn(usize) -> [u8; 3]) -> Vec<StripRun> {
    if n == 0 || phys_width == 0 {
        return Vec::new();
    }
    let mut runs: Vec<StripRun> = Vec::with_capacity(n.min(phys_width as usize));
    let mut push = |x: u32, right: u32, color: [u8; 3]| {
        if right <= x {
            return;
        }
        if let Some(last) = runs.last_mut()
            && last.right == x
            && last.color == color
        {
            last.right = right;
            return;
        }
        runs.push(StripRun { x, right, color });
    };

    if n <= phys_width as usize {
        for i in 0..n {
            let (x, right) = strip_cell(i, n, phys_width);
            push(x, right, color_at(i));
        }
    } else {
        let n128 = n as u128;
        let w128 = u128::from(phys_width);
        for px in 0..phys_width {
            // Unique slot `i` whose `strip_cell(i, n, W)` spans `(px, px + 1)`:
            // `i + 1 = ceil((px + 1) * n / W)`.
            let next_i = (u128::from(px + 1) * n128).div_ceil(w128);
            let slot = (next_i - 1) as usize;
            push(px, px + 1, color_at(slot));
        }
    }

    runs
}

/// `color` under the strip's shade.
pub fn shaded(color: [u8; 3]) -> [u8; 3] {
    let (over, a) = SHADE;
    std::array::from_fn(|i| (color[i] as f32 * (1.0 - a) + over[i] as f32 * a).round() as u8)
}

/// The colour strip's place in the window, on whole device pixels. Painting,
/// presses and the playhead all measure from here.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Strip {
    left: f32,
    pixels: u32,
    scale: f32,
}

impl Strip {
    /// A strip over the column at `left`, `width` logical pixels wide.
    pub fn new(left: f32, width: f32, scale: f32) -> Self {
        let edge = |x: f32| (x * scale).round();
        let pixels = (edge(left + width) - edge(left)).max(0.0) as u32;
        Self { left: snap(left, scale), pixels, scale }
    }

    /// Left edge in logical pixels.
    pub fn left(&self) -> f32 {
        self.left
    }

    /// Width in logical pixels.
    pub fn width(&self) -> f32 {
        self.pixels as f32 / self.scale
    }

    /// Width in device pixels.
    pub fn pixels(&self) -> u32 {
        self.pixels
    }

    /// The slot of `n` under the window's `x`. Beyond the ends, the first or last.
    pub fn hit(&self, x: f32, n: usize) -> Option<usize> {
        strip_hit(f64::from(x - self.left) / f64::from(self.width()), n)
    }

    /// Where the playhead's middle stands in the window for position `pos` of `n`.
    pub fn playhead(&self, pos: f64, n: usize) -> f32 {
        self.left + playhead_x(pos, n, self.width())
    }
}

/// Which letters the compact index shows. It follows the record or the artist
/// that was chosen, and stays where the arrows took it until another one is.
#[derive(Clone, Debug)]
pub struct LetterWindow<K = AlbumId> {
    start: u8,
    seen: Option<K>,
}

impl<K> Default for LetterWindow<K> {
    fn default() -> Self {
        Self { start: 0, seen: None }
    }
}

impl<K: PartialEq> LetterWindow<K> {
    /// The first letter to show while `chosen`, in `bucket`, is the chosen one.
    pub fn follow(&mut self, chosen: Option<K>, bucket: Bucket) -> u8 {
        if chosen.is_some() && chosen != self.seen {
            self.start = match self.seen {
                None => alphabet_window(bucket).start,
                Some(_) => follow_alphabet_window(self.start, bucket),
            };
            self.seen = chosen;
        }
        self.start
    }

    /// Turns a page back (`-1`) or on (`1`). Returns the first letter now.
    pub fn page(&mut self, direction: i8) -> u8 {
        self.start = page(self.start, direction);
        self.start
    }

    /// Turns to the letters around `letter` if it is not shown.
    pub fn reveal(&mut self, letter: u8) {
        self.start = follow_alphabet_window(self.start, Bucket(letter));
    }

    pub fn start(&self) -> u8 {
        self.start
    }
}

/// The row of letters: all of them when wide, seven between two arrows when
/// compact.
#[derive(Clone, Debug, PartialEq)]
pub struct LetterRow {
    at: Rect,
    letters: Range<u8>,
    /// Where the first letter begins, and the width of each.
    first: f32,
    cell: f32,
    paged: bool,
}

impl LetterRow {
    /// Letters over `at`; `start` is the first one when compact.
    pub fn new(at: Rect, class: SizeClass, start: u8) -> Self {
        let paged = class == SizeClass::Compact;
        let side = if paged { PAGE_WIDTH } else { 0.0 };
        let start = if paged { start.min(MAX_WINDOW_START) } else { 0 };
        let shown = if paged { COMPACT_WINDOW_LEN } else { BUCKET_COUNT };
        Self {
            at,
            letters: start..start + shown,
            first: at.x + side,
            cell: (at.w - 2.0 * side).max(0.0) / f32::from(shown),
            paged,
        }
    }

    /// The whole row.
    pub fn bounds(&self) -> Rect {
        self.at
    }

    /// The letters shown, as buckets.
    pub fn letters(&self) -> Range<u8> {
        self.letters.clone()
    }

    /// The target of `letter`, which must be one of those shown.
    pub fn rect(&self, letter: u8) -> Rect {
        let i = f32::from(letter.saturating_sub(self.letters.start));
        Rect { x: self.first + i * self.cell, w: self.cell, ..self.at }
    }

    /// The letter nearest to the window's `x`.
    pub fn at(&self, x: f32) -> u8 {
        let i = ((x - self.first) / self.cell).floor().clamp(0.0, f32::from(self.letters.end - self.letters.start - 1));
        self.letters.start + i as u8
    }

    /// The arrow to earlier letters.
    pub fn earlier(&self) -> Option<Rect> {
        self.paged.then_some(Rect { w: PAGE_WIDTH, ..self.at })
    }

    /// The arrow to later letters.
    pub fn later(&self) -> Option<Rect> {
        self.paged.then_some(Rect { x: self.at.x + self.at.w - PAGE_WIDTH, w: PAGE_WIDTH, ..self.at })
    }
}
