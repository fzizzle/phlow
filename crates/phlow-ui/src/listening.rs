//! Listening mode and queue pure logic: shared queue slicing, occurrence-keyed
//! row actions, focus movement and restoration, virtualised future-list ranges,
//! and the glass draft's geometry for `#stage`, `.qrow`, and `#sheet.queuePop`.

use std::ops::Range;

use phlow_audio::{AudioCmd, QueueItem, QueueKey};

use crate::header::Rect;
use crate::layout::{Frame, SizeClass};
use crate::player;

/// Extra base-colour shade painted over the queue region in listening mode.
pub const LISTENING_QUEUE_SHADE_ALPHA: f32 = 0.40;
/// Queue lane header height (`.laneTop`).
pub const LANE_HEADER_HEIGHT: f32 = 44.0;
/// Queue row, separator (`.qsep`: 1 px + 6 px vertical margins), and end-of-queue heights.
pub const QUEUE_ROW_HEIGHT: f32 = 56.0;
pub const QUEUE_SEP_HEIGHT: f32 = 13.0;
pub const QUEUE_END_HEIGHT: f32 = 56.0;

const QUEUE_SEP_MARGIN: f32 = 6.0;
const QUEUE_SEP_INSET: f32 = 14.0;
const POPOVER_MAX_WIDTH: f32 = 416.0;
const POPOVER_MAX_HEIGHT: f32 = 520.0;
const POPOVER_EDGE_MARGIN: f32 = 12.0;
pub const POPOVER_DECK_GAP: f32 = 12.0;
const POPOVER_TOP_CLEARANCE: f32 = 36.0;
const POPOVER_HEADER_HEIGHT: f32 = 56.0;
const POPOVER_BODY_PAD: f32 = 12.0;

// ------------------------------------------------------------------ queue slices

/// The currently playing occurrence, borrowed from the shared queue slice.
pub fn current(items: &[QueueItem], cursor: Option<usize>) -> Option<&QueueItem> {
    cursor.and_then(|c| items.get(c))
}

/// Future occurrences strictly after `cursor`, or the whole slice when `cursor` is `None`.
/// An out-of-range cursor returns an empty slice so past rows never surface.
pub fn upcoming(items: &[QueueItem], cursor: Option<usize>) -> &[QueueItem] {
    match cursor {
        None => items,
        Some(c) => match c.checked_add(1) {
            Some(start) if start < items.len() => &items[start..],
            _ => &[],
        },
    }
}

fn visible_len(items: &[QueueItem], cursor: Option<usize>) -> usize {
    usize::from(current(items, cursor).is_some()) + upcoming(items, cursor).len()
}

fn visible_key(items: &[QueueItem], cursor: Option<usize>, row: usize) -> Option<QueueKey> {
    let future = upcoming(items, cursor);
    match current(items, cursor) {
        Some(cur) if row == 0 => Some(cur.key),
        Some(_) => future.get(row - 1).map(|i| i.key),
        None => future.get(row).map(|i| i.key),
    }
}

fn visible_pos(items: &[QueueItem], cursor: Option<usize>, key: QueueKey) -> Option<usize> {
    let future = upcoming(items, cursor);
    if let Some(cur) = current(items, cursor) {
        if cur.key == key {
            return Some(0);
        }
        return future.iter().position(|i| i.key == key).map(|u| u + 1);
    }
    future.iter().position(|i| i.key == key)
}

// ------------------------------------------------------------------ row actions & labels

/// Engine command for activating (clicking / pressing Enter on) occurrence `key`.
///
/// Current row toggles play/pause; a future occurrence jumps to that occurrence;
/// past, missing, or out-of-range occurrences do nothing so stale rows never misfire.
pub fn pick_action(items: &[QueueItem], cursor: Option<usize>, key: QueueKey) -> Option<AudioCmd> {
    if current(items, cursor).is_some_and(|cur| cur.key == key) {
        return Some(AudioCmd::Toggle);
    }
    upcoming(items, cursor)
        .iter()
        .any(|item| item.key == key)
        .then_some(AudioCmd::Jump(key))
}

/// Accessible tooltip for a queue row's pick button.
pub fn pick_tooltip(is_current: bool, playing: bool, song_title: &str) -> String {
    if is_current {
        String::from(if playing { "Pause" } else { "Play" })
    } else {
        format!("Play {song_title}")
    }
}

/// Accessible tooltip for a future queue row's remove button.
pub fn remove_tooltip(song_title: &str) -> String {
    format!("Remove {song_title} from queue")
}

// ------------------------------------------------------------------ focus management

/// Which occurrence should receive focus after removing `removed` from `items`
/// (evaluated against the queue snapshot immediately before removal).
///
/// Moves to the next upcoming occurrence, else the previous upcoming occurrence,
/// else the current occurrence, else `None`.
pub fn focus_after_remove(
    items: &[QueueItem],
    cursor: Option<usize>,
    removed: QueueKey,
) -> Option<QueueKey> {
    let future = upcoming(items, cursor);
    if let Some(pos) = future.iter().position(|item| item.key == removed) {
        if let Some(next) = future.get(pos + 1) {
            return Some(next.key);
        }
        if pos > 0
            && let Some(prev) = future.get(pos - 1)
        {
            return Some(prev.key);
        }
        return current(items, cursor).map(|item| item.key);
    }
    if let Some(cur) = current(items, cursor)
        && cur.key == removed
    {
        return Some(cur.key);
    }
    future
        .first()
        .or_else(|| current(items, cursor))
        .map(|item| item.key)
}

/// Keyboard focus inside a queue surface, keyed by occurrence `QueueKey` with a
/// remembered visible slot for graceful fallback when that occurrence vanishes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct QueueFocus {
    pub key: Option<QueueKey>,
    last_row: usize,
}

impl QueueFocus {
    /// Moves focus to occurrence `key` if it is currently visible in the queue.
    pub fn set(&mut self, key: QueueKey, items: &[QueueItem], cursor: Option<usize>) -> bool {
        let Some(row) = visible_pos(items, cursor, key) else {
            return false;
        };
        self.key = Some(key);
        self.last_row = row;
        true
    }

    /// Clears queue focus.
    pub fn clear(&mut self) {
        self.key = None;
        self.last_row = 0;
    }

    /// Gives focus to the current row (or the first upcoming row when no cursor is set).
    /// Used when opening the queue popover and when pressing `Q` inside listening mode.
    pub fn focus_current(&mut self, items: &[QueueItem], cursor: Option<usize>) -> Option<QueueKey> {
        let key = visible_key(items, cursor, 0)?;
        self.key = Some(key);
        self.last_row = 0;
        self.key
    }

    /// Current visible row index of the focused occurrence, if still present.
    pub fn visible_index(&self, items: &[QueueItem], cursor: Option<usize>) -> Option<usize> {
        visible_pos(items, cursor, self.key?)
    }

    /// Reconciles focus against a new queue snapshot: stays pinned to the same
    /// occurrence key, or falls back to the nearest surviving row (`None` if empty).
    pub fn reconcile(&mut self, items: &[QueueItem], cursor: Option<usize>) -> Option<QueueKey> {
        let key = self.key?;
        if let Some(row) = visible_pos(items, cursor, key) {
            self.last_row = row;
            return Some(key);
        }
        let count = visible_len(items, cursor);
        if count == 0 {
            self.clear();
            return None;
        }
        let target = self.last_row.min(count - 1);
        let next = visible_key(items, cursor, target)?;
        self.key = Some(next);
        self.last_row = target;
        self.key
    }

    /// Moves focus immediately after removing `removed` (evaluated on the pre-removal slice).
    pub fn after_remove(
        &mut self,
        items: &[QueueItem],
        cursor: Option<usize>,
        removed: QueueKey,
    ) -> Option<QueueKey> {
        let next = focus_after_remove(items, cursor, removed);
        self.key = next;
        self.last_row = match next {
            Some(k) => {
                let removed_row = visible_pos(items, cursor, removed);
                let next_row = visible_pos(items, cursor, k).unwrap_or(0);
                match removed_row {
                    Some(r) if next_row > r => next_row - 1,
                    _ => next_row,
                }
            }
            None => 0,
        };
        self.key
    }

    /// Steps focus by `delta` visible rows, clamped to `[0, count - 1]`.
    pub fn step(
        &mut self,
        items: &[QueueItem],
        cursor: Option<usize>,
        delta: isize,
    ) -> Option<QueueKey> {
        let count = visible_len(items, cursor);
        if count == 0 {
            self.clear();
            return None;
        }
        let base = self
            .visible_index(items, cursor)
            .unwrap_or_else(|| self.last_row.min(count - 1));
        let target = if delta < 0 {
            base.saturating_sub(delta.unsigned_abs())
        } else {
            base.saturating_add(delta as usize).min(count - 1)
        };
        let key = visible_key(items, cursor, target)?;
        self.key = Some(key);
        self.last_row = target;
        self.key
    }
}

// ------------------------------------------------------------------ volume & virtualisation

/// Whether both queue surfaces host the shared volume control (below 980 px).
pub fn show_queue_volume(f: &Frame) -> bool {
    !player::deck(f).volume
}

/// Width of the volume rail in a queue's header: longer than the deck's.
const VOLUME_RAIL: f32 = 112.0;
const VOLUME_GAP: f32 = 4.0;

/// The speaker and the rail in a queue's header, which end at `right` with their
/// middle at `y`. There are none where the deck has both, and no speaker where
/// the deck has that.
pub fn volume_parts(f: &Frame, right: f32, y: f32) -> Option<(Option<Rect>, Rect)> {
    if !show_queue_volume(f) {
        return None;
    }
    let rail = Rect { x: right - VOLUME_RAIL, y: y - player::RAIL / 2.0, w: VOLUME_RAIL, h: player::RAIL };
    let side = player::HIT;
    let speaker = Rect { x: rail.x - VOLUME_GAP - side, y: y - side / 2.0, w: side, h: side };
    Some(((!player::deck(f).speaker).then_some(speaker), rail))
}

/// Half-open range of upcoming row indices visible in `[scroll_y, scroll_y + viewport_h]`
/// expanded by `overscan` rows on each side. O(1) for any queue length.
pub fn visible_upcoming_range(
    upcoming_count: usize,
    scroll_y: f32,
    viewport_h: f32,
    overscan: usize,
) -> Range<usize> {
    if upcoming_count == 0 || !scroll_y.is_finite() || !viewport_h.is_finite() || viewport_h <= 0.0
    {
        return 0..0;
    }
    let (y, h, row) = (scroll_y.max(0.0) as f64, viewport_h as f64, QUEUE_ROW_HEIGHT as f64);
    let first = (y / row).floor() as usize;
    let end = ((y + h) / row).ceil() as usize;
    let start = first.saturating_sub(overscan).min(upcoming_count);
    let stop = end.saturating_add(overscan).min(upcoming_count).max(start);
    start..stop
}

// ------------------------------------------------------------------ stage & popover geometry

/// Split of a queue body rectangle into optional current row, separator, and upcoming list.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QueueBodyLayout {
    pub body: Rect,
    pub current_row: Option<Rect>,
    pub separator: Option<Rect>,
    pub list: Rect,
}

/// Splits `body` into the pinned current row, 1 px separator, and scrollable upcoming list.
/// Shared by both the listening stage lane and the glass queue popover.
pub fn queue_body_layout(body: Rect, has_current: bool) -> QueueBodyLayout {
    if !has_current {
        return QueueBodyLayout { body, current_row: None, separator: None, list: body };
    }
    let cur_h = QUEUE_ROW_HEIGHT.min(body.h);
    let current_row = Rect { x: body.x, y: body.y, w: body.w, h: cur_h };
    let separator = Rect {
        x: body.x + QUEUE_SEP_INSET,
        y: body.y + cur_h + QUEUE_SEP_MARGIN,
        w: (body.w - 2.0 * QUEUE_SEP_INSET).max(0.0),
        h: 1.0,
    };
    let list_y = body.y + cur_h + QUEUE_SEP_HEIGHT;
    let list = Rect {
        x: body.x,
        y: list_y,
        w: body.w,
        h: (body.y + body.h - list_y).max(0.0),
    };
    QueueBodyLayout { body, current_row: Some(current_row), separator: Some(separator), list }
}

/// Window-coordinate geometry of the listening stage (`#stage`, `#now`, `#lane`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StageLayout {
    pub stage: Rect,
    pub art: Rect,
    pub title: Rect,
    pub album: Rect,
    pub lane: Rect,
    pub lane_header: Rect,
    pub queue: QueueBodyLayout,
    pub show_volume: bool,
}

/// Computes listening-stage geometry matching the draft's `layout()` and `#stage` CSS.
pub fn stage_layout(f: &Frame, has_current: bool) -> StageLayout {
    let (stage, big, left_w, now_y, title_gap, title_h, album_h, lane) = match f.class {
        SizeClass::Wide => {
            let sw = (f.w - 96.0).clamp(0.0, 1320.0);
            let sx = (f.w - sw) / 2.0;
            let sh = (f.player_top - 24.0 - 80.0).max(0.0);
            let big = (sw * 0.56).min(sh - 108.0).min(680.0).round().max(160.0);
            let left_w = sw * 0.56;
            let now_h = big + 22.0 + 46.0 + 4.0 + 26.0;
            let now_y = 80.0 + ((sh - now_h) / 2.0).max(0.0);
            let lane_h = now_h.min(sh).max(0.0);
            let lane = Rect { x: sx + left_w + sw * 0.06, y: 80.0 + (sh - lane_h) / 2.0, w: sw * 0.38, h: lane_h };
            (Rect { x: sx, y: 80.0, w: sw, h: sh }, big, left_w, now_y, 22.0, 46.0, 26.0, lane)
        }
        SizeClass::Compact => {
            let sw = (f.w - 32.0).max(0.0);
            let sh = (f.player_top - f.apart - 12.0 - 64.0).max(0.0);
            let mut big = (0.76 * f.w).min(0.40 * sh).min(360.0).round();
            let need = big + 12.0 + 32.0 + 4.0 + 22.0 + 12.0 + LANE_HEADER_HEIGHT + 200.0;
            if need > sh {
                big = (big - (need - sh)).max(128.0);
            }
            big = big.max(128.0);
            let lane_y = 64.0 + big + 12.0 + 32.0 + 4.0 + 22.0 + 12.0;
            let lane = Rect { x: 16.0, y: lane_y, w: sw, h: (64.0 + sh - lane_y).max(0.0) };
            (Rect { x: 16.0, y: 64.0, w: sw, h: sh }, big, sw, 64.0, 12.0, 32.0, 22.0, lane)
        }
    };

    let art = Rect { x: stage.x + (left_w - big) / 2.0, y: now_y, w: big, h: big };
    let title = Rect { x: stage.x, y: art.y + big + title_gap, w: left_w, h: title_h };
    let album = Rect { x: stage.x, y: title.y + title_h + 4.0, w: left_w, h: album_h };
    let header_h = LANE_HEADER_HEIGHT.min(lane.h);
    let lane_header = Rect { x: lane.x, y: lane.y, w: lane.w, h: header_h };
    let queue_wrap = Rect {
        x: lane.x,
        y: lane.y + header_h,
        w: lane.w,
        h: (lane.h - header_h).max(0.0),
    };

    StageLayout {
        stage,
        art,
        title,
        album,
        lane,
        lane_header,
        queue: queue_body_layout(queue_wrap, has_current),
        show_volume: show_queue_volume(f),
    }
}

/// Where the shade under the queue lies: `soft` rises to its full strength
/// towards `full`, which goes on to the edges of the window, so that it shows no
/// box around the queue.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StageShade {
    pub soft: Rect,
    pub full: Rect,
    /// Whether it rises from left to right, beside the record, or downwards
    /// under it.
    pub across: bool,
}

/// The shade of [`LISTENING_QUEUE_SHADE_ALPHA`] for this window.
pub fn stage_shade(f: &Frame) -> StageShade {
    let s = stage_layout(f, true);
    match f.class {
        SizeClass::Wide => {
            let from = s.art.x + s.art.w / 2.0;
            StageShade {
                soft: Rect { x: from, y: 0.0, w: s.lane.x - from, h: f.h },
                full: Rect { x: s.lane.x, y: 0.0, w: f.w - s.lane.x, h: f.h },
                across: true,
            }
        }
        SizeClass::Compact => {
            let from = s.art.y + s.art.h / 2.0;
            StageShade {
                soft: Rect { x: 0.0, y: from, w: f.w, h: s.lane.y - from },
                full: Rect { x: 0.0, y: s.lane.y, w: f.w, h: f.h - s.lane.y },
                across: false,
            }
        }
    }
}

/// How much of the shade there is `t` of the way through its soft part.
pub fn shade_rise(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

/// The button that closes the popover, in its header.
pub fn popover_close(panel: Rect) -> Rect {
    Rect { x: panel.x + panel.w - 8.0 - player::HIT, y: panel.y + popover_middle() - player::HIT / 2.0, w: player::HIT, h: player::HIT }
}

/// How far under its top the controls in the popover's header have their middle:
/// 6 px are left above them.
pub fn popover_middle() -> f32 {
    (POPOVER_HEADER_HEIGHT + 6.0) / 2.0
}

/// Window-coordinate geometry of the glass queue popover (`#sheet.queuePop`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QueuePopoverLayout {
    pub panel: Rect,
    pub header: Rect,
    pub queue: QueueBodyLayout,
    pub show_volume: bool,
}

/// Computes queue popover bounds above the player deck, matching `#sheet.queuePop`.
pub fn popover_layout(f: &Frame, has_current: bool, upcoming_count: usize) -> QueuePopoverLayout {
    let w = POPOVER_MAX_WIDTH.min((f.w - 2.0 * POPOVER_EDGE_MARGIN).max(0.0));
    let max_h = POPOVER_MAX_HEIGHT.min((f.player_top - POPOVER_TOP_CLEARANCE).max(0.0));
    let x = ((f.w + f.player_w) / 2.0 - w).max(POPOVER_EDGE_MARGIN);
    let bottom = (f.player_top - POPOVER_DECK_GAP).max(0.0);

    let list_h = if upcoming_count == 0 { QUEUE_END_HEIGHT } else { upcoming_count as f32 * QUEUE_ROW_HEIGHT };
    let content_h = list_h + if has_current { QUEUE_ROW_HEIGHT + QUEUE_SEP_HEIGHT } else { 0.0 };
    let h = (POPOVER_HEADER_HEIGHT + content_h + POPOVER_BODY_PAD).min(max_h);
    let y = (bottom - h).max(0.0);

    let header_h = POPOVER_HEADER_HEIGHT.min(h);
    let body = Rect {
        x: x + POPOVER_BODY_PAD,
        y: y + header_h,
        w: (w - 2.0 * POPOVER_BODY_PAD).max(0.0),
        h: (h - header_h - POPOVER_BODY_PAD).max(0.0),
    };

    QueuePopoverLayout {
        panel: Rect { x, y, w, h },
        header: Rect { x, y, w, h: header_h },
        queue: queue_body_layout(body, has_current),
        show_volume: show_queue_volume(f),
    }
}
