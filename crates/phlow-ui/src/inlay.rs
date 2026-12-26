//! The album inlay without a window: where the songs of an album sit, which
//! album's songs show while the covers travel, how the list scrolls and fades
//! at its edges, and what a row may do once it is stale.

use std::ops::Range;
use std::time::{Duration, Instant};

use phlow_library::{AlbumId, Snapshot, TrackId};

use crate::header::Rect;
use crate::layout::SizeClass;
use crate::state::Action;

/// Maximum width of a single centred column in logical pixels.
pub const SINGLE_COLUMN_MAX_WIDTH: f32 = 504.0;

/// Horizontal gutter between two inlay columns in wide viewports.
pub const TWO_COLUMN_GUTTER: f32 = 48.0;

/// Maximum number of songs kept in a single column on wide viewports.
pub const WIDE_SINGLE_COLUMN_MAX_TRACKS: usize = 5;

/// Gap above the first song of a new disc.
pub const DISC_GAP: f32 = 8.0;

/// Length of the fade at the bottom of the list while more songs follow.
pub const FADE: f32 = 28.0;

/// Length of the fade at the top of the list once it is scrolled.
pub const TOP_FADE: f32 = 12.0;

/// How long the covers must stay on one record before its songs show in passing.
pub const QUIET: Duration = Duration::from_millis(70);

/// Splits `n` album tracks into one or two column index ranges read down then across.
///
/// - Empty albums return an empty vector.
/// - Compact viewports or albums with at most 5 songs use one column `0..n`.
/// - Wide viewports with more than 5 songs split at `ceil(n / 2)` into
///   `[0..split, split..n]`.
#[allow(clippy::single_range_in_vec_init)] // a list of column ranges, one here
pub fn inlay_columns(n: usize, class: SizeClass) -> Vec<Range<usize>> {
    if n == 0 {
        return Vec::new();
    }
    if class == SizeClass::Compact || n <= WIDE_SINGLE_COLUMN_MAX_TRACKS {
        return vec![0..n];
    }
    let split = n.div_ceil(2);
    vec![0..split, split..n]
}

/// Whether track at `offset` within `album_tracks` starts a new disc and should
/// receive the 8 px disc-change visual inset (suppressed at the top of a column).
/// A song without a disc number says nothing about its disc, so a half-tagged
/// album gets no gaps around it.
pub fn has_disc_break(
    snapshot: &Snapshot,
    album_tracks: &[u32],
    offset: usize,
    column_start: usize,
) -> bool {
    if offset == 0 || offset == column_start || offset >= album_tracks.len() {
        return false;
    }
    let prev = &snapshot.tracks[album_tracks[offset - 1] as usize];
    let curr = &snapshot.tracks[album_tracks[offset] as usize];
    prev.disc_no.is_some() && curr.disc_no.is_some() && prev.disc_no != curr.disc_no
}

// ---------------------------------------------------------------- rows

#[derive(Clone, Debug, PartialEq)]
struct Column {
    x: f32,
    w: f32,
    first: usize,
    /// Top of each song's row.
    tops: Vec<f32>,
}

/// Where every song of one album sits, in the list's own coordinates.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rows {
    columns: Vec<Column>,
    row: f32,
    height: f32,
}

impl Rows {
    /// Lays out `n` songs in rows of `row` over the `reading` width.
    /// `disc_break(offset, column_start)` says whether a song opens a disc gap.
    pub fn new(
        n: usize,
        reading: f32,
        row: f32,
        class: SizeClass,
        disc_break: impl Fn(usize, usize) -> bool,
    ) -> Rows {
        let split = inlay_columns(n, class);
        let two = split.len() > 1;
        let w = if two { (reading - TWO_COLUMN_GUTTER) / 2.0 } else { reading.min(SINGLE_COLUMN_MAX_WIDTH) };
        let columns: Vec<Column> = split
            .into_iter()
            .enumerate()
            .map(|(c, songs)| {
                let first = songs.start;
                let mut y = 0.0;
                let tops = songs
                    .map(|i| {
                        if disc_break(i, first) {
                            y += DISC_GAP;
                        }
                        let top = y;
                        y += row;
                        top
                    })
                    .collect();
                let x = if two { c as f32 * (w + TWO_COLUMN_GUTTER) } else { (reading - w) / 2.0 };
                Column { x, w, first, tops }
            })
            .collect();
        let height = columns.iter().filter_map(|c| c.tops.last()).fold(0.0f32, |h, top| h.max(top + row));
        Rows { columns, row, height }
    }

    /// Height of the longest column.
    pub fn height(&self) -> f32 {
        self.height
    }

    /// The row of the song at `offset` in the album.
    pub fn rect(&self, offset: usize) -> Option<Rect> {
        let c = self.columns.iter().find(|c| (c.first..c.first + c.tops.len()).contains(&offset))?;
        Some(Rect { x: c.x, y: c.tops[offset - c.first], w: c.w, h: self.row })
    }

    /// How many titles are still below the bottom of the viewport.
    pub fn below(&self, bottom: f32) -> usize {
        self.columns.iter().map(|column| {
            let shown = column.tops.partition_point(|top| top + self.row * 0.5 <= bottom);
            column.tops.len() - shown
        }).sum()
    }

    /// The songs whose rows reach into `top..bottom`, with their offset in the album.
    pub fn visible(&self, top: f32, bottom: f32) -> impl Iterator<Item = (usize, Rect)> + '_ {
        self.columns.iter().flat_map(move |c| {
            let from = c.tops.partition_point(|y| y + self.row <= top);
            let to = c.tops.partition_point(|y| *y < bottom).max(from);
            (from..to).map(move |i| (c.first + i, Rect { x: c.x, y: c.tops[i], w: c.w, h: self.row }))
        })
    }
}

// ---------------------------------------------------------------- whose songs

/// Which songs the list shows: one album in one snapshot and one order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InlayKey {
    pub generation: u64,
    pub album: AlbumId,
    pub order_rev: u64,
}

/// Whose songs the list shows, and whose come next. While records pass, the
/// songs wait until one has stayed in front for [`QUIET`]; a landing or a jump
/// shows them at once.
#[derive(Clone, Debug, Default)]
pub struct Turn {
    shown: Option<InlayKey>,
    next: Option<(Option<InlayKey>, Instant)>,
}

impl Turn {
    /// `key` is in front. Returns whether to show its songs now.
    pub fn want(&mut self, key: Option<InlayKey>, travelling: bool, now: Instant) -> bool {
        if key == self.shown {
            self.next = None;
            return false;
        }
        let waited = self.next.is_some_and(|(k, at)| k == key && now >= at);
        if self.shown.is_none() || !travelling || waited {
            self.shown = key;
            self.next = None;
            return true;
        }
        if self.next.is_none_or(|(k, _)| k != key) {
            self.next = Some((key, now + QUIET));
        }
        false
    }

    /// Whether the songs shown are those of the record in front. Others can no
    /// longer be pressed.
    pub fn live(&self) -> bool {
        self.next.is_none()
    }

    /// When the next album's songs are due.
    pub fn next_wake(&self) -> Option<Instant> {
        self.next.map(|(_, at)| at)
    }

    /// Whose songs are showing.
    pub fn shown(&self) -> Option<InlayKey> {
        self.shown
    }
}

// ---------------------------------------------------------------- scrolling

/// Speed of a wheel notch and of keys, as the spring's angular frequency.
const GLIDE: f64 = 26.0;
/// A flick runs on for about three times the inverse of this, in seconds.
const RUN_ON: f64 = 4.0;
/// The part of a touchpad gesture that sets a flick's speed.
const FLICK_WINDOW: Duration = Duration::from_millis(80);
/// A finger resting this long before it lifts does not flick.
const FLICK_REST: Duration = Duration::from_millis(50);
const MAX_STEP: f64 = 0.045;
/// A glide starts at most this many views from where it ends.
const STRETCH: f64 = 2.0;

/// Scroll position of the list: wheel notches and keys glide on a critically
/// damped spring, a touchpad moves it directly and may flick it.
#[derive(Clone, Debug, Default)]
pub struct ListScroll {
    /// Down to three million pixels, where an `f32` would stumble.
    pos: f64,
    target: f64,
    vel: f64,
    omega: f64,
    content: f64,
    view: f64,
    last: Option<Instant>,
    /// Recent touchpad movement.
    moves: Vec<(Instant, f64)>,
}

impl ListScroll {
    pub fn pos(&self) -> f32 {
        self.pos as f32
    }

    /// The position without loss, for a list of any length.
    pub fn exact(&self) -> f64 {
        self.pos
    }

    /// How much of the content is still below the view.
    pub fn below(&self) -> f32 {
        (self.max() - self.pos).max(0.0) as f32
    }

    /// Where it is going, or is.
    pub fn target(&self) -> f64 {
        self.target
    }

    /// Height of the view, as last set.
    pub fn view(&self) -> f64 {
        self.view
    }

    /// Full-precision travel for controls that map a fraction onto the list.
    pub(crate) fn max(&self) -> f64 {
        (self.content - self.view).max(0.0)
    }

    pub fn is_moving(&self) -> bool {
        self.pos != self.target || self.vel != 0.0
    }

    /// Sets the height of the content and of the view, keeping the position
    /// inside them.
    pub fn extent(&mut self, content: impl Into<f64>, view: impl Into<f64>) {
        let extent = (content.into(), view.into());
        if extent == (self.content, self.view) {
            // It may still be settling.
            return;
        }
        (self.content, self.view) = extent;
        let max = self.max();
        self.target = self.target.min(max);
        if self.pos > max {
            (self.pos, self.vel) = (max, 0.0);
        }
    }

    /// As [`Self::extent`], for a view that grew at its end while somebody looks
    /// on: from past the new end the list glides there.
    pub fn settle(&mut self, content: impl Into<f64>, view: impl Into<f64>, now: Instant) {
        (self.content, self.view) = (content.into(), view.into());
        let max = self.max();
        if self.pos > max {
            if !self.is_moving() {
                self.last = Some(now);
            }
            self.omega = GLIDE;
        }
        self.target = self.target.min(max);
    }

    /// The rows have another height: the list is at `pos` now, and goes on to
    /// `target` if it was on its way.
    pub fn carry(&mut self, pos: f64, target: f64) {
        let max = self.max();
        (self.pos, self.target) = (pos.clamp(0.0, max), target.clamp(0.0, max));
    }

    /// Back to the top at once, for another album.
    pub fn reset(&mut self) {
        self.place(0.0);
    }

    /// At `to` at once, wherever it was going.
    pub fn place(&mut self, to: impl Into<f64>) {
        let to = to.into().clamp(0.0, self.max());
        (self.pos, self.target, self.vel) = (to, to, 0.0);
        self.moves.clear();
    }

    /// Where it was going, at once. Fingers still on the touchpad keep hold of it.
    pub fn arrive(&mut self) {
        (self.pos, self.vel) = (self.target, 0.0);
    }

    /// To `to`, gliding there or at once. Of a long way only the last stretch is
    /// glided. Returns whether there was anywhere to go.
    pub fn go(&mut self, to: impl Into<f64>, glide: bool, now: Instant) -> bool {
        self.moves.clear();
        self.head_for_last_stretch(to.into(), glide, now)
    }

    fn head_for_last_stretch(&mut self, to: f64, glide: bool, now: Instant) -> bool {
        let moved = self.head_for(to, GLIDE, glide, now);
        let (way, most) = (self.target - self.pos, STRETCH * self.view);
        if moved && way.abs() > most {
            self.pos = self.target - most.copysign(way);
        }
        moved
    }

    /// The content moved by `by`, and the view with it.
    pub fn shift(&mut self, by: f64) {
        let max = self.max();
        (self.pos, self.target) = ((self.pos + by).clamp(0.0, max), (self.target + by).clamp(0.0, max));
    }

    /// Other rows are in the list, each `row` high, and fill `content`. The first
    /// one of `seen` that is `still` among them stays where it is. At its top the
    /// list stays at its top: that is where new rows show.
    pub fn swap_rows(
        &mut self,
        seen: Range<usize>,
        still: impl Fn(usize) -> Option<usize>,
        row: f32,
        content: impl Into<f64>,
    ) {
        let (content, view) = (content.into(), self.view);
        let by = seen.into_iter().find_map(|i| Some((still(i)? as f64 - i as f64) * f64::from(row))).unwrap_or(0.0);
        // Room for the old rows and the new ones, so that the way there is free.
        self.extent(self.content.max(content), view);
        if self.pos > 0.0 {
            self.shift(by);
        }
        self.extent(content, view);
    }

    fn head_for(&mut self, to: f64, omega: f64, glide: bool, now: Instant) -> bool {
        let to = to.clamp(0.0, self.max());
        if to == self.target {
            return false;
        }
        if !self.is_moving() {
            self.last = Some(now);
        }
        (self.target, self.omega) = (to, omega);
        if !glide {
            (self.pos, self.vel) = (to, 0.0);
        }
        true
    }

    /// Scrolls by `delta`, gliding there or at once. Returns whether there was
    /// anywhere to go.
    pub fn by(&mut self, delta: f32, glide: bool, now: Instant) -> bool {
        self.moves.clear();
        self.head_for(self.target + f64::from(delta), GLIDE, glide, now)
    }

    /// Brings `top..bottom` of the content fully into view, clear of the fades.
    /// Of a long way only the last stretch is glided.
    pub fn reveal(&mut self, top: impl Into<f64>, bottom: impl Into<f64>, glide: bool, now: Instant) -> bool {
        let (top, bottom) = (top.into() - f64::from(TOP_FADE), bottom.into() + f64::from(FADE));
        let to = self.target.max(bottom - self.view).min(top);
        self.head_for_last_stretch(to, glide, now)
    }

    /// The touchpad moved by `delta`. Returns whether the list did.
    pub fn drag(&mut self, delta: f32, now: Instant) -> bool {
        let from = self.pos;
        let delta = f64::from(delta);
        self.pos = (self.pos + delta).clamp(0.0, self.max().max(from));
        (self.target, self.vel) = (self.pos.min(self.max()), 0.0);
        self.moves.retain(|(at, _)| now.saturating_duration_since(*at) < FLICK_WINDOW);
        self.moves.push((now, delta));
        self.pos != from
    }

    /// The fingers left the touchpad. With `flick` the list runs on at the
    /// speed they had. Returns whether it does.
    pub fn let_go(&mut self, flick: bool, now: Instant) -> bool {
        let moves = std::mem::take(&mut self.moves);
        let Some(&(last, _)) = moves.last() else { return false };
        if !flick || now.saturating_duration_since(last) >= FLICK_REST {
            return false;
        }
        // What the first event brought was moved before its time.
        let time = last.saturating_duration_since(moves[0].0).as_secs_f64();
        if time <= 0.0 {
            return false;
        }
        let vel = moves[1..].iter().map(|(_, delta)| delta).sum::<f64>() / time;
        // From rest at this distance the spring decays from exactly this speed.
        let moved = self.head_for(self.pos + vel / RUN_ON, RUN_ON, true, now);
        if moved {
            self.vel = vel;
            self.last = Some(now);
        }
        moved
    }

    /// Advances to `now`. Returns whether another frame is needed.
    pub fn step(&mut self, now: Instant) -> bool {
        let dt = self.last.map_or(0.0, |t| now.saturating_duration_since(t).as_secs_f64()).min(MAX_STEP);
        self.last = Some(now);
        if !self.is_moving() {
            return false;
        }
        let w = self.omega;
        let x = self.pos - self.target;
        let c = self.vel + w * x;
        let decay = (-w * dt).exp();
        // It may start past its end, but go no further.
        let end = self.max().max(self.pos);
        self.pos = self.target + (x + c * dt) * decay;
        self.vel = (self.vel - w * c * dt) * decay;
        let passed = (self.pos - self.target) * x < 0.0;
        let near = (self.pos - self.target).abs() < 0.2 && self.vel.abs() < 12.0;
        if passed || near || !(0.0..=end).contains(&self.pos) {
            (self.pos, self.vel) = (self.target, 0.0);
        }
        self.is_moving()
    }
}

// ---------------------------------------------------------------- fade

/// A part of a row that the list's fades leave at one `alpha`, between two
/// rows of device pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Band {
    pub top: i32,
    pub bottom: i32,
    pub alpha: f32,
}

impl Band {
    /// Where to clip to paint exactly this band, in logical pixels. GPUI rounds
    /// a mask outward, so it stops a little short of the band's edges: an edge
    /// shared with the next band would paint that pixel twice.
    pub fn mask(&self, scale: f32) -> (f32, f32) {
        ((self.top as f32 + 0.25) / scale, (self.bottom as f32 - 0.25) / scale)
    }
}

/// Device pixels to one step of a fade.
const BAND: i32 = 2;

/// The parts of a row to paint, from the top, and what alpha the list's fades
/// leave each. `row` and `view` are `(top, bottom)` in the same logical
/// coordinates, `fades` the lengths at the top and bottom of the view.
pub fn fade_bands(row: (f32, f32), view: (f32, f32), fades: (f32, f32), scale: f32) -> Vec<Band> {
    let at = |v: f32| (v * scale).round() as i32;
    let (view, fades) = ((at(view.0), at(view.1)), (at(fades.0), at(fades.1)));
    let (top, bottom) = (at(row.0).max(view.0), at(row.1).min(view.1));
    let mut out = Vec::new();
    if bottom <= top {
        return out;
    }
    let (clear, dim) = (view.0 + fades.0, (view.1 - fades.1).max(view.0 + fades.0));
    let mut band = |from: i32, to: i32, alpha: f32| {
        let (top, bottom) = (from.max(top), to.min(bottom));
        if bottom > top {
            out.push(Band { top, bottom, alpha });
        }
    };
    let middle = |from: i32, to: i32| (from + to) as f32 / 2.0;
    for from in (view.0..clear).step_by(BAND as usize) {
        let to = (from + BAND).min(clear);
        band(from, to, (middle(from, to) - view.0 as f32) / fades.0 as f32);
    }
    band(clear, dim, 1.0);
    for from in (dim..view.1).step_by(BAND as usize) {
        let to = (from + BAND).min(view.1);
        band(from, to, (view.1 as f32 - middle(from, to)) / fades.1 as f32);
    }
    out
}

/// What the list's fades leave at `y`, for something that is painted whole.
/// `view` and `fades` as for [`fade_bands`].
pub fn faded(y: f32, view: (f32, f32), fades: (f32, f32)) -> f32 {
    if y < view.0 || y > view.1 {
        return 0.0;
    }
    let end = |inside: f32, fade: f32| if fade > 0.0 { (inside / fade).min(1.0) } else { 1.0 };
    end(y - view.0, fades.0).min(end(view.1 - y, fades.1))
}

// ---------------------------------------------------------------- activation

/// Identity of one inlay row captured when the row was painted.
///
/// A click or key press resolves against this key, never against a row index,
/// so a row painted for an older snapshot or a previous front album cannot act
/// on whatever now occupies its position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowKey {
    pub generation: u64,
    pub album: AlbumId,
    pub track: TrackId,
}

/// Resolves activation of inlay row `row` against the live snapshot `s`.
///
/// - A row from another snapshot generation, or for an album other than the
///   current `front`, does nothing (`Action::None`).
/// - The row of the `current` playing track toggles play/pause.
/// - Any other row replaces playback with the full album, starting at the
///   row's offset in album order.
/// - A track no longer in the album also does nothing.
pub fn row_action(row: RowKey, s: &Snapshot, front: AlbumId, current: Option<TrackId>) -> Action {
    if row.generation != s.generation || row.album != front {
        return Action::None;
    }
    let Some(album) = s.album_by_id(row.album) else {
        return Action::None;
    };
    let Some(offset) = s.albums[album as usize]
        .tracks
        .iter()
        .position(|&t| s.tracks[t as usize].id == row.track)
    else {
        return Action::None;
    };
    if current == Some(row.track) {
        return Action::TogglePlay;
    }
    Action::PlayAlbum {
        album,
        from_track: offset,
    }
}
