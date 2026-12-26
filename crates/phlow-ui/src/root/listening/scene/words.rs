//! The song's title, and whose it is, on a scene.

use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{AnyElement, Hsla, IntoElement, ParentElement, SharedString, Styled, Window, div, point, px};
use phlow_scenes::{Rect, Stand, Words};
use phlow_theme::Theme;

use super::song::Shown;
use crate::root::inlay::layer_with_app;
use crate::text::{BODY_TRACKING, Line, Look, NAME_TRACKING, fit_line, full_line, two_lines};

/// Line heights of the title and the credit, in their sizes, and the space between.
const LINES: (f32, f32) = (1.16, 1.4);
const GAP: f32 = 5.0;
/// An album that has less room than this many letters of its size is left out.
const LEAST: f32 = 4.0;
/// So far the words keep from a sheet, and so wide they are at least beside it.
pub(super) const CLEAR: f32 = 16.0;
const NARROWEST: f32 = 200.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Part {
    Title,
    Artist,
    Album,
}

struct Piece {
    part: Part,
    text: SharedString,
    line: Line,
    x: f32,
    y: f32,
}

/// The words as they were set for one place.
pub(super) struct Ink {
    pieces: Vec<Piece>,
    pub at: Rect,
}

impl Ink {
    /// As large as they can be: the title on one line, then on two, then cut. Without room for
    /// both lines the title stands alone, and without room for that there are no words.
    pub fn set(words: &Words, shown: &Shown, theme: &Theme, window: &Window) -> Option<Self> {
        let look = |family: &str, weight: f32, size: f32, line: f32, tracking: f32| Look {
            family: family.to_owned().into(),
            weight,
            size,
            line: (size * line).round(),
            tracking,
        };
        let size = match shown.title.chars().count() {
            0..=14 => words.title,
            15..=25 => words.long[0],
            _ => words.long[1],
        };
        let title = look(&theme.fonts.display, 600.0, size, LINES.0, NAME_TRACKING);
        let credit = look(&theme.fonts.body, 500.0, words.credit, LINES.1, BODY_TRACKING);
        let (room, height) = (words.at.w, words.at.h + 0.5);
        if room < 1.0 || shown.title.is_empty() {
            return None;
        }
        let by = credits(words, shown, &credit, room, window);
        let under = if by.is_empty() { 0.0 } else { GAP + credit.line };
        let whole = Some(full_line(&shown.title, &title, window)).filter(|l| l.width() <= room);
        let cut = || vec![fit_line(&shown.title, &title, room, window)];
        let (lines, by) = if title.line + under > height {
            if title.line > height {
                return None;
            }
            (whole.map_or_else(cut, |l| vec![l]), Vec::new())
        } else if let Some(line) = whole {
            (vec![line], by)
        } else {
            let two = (title.line * 2.0 + under <= height).then(|| two_lines(&shown.title, &title, room, true, window)).flatten();
            (two.map_or_else(cut, Vec::from), by)
        };

        let mut rows: Vec<Vec<(Part, SharedString, Line)>> = lines
            .into_iter()
            .map(|line| vec![(Part::Title, shown.title.clone(), line)])
            .collect();
        let titles = rows.len();
        if !by.is_empty() {
            rows.push(by);
        }
        let all = titles as f32 * title.line + if rows.len() > titles { under } else { 0.0 };
        let top = words.at.y
            + match words.stand {
                Stand::Top => 0.0,
                Stand::Middle => (words.at.h - all) / 2.0,
                Stand::Bottom => words.at.h - all,
            };
        let (mut y, mut pieces) = (top, Vec::new());
        let (mut left, mut right) = (f32::MAX, f32::MIN);
        for (i, row) in rows.into_iter().enumerate() {
            y += if i == titles { GAP } else { 0.0 };
            let wide: f32 = row.iter().map(|(.., line)| line.width()).sum();
            let mut x = words.at.x + if words.centred { (room - wide) / 2.0 } else { 0.0 };
            (left, right) = (left.min(x), right.max(x + wide));
            let high = row.first().map_or(0.0, |(.., line)| line.height());
            for (part, text, line) in row {
                let wide = line.width();
                pieces.push(Piece { part, text: line.says(&text).to_owned().into(), line, x, y });
                x += wide;
            }
            y += high;
        }
        Some(Self { pieces, at: Rect { x: left, y: top, w: right - left, h: all } })
    }

    /// Whether they look the same in the same place.
    fn same(&self, other: &Self) -> bool {
        let look = |p: &Piece| (p.part, p.text.clone(), p.x, p.y, p.line.width());
        self.pieces.len() == other.pieces.len() && self.pieces.iter().zip(&other.pieces).all(|(a, b)| look(a) == look(b))
    }

    /// The lines in `inks`: those of the title, the artist and the album.
    pub fn element(self: &Rc<Self>, inks: [Hsla; 3], opacity: f32) -> AnyElement {
        let ink = self.clone();
        let lines = layer_with_app(move |_, window, cx| {
            for p in &ink.pieces {
                let at = window.pixel_snap_point(point(px(p.x), px(p.y)));
                p.line.paint(at, inks[p.part as usize], window, cx);
            }
        });
        div().absolute().size_full().opacity(opacity).child(lines).into_any_element()
    }
}

/// The artist, and after it the album if the scene wants that and it has some room.
fn credits(words: &Words, shown: &Shown, look: &Look, room: f32, window: &Window) -> Vec<(Part, SharedString, Line)> {
    let mut out = Vec::new();
    if !shown.artist.is_empty() {
        out.push((Part::Artist, shown.artist.clone(), fit_line(&shown.artist, look, room, window)));
    }
    if words.album && !shown.album.is_empty() {
        let left = room - out.iter().map(|(.., line)| line.width()).sum::<f32>();
        let text: SharedString = if out.is_empty() { shown.album.clone() } else { format!(" · {}", shown.album).into() };
        let line = fit_line(&text, look, left.max(1.0), window);
        if !line.cut || left > LEAST * look.size {
            out.push((Part::Album, text, line));
        }
    }
    out
}

/// What is left of the words' box beside an open sheet, if that is enough. A centred box gives up
/// as much on its other side.
pub(super) fn beside(at: Rect, centred: bool, sheet: Rect) -> Option<Rect> {
    let apart = |a: f32, a_long: f32, b: f32, b_long: f32| a + a_long + CLEAR <= b || b + b_long + CLEAR <= a;
    if apart(at.x, at.w, sheet.x, sheet.w) || apart(at.y, at.h, sheet.y, sheet.h) {
        return Some(at);
    }
    let less = at.x + at.w - (sheet.x - CLEAR);
    let (x, w) = if centred { (at.x + less, at.w - 2.0 * less) } else { (at.x, at.w - less) };
    (w >= NARROWEST).then_some(Rect { x, w, ..at })
}

/// The words that show, and how they change.
#[derive(Default)]
pub(super) struct Lines {
    now: Option<Rc<Ink>>,
    /// Those that go, and how strong they were.
    old: Option<(Rc<Ink>, f32)>,
    /// Since when they change, and how long each of the two halves takes.
    turn: Option<(Instant, Duration)>,
    /// The song, and whether a sheet is open.
    of: Option<(u64, bool)>,
}

impl Lines {
    /// Another song, or a sheet that opens or closes, has the old words go first. In any other
    /// case, as in a window of another size, the new ones just take their place.
    pub fn change(&mut self, ink: Option<Ink>, of: (u64, bool), swap: Duration, now: Instant) {
        self.settle(now);
        let turns = self.of.replace(of).is_some_and(|old| old != of) && !swap.is_zero();
        let same = match (&self.now, &ink) {
            (Some(a), Some(b)) => a.same(b),
            (a, b) => a.is_none() && b.is_none(),
        };
        if same {
            return;
        }
        let ink = ink.map(Rc::new);
        if turns {
            let [old, new] = self.strengths(now);
            // While others still go, these only take the place of those that were to come.
            if old == 0.0 {
                self.old = self.now.take().filter(|_| new > 0.0).map(|ink| (ink, new));
                // With nothing to go they come at once.
                let since = if self.old.is_none() { now.checked_sub(swap).unwrap_or(now) } else { now };
                self.turn = Some((since, swap));
            }
        }
        self.now = ink;
    }

    fn settle(&mut self, now: Instant) {
        if !self.moving(now) {
            (self.old, self.turn) = (None, None);
        }
    }

    /// Of the words that go and of those that come.
    fn strengths(&self, now: Instant) -> [f32; 2] {
        let Some((since, swap)) = self.turn else { return [0.0, 1.0] };
        let t = now.saturating_duration_since(since).as_secs_f32() / swap.as_secs_f32();
        [self.old.as_ref().map_or(0.0, |(_, from)| from * (1.0 - t).max(0.0)), (t - 1.0).clamp(0.0, 1.0)]
    }

    pub fn moving(&self, now: Instant) -> bool {
        self.turn.is_some_and(|(since, swap)| now < since + swap * 2)
    }

    /// What is to be painted, and how strongly.
    pub fn shown(&self, now: Instant) -> impl Iterator<Item = (&Rc<Ink>, f32)> {
        let [old, new] = self.strengths(now);
        let old = self.old.as_ref().map(|(ink, _)| (ink, old));
        old.into_iter().chain(self.now.as_ref().map(|ink| (ink, new))).filter(|(_, much)| *much > 0.0)
    }

    /// Where those are that show or are coming.
    pub fn at(&self) -> Rect {
        self.now.as_ref().map_or(Rect::default(), |ink| ink.at)
    }
}

#[cfg(test)]
impl Ink {
    pub fn says(&self, part: Part) -> Vec<String> {
        self.pieces.iter().filter(|p| p.part == part).map(|p| p.text.to_string()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_gives_way_to_a_sheet() {
        let at = Rect { x: 40.0, y: 500.0, w: 1000.0, h: 100.0 };
        let sheet = Rect { x: 800.0, y: 300.0, w: 360.0, h: 400.0 };
        let left = beside(at, false, sheet).unwrap();
        assert_eq!((left.x, left.x + left.w), (40.0, 784.0));
        let middle = beside(at, true, sheet).unwrap();
        assert_eq!((middle.x, middle.x + middle.w), (296.0, 784.0));
        assert_eq!(beside(at, false, Rect { y: 616.0, ..sheet }), Some(at), "it only has to be clear");
        assert!(beside(at, false, Rect { y: 615.0, ..sheet }).unwrap().w < at.w);
        assert_eq!(beside(at, true, Rect { x: 600.0, ..sheet }), None);
        assert_eq!(beside(at, false, Rect { x: 0.0, ..sheet }), None);
    }
}
