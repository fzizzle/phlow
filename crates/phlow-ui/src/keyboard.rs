//! The keys as something to look at: the illustrated keyboard and where its
//! keys stand, the shortest way from one record to another, and where the keys
//! go that hold themselves up beside the controls while Alt is down. All of it
//! without a window; `root/keys.rs` and `root/board.rs` draw it.

use crate::header::Rect;
use crate::layout::{Frame, SizeClass};

// ------------------------------------------------------------ the keyboard

/// The three rows of letters of a keyboard.
pub type Letters = [&'static str; 3];

const QWERTY: Letters = ["qwertyuiop", "asdfghjkl", "zxcvbnm"];
const QWERTZ: Letters = ["qwertzuiop", "asdfghjkl", "yxcvbnm"];
const AZERTY: Letters = ["azertyuiop", "qsdfghjklm", "wxcvbn"];

/// The letters where the layout called `name` has them. What is not known has
/// them as most keyboards do.
pub fn letters(name: &str) -> Letters {
    let name = name.to_lowercase();
    let is = |names: &[&str]| names.iter().any(|n| name.contains(n));
    // These say it themselves, whatever language they are for.
    if is(&["qwerty"]) {
        QWERTY
    } else if is(&["azerty"]) || is(&["french", "belgian"]) && !is(&["canad", "switzerland", "bépo", "bepo", "dvorak"]) {
        AZERTY
    } else if is(&["qwertz", "german", "austria", "swiss", "switzerland", "hungarian", "czech", "slovak", "slovenian", "croatian"]) {
        QWERTZ
    } else {
        QWERTY
    }
}

/// How a key is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    /// A picture over its letter.
    Tall,
    /// Everything in one line.
    Flat,
}

/// A key of the keyboard, by the name GPUI has for it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cap {
    pub key: &'static str,
    pub shape: Shape,
    pub rect: Rect,
}

/// Where everything of the keyboard stands, in window coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct Board {
    pub panel: Rect,
    /// Where it says what a key does.
    pub words: Rect,
    pub close: Rect,
    pub caps: Vec<Cap>,
    /// Keys that do nothing here. They only make it look like a keyboard.
    pub blanks: Vec<Rect>,
}

/// From one key to the next: the least that a finger still hits, and the most.
const PITCH: (f32, f32) = (30.0, 62.0);
/// Between two keys.
const GAP: f32 = 5.0;
const PAD: f32 = 12.0;
/// Between the keyboard and the deck.
const OVER_DECK: f32 = 12.0;
/// The first row is lower than the others.
const FIRST_ROW: f32 = 0.8;
/// How many keys wide the letters are, and with the arrows beside them.
const NARROW: f32 = 11.5;
const WIDE: f32 = 14.9;
/// The size of the button that closes it, at most.
const CLOSE: f32 = 40.0;

/// The keyboard over the deck, in place of the songs and the index. `None` where
/// it would be too small to read.
pub fn board(f: &Frame, letters: Letters) -> Option<Board> {
    let bottom = f.player_top - f.apart - OVER_DECK;
    let room = (f.w - 24.0 - 2.0 * PAD, bottom - f.song_top - 2.0 * PAD);
    let rows = FIRST_ROW + 4.0;
    let arrows = f.class == SizeClass::Wide;
    let across = if arrows { WIDE } else { NARROW };
    let u = (room.0 / across).min(room.1 / rows).min(PITCH.1).floor();
    if u < PITCH.0 {
        return None;
    }
    let (w, h) = (u * across + 2.0 * PAD, u * rows + 2.0 * PAD);
    let panel = Rect { x: ((f.w - w) / 2.0).round(), y: (bottom - h).round(), w, h };
    let (left, top) = (panel.x + PAD, panel.y + PAD);
    // A key `at` so many keys from the left, in a row, and so many wide.
    let place = |at: f32, row: usize, wide: f32| {
        let (y, h) = if row == 0 { (0.0, FIRST_ROW) } else { (FIRST_ROW + (row - 1) as f32, 1.0) };
        Rect { x: left + at * u + GAP / 2.0, y: top + y * u + GAP / 2.0, w: wide * u - GAP, h: h * u - GAP }
    };
    let mut caps = Vec::with_capacity(44);
    let mut cap = |key, shape, at, row, wide| caps.push(Cap { key, shape, rect: place(at, row, wide) });
    for (i, key) in ["escape", "1", "2", "3"].into_iter().enumerate() {
        cap(key, Shape::Flat, i as f32 * 1.25, 0, 1.25);
    }
    let mut blanks = Vec::new();
    for ((row, keys), inset) in letters.iter().enumerate().zip([0.0, 0.25, 0.75]) {
        for (i, key) in split(keys).enumerate() {
            cap(key, Shape::Tall, inset + i as f32, row + 1, 1.0);
        }
        let end = inset + keys.len() as f32;
        match row {
            0 => blanks.push(place(end, 1, NARROW - end)),
            1 => cap("enter", Shape::Flat, end, 2, NARROW - end),
            _ => {
                blanks.extend((0..(8.75 - end) as usize).map(|i| place(end + i as f32, 3, 1.0)));
                cap(".", Shape::Tall, 8.75, 3, 1.0);
                cap("/", Shape::Tall, 9.75, 3, 1.0);
            }
        }
    }
    cap("shift", Shape::Flat, 0.0, 4, 2.0);
    if arrows {
        cap("space", Shape::Flat, 2.0, 4, NARROW - 2.0);
        let at = WIDE - 3.0;
        for (key, x, row, wide) in [
            ("home", 0.0, 1, 1.5),
            ("pageup", 1.5, 1, 1.5),
            ("end", 0.0, 2, 1.5),
            ("pagedown", 1.5, 2, 1.5),
            ("up", 1.0, 3, 1.0),
            ("left", 0.0, 4, 1.0),
            ("down", 1.0, 4, 1.0),
            ("right", 2.0, 4, 1.0),
        ] {
            cap(key, Shape::Tall, at + x, row, wide);
        }
    } else {
        cap("space", Shape::Flat, 2.0, 4, NARROW - 4.0);
        cap("left", Shape::Tall, NARROW - 2.0, 4, 1.0);
        cap("right", Shape::Tall, NARROW - 1.0, 4, 1.0);
    }
    let middle = top + FIRST_ROW * u / 2.0;
    let side = CLOSE.min((FIRST_ROW * u).floor());
    let close = Rect { x: panel.x + panel.w - PAD - side, y: middle - side / 2.0, w: side, h: side };
    let from = left + 5.0 * u + 12.0;
    let words = Rect { x: from, y: top, w: (close.x - from - 8.0).max(0.0), h: FIRST_ROW * u };
    Some(Board { panel, words, close, caps, blanks })
}

/// The letters of a row, one by one.
fn split(row: &'static str) -> impl Iterator<Item = &'static str> {
    (0..row.len()).map(move |i| &row[i..=i])
}

// ------------------------------------------------------------ where letters lead

/// The first of `titles` that begins with what was `typed` and then `letter`,
/// as the covers find it. Titles are folded, and `typed` is as it was typed.
pub fn letter_target(titles: &[String], typed: &str, letter: char) -> Option<usize> {
    let mut all = typed.to_owned();
    all.push(letter);
    let needle = phlow_library::fold(&all);
    titles.iter().position(|t| t.starts_with(&needle))
}

/// How many records Page Up and Page Down skip.
const PAGE: usize = 10;
/// The longest way that is worth showing, and how many letters of it.
const LONGEST: usize = 4;
const SPELLED: usize = 3;

/// The fewest keys from the record `from` to the record `to`, as they are
/// written on them. `None` when they are too many to remember.
pub fn way_to(titles: &[String], from: usize, to: usize) -> Option<Vec<String>> {
    if from == to || from.max(to) >= titles.len() {
        return None;
    }
    let steps = |from: usize, to: usize| {
        let arrow = if to > from { "→" } else { "←" };
        std::iter::repeat_n(arrow.to_owned(), to.abs_diff(from))
    };
    let mut ways: Vec<Vec<String>> = Vec::new();
    let mut add = |way: Vec<String>| {
        if way.len() <= LONGEST {
            ways.push(way);
        }
    };
    if from.abs_diff(to) <= SPELLED {
        add(steps(from, to).collect());
    }
    if to == 0 {
        add(vec!["Home".into()]);
    }
    if to + 1 == titles.len() {
        add(vec!["End".into()]);
    }
    let page = if to > from { (from + PAGE).min(titles.len() - 1) } else { from.saturating_sub(PAGE) };
    if page.abs_diff(to) <= SPELLED {
        let name = if to > from { "PgDn" } else { "PgUp" };
        add(std::iter::once(name.to_owned()).chain(steps(page, to)).collect());
    }
    let mut typed = String::new();
    let mut keys = Vec::new();
    for letter in titles[to].chars().take(SPELLED).take_while(char::is_ascii_lowercase) {
        let Some(at) = letter_target(titles, &typed, letter) else { break };
        // Alone these three do something else.
        let shift = typed.is_empty() && matches!(letter, 'm' | 'q' | 'f');
        let cap = letter.to_ascii_uppercase();
        keys.push(if shift { format!("Shift {cap}") } else { cap.to_string() });
        typed.push(letter);
        if at.abs_diff(to) <= SPELLED {
            add(keys.iter().cloned().chain(steps(at, to)).collect());
        }
    }
    // Of ways that are as long, the first is the plainest.
    ways.into_iter().min_by_key(Vec::len)
}

// ------------------------------------------------------------ keys on controls

/// Where a key goes beside what it is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// Over its upper edge.
    Above,
    /// Over its lower edge.
    Below,
    /// In its middle.
    Middle,
}

/// Height of a key beside a control, and the space between two.
pub const TAG_HEIGHT: f32 = 22.0;
const TAG_GAP: f32 = 4.0;
/// How far a key lies over its control. Its icon stays free.
const OVERLAP: f32 = 7.0;
/// What stays free at the edges of the window.
const EDGE: f32 = 6.0;

/// Where keys of these widths go beside their controls, the important ones
/// first. A key that would lie over another moves aside, then further off, and
/// goes if there is no room at all: half a key says nothing.
pub fn place_tags(tags: &[(Rect, Side, f32)], window: (f32, f32)) -> Vec<Option<Rect>> {
    let mut placed: Vec<Rect> = Vec::with_capacity(tags.len());
    let place = |&(at, side, w): &(Rect, Side, f32)| {
        let h = TAG_HEIGHT;
        let (y, off) = match side {
            Side::Above => (at.y - h + OVERLAP, -1.0),
            Side::Below => (at.y + at.h - OVERLAP, 1.0),
            Side::Middle => (at.y + (at.h - h) / 2.0, 1.0),
        };
        let x = at.x + (at.w - w) / 2.0;
        let aside = (w / 2.0).max(12.0);
        let tries = [(0.0, 0.0), (-0.5, 0.0), (0.5, 0.0), (-1.0, 0.0), (1.0, 0.0), (0.0, 1.0), (-1.0, 1.0), (1.0, 1.0)];
        let spot = tries.into_iter().find_map(|(dx, tier)| {
            let r = Rect {
                x: (x + dx * aside).clamp(EDGE, (window.0 - w - EDGE).max(EDGE)),
                y: (y + off * tier * (h + TAG_GAP)).clamp(EDGE, (window.1 - h - EDGE).max(EDGE)),
                w,
                h,
            };
            placed.iter().all(|p| clear(p, &r)).then_some(r)
        });
        placed.extend(spot);
        spot
    };
    tags.iter().map(place).collect()
}

fn clear(a: &Rect, b: &Rect) -> bool {
    a.x + a.w + TAG_GAP <= b.x || b.x + b.w + TAG_GAP <= a.x || a.y + a.h + TAG_GAP <= b.y || b.y + b.h + TAG_GAP <= a.y
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::frame;

    fn apart(a: &Rect, b: &Rect) -> bool {
        a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y
    }

    #[test]
    fn the_keyboard_fits_between_the_caption_and_the_deck() {
        for (w, h) in [
            (2560.0, 1440.0), (1920.0, 1080.0), (1440.0, 900.0), (1280.0, 720.0),
            (1280.0, 560.0), (900.0, 760.0), (700.0, 800.0), (420.0, 880.0),
        ] {
            for name in ["English (US)", "French", "German"] {
                let f = frame(w, h);
                let b = board(&f, letters(name)).unwrap_or_else(|| panic!("{w}x{h}"));
                assert!(b.panel.y >= f.song_top && b.panel.y + b.panel.h < f.player_top, "{w}x{h}");
                assert!(b.panel.x >= 12.0 && b.panel.x + b.panel.w <= w - 12.0 && b.words.w > 0.0, "{w}x{h}");
                let mut all: Vec<Rect> = b.caps.iter().map(|c| c.rect).chain(b.blanks.iter().copied()).collect();
                all.extend([b.words, b.close]);
                for (i, a) in all.iter().enumerate() {
                    assert!(a.x >= b.panel.x && a.x + a.w <= b.panel.x + b.panel.w, "{w}x{h}: {a:?}");
                    assert!(a.y >= b.panel.y && a.y + a.h <= b.panel.y + b.panel.h, "{w}x{h}: {a:?}");
                    assert!(all[..i].iter().all(|o| apart(a, o)), "{w}x{h}: {a:?}");
                }
                for c in 'a'..='z' {
                    assert_eq!(b.caps.iter().filter(|k| k.key == c.to_string()).count(), 1, "{name}: {c}");
                }
            }
        }
        for (w, h) in [(480.0, 440.0), (360.0, 640.0), (1280.0, 520.0)] {
            assert_eq!(board(&frame(w, h), QWERTY), None, "{w}x{h}");
        }
    }

    #[test]
    fn the_letters_stand_as_on_the_keyboard() {
        for (name, first) in [
            ("English (US)", QWERTY),
            ("unknown", QWERTY),
            ("French (AZERTY)", AZERTY),
            ("French", AZERTY),
            ("Belgian", AZERTY),
            ("French (Canada)", QWERTY),
            ("French (Switzerland)", QWERTZ),
            ("German (Austria)", QWERTZ),
            ("Czech (QWERTY)", QWERTY),
        ] {
            assert_eq!(letters(name), first, "{name}");
        }
    }

    #[test]
    fn the_shortest_way_goes_by_letters_pages_or_steps() {
        let titles: Vec<String> =
            ["abbey road", "aja", "blue", "blue lines", "currents", "dummy", "ed", "fragile", "frank", "freak", "gold", "hats", "in rainbows", "june"]
                .map(String::from)
                .into();
        let way = |from, to| way_to(&titles, from, to).map(|w| w.join(" ")).unwrap_or_default();
        assert_eq!(way(3, 4), "→");
        assert_eq!(way(5, 3), "← ←", "as long as by letters");
        assert_eq!(way(3, 0), "Home");
        assert_eq!(way(2, 13), "End");
        assert_eq!(way(1, 11), "PgDn");
        assert_eq!(way(0, 5), "D");
        assert_eq!(way(0, 6), "E");
        assert_eq!(way(0, 7), "Shift F", "alone it opens the listening view");
        assert_eq!(way(0, 9), "PgDn ←");
        assert_eq!(way(13, 1), "A →");
        assert_eq!((way(4, 4), way(0, 99)), (String::new(), String::new()));
    }

    #[test]
    fn keys_beside_controls_never_lie_over_each_other() {
        let at = |x: f32| Rect { x, y: 900.0, w: 40.0, h: 40.0 };
        let tags = [(at(100.0), Side::Above, 48.0), (at(56.0), Side::Above, 56.0), (at(144.0), Side::Above, 56.0), (at(188.0), Side::Above, 20.0)];
        let spots = place_tags(&tags, (400.0, 1000.0));
        let there: Vec<Rect> = spots.iter().flatten().copied().collect();
        assert_eq!(there.len(), 4, "{spots:?}");
        for (i, a) in there.iter().enumerate() {
            assert!(there[..i].iter().all(|b| clear(a, b)), "{spots:?}");
        }
        // The same place over and over: what has no room is not there.
        let spots = place_tags(&[(at(100.0), Side::Below, 40.0); 12], (400.0, 1000.0));
        assert!(spots[0].is_some() && spots.iter().any(Option::is_none));
        // And none leaves the window.
        let corner = Rect { x: 0.0, y: 0.0, w: 10.0, h: 10.0 };
        let spot = place_tags(&[(corner, Side::Above, 60.0)], (400.0, 1000.0))[0].unwrap();
        assert_eq!((spot.x, spot.y), (EDGE, EDGE));
    }
}
