//! One line of text: shaped by the system, tracked like the design, and cut at
//! a letter when it is too long.
//!
//! GPUI 0.3 has no letter spacing. The font's own shaping is kept (joining,
//! marks, fallback fonts, writing direction) and only the finished glyphs are
//! moved, so what is measured is exactly what is painted.

use std::ops::Range;
use std::sync::Arc;

use gpui::{
    App, Bounds, BoxShadow, Corners, DecorationRun, Font, FontWeight, Hsla, LineLayout, Pixels, Point, ShapedGlyphs, ShapedRun, SharedString, TextAlign,
    TextRun, Window, font, point, px,
};
use phlow_theme::Theme;
use unicode_segmentation::UnicodeSegmentation;

use crate::cost;
use crate::tooltip::even_digits;

/// Letter spacing of the album title, in ems.
pub const TITLE_TRACKING: f32 = -0.032;
/// Letter spacing of the artist line, in ems.
pub const ARTIST_TRACKING: f32 = -0.005;
/// Letter spacing of the song in the deck, in ems.
pub const SONG_TRACKING: f32 = -0.015;
/// Letter spacing of an artist's name in the directory, in ems.
pub const NAME_TRACKING: f32 = -0.035;
/// Letter spacing of everything else, in ems.
pub const BODY_TRACKING: f32 = -0.02;

/// The album title's `0 2px 12px #07092144`, for a box instead of letters: the
/// blur as a sigma, and the alpha times the share of the box that ink covers.
const TITLE_SHADE: BoxShadow = BoxShadow {
    color: Hsla { h: 0.654, s: 0.65, l: 0.078, a: 0.115 },
    offset: Point { x: px(0.0), y: px(2.0) },
    blur_radius: px(6.0),
    spread_radius: px(0.0),
    inset: false,
};

/// Weight of the letters in the index.
pub const LETTER_WEIGHT: f32 = 600.0;
/// Weight of the part of a name that a search looked for.
pub const MARK_WEIGHT: f32 = 650.0;

/// Weight of a word that stands for what is not there.
pub const PLAIN_WEIGHT: f32 = 400.0;

/// The least that is left of a name in [`fit_name`], with the ellipsis.
const LEAST_NAME: usize = 4;

/// How a line of text looks.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub family: SharedString,
    pub weight: f32,
    pub size: f32,
    /// Line height in logical pixels.
    pub line: f32,
    /// Letter spacing in ems.
    pub tracking: f32,
}

/// A shaped line, ready to paint anywhere in any colour.
#[derive(Clone, Debug)]
pub struct Line {
    layout: Arc<LineLayout>,
    height: f32,
    /// Whether the text was cut and ends in an ellipsis.
    pub cut: bool,
    /// What is left of it then.
    left: Option<Arc<str>>,
}

impl Line {
    pub fn width(&self) -> f32 {
        self.layout.width.into()
    }

    /// What can be read of `text`, which the line was set from.
    pub fn says<'a>(&'a self, text: &'a str) -> &'a str {
        self.left.as_deref().unwrap_or(text)
    }

    /// Where the letters of `range` stand, from the left edge of the line. `None`
    /// where they were cut off.
    pub fn stretch(&self, range: &Range<usize>) -> Option<(f32, f32)> {
        let end = self.left.as_ref().map_or(self.layout.len, |left| left.len() - '…'.len_utf8()).min(range.end);
        let at = |i: usize| f32::from(self.layout.x_for_index(i));
        (range.start < end).then(|| (at(range.start), at(end)))
    }

    /// Height of the line box.
    pub fn height(&self) -> f32 {
        self.height
    }

    /// From the top of the line box to the line that its letters stand on.
    pub fn baseline(&self) -> f32 {
        tight(&self.layout, self.height).0 + f32::from(self.layout.ascent)
    }

    /// Paints a soft shade where the line's capitals will stand. GPUI cannot
    /// blur text. This box is within .02 alpha of the blurred letters.
    pub fn paint_shade(&self, origin: Point<Pixels>, window: &mut Window) {
        let (size, rise) = (f32::from(self.layout.font_size), f32::from(self.layout.ascent));
        let above = (self.height - rise - f32::from(self.layout.descent)) / 2.0;
        let capital = size * 0.73;
        let bounds = Bounds {
            origin: point(origin.x, origin.y + px(above + rise - capital)),
            size: gpui::size(self.layout.width, px(capital)),
        };
        window.paint_drop_shadows(bounds, Corners::default(), &[TITLE_SHADE]);
    }

    /// Paints the line with its left edge and the top of its line box at `origin`.
    pub fn paint(&self, origin: Point<Pixels>, color: Hsla, window: &mut Window, cx: &mut App) {
        let run = DecorationRun {
            len: self.layout.len as u32,
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let (down, height) = tight(&self.layout, self.height);
        let origin = point(origin.x, origin.y + px(down));
        let _ = cost::text(|| self.layout.paint(origin, px(height), TextAlign::Left, None, &[run], window, cx));
    }
}

/// How far under the top of a line box of `height` the letters of `line` begin,
/// and how high they are. GPUI skips a letter when a box of the font's height
/// from the top of the line misses the mask, so a line painted in parts must
/// not begin above its letters, or their feet are missing.
pub fn tight(line: &LineLayout, height: f32) -> (f32, f32) {
    let letters = f32::from(line.ascent) + f32::from(line.descent);
    ((height - letters) / 2.0, letters)
}

/// Whether letters of the script `c` belongs to are drawn joined, so moving
/// them apart or together would break the line.
fn joined(c: char) -> bool {
    matches!(c as u32,
        0x0600..=0x08FF      // Arabic, Syriac, Thaana, N'Ko, Mandaic
        | 0x0900..=0x0A7F    // Devanagari, Bengali, Gurmukhi
        | 0x1800..=0x18AF    // Mongolian
        | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF)
}

/// Whether `a` is a T, whose bar is at the height of what stands on the stem of `b`.
fn under_a_bar(a: char, b: char) -> bool {
    let bar = matches!(a, 'T' | 'Ţ' | 'Ť' | 'Ŧ' | 'Ț' | 'Ṫ' | 'Ṭ' | 'Ṯ' | 'Ṱ' | 'Τ' | 'Т');
    let dotted = matches!(b, 'i' | 'j' | 'ì'..='ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ĵ' | 'ǐ' | 'ǰ' | 'ȉ' | 'ȋ' | 'ḭ' | 'ḯ' | 'ỉ' | 'ị'
        | 'ί' | 'ϊ' | 'ΐ' | 'і' | 'ї' | 'ј');
    bar && dotted
}

/// `line` with `by` pixels more between its letters. Marks stay on their
/// letter and joined scripts stay joined. With less space, a T and an i keep
/// what they have, or the dot would touch the bar. Letters are counted from the left as
/// they stand: a line set from the right is shaped from its other end.
pub fn tracked(line: &LineLayout, text: &str, by: f32) -> LineLayout {
    let at = |index: usize| text.get(index..).and_then(|t| t.chars().next());
    let is_joined = |index: usize| at(index).is_some_and(joined);
    let touch = |a: usize, b: usize| by < 0.0 && at(a).zip(at(b)).is_some_and(|(a, b)| under_a_bar(a, b));
    // Each letter's place in the text and its leftmost glyph, then its shift.
    let mut letters: Vec<(usize, f32)> = Vec::with_capacity(line.len);
    let mut of_glyph = Vec::with_capacity(line.len);
    for glyph in line.runs.iter().flat_map(|r| r.glyphs.iter()) {
        let x = f32::from(glyph.position.x);
        match letters.last_mut() {
            Some((index, left)) if *index == glyph.index => *left = left.min(x),
            _ => letters.push((glyph.index, x)),
        }
        of_glyph.push(letters.len() - 1);
    }
    let mut order: Vec<usize> = (0..letters.len()).collect();
    order.sort_by(|a, b| letters[*a].1.total_cmp(&letters[*b].1));
    let mut shifts = vec![0.0; letters.len()];
    let mut shift = 0.0;
    for pair in order.windows(2) {
        let (a, b) = (letters[pair[0]].0, letters[pair[1]].0);
        if !is_joined(a) && !is_joined(b) && !touch(a, b) {
            shift += by;
        }
        shifts[pair[1]] = shift;
    }
    let mut at = of_glyph.into_iter();
    let runs = line.runs.iter().map(|run| {
        let mut glyphs = ShapedGlyphs::with_capacity(run.glyphs.len());
        for (glyph, letter) in run.glyphs.iter().zip(at.by_ref()) {
            let mut glyph = glyph.clone();
            glyph.position = point(glyph.position.x + px(shifts[letter]), glyph.position.y);
            glyphs.push(glyph);
        }
        ShapedRun { font_id: run.font_id, glyphs }
    });
    LineLayout {
        font_size: line.font_size,
        width: line.width + px(shift),
        ascent: line.ascent,
        descent: line.descent,
        runs: runs.collect(),
        len: line.len,
    }
}

/// `text` cut after a whole letter so that it fits `room` with an ellipsis, or
/// `None` when it fits as it is.
pub fn cut_line(text: &str, room: f32, mut measure: impl FnMut(&str) -> f32) -> Option<String> {
    if measure(text) <= room {
        return None;
    }
    let ends: Vec<usize> = text.grapheme_indices(true).map(|(i, _)| i).collect();
    let cut = |end: usize| format!("{}…", text[..end].trim_end());
    // The longest start that fits: `ends[fits]` does, `ends[over]` does not.
    let (mut fits, mut over) = (0, ends.len());
    while over - fits > 1 {
        let mid = (fits + over) / 2;
        if measure(&cut(ends[mid])) <= room { fits = mid } else { over = mid }
    }
    Some(cut(ends.get(fits).copied().unwrap_or(0)))
}

/// The weight CSS would pick for `weight` from a family that comes in steps of
/// a hundred, as Inter's static files do. GPUI takes the nearest, so 450 would
/// turn out lighter than the design and 630 too.
pub fn stepped_weight(weight: f32) -> f32 {
    let step = weight / 100.0;
    let step = if weight < 400.0 { step.floor() } else { step.ceil() };
    (step * 100.0).clamp(100.0, 900.0)
}

fn face(family: SharedString, weight: f32) -> Font {
    let mut face = font(family);
    face.weight = FontWeight(stepped_weight(weight));
    face
}

/// The faces `theme` sets lines in. The system sorts its fonts for each the
/// first time a line needs it, which takes 10 ms, so they are warmed off the
/// UI thread while the window opens.
pub fn faces(theme: &Theme) -> Vec<Font> {
    let (display, body) = (&theme.fonts.display, &theme.fonts.body);
    let mut out: Vec<Font> = Vec::new();
    for set in [&theme.type_scale.wide, &theme.type_scale.compact] {
        for (family, weight) in [
            (display, set.album_title.weight as f32),
            (body, set.artist_line.weight as f32),
            (body, set.row.weight as f32),
            (body, LETTER_WEIGHT),
            (display, set.artist_entry.weight as f32),
            (display, set.player_title.weight as f32),
            (body, set.player_subtitle.weight as f32),
            (display, set.listening_song.weight as f32),
            (body, set.listening_album.weight as f32),
            (body, set.search.weight as f32),
            (body, set.hit.weight as f32),
            (body, set.hit_album.weight as f32),
            (body, MARK_WEIGHT),
            (body, PLAIN_WEIGHT),
        ] {
            let face = face(family.clone().into(), weight);
            if !out.contains(&face) {
                out.push(face);
            }
        }
        // The figures of the Songs table.
        let figures = Font { features: even_digits(), ..face(body.clone().into(), set.artist_line.weight as f32) };
        if !out.contains(&figures) {
            out.push(figures);
        }
    }
    out
}

/// `line` standing on the baseline of the face it is set in, whatever letters
/// it borrows from taller fonts. Some systems count a descent below zero.
pub fn level(line: LineLayout, ascent: Pixels, descent: Pixels) -> LineLayout {
    LineLayout { ascent, descent: descent.abs(), ..line }
}

/// Shapes `text` as it will be painted. It must not contain a line break.
pub(crate) fn shape(text: &str, look: &Look, window: &Window) -> LineLayout {
    shape_in(text, face(look.family.clone(), look.weight), look, window)
}

fn shape_in(text: &str, face: Font, look: &Look, window: &Window) -> LineLayout {
    shape_runs(text, &[(text.len(), face)], look, window)
}

/// Shapes `text` in the faces of `runs`, whose lengths add up to its own. The
/// first one says where the line stands.
fn shape_runs(text: &str, runs: &[(usize, Font)], look: &Look, window: &Window) -> LineLayout {
    let system = window.text_system();
    let (id, size) = (system.resolve_font(&runs[0].1), px(look.size));
    if text.is_empty() {
        // Nothing to shape, and the system would look through its fonts for it,
        // which takes 6 ms the first time.
        let (ascent, descent) = (system.ascent(id, size), system.descent(id, size).abs());
        return LineLayout { font_size: size, ascent, descent, ..LineLayout::default() };
    }
    let runs: Vec<TextRun> = runs
        .iter()
        .map(|(len, face)| TextRun {
            len: *len,
            font: face.clone(),
            color: gpui::white(),
            background_color: None,
            underline: None,
            strikethrough: None,
        })
        .collect();
    let line = cost::text(|| system.shape_line(text.to_owned().into(), size, &runs, None));
    let line = tracked(&line, text, look.tracking * look.size);
    level(line, system.ascent(id, size), system.descent(id, size))
}

/// Shapes `text` in full, however long it is.
pub fn full_line(text: &str, look: &Look, window: &Window) -> Line {
    Line { layout: Arc::new(shape(text, look, window)), height: look.line, cut: false, left: None }
}

/// Shapes `text` to fit `room`, cutting it with an ellipsis if it must.
pub fn fit_line(text: &str, look: &Look, room: f32, window: &Window) -> Line {
    let line = full_line(text, look, window);
    if line.width() <= room {
        return line;
    }
    let cut = cut_line(text, room, |t| shape(t, look, window).width.into());
    let line = full_line(cut.as_deref().unwrap_or(text), look, window);
    Line { cut: true, left: cut.map(Arc::from), ..line }
}

/// `text` on two lines that both fit `room`, broken at a space: the last one whose first line
/// fits leaves the least for the second, and `even` takes the two that are most alike in width.
pub fn two_lines(text: &str, look: &Look, room: f32, even: bool, window: &Window) -> Option<[Line; 2]> {
    let fits = |text: &str| Some(full_line(text, look, window)).filter(|l| l.width() <= room);
    let mut pairs = text.match_indices(' ').rev().filter_map(|(i, _)| Some([fits(&text[..i])?, fits(&text[i + 1..])?]));
    if !even {
        return pairs.next();
    }
    let apart = |[a, b]: &[Line; 2]| (a.width() - b.width()).abs();
    pairs.min_by(|a, b| apart(a).total_cmp(&apart(b)))
}

/// Shapes `head`, `name` and `tail` as one line that fits `room`. Only the name is
/// cut, and `None` when nothing worth reading would be left of it.
pub fn fit_name(head: &str, name: &str, tail: &str, look: &Look, room: f32, window: &Window) -> Option<Line> {
    let whole = |name: &str| format!("{head}{name}{tail}");
    let line = full_line(&whole(name), look, window);
    if line.width() <= room {
        return Some(line);
    }
    let cut = cut_line(name, room, |t| shape(&whole(t), look, window).width.into())?;
    if cut.graphemes(true).count() < LEAST_NAME {
        return None;
    }
    let line = full_line(&whole(&cut), look, window);
    (line.width() <= room).then_some(Line { cut: true, ..line })
}

/// The stretches of `text` inside and outside of `mark`, which is a range of the
/// whole text while this may be a start of it with an ellipsis: their lengths,
/// and whether each is marked. Empty ones are left out.
pub fn mark_runs(text: &str, mark: Option<Range<usize>>) -> Vec<(usize, bool)> {
    let whole = |at: usize| (at..text.len()).find(|i| text.is_char_boundary(*i)).unwrap_or(text.len());
    let (from, to) = mark.map_or((text.len(), text.len()), |m| (whole(m.start), whole(m.end)));
    let runs = [(from, false), (to - from, true), (text.len() - to, false)];
    runs.into_iter().filter(|(len, _)| *len > 0).collect()
}

/// Shapes `text` to fit `room` like [`fit_line`], with what is in `mark` in
/// `weight` instead of the weight of `look`.
pub fn fit_marked(text: &str, mark: Option<Range<usize>>, weight: f32, look: &Look, room: f32, window: &Window) -> Line {
    let faces = [look.weight, weight].map(|w| face(look.family.clone(), w));
    let set = |text: &str| {
        let mut runs = mark_runs(text, mark.clone());
        if runs.is_empty() {
            runs.push((0, false));
        }
        let runs: Vec<(usize, Font)> = runs.into_iter().map(|(len, marked)| (len, faces[usize::from(marked)].clone())).collect();
        shape_runs(text, &runs, look, window)
    };
    let cut = cut_line(text, room, |t| set(t).width.into());
    let layout = Arc::new(set(cut.as_deref().unwrap_or(text)));
    Line { layout, height: look.line, cut: cut.is_some(), left: cut.map(Arc::from) }
}

/// Shapes `text` to fit `room` like [`fit_marked`], with all of `marks` in
/// `weight`. They are in order and do not overlap.
pub fn fit_marks(text: &str, marks: &[Range<usize>], weight: f32, look: &Look, room: f32, window: &Window) -> Line {
    let faces = [look.weight, weight].map(|w| face(look.family.clone(), w));
    let set = |shown: &str| {
        let mut runs: Vec<(usize, Font)> = Vec::with_capacity(2 * marks.len() + 1);
        let mut at = 0;
        let whole = |to: usize| (to..shown.len()).find(|i| shown.is_char_boundary(*i)).unwrap_or(shown.len());
        for mark in marks {
            for (to, face) in [(whole(mark.start), &faces[0]), (whole(mark.end), &faces[1])] {
                if to > at {
                    runs.push((to - at, face.clone()));
                    at = to;
                }
            }
        }
        if at < shown.len() || runs.is_empty() {
            runs.push((shown.len() - at, faces[0].clone()));
        }
        shape_runs(shown, &runs, look, window)
    };
    let cut = cut_line(text, room, |t| set(t).width.into());
    let layout = Arc::new(set(cut.as_deref().unwrap_or(text)));
    Line { layout, height: look.line, cut: cut.is_some(), left: cut.map(Arc::from) }
}

/// Shapes the digits of `text` all equally wide, so that they stand under each
/// other in a column. They are cut like any other line if they must be.
pub fn fit_figures(text: &str, look: &Look, room: f32, window: &Window) -> Line {
    let layout = shape_in(text, even(look), look, window);
    if f32::from(layout.width) <= room {
        return Line { layout: Arc::new(layout), height: look.line, cut: false, left: None };
    }
    fit_line(text, look, room, window)
}

/// The face of `look` with digits of one width.
fn even(look: &Look) -> Font {
    Font { features: even_digits(), ..face(look.family.clone(), look.weight) }
}
