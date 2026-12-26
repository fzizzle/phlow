//! Search pure logic: stamp acceptance, header field and results popover bounds,
//! the expand/collapse choreography, hit flattening/highlighting, activation,
//! and reversible search sessions on top of `phlow_library::search`.

use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

use phlow_library::{
    AlbumId, ArtistId, LibraryCmd, Mark, Order, SearchHits, SearchStamp, Snapshot, TrackId, What, fold,
};
use unicode_segmentation::UnicodeSegmentation;

use crate::header::{Rect, header_layout};
use crate::layout::{Frame, SizeClass};
use crate::state::{Action, Browse, Focus, Place, ScopeOrigin, View};

/// Popup category caps matching the glass draft (5 albums, 3 artists, 8 songs = 16 max).
pub const MAX_ALBUM_HITS: usize = 5;
pub const MAX_ARTIST_HITS: usize = 3;
pub const MAX_TRACK_HITS: usize = 8;

/// Wide open search field width in logical pixels.
pub const WIDE_OPEN_WIDTH: f32 = 380.0;

/// Results popover (`GlassKind::Results` / `#results`) geometry constants.
pub const RESULTS_TOP_OFFSET: f32 = 56.0;
pub const RESULTS_MAX_HEIGHT: f32 = 560.0;
pub const RESULTS_PLAYER_CLEARANCE: f32 = 100.0;
pub const RESULTS_PADDING: f32 = 6.0;
pub const HIT_ROW_HEIGHT: f32 = 48.0;
pub const NO_MATCH_ROW_HEIGHT: f32 = 48.0;
/// The best guess of the forgiving search, and the line under its list.
pub const BEST_ROW_HEIGHT: f32 = 84.0;
pub const FOOT_HEIGHT: f32 = 36.0;
/// How many rows the forgiving search shows.
pub const MAX_BEST: usize = 24;

/// Accessible name for the empty-result state.
pub const NO_MATCH_LABEL: &str = "No matches";

const WIDTH_DURATION: Duration = Duration::from_millis(440);
const WIDTH_EXIT_DELAY: Duration = Duration::from_millis(40);
const INPUT_ENTER_DELAY: Duration = Duration::from_millis(160);
const INPUT_ENTER_DURATION: Duration = Duration::from_millis(220);
const CLOSE_ENTER_DELAY: Duration = Duration::from_millis(200);
const CLOSE_FADE_DURATION: Duration = Duration::from_millis(200);
const CLOSE_SCALE_DURATION: Duration = Duration::from_millis(300);
const EXIT_FADE_DURATION: Duration = Duration::from_millis(120);
const CLOSE_HIDDEN_SCALE: f32 = 0.8;
const GROUP_FADE_DURATION: Duration = Duration::from_millis(200);
/// The results come down by this much while they fade in.
const DROP: f32 = 6.0;
const DROP_DURATION: Duration = Duration::from_millis(260);

/// Space around the buttons in the field, before its text and after it.
const FIELD_PADDING: f32 = 3.0;
const TEXT_PADDING: (f32, f32) = (4.0, 2.0);

// ------------------------------------------------------------------ stamp acceptance

/// Whether a `SearchResults` payload stamped with `received` may be accepted
/// and displayed as actionable rows.
pub fn accept(open: bool, current: SearchStamp, received: SearchStamp) -> bool {
    open && current == received
}

// ------------------------------------------------------------------ hits, flattening & activation

/// One flattened search popup hit referencing an index in the current `Snapshot`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Hit {
    Album(u32),
    Artist(u32),
    Track(u32),
}

/// What a hit is about, whatever becomes of its row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HitId {
    Album(AlbumId),
    Artist(ArtistId),
    Track(TrackId),
}

pub fn hit_id(hit: Hit, s: &Snapshot) -> Option<HitId> {
    match hit {
        Hit::Album(i) => s.albums.get(i as usize).map(|a| HitId::Album(a.id)),
        Hit::Artist(i) => s.artists.get(i as usize).map(|a| HitId::Artist(a.id)),
        Hit::Track(i) => s.tracks.get(i as usize).map(|t| HitId::Track(t.id)),
    }
}

fn remap_hit(hit: Hit, old: &Snapshot, new: &Snapshot) -> Option<Hit> {
    match hit_id(hit, old)? {
        HitId::Album(id) => new.album_by_id(id).map(Hit::Album),
        HitId::Artist(id) => new.artist_by_id(id).map(Hit::Artist),
        HitId::Track(id) => new.track_by_id(id).map(Hit::Track),
    }
}

/// Flattens `SearchHits` into the draft's popup order and caps: up to 5 albums,
/// 3 artists, and 8 songs (at most 16 hits total), independent of the full
/// filtered album `Order`.
///
/// The forgiving search has an order of its own, and that counts.
pub fn flatten(h: &SearchHits) -> Vec<Hit> {
    if let Some(best) = &h.best {
        let hit = |what| match what {
            What::Album(i) => Hit::Album(i),
            What::Artist(i) => Hit::Artist(i),
            What::Track(i) => Hit::Track(i),
        };
        return best.iter().take(MAX_BEST).map(|f| hit(f.what)).collect();
    }
    let mut out = Vec::with_capacity(
        h.albums.len().min(MAX_ALBUM_HITS)
            + h.artists.len().min(MAX_ARTIST_HITS)
            + h.tracks.len().min(MAX_TRACK_HITS),
    );
    out.extend(h.albums.iter().take(MAX_ALBUM_HITS).copied().map(Hit::Album));
    out.extend(h.artists.iter().take(MAX_ARTIST_HITS).copied().map(Hit::Artist));
    out.extend(h.tracks.iter().take(MAX_TRACK_HITS).copied().map(Hit::Track));
    out
}

fn centre_album_unscoped(album: u32, s: &Snapshot, b: &mut Browse) -> bool {
    let Some(row) = s.albums.get(album as usize) else {
        return false;
    };
    b.search_open = false;
    b.clear_search_order(s);
    b.set_view(View::Albums { scope: None }, s);
    // The record may be anywhere: the covers are there, and do not travel.
    b.order_rev = b.order_rev.wrapping_add(1);
    b.album_id = Some(row.id);
    b.album_target = b.order(s).slot(album).unwrap_or(0) as u32;
    b.song_focus = None;
    b.track_focus_id = None;
    b.focus = Focus::Surface;
    true
}

/// Activates a search hit against snapshot `s`, updating `b` and returning the UI `Action`.
///
/// - `Hit::Album(a)`: centres `a` in unscoped Albums (no playback).
/// - `Hit::Artist(ar)`: opens that artist's scoped album order (no playback).
/// - `Hit::Track(t)`: centres the song's album in unscoped Albums and plays from that song.
pub fn activate(hit: Hit, s: &Snapshot, b: &mut Browse) -> Action {
    match hit {
        Hit::Album(album) => {
            if !centre_album_unscoped(album, s, b) {
                return Action::None;
            }
            Action::ShowAlbum(album)
        }
        Hit::Artist(artist) => {
            let Some(ar) = s.artists.get(artist as usize) else {
                return Action::None;
            };
            b.search_open = false;
            b.open_artist(ar.id, ScopeOrigin::Albums, s);
            Action::SetView(b.view().clone())
        }
        Hit::Track(track) => {
            let Some(t) = s.tracks.get(track as usize) else {
                return Action::None;
            };
            let album = t.album;
            let Some(album_row) = s.albums.get(album as usize) else {
                return Action::None;
            };
            let from_track = album_row.tracks.iter().position(|&ti| ti == track).unwrap_or(0);
            if !centre_album_unscoped(album, s, b) {
                return Action::None;
            }
            b.mark_explicit_playback();
            Action::PlayAlbum { album, from_track }
        }
    }
}

/// Finds the first folded match of `query` (or its first matching token) inside
/// `text`, returning a valid UTF-8 grapheme-boundary byte range in `text`.
pub fn highlight_range(text: &str, query: &str) -> Option<Range<usize>> {
    let needle = fold(query);
    if needle.is_empty() || text.is_empty() {
        return None;
    }

    let mut folded = String::with_capacity(text.len());
    let mut spans: Vec<(usize, usize)> = Vec::with_capacity(text.len());
    let mut pending_space: Option<(usize, usize)> = None;

    for (start, g) in text.grapheme_indices(true) {
        let end = start + g.len();
        if g.chars().all(char::is_whitespace) {
            if !folded.is_empty() {
                pending_space = Some(match pending_space {
                    Some((s, _)) => (s, end),
                    None => (start, end),
                });
            }
            continue;
        }
        let fg = fold(g);
        if fg.is_empty() {
            continue;
        }
        if let Some(sp) = pending_space.take() {
            folded.push(' ');
            spans.push(sp);
        }
        for _ in fg.bytes() {
            spans.push((start, end));
        }
        folded.push_str(&fg);
    }

    let (m_start, m_len) = folded
        .find(&needle)
        .map(|pos| (pos, needle.len()))
        .or_else(|| {
            needle
                .split(' ')
                .filter(|tok| !tok.is_empty())
                .find_map(|tok| folded.find(tok).map(|pos| (pos, tok.len())))
        })?;

    if m_len == 0 || m_start + m_len > spans.len() {
        return None;
    }
    Some(spans[m_start].0..spans[m_start + m_len - 1].1)
}

// ------------------------------------------------------------------ geometry & hit testing

/// Returns `(left, width)` of the header search field when closed or open.
///
/// The right edge stays pinned at `inset + 88 + 6` (compact) or `inset + 92 + 8`
/// (wide), matching `header::header_layout`, so the field grows leftward and
/// `#results` shares its exact horizontal edges.
pub fn field_bounds(f: &Frame, open: bool) -> (f32, f32) {
    let header = header_layout(f, false);
    let (first, closed) = (header.left.x, header.search);
    let right = closed.x + closed.w;
    if !open {
        return (closed.x, closed.w);
    }
    let width = match f.class {
        SizeClass::Compact => (right - first).max(closed.w),
        SizeClass::Wide => WIDE_OPEN_WIDTH.min((right - first).max(closed.w)),
    };
    (right - width, width)
}

/// Full rectangle of the header search box in window coordinates.
pub fn field_rect(f: &Frame, open: bool) -> Rect {
    let closed = header_layout(f, false).search;
    let (x, w) = field_bounds(f, open);
    Rect { x, y: closed.y, w, h: closed.h }
}

/// The field on its way from closed (`t` = 0) to open. Its right edge stays.
pub fn field_between(f: &Frame, t: f32) -> Rect {
    let (closed, open) = (field_rect(f, false), field_rect(f, true));
    let w = lerp(closed.w, open.w, t);
    Rect { x: open.x + open.w - w, w, ..open }
}

/// What the field holds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FieldParts {
    /// The magnifier: the closed field's button.
    pub glyph: Rect,
    pub text: Rect,
    pub close: Rect,
}

/// The parts of a field that is `rect` just now.
pub fn field_parts(f: &Frame, rect: Rect) -> FieldParts {
    let side = f.header_button();
    let glyph = Rect { x: rect.x + FIELD_PADDING, y: rect.y + FIELD_PADDING, w: side, h: side };
    let close = Rect { x: rect.x + rect.w - FIELD_PADDING - side, ..glyph };
    let left = glyph.x + side + TEXT_PADDING.0;
    let text = Rect { x: left, w: (close.x - TEXT_PADDING.1 - left).max(0.0), ..glyph };
    FieldParts { glyph, text, close }
}

/// Where the rows are in the results `panel`.
pub fn results_list(panel: Rect) -> Rect {
    let p = RESULTS_PADDING;
    Rect { x: panel.x + p, y: panel.y + p, w: panel.w - 2.0 * p, h: panel.h - 2.0 * p }
}

/// Opacity of the results, and how far from their place they are, `after` they
/// came up.
pub fn results_drop(after: Duration) -> (f32, f32) {
    let t = opus_ease(progress(after, Duration::ZERO, DROP_DURATION));
    (t, DROP * (t - 1.0))
}

/// Bounds of the `GlassKind::Results` popup panel beneath the expanded search field.
///
/// Shares horizontal edges with `field_bounds(f, true)`, sits at `header_top + 56`,
/// and caps height at `min(560, player_top - 100)`.
pub fn results_bounds(f: &Frame, hit_count: usize) -> Rect {
    let (x, w) = field_bounds(f, true);
    let y = f.header_top() + RESULTS_TOP_OFFSET;
    let max_h = RESULTS_MAX_HEIGHT.min((f.player_top - RESULTS_PLAYER_CLEARANCE).max(0.0));
    let rows_h = if hit_count == 0 { NO_MATCH_ROW_HEIGHT } else { hit_count as f32 * HIT_ROW_HEIGHT };
    Rect { x, y, w, h: (rows_h + 2.0 * RESULTS_PADDING).min(max_h) }
}

/// How the rows of an answer stand in the panel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rows {
    pub count: usize,
    /// The first one is the best guess, and larger.
    pub ranked: bool,
    /// There is a line under the list.
    pub foot: bool,
}

impl Rows {
    pub fn height(&self, i: usize) -> f32 {
        if self.ranked && i == 0 { BEST_ROW_HEIGHT } else { HIT_ROW_HEIGHT }
    }

    /// Where row `i` begins, from the top of the first; that of `count` is the
    /// height of all.
    pub fn top(&self, i: usize) -> f64 {
        let more = if self.ranked && i > 0 { BEST_ROW_HEIGHT - HIT_ROW_HEIGHT } else { 0.0 };
        i as f64 * f64::from(HIT_ROW_HEIGHT) + f64::from(more)
    }

    /// The panel under the open field.
    pub fn panel(&self, f: &Frame) -> Rect {
        let plain = results_bounds(f, self.count);
        if !self.ranked || self.count == 0 {
            return plain;
        }
        let most = results_bounds(f, usize::from(u16::MAX)).h;
        let foot = if self.foot { FOOT_HEIGHT } else { 0.0 };
        Rect { h: (self.top(self.count) as f32 + foot + 2.0 * RESULTS_PADDING).min(most), ..plain }
    }

    /// The line at the foot of `panel`. A low one has room for the rows only.
    pub fn foot(&self, panel: Rect) -> Option<Rect> {
        let there = self.foot && self.count > 0 && panel.h >= BEST_ROW_HEIGHT + FOOT_HEIGHT + 2.0 * RESULTS_PADDING;
        there.then_some(Rect { y: panel.y + panel.h - FOOT_HEIGHT, h: FOOT_HEIGHT, ..panel })
    }

    /// Where the rows are in `panel`.
    pub fn list(&self, panel: Rect) -> Rect {
        let foot = self.foot(panel).map_or(0.0, |foot| foot.h);
        results_list(Rect { h: panel.h - foot, ..panel })
    }
}

/// Whether a pointer press at `(x, y)` falls outside both the expanded search field
/// and (when shown, including while a query is pending with retained rows) the
/// results popover, cancelling search without firing covered sleeves.
pub fn is_outside_click(
    f: &Frame,
    open: bool,
    show_results: bool,
    hit_count: usize,
    x: f32,
    y: f32,
) -> bool {
    open && !field_rect(f, true).contains(x, y)
        && !(show_results && results_bounds(f, hit_count).contains(x, y))
}

// ------------------------------------------------------------------ field choreography

/// Sampled state of the search field expand/collapse animation at one instant.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SearchMotionSample {
    /// Interpolation factor for width: `0.0` = closed (46/48 px), `1.0` = open.
    pub width_t: f32,
    /// Opacity of the text input (`0.0..=1.0`).
    pub input_opacity: f32,
    /// Opacity of the close glyph (`0.0..=1.0`).
    pub close_opacity: f32,
    /// Scale of the close glyph (`0.8..=1.0`).
    pub close_scale: f32,
    /// Opacity of the compact header group that the open field covers.
    pub group_opacity: f32,
    /// Whether further animation frames are needed.
    pub active: bool,
}

impl SearchMotionSample {
    fn endpoint(open: bool) -> Self {
        let v = if open { 1.0 } else { 0.0 };
        Self {
            width_t: v,
            input_opacity: v,
            close_opacity: v,
            close_scale: if open { 1.0 } else { CLOSE_HIDDEN_SCALE },
            group_opacity: 1.0 - v,
            active: false,
        }
    }
}

/// Pure evaluator for the draft's search field choreography (independent of typing).
#[derive(Clone, Copy, Debug)]
pub struct SearchMotion {
    open: bool,
    started: Instant,
    reduced: bool,
    from: SearchMotionSample,
}

impl SearchMotion {
    pub fn closed(now: Instant) -> Self {
        Self { open: false, started: now, reduced: true, from: SearchMotionSample::endpoint(false) }
    }

    pub fn set_open(&mut self, open: bool, now: Instant, reduced_motion: bool) {
        self.from = if reduced_motion { SearchMotionSample::endpoint(open) } else { self.sample(now) };
        self.open = open;
        self.started = now;
        self.reduced = reduced_motion;
    }

    /// Where it was going, at once.
    pub fn arrive(&mut self, now: Instant) {
        self.set_open(self.open, now, true);
    }

    pub fn sample(&self, now: Instant) -> SearchMotionSample {
        let end = SearchMotionSample::endpoint(self.open);
        if self.reduced {
            return end;
        }
        let elapsed = now.saturating_duration_since(self.started);
        let (wp, ip, cp, sp, total) = if self.open {
            (
                opus_ease(progress(elapsed, Duration::ZERO, WIDTH_DURATION)),
                progress(elapsed, INPUT_ENTER_DELAY, INPUT_ENTER_DURATION),
                progress(elapsed, CLOSE_ENTER_DELAY, CLOSE_FADE_DURATION),
                opus_ease(progress(elapsed, CLOSE_ENTER_DELAY, CLOSE_SCALE_DURATION)),
                WIDTH_DURATION
                    .max(INPUT_ENTER_DELAY + INPUT_ENTER_DURATION)
                    .max(CLOSE_ENTER_DELAY + CLOSE_SCALE_DURATION),
            )
        } else {
            let fp = progress(elapsed, Duration::ZERO, EXIT_FADE_DURATION);
            (
                opus_ease(progress(elapsed, WIDTH_EXIT_DELAY, WIDTH_DURATION)),
                fp,
                fp,
                fp,
                EXIT_FADE_DURATION.max(WIDTH_EXIT_DELAY + WIDTH_DURATION),
            )
        };
        SearchMotionSample {
            width_t: lerp(self.from.width_t, end.width_t, wp),
            input_opacity: lerp(self.from.input_opacity, end.input_opacity, ip),
            close_opacity: lerp(self.from.close_opacity, end.close_opacity, cp),
            close_scale: lerp(self.from.close_scale, end.close_scale, sp),
            group_opacity: lerp(self.from.group_opacity, end.group_opacity, progress(elapsed, Duration::ZERO, GROUP_FADE_DURATION)),
            active: elapsed < total,
        }
    }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn progress(elapsed: Duration, delay: Duration, duration: Duration) -> f32 {
    if elapsed <= delay {
        return 0.0;
    }
    if duration.is_zero() {
        return 1.0;
    }
    ((elapsed - delay).as_secs_f32() / duration.as_secs_f32()).clamp(0.0, 1.0)
}

fn opus_ease(u: f32) -> f32 {
    cubic_bezier(0.22, 0.9, 0.24, 1.0, u)
}

fn cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32, u: f32) -> f32 {
    if u <= 0.0 {
        return 0.0;
    }
    if u >= 1.0 {
        return 1.0;
    }
    let bez = |a: f32, b: f32, t: f32| {
        let mt = 1.0 - t;
        3.0 * mt * mt * t * a + 3.0 * mt * t * t * b + t * t * t
    };
    let (mut lo, mut hi, mut t) = (0.0_f32, 1.0_f32, u);
    for _ in 0..8 {
        let x = bez(x1, x2, t) - u;
        if x.abs() < 1e-6 {
            break;
        }
        if x < 0.0 { lo = t; } else { hi = t; }
        let mt = 1.0 - t;
        let dx = 3.0 * mt * mt * x1 + 6.0 * mt * t * (x2 - x1) + 3.0 * t * t * (1.0 - x2);
        let next = if dx.abs() > 1e-6 { t - x / dx } else { 0.5 * (lo + hi) };
        t = if next > lo && next < hi { next } else { 0.5 * (lo + hi) };
    }
    bez(y1, y2, t).clamp(0.0, 1.0)
}

// ------------------------------------------------------------------ reversible search session

/// Result of pressing Escape while a `SearchSession` may be open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EscapeOutcome {
    /// Search was not open; caller handles Escape normally.
    Ignored,
    /// Query was non-empty: cleared text, invalidated in-flight results, restored
    /// pre-search browse state, and kept the search field open and focused.
    Cleared,
    /// Query was empty: closed search and restored pre-search browse state and focus.
    Closed,
}

/// Reversible search session state.
///
/// **Create one `SearchSession` per library engine and reuse it for every
/// opening.** `phlow_library::LibraryHandle` tracks the highest `SearchStamp::query`
/// it has seen and drops lower counters as stale; constructing a fresh session
/// would reset `query` to `0` and cause the engine to discard subsequent searches.
///
/// Remembers the [`Place`] it was opened from, stamps every query with
/// `(query, snapshot)`, keeps the panel and its previous rows visible but inert
/// while a new query is pending, and keeps the selected item across rescans. The
/// records it finds go to [`Browse`], as the worker's own `Arc<Order>`.
#[derive(Clone, Debug)]
pub struct SearchSession {
    open: bool,
    query: String,
    current_stamp: SearchStamp,
    delivered_stamp: Option<SearchStamp>,
    hits: Vec<Hit>,
    /// Whether queries go to the forgiving search.
    forgiving: bool,
    /// What was typed of each of `hits`, if the forgiving search gave them.
    marks: Option<Vec<Vec<Mark>>>,
    selected: Option<usize>,
    /// What a rescan should select again: the item that was selected, then its
    /// neighbours from the nearest on. Empty when nothing is to be found again.
    reselect: Vec<HitId>,
    /// The query that Enter was pressed for before its answer was there.
    entered: Option<SearchStamp>,
    /// Results have arrived since the query was last blank.
    panel: bool,
    origin: Option<Place>,
    filter_albums: bool,
}

impl SearchSession {
    /// Creates the single long-lived search session paired with one library engine.
    /// Reuse this instance across every `open` / `cancel` / `escape` / activation
    /// cycle so `SearchStamp::query` stays strictly monotonic for that engine.
    pub fn new(snapshot_generation: u64) -> Self {
        Self {
            open: false,
            query: String::new(),
            current_stamp: SearchStamp { query: 0, snapshot: snapshot_generation },
            delivered_stamp: None,
            hits: Vec::new(),
            forgiving: false,
            marks: None,
            selected: None,
            reselect: Vec::new(),
            entered: None,
            panel: false,
            origin: None,
            filter_albums: false,
        }
    }

    pub fn is_open(&self) -> bool { self.open }

    /// Where browsing was when the search that is open began.
    pub fn origin(&self) -> Option<&Place> { self.origin.as_ref() }

    pub fn query(&self) -> &str { &self.query }
    pub fn current_stamp(&self) -> SearchStamp { self.current_stamp }
    pub fn hits(&self) -> &[Hit] { &self.hits }
    pub fn selected(&self) -> Option<usize> { self.selected }

    /// Whether the rows are in one order, the best guess first.
    pub fn ranked(&self) -> bool { self.marks.is_some() }

    /// What was typed of the name in row `index`.
    pub fn marks(&self, index: usize) -> &[Mark] {
        self.marks.as_ref().and_then(|m| m.get(index)).map_or(&[], Vec::as_slice)
    }

    /// Whether the covers show what was found.
    pub fn leads_covers(&self) -> bool { self.filter_albums }

    /// Which search answers from the next query on.
    pub fn set_forgiving(&mut self, on: bool) { self.forgiving = on; }

    /// Asks again what is typed, for another kind of answer.
    pub fn ask_again(&mut self, s: &Snapshot) -> Option<LibraryCmd> {
        if !self.open || fold(&self.query).is_empty() {
            return None;
        }
        self.current_stamp.snapshot = s.generation;
        self.reselect.clear();
        self.invalidate(false);
        Some(self.ask())
    }

    fn ask(&self) -> LibraryCmd {
        let (stamp, query) = (self.current_stamp, self.query.clone());
        if self.forgiving { LibraryCmd::Find { stamp, query } } else { LibraryCmd::Search { stamp, query } }
    }

    /// Whether results matching the current stamp have been delivered.
    pub fn has_results(&self) -> bool {
        self.open && self.delivered_stamp == Some(self.current_stamp)
    }

    /// Whether the popup should display the named "No matches" state (fresh results only).
    pub fn is_no_match(&self) -> bool {
        self.has_results() && !fold(&self.query).is_empty() && self.hits.is_empty()
    }

    /// Whether the results glass panel should be shown beneath the field.
    ///
    /// Once shown it stays while a query is pending, so that it does not vanish on
    /// every keystroke and clicks inside it do not cancel. It is inert then, and
    /// shows the last rows, or nothing if there were none.
    pub fn show_results_panel(&self) -> bool {
        self.panel
    }

    /// The currently selected hit, only when results are fresh for `current_stamp`.
    pub fn active_hit(&self) -> Option<Hit> {
        self.has_results()
            .then(|| self.selected.and_then(|i| self.hits.get(i).copied()))
            .flatten()
    }

    /// Opens search, remembering where `browse` is (also in Listening, which it leaves).
    /// Returns `true` if search transitioned from closed to open.
    pub fn open(&mut self, browse: &mut Browse, s: &Snapshot) -> bool {
        if self.open {
            browse.focus = Focus::Input;
            return false;
        }
        self.origin = Some(browse.place());
        self.filter_albums = matches!(browse.browsing(), View::Albums { .. });
        if let View::Listening { origin } = browse.view().clone() {
            browse.set_view(*origin, s);
        }
        browse.search_open = true;
        browse.focus = Focus::Input;

        self.open = true;
        self.query.clear();
        self.current_stamp.snapshot = s.generation;
        self.invalidate(true);
        true
    }

    /// Commits a text change immediately (no debounce).
    ///
    /// Keeps the last rows visible but inert while the new query is pending,
    /// bumps the query counter so in-flight results are invalidated, resets any
    /// rescan reselect target, and restores pre-search browse state when blank.
    pub fn set_query(
        &mut self,
        query: String,
        browse: &mut Browse,
        s: &Snapshot,
    ) -> Option<LibraryCmd> {
        if !self.open || query == self.query {
            return None;
        }
        self.query = query;
        self.current_stamp.snapshot = s.generation;

        if fold(&self.query).is_empty() {
            self.restore_origin(browse, s, true);
            self.invalidate(true);
            return None;
        }
        self.reselect.clear();
        self.invalidate(false);
        Some(self.ask())
    }

    /// Applies results from the library search worker if `accept` passes and
    /// `stamp.snapshot == s.generation`.
    ///
    /// In Albums the covers become the records of `order`. Selects the remembered album, artist or track again after a rescan, or its
    /// nearest neighbour that is left; resets to row `0` after a query edit.
    pub fn apply_results(
        &mut self,
        stamp: SearchStamp,
        hits: &SearchHits,
        order: Arc<Order>,
        browse: &mut Browse,
        s: &Snapshot,
    ) -> bool {
        if !accept(self.open, self.current_stamp, stamp) || stamp.snapshot != s.generation {
            return false;
        }
        self.hits = flatten(hits);
        self.marks = hits.best.as_ref().map(|best| best.iter().take(MAX_BEST).map(|f| f.marks.clone()).collect());
        let row_of = |id: &HitId| self.hits.iter().position(|&h| hit_id(h, s) == Some(*id));
        let row = self.reselect.iter().find_map(row_of).unwrap_or(0);
        self.selected = (!self.hits.is_empty()).then_some(row);
        self.reselect.clear();
        self.delivered_stamp = Some(stamp);
        self.panel = true;

        if self.filter_albums {
            browse.set_search_order(order, s);
        }
        true
    }

    /// The row of `id` in the answer to what is typed now. What was painted may
    /// be older than that answer, so a press is about this and not about a place.
    pub fn row_of(&self, id: HitId, s: &Snapshot) -> Option<usize> {
        self.has_results().then(|| self.hits.iter().position(|&h| hit_id(h, s) == Some(id))).flatten()
    }

    /// Enter: the row to take now. Before the answer is there it is remembered,
    /// and `take_entered` gives the row once it is.
    pub fn enter(&mut self) -> Option<usize> {
        let asked = self.open && !fold(&self.query).is_empty();
        self.entered = (asked && !self.has_results()).then_some(self.current_stamp);
        self.has_results().then_some(self.selected).flatten()
    }

    /// Whether Enter was pressed before the answer was there.
    pub fn entered(&self) -> bool {
        self.entered.is_some()
    }

    /// The row for an Enter from before this answer, once.
    pub fn take_entered(&mut self) -> Option<usize> {
        self.has_results().then_some(())?;
        self.entered.take().filter(|stamp| *stamp == self.current_stamp).and(self.selected)
    }

    /// Highlights row `index`, which the pointer is on (inert while pending).
    pub fn select(&mut self, index: usize) -> bool {
        let moves = self.has_results() && index < self.hits.len() && self.selected != Some(index);
        if moves {
            self.selected = Some(index);
        }
        moves
    }

    /// Steps popup highlight by `delta` rows, clamped to valid hits (inert while pending).
    pub fn step_selection(&mut self, delta: isize) -> Option<usize> {
        self.entered = None;
        if !self.has_results() || self.hits.is_empty() {
            return None;
        }
        let base = self.selected.unwrap_or(0);
        let next = if delta < 0 {
            base.saturating_sub(delta.unsigned_abs())
        } else {
            base.saturating_add(delta as usize).min(self.hits.len() - 1)
        };
        self.selected = Some(next);
        self.selected
    }

    /// Activates the currently highlighted hit (Enter) if results are fresh.
    pub fn activate_selected(&mut self, browse: &mut Browse, s: &Snapshot) -> Action {
        let Some(index) = self.selected else {
            return Action::None;
        };
        self.activate_index(index, browse, s)
    }

    /// Activates hit `index` (click) if results are fresh.
    pub fn activate_index(&mut self, index: usize, browse: &mut Browse, s: &Snapshot) -> Action {
        if !self.has_results() {
            return Action::None;
        }
        let Some(&hit) = self.hits.get(index) else {
            return Action::None;
        };
        self.close();
        activate(hit, s, browse)
    }

    /// Two-step Escape: first clears query and restores pre-search browse state
    /// while keeping search open; second closes search and restores focus.
    pub fn escape(&mut self, browse: &mut Browse, s: &Snapshot) -> EscapeOutcome {
        if !self.open {
            return EscapeOutcome::Ignored;
        }
        if !self.query.is_empty() {
            self.query.clear();
            self.restore_origin(browse, s, true);
            self.invalidate(true);
            return EscapeOutcome::Cleared;
        }
        self.cancel(browse, s);
        EscapeOutcome::Closed
    }

    /// Cancels search immediately (close button or outside click), restoring
    /// pre-search browse state and invalidating any in-flight worker results.
    pub fn cancel(&mut self, browse: &mut Browse, s: &Snapshot) -> bool {
        if !self.open {
            return false;
        }
        self.query.clear();
        self.restore_origin(browse, s, false);
        self.close();
        true
    }

    /// Handles a new library snapshot arriving while search may be open.
    ///
    /// `browse` has adopted it already, and so shows the records found before
    /// until the query is answered again. Rebases the saved place by ID,
    /// remembers the selected item and its neighbours by ID so reissued results
    /// keep the highlight there, remaps retained rows to `new` while inert, and
    /// reissues any non-blank query.
    pub fn on_snapshot(
        &mut self,
        old: &Snapshot,
        new: &Snapshot,
        browse: &mut Browse,
    ) -> Option<LibraryCmd> {
        let was_fresh = self.has_results();
        self.current_stamp.snapshot = new.generation;
        if let Some(origin) = &mut self.origin {
            origin.rebase(old, new);
        }
        if !self.open {
            return None;
        }
        if was_fresh && let Some(selected) = self.selected {
            let mut rows: Vec<usize> = (0..self.hits.len()).collect();
            rows.sort_by_key(|&i| (i.abs_diff(selected), i < selected));
            self.reselect = rows.into_iter().filter_map(|i| hit_id(self.hits[i], old)).collect();
        }
        let left: Vec<Option<Hit>> = self.hits.iter().map(|&h| remap_hit(h, old, new)).collect();
        if let Some(marks) = &mut self.marks {
            let mut left = left.iter();
            marks.retain(|_| left.next().is_some_and(Option::is_some));
        }
        self.hits = left.into_iter().flatten().collect();
        browse.search_open = true;
        browse.focus = Focus::Input;

        if fold(&self.query).is_empty() {
            self.invalidate(true);
            return None;
        }
        self.invalidate(false);
        Some(self.ask())
    }

    fn close(&mut self) {
        self.open = false;
        self.query.clear();
        self.origin = None;
        self.filter_albums = false;
        self.invalidate(true);
    }

    fn invalidate(&mut self, clear_hits: bool) {
        self.selected = None;
        self.entered = None;
        self.delivered_stamp = None;
        self.current_stamp.query = self.current_stamp.query.wrapping_add(1);
        if clear_hits {
            self.panel = false;
            self.hits.clear();
            self.marks = None;
            self.reselect.clear();
        }
    }

    /// Goes back to where search was opened, or while it stays open to the view
    /// that was there under Listening.
    fn restore_origin(&self, browse: &mut Browse, s: &Snapshot, keep_open: bool) {
        if let Some(origin) = &self.origin {
            browse.go_back(origin, s);
            if keep_open && let View::Listening { origin: inner } = origin.view().clone() {
                browse.set_view(*inner, s);
            }
        }
        browse.search_open = keep_open;
        if keep_open {
            browse.focus = Focus::Input;
        } else if browse.focus == Focus::Input {
            browse.focus = Focus::Surface;
        }
    }
}
