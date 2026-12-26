//! Where each grapheme of a shaped line stands, also in text that runs from the
//! right. GPUI's own lookups expect a line that runs from the left.

use std::ops::Range;

use gpui::LineLayout;
use unicode_segmentation::UnicodeSegmentation;

/// Whether `c` is written from the right, or `None` if it goes with its
/// neighbours. Digits run from the left in every script.
fn from_the_right(c: char) -> Option<bool> {
    match c as u32 {
        0x0660..=0x0669 | 0x06F0..=0x06F9 => Some(false),
        0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFE | 0x10800..=0x10FFF | 0x1E800..=0x1EFFF => Some(true),
        _ => c.is_alphanumeric().then_some(false),
    }
}

/// Whether the line as a whole runs from the right: its first letter decides.
pub(super) fn runs_from_the_right(text: &str) -> bool {
    text.chars().filter(|c| c.is_alphabetic()).find_map(from_the_right).unwrap_or(false)
}

/// The place of one grapheme in the shaped line.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Cell {
    pub(super) range: Range<usize>,
    left: f32,
    right: f32,
    /// Read from the right.
    rtl: bool,
}

impl Cell {
    fn start_x(&self) -> f32 {
        if self.rtl { self.right } else { self.left }
    }

    fn end_x(&self) -> f32 {
        if self.rtl { self.left } else { self.right }
    }
}

/// The graphemes of `text` in reading order, each with its place in `line`.
pub(super) fn cells(line: &LineLayout, text: &str) -> Vec<Cell> {
    let mut cells: Vec<Cell> =
        text.grapheme_indices(true).map(|(i, g)| Cell { range: i..i + g.len(), left: 0.0, right: 0.0, rtl: false }).collect();
    if cells.is_empty() {
        return cells;
    }
    let mut lefts: Vec<Option<f32>> = vec![None; cells.len()];
    for glyph in line.runs.iter().flat_map(|r| r.glyphs.iter()) {
        let (i, x) = (cells.partition_point(|c| c.range.end <= glyph.index).min(cells.len() - 1), f32::from(glyph.position.x));
        lefts[i] = Some(lefts[i].map_or(x, |left| left.min(x)));
    }

    // A sign between letters of one direction goes with them. Between the two
    // directions it goes with the line. A number runs from the left, but for the
    // signs around it counts as the letters before it.
    let base = runs_from_the_right(text);
    let number = |i: usize| cells.get(i).is_some_and(|c| text[c.range.clone()].starts_with(char::is_numeric));
    let mut letters = base;
    // How each runs, and how it counts for the signs around it.
    let own: Vec<Option<(bool, bool)>> = (0..cells.len())
        .map(|i| {
            let grapheme = &text[cells[i].range.clone()];
            let inside = matches!(grapheme, "." | "," | ":" | "/" | "+" | "-") && i > 0 && number(i - 1) && number(i + 1);
            if inside || number(i) {
                return Some((false, letters));
            }
            letters = grapheme.chars().find_map(from_the_right)?;
            Some((letters, letters))
        })
        .collect();
    let mut before = base;
    let mut after: Vec<bool> = vec![base; cells.len()];
    let mut next = base;
    for i in (0..cells.len()).rev() {
        next = own[i].map_or(next, |o| o.1);
        after[i] = next;
    }
    for (i, cell) in cells.iter_mut().enumerate() {
        before = own[i].map_or(before, |o| o.1);
        cell.rtl = own[i].map_or(if before == after[i] { before } else { base }, |o| o.0);
    }

    // What is drawn reaches to the next thing drawn on its right.
    let mut drawn: Vec<(usize, f32)> = lefts.iter().enumerate().filter_map(|(i, x)| x.map(|x| (i, x))).collect();
    drawn.sort_by(|a, b| a.1.total_cmp(&b.1));
    for (n, &(i, left)) in drawn.iter().enumerate() {
        cells[i].left = left;
        cells[i].right = drawn.get(n + 1).map_or(f32::from(line.width), |d| d.1).max(left);
    }
    // Letters drawn as one with those before them (a ligature) share its width.
    let mut first = 0;
    while first < cells.len() {
        let end = (first + 1..cells.len()).find(|i| lefts[*i].is_some()).unwrap_or(cells.len());
        let (left, right, rtl) = (cells[first].left, cells[first].right, cells[first].rtl);
        let share = (right - left) / (end - first) as f32;
        for (n, cell) in cells[first..end].iter_mut().enumerate() {
            let x = if rtl { right - share * (n + 1) as f32 } else { left + share * n as f32 };
            (cell.left, cell.right, cell.rtl) = (x, x + share, rtl);
        }
        first = end;
    }
    cells
}

/// Where the caret stands before the grapheme at `at`, or after the last one.
pub(super) fn caret_x(cells: &[Cell], at: usize) -> f32 {
    match cells.iter().find(|c| c.range.end > at) {
        Some(cell) => cell.start_x(),
        None => cells.last().map_or(0.0, Cell::end_x),
    }
}

/// The stretches of the line that show `range`, from left to right. There can
/// be several where the writing changes direction.
pub(super) fn stretches(cells: &[Cell], range: &Range<usize>) -> Vec<(f32, f32)> {
    let mut found: Vec<(f32, f32)> =
        cells.iter().filter(|c| c.range.start < range.end && range.start < c.range.end).map(|c| (c.left, c.right)).collect();
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<(f32, f32)> = Vec::new();
    for (left, right) in found {
        match out.last_mut() {
            Some(last) if left - last.1 < 0.5 => last.1 = last.1.max(right),
            _ => out.push((left, right)),
        }
    }
    out
}

/// The grapheme at `x`, or the outermost one on that side.
pub(super) fn cell_at(cells: &[Cell], x: f32) -> Option<&Cell> {
    let far = |c: &Cell| (c.left - x).max(x - c.right).max(0.0);
    cells.iter().filter(|c| c.right > c.left).min_by(|a, b| far(a).total_cmp(&far(b)))
}

/// The caret position nearest to `x`.
pub(super) fn index_at(cells: &[Cell], x: f32) -> usize {
    cell_at(cells, x).map_or(0, |c| {
        let on_the_left = x < (c.left + c.right) / 2.0;
        if on_the_left != c.rtl { c.range.start } else { c.range.end }
    })
}

#[cfg(test)]
mod tests {
    use gpui::{FontId, GlyphId, ShapedGlyph, ShapedGlyphs, ShapedRun, point, px};

    use super::*;

    /// Glyphs of 10 px each for the clusters at `at`, from the left.
    fn line(at: &[usize]) -> LineLayout {
        let glyphs = at.iter().enumerate().map(|(i, &index)| ShapedGlyph {
            id: GlyphId(1),
            position: point(px(i as f32 * 10.0), px(0.0)),
            index,
            is_emoji: false,
        });
        LineLayout {
            width: px(at.len() as f32 * 10.0),
            runs: vec![ShapedRun { font_id: FontId(0), glyphs: ShapedGlyphs::from_vec(glyphs.collect()) }],
            ..LineLayout::default()
        }
    }

    fn carets(cells: &[Cell]) -> Vec<f32> {
        cells.iter().map(|c| c.range.start).chain(cells.last().map(|c| c.range.end)).map(|i| caret_x(cells, i)).collect()
    }

    #[test]
    fn a_hebrew_caret_starts_at_the_right() {
        let cells = cells(&line(&[6, 4, 2, 0]), "שלום");
        assert_eq!(carets(&cells), [40.0, 30.0, 20.0, 10.0, 0.0]);
        assert_eq!((index_at(&cells, 39.0), index_at(&cells, 31.0)), (0, 2));
        assert_eq!((index_at(&cells, -5.0), index_at(&cells, 99.0)), (8, 0));
        assert_eq!(stretches(&cells, &(0..4)), [(20.0, 40.0)]);
    }

    /// The word "שלום" stands reversed inside a line that runs from the left.
    #[test]
    fn a_selection_across_directions_falls_apart() {
        let text = "ab שלום c";
        let cells = cells(&line(&[0, 1, 2, 9, 7, 5, 3, 11, 12]), text);
        assert_eq!(cells.iter().map(|c| c.rtl).collect::<Vec<_>>(), [false, false, false, true, true, true, true, false, false]);
        assert_eq!(stretches(&cells, &(1..5)), [(10.0, 30.0), (60.0, 70.0)]);
        assert_eq!(caret_x(&cells, text.len()), 90.0);
    }

    /// A number after Hebrew stands to the left of it, with the space between.
    #[test]
    fn a_number_keeps_the_space_before_it_in_the_hebrew() {
        let cells = cells(&line(&[0, 1, 2, 3, 13, 14, 12, 10, 8, 6, 4]), "abc שלום 12");
        assert_eq!(carets(&cells), [0.0, 10.0, 20.0, 30.0, 110.0, 100.0, 90.0, 80.0, 70.0, 40.0, 50.0, 60.0]);
        assert_eq!((index_at(&cells, 69.0), index_at(&cells, 61.0)), (12, 13));
    }

    #[test]
    fn a_sign_inside_a_number_belongs_to_it() {
        let cells = cells(&line(&[9, 10, 11, 8, 6, 4, 2, 0]), "שלום 1.5");
        assert_eq!(carets(&cells), [80.0, 70.0, 60.0, 50.0, 40.0, 0.0, 10.0, 20.0, 30.0]);
    }

    #[test]
    fn letters_of_a_ligature_share_its_width() {
        let left = cells(&line(&[0, 3]), "ffix");
        assert_eq!(carets(&left).iter().map(|x| x.round()).collect::<Vec<_>>(), [0.0, 3.0, 7.0, 10.0, 20.0]);
        // Lam and alef, then mim.
        let right = cells(&line(&[4, 0]), "لام");
        assert_eq!(carets(&right), [20.0, 15.0, 10.0, 0.0]);
    }

    #[test]
    fn marks_and_undrawn_letters_have_a_place() {
        assert_eq!(carets(&cells(&line(&[0, 1, 3]), "e\u{301}x")), [0.0, 20.0, 30.0]);
        assert_eq!(carets(&cells(&line(&[]), "ab")), [0.0, 0.0, 0.0]);
        assert_eq!((caret_x(&[], 0), index_at(&[], 5.0)), (0.0, 0));
    }
}
