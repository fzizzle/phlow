//! The text of the field and its editing, by grapheme and word. Offsets are
//! UTF-8 bytes, and UTF-16 units where they come from the platform.

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

/// How many graphemes the field holds. The rest of a longer text is dropped.
const MOST: usize = 1000;

/// `text` on one line: each line break or tab as a space, and no other control
/// characters.
fn single_line(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' if chars.peek() == Some(&'\n') => {}
            '\n' | '\r' | '\t' | '\u{b}' | '\u{c}' | '\u{85}' | '\u{2028}' | '\u{2029}' => out.push(' '),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// As much of `text` as fits beside `taken` graphemes.
fn cut(text: &str, taken: usize) -> &str {
    let room = MOST.saturating_sub(taken);
    &text[..text.grapheme_indices(true).nth(room).map_or(text.len(), |(i, _)| i)]
}

/// The last grapheme boundary before `at`.
fn grapheme_before(text: &str, at: usize) -> usize {
    text.grapheme_indices(true).map(|(i, _)| i).take_while(|i| *i < at).last().unwrap_or(0)
}

/// The first grapheme boundary after `at`.
fn grapheme_after(text: &str, at: usize) -> usize {
    text.grapheme_indices(true).map(|(i, _)| i).find(|i| *i > at).unwrap_or(text.len())
}

/// `at`, or the boundary before it if it stands inside a grapheme.
fn grapheme_floor(text: &str, at: usize) -> usize {
    if at >= text.len() { text.len() } else { grapheme_before(text, at + 1) }
}

/// `at`, or the boundary after it if it stands inside a grapheme.
fn grapheme_ceil(text: &str, at: usize) -> usize {
    if at == 0 { 0 } else { grapheme_after(text, at - 1) }
}

fn is_word(segment: &str) -> bool {
    segment.chars().any(char::is_alphanumeric)
}

/// Where the word before `at` starts.
fn word_before(text: &str, at: usize) -> usize {
    let words = text.split_word_bound_indices().take_while(|(i, _)| *i < at);
    grapheme_floor(text, words.filter(|(_, w)| is_word(w)).last().map_or(0, |(i, _)| i))
}

/// Where the word after `at` ends.
fn word_after(text: &str, at: usize) -> usize {
    let mut ends = text.split_word_bound_indices().filter(|(_, w)| is_word(w)).map(|(i, w)| i + w.len());
    grapheme_ceil(text, ends.find(|end| *end > at).unwrap_or(text.len()))
}

/// The word, space or sign at `at`, or the last one when `at` is past the end.
pub(super) fn word_at(text: &str, at: usize) -> Range<usize> {
    let word = text.split_word_bound_indices().map(|(i, w)| i..i + w.len()).take_while(|w| w.start <= at).last();
    let word = word.unwrap_or(0..0);
    grapheme_floor(text, word.start)..grapheme_ceil(text, word.end)
}

/// The byte at UTF-16 offset `units`. Inside a surrogate pair it is the start
/// of the character, or its end for `up`.
fn from_utf16(text: &str, units: usize, up: bool) -> usize {
    let mut seen = 0;
    for (i, c) in text.char_indices() {
        if seen >= units {
            return i;
        }
        seen += c.len_utf16();
        if seen > units && !up {
            return i;
        }
    }
    text.len()
}

pub(super) fn to_utf16(text: &str, byte: usize) -> usize {
    text[..byte].encode_utf16().count()
}

#[derive(Clone, Copy)]
pub(super) enum Step {
    Back,
    On,
    WordBack,
    WordOn,
    Start,
    End,
}

/// The text, what is selected in it and what is being composed.
///
/// The selection keeps to grapheme boundaries. Only while composing may it
/// stand where the input method puts it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Buffer {
    pub(super) text: String,
    pub(super) selection: Range<usize>,
    /// The caret is at the start of the selection.
    pub(super) reversed: bool,
    /// The part an input method is still composing. Never empty.
    pub(super) marked: Option<Range<usize>>,
}

impl Buffer {
    /// `text` with the caret at its end.
    pub(super) fn new(text: &str) -> Self {
        let text = cut(&single_line(text), 0).to_owned();
        Self { selection: text.len()..text.len(), text, ..Self::default() }
    }

    pub(super) fn caret(&self) -> usize {
        if self.reversed { self.selection.start } else { self.selection.end }
    }

    pub(super) fn anchor(&self) -> usize {
        if self.reversed { self.selection.end } else { self.selection.start }
    }

    /// Selects whole graphemes, also for places that the text no longer has.
    pub(super) fn select(&mut self, anchor: usize, caret: usize) {
        let [anchor, caret] = [anchor, caret].map(|at| grapheme_floor(&self.text, at));
        self.selection = anchor.min(caret)..anchor.max(caret);
        self.reversed = caret < anchor;
    }

    fn step(&self, step: Step) -> usize {
        let (text, at) = (self.text.as_str(), self.caret());
        match step {
            Step::Back => grapheme_before(text, at),
            Step::On => grapheme_after(text, at),
            Step::WordBack => word_before(text, at),
            Step::WordOn => word_after(text, at),
            Step::Start => 0,
            Step::End => text.len(),
        }
    }

    /// Moves the caret. Without `extend`, a single step out of a selection only
    /// drops it, at the end the step leads to.
    pub(super) fn go(&mut self, step: Step, extend: bool) {
        if extend {
            return self.select(self.anchor(), self.step(step));
        }
        let to = match step {
            Step::Back if !self.selection.is_empty() => self.selection.start,
            Step::On if !self.selection.is_empty() => self.selection.end,
            _ => self.step(step),
        };
        self.select(to, to);
    }

    /// Deletes the selection, or else what lies between the caret and `step`.
    pub(super) fn delete(&mut self, step: Step) {
        if self.selection.is_empty() {
            self.select(self.caret(), self.step(step));
        }
        self.put(self.selection.clone(), "");
    }

    /// Puts `new` in place of `range`, with the caret after it. The letters on
    /// both sides may have become one grapheme, which the caret then passes.
    fn put(&mut self, range: Range<usize>, new: &str) {
        self.text.replace_range(range.clone(), new);
        self.marked = None;
        let caret = grapheme_ceil(&self.text, range.start + new.len());
        self.select(caret, caret);
    }

    /// A range from the platform, which may be in any order and end anywhere.
    pub(super) fn range(&self, utf16: Range<usize>) -> Range<usize> {
        let (start, end) = (utf16.start.min(utf16.end), utf16.start.max(utf16.end));
        let from = from_utf16(&self.text, start, false);
        from..if start == end { from } else { from_utf16(&self.text, end, true) }
    }

    /// `range` grown to whole graphemes. A caret stays a caret.
    pub(super) fn whole(&self, range: Range<usize>) -> Range<usize> {
        let start = grapheme_floor(&self.text, range.start);
        start..if range.is_empty() { start } else { grapheme_ceil(&self.text, range.end) }
    }

    /// What of `new` there is room for in place of `range`, on one line.
    fn fit(&self, range: &Range<usize>, new: &str) -> String {
        let taken = self.text[..range.start].graphemes(true).count() + self.text[range.end..].graphemes(true).count();
        let line = single_line(new);
        cut(&line, taken).to_owned()
    }

    /// What text from the platform replaces. Inside the composition the range
    /// is the input method's own: a mark it composes may have joined the letter
    /// before, which must stay.
    fn target(&self, utf16: Option<Range<usize>>) -> Range<usize> {
        let Some(range) = utf16.map(|r| self.range(r)) else {
            return self.marked.clone().unwrap_or_else(|| self.selection.clone());
        };
        match &self.marked {
            Some(marked) if marked.start <= range.start && range.end <= marked.end => range,
            _ => self.whole(range),
        }
    }

    /// Whether text from an input method says nothing: it sends empty text when
    /// it starts and for a compose key, and neither is a deletion.
    fn is_idle(&self, utf16: &Option<Range<usize>>, new: &str) -> bool {
        new.is_empty() && utf16.is_none() && self.marked.is_none()
    }

    pub(super) fn commit(&mut self, utf16: Option<Range<usize>>, new: &str) {
        let at = self.target(utf16.clone());
        let new = self.fit(&at, new);
        if !self.is_idle(&utf16, &new) {
            self.put(at, &new);
        }
    }

    /// Puts `new` in as text still being composed, with the selection at
    /// `caret` in UTF-16 units from its start.
    pub(super) fn compose(&mut self, utf16: Option<Range<usize>>, new: &str, caret: Option<Range<usize>>) {
        let at = self.target(utf16.clone());
        let line = self.fit(&at, new);
        if self.is_idle(&utf16, &line) {
            return;
        }
        self.put(at.clone(), &line);
        if line.is_empty() {
            return;
        }
        let marked = at.start..at.start + line.len();
        let place = |units: usize| marked.start + single_line(&new[..from_utf16(new, units, false)]).len().min(line.len());
        let (from, to) = caret.map_or((marked.end, marked.end), |c| (place(c.start), place(c.end)));
        // Not by graphemes: a mark it composes may have joined the letter before.
        self.selection = from.min(to)..from.max(to);
        self.reversed = false;
        self.marked = Some(marked);
    }

    /// Ends the composition and keeps its text.
    pub(super) fn unmark(&mut self) {
        if self.marked.take().is_some() {
            let caret = grapheme_ceil(&self.text, self.caret());
            self.select(caret, caret);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_break_becomes_one_space() {
        assert_eq!(single_line("a\r\nb\rc\td\u{2029}e\u{7}\0f"), "a b c d ef");
    }

    /// Places kept from an older text may lie inside a letter, or past the end.
    #[test]
    fn a_selection_takes_whole_graphemes_of_this_text() {
        let mut b = Buffer::new("a한e\u{301}");
        b.select(99, 2);
        assert_eq!((b.selection.clone(), b.reversed), (1..7, true));
        b.select(5, 5);
        assert_eq!(b.selection, 4..4);
    }

    /// Deleting what stood between two halves can join them.
    #[test]
    fn the_caret_never_rests_inside_a_grapheme() {
        let mut b = Buffer { text: "👨\u{200d}x👩".into(), ..Buffer::default() };
        let at = b.text.find('x').unwrap();
        b.select(at, at + 1);
        b.delete(Step::Back);
        assert_eq!((b.text.as_str(), b.selection.clone()), ("👨\u{200d}👩", 11..11));
    }
}
