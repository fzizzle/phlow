//! One artist's records laid out under their name, without a window: how high
//! the gap is that opens for them, where each cover stands, and where it comes
//! from. A cover is one square picture at any width: the one that is chosen
//! shows whole, and the others are cut from their middle.

use std::time::{Duration, Instant};

use crate::artists::Directory;
use crate::header::Rect;
use crate::layout::SizeClass;

/// How long the names part, or close again.
pub const PART: Duration = Duration::from_millis(340);
/// How long another record takes to open among its neighbours.
pub const WALK: Duration = Duration::from_millis(220);

/// Space over the covers, between them and their caption, and under it.
const OVER: f32 = 2.0;
const CAPTION_GAP: f32 = 12.0;
const UNDER: f32 = 16.0;
/// The least between the line under the title and the credit of a photo in it.
const CREDIT_CLEAR: f32 = 16.0;

/// Fast at first, and slow to its end.
pub fn ease(since: Instant, takes: Duration, now: Instant) -> f32 {
    let t = now.saturating_duration_since(since).as_secs_f32() / takes.as_secs_f32();
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

pub fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// The gap under a name, in the coordinates of its row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Band {
    /// Height of the gap.
    pub h: f32,
    /// Top of the covers and the side of a whole one.
    pub top: f32,
    pub side: f32,
    /// Where the covers begin, and the width they have.
    pub left: f32,
    pub room: f32,
    /// Top of the caption's box, and the heights of its two lines.
    pub caption: f32,
    pub lines: (f32, f32),
    pub gap: f32,
    /// The least that shows of a cover.
    pub least: f32,
}

impl Band {
    pub fn new(d: &Directory) -> Self {
        let (most, least_side, lines, gap, least) = match d.class {
            SizeClass::Wide => (300.0, 96.0, (26.0, 20.0), 5.0, 24.0),
            // As wide as a finger needs at least.
            SizeClass::Compact => (200.0, 72.0, (22.0, 18.0), 4.0, 30.0),
        };
        let room = (d.list.w - d.inset.0 - d.inset.1).max(1.0);
        let words = OVER + CAPTION_GAP + lines.0 + lines.1 + UNDER;
        // The name, its records and some of the names around them fit in the list.
        let side = (d.list.h * 0.48).min(d.list.h - d.row - words).min(room * 0.6).clamp(least_side, most);
        // Even, so that it is whole pixels at a scale of one and a half too.
        let side = (side / 2.0).round() * 2.0;
        let top = d.row + OVER;
        Self { h: side + words, top, side, left: d.inset.0, room, caption: top + side + CAPTION_GAP, lines, gap, least }
    }
}

/// Left edge and width of what shows of a cover.
pub type Span = (f32, f32);

/// Where the covers of `n` records stand side by side with one of them whole,
/// counted from the left end of their room.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shelf {
    n: usize,
    selected: usize,
    side: f32,
    strip: f32,
    gap: f32,
    /// How far they are moved along when they are too many for the room.
    along: f32,
    room: f32,
}

impl Shelf {
    pub fn new(b: &Band, n: usize, selected: usize) -> Self {
        let others = n.saturating_sub(1) as f32;
        let strip = if n > 1 {
            ((b.room - b.side - others * b.gap) / others).clamp(b.least, b.side)
        } else {
            b.side
        };
        let selected = selected.min(n.saturating_sub(1));
        let total = b.side + others * (strip + b.gap);
        let middle = selected as f32 * (strip + b.gap) + b.side / 2.0;
        let along = (middle - b.room / 2.0).clamp(0.0, (total - b.room).max(0.0));
        Self { n, selected, side: b.side, strip, gap: b.gap, along, room: b.room }
    }

    /// Where the record at `i` stands. It may be outside of the room.
    pub fn span(&self, i: usize) -> Span {
        let after = if i > self.selected { self.side - self.strip } else { 0.0 };
        let x = i as f32 * (self.strip + self.gap) + after - self.along;
        (x, if i == self.selected { self.side } else { self.strip })
    }

    /// All of them, for the way to another record.
    pub fn spans(&self) -> Vec<Span> {
        (0..self.n).map(|i| self.span(i)).collect()
    }

    /// What the room leaves of `span`: at its ends a cover gets narrower, as if
    /// it went under the edge.
    pub fn cut(&self, (x, w): Span) -> Option<Span> {
        let (from, to) = (x.max(0.0), (x + w).min(self.room));
        (to - from >= 1.0).then_some((from, to - from))
    }

    /// The records of which something shows.
    pub fn seen(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.n).filter(|i| self.cut(self.span(*i)).is_some())
    }
}

/// The colour beside the name that the record at `i` of `n` unfolds from, in the
/// coordinates of the row.
pub fn colour_rect(d: &Directory, i: usize, n: usize) -> Rect {
    let shown = n.min(d.most).max(1);
    let k = if n > 1 { (i * (shown - 1) + (n - 1) / 2) / (n - 1) } else { 0 };
    let (w, h) = d.swatch;
    let x = d.list.w - d.inset.1 - w - (shown - 1 - k) as f32 * (w + d.gap);
    Rect { x, y: (d.row - h) / 2.0, w, h }
}

/// `t` of the way from `a` to `b`.
pub fn between(a: Rect, b: Rect, t: f32) -> Rect {
    Rect { x: mix(a.x, b.x, t), y: mix(a.y, b.y, t), w: mix(a.w, b.w, t), h: mix(a.h, b.h, t) }
}

/// Where a credit goes that is `whole` pixels long, on the line that has the facts
/// from `x` on, `w` wide: at the right end of the room, or at the left one when a
/// record at the right has its facts there. Returns the room it has, and whether
/// that is the right end.
pub fn credit_room(room: f32, (x, w): Span, whole: f32) -> (f32, bool) {
    let (left, right) = (x - CREDIT_CLEAR, room - x - w - CREDIT_CLEAR);
    let at_right = whole <= right || whole > left && right >= left;
    (if at_right { right } else { left }.max(0.0), at_right)
}

/// What the caption says under the title: the year, if there is one, and the songs.
pub fn facts(year: Option<i32>, songs: usize) -> String {
    let songs = format!("{songs} {}", if songs == 1 { "song" } else { "songs" });
    year.map_or(songs.clone(), |y| format!("{y} · {songs}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::frame;

    fn band(w: f32, h: f32) -> (Directory, Band) {
        let f = frame(w, h);
        let d = Directory::new(&f);
        (d, Band::new(&d))
    }

    #[test]
    fn the_gap_fits_between_the_names() {
        for (w, h) in [(1280.0, 800.0), (2560.0, 1440.0), (900.0, 700.0), (840.0, 1400.0), (420.0, 740.0), (360.0, 640.0)] {
            let (d, b) = band(w, h);
            assert!(d.row + b.h <= d.list.h, "{w}x{h}: {b:?} in {:?}", d.list);
            assert!(b.caption + b.lines.0 + b.lines.1 < d.row + b.h);
            assert!(b.side < b.room);
        }
    }

    #[test]
    fn one_record_is_whole_and_the_others_fill_the_room() {
        let (_, b) = band(1280.0, 800.0);
        for n in [1, 2, 3, 7, 12] {
            for selected in 0..n {
                let shelf = Shelf::new(&b, n, selected);
                let spans = shelf.spans();
                assert_eq!(spans[selected].1, b.side);
                assert_eq!(spans[0].0, 0.0);
                assert!(spans.windows(2).all(|p| (p[0].0 + p[0].1 + b.gap - p[1].0).abs() < 0.01));
                let end = spans[n - 1].0 + spans[n - 1].1;
                assert!(end <= b.room + 0.01);
                assert_eq!(shelf.seen().count(), n);
            }
        }
        // Few enough are all whole.
        assert!(Shelf::new(&b, 3, 0).spans().iter().all(|s| s.1 == b.side));
    }

    #[test]
    fn of_too_many_the_chosen_one_stays_in_the_room() {
        for (w, h) in [(1280.0, 800.0), (420.0, 740.0)] {
            let (_, b) = band(w, h);
            for selected in [0, 1, 50, 118, 119] {
                let shelf = Shelf::new(&b, 120, selected);
                let (x, wide) = shelf.span(selected);
                assert!(x >= 0.0 && x + wide <= b.room + 0.01, "{selected}: {x}");
                let seen: Vec<usize> = shelf.seen().collect();
                assert!(seen.len() < 40 && seen.contains(&selected));
                assert!(selected == 119 || seen.contains(&(selected + 1)), "the next one can be pressed");
            }
        }
    }

    #[test]
    fn covers_come_from_the_colours_beside_the_name() {
        let (d, _) = band(1280.0, 800.0);
        let end = d.list.w - d.inset.1;
        for n in [1, 5, 12, 80] {
            let (first, last) = (colour_rect(&d, 0, n), colour_rect(&d, n - 1, n));
            let shown = n.min(d.most) as f32;
            assert!((last.x + last.w - end).abs() < 0.01);
            assert!((end - first.x - shown * d.swatch.0 - (shown - 1.0) * d.gap).abs() < 0.01);
        }
    }

    #[test]
    fn a_credit_keeps_clear_of_the_facts() {
        // At the right, also when it has to be cut there.
        assert_eq!(credit_room(528.0, (0.0, 90.0), 190.0), (422.0, true));
        assert_eq!(credit_room(288.0, (57.0, 100.0), 190.0), (115.0, true));
        // The record at the right end has its facts there.
        assert_eq!(credit_room(528.0, (328.0, 90.0), 190.0), (312.0, false));
        assert_eq!(credit_room(100.0, (0.0, 100.0), 190.0), (0.0, true));
    }

    #[test]
    fn the_caption_counts() {
        assert_eq!(facts(Some(1969), 17), "1969 · 17 songs");
        assert_eq!(facts(None, 1), "1 song");
    }
}
