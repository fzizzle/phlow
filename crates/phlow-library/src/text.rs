//! Text normalisation, A to Z buckets and collation.

use icu_collator::options::{CollatorOptions, Strength};
use icu_collator::preferences::CollationNumericOrdering;
use icu_collator::{CollatorBorrowed, CollatorPreferences};
use std::cmp::Ordering;
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

/// Latin letters that do not decompose, mapped to their plain lowercase form.
pub(crate) fn latin_base(c: char) -> Option<&'static str> {
    Some(match c {
        'Ø' | 'ø' => "o",
        'Æ' | 'æ' => "ae",
        'Œ' | 'œ' => "oe",
        'Ł' | 'ł' => "l",
        'ß' => "ss",
        'Đ' | 'đ' => "d",
        'Þ' | 'þ' => "th",
        'ı' => "i",
        _ => return None,
    })
}

/// Trim, decompose, drop combining marks, lowercase, collapse whitespace.
pub fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    fold_into(s, &mut out);
    out
}

/// Appends `fold(s)` to `out` without allocating. ASCII input skips decomposition.
pub fn fold_into(s: &str, out: &mut String) {
    // Whitespace runs become one space, emitted only between words.
    let mut w = Collapse { wrote: false, pending: false };
    if s.is_ascii() {
        for b in s.bytes() {
            w.push((b as char).to_ascii_lowercase(), out);
        }
        return;
    }
    for c in s.nfd().filter(|c| !is_combining_mark(*c)) {
        match latin_base(c) {
            Some(r) => r.chars().for_each(|c| w.push(c, out)),
            None => c.to_lowercase().for_each(|c| w.push(c, out)),
        }
    }
}

/// Whether two names are one, whatever their accents and capitals. Other than for [`fold`], a
/// mark counts where it is part of the letter: `ガ` is not `カ`.
pub(crate) fn same_name(a: &str, b: &str) -> bool {
    let plain = |s: &str| {
        let (mut out, mut w) = (String::with_capacity(s.len()), Collapse { wrote: false, pending: false });
        // Latin, Greek or Cyrillic, once taken apart.
        let mut accented = false;
        for c in s.nfd() {
            if !is_combining_mark(c) {
                accented = c.is_alphabetic() && c < '\u{530}';
            } else if accented {
                continue;
            }
            match latin_base(c) {
                Some(r) => r.chars().for_each(|c| w.push(c, &mut out)),
                None => c.to_lowercase().for_each(|c| w.push(c, &mut out)),
            }
        }
        out
    };
    plain(a) == plain(b)
}

struct Collapse {
    wrote: bool,
    pending: bool,
}

impl Collapse {
    #[inline]
    fn push(&mut self, c: char, out: &mut String) {
        if c.is_whitespace() {
            self.pending = self.wrote;
        } else {
            if self.pending {
                out.push(' ');
                self.pending = false;
            }
            out.push(c);
            self.wrote = true;
        }
    }
}

/// Remove a trailing disc marker without folding: `(disc N)`, `[disc N]`,
/// `(cd N)`, `[cd N]`, `disc N`, `cd N` (case-insensitive, N is 1 to 2 digits).
/// Returns the input unchanged when stripping would leave nothing.
pub fn strip_disc_suffix(s: &str) -> &str {
    let out = strip_disc_suffix_inner(s);
    if out.trim().is_empty() { s } else { out }
}

fn strip_disc_suffix_inner(s: &str) -> &str {
    let t = s.trim_end();
    let bytes = t.as_bytes();
    let (inner_end, close) = match bytes.last() {
        Some(b')') => (t.len() - 1, Some(b'(')),
        Some(b']') => (t.len() - 1, Some(b'[')),
        _ => (t.len(), None),
    };
    let inner = &t[..inner_end];
    // Trailing 1-2 digits.
    let digits = inner.bytes().rev().take_while(u8::is_ascii_digit).count();
    if digits == 0 || digits > 2 {
        return t;
    }
    let rest = inner[..inner.len() - digits].trim_end_matches([' ', '\t']);
    if rest.len() == inner.len() - digits {
        return t; // need whitespace between word and number
    }
    let lower = rest.to_ascii_lowercase();
    let word_len = if lower.ends_with("disc") {
        4
    } else if lower.ends_with("cd") {
        2
    } else {
        return t;
    };
    let before_word = &rest[..rest.len() - word_len];
    match close {
        Some(open) => match before_word.trim_end().strip_suffix(open as char) {
            Some(b) => b.trim_end(),
            None => t,
        },
        None => {
            // Bare marker must start a word.
            if before_word.is_empty() || before_word.ends_with(char::is_whitespace) {
                before_word.trim_end()
            } else {
                t
            }
        }
    }
}

/// Identity key for an album title: marker stripped, then folded.
pub fn album_title_key(s: &str) -> String {
    fold(strip_disc_suffix(s))
}

/// A to Z navigation bucket: 0 is `#`, 1..=26 are A to Z.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Bucket(pub u8);

impl Bucket {
    pub fn glyph(self) -> char {
        match self.0 {
            n @ 1..=26 => (b'A' + n - 1) as char,
            _ => '#',
        }
    }
}

pub fn bucket_of(s: &str) -> Bucket {
    let first = s
        .trim()
        .nfd()
        .find(|c| !is_combining_mark(*c))
        .map(|c| match latin_base(c) {
            Some(r) => r.chars().next().unwrap().to_ascii_uppercase(),
            None => c.to_ascii_uppercase(),
        });
    match first {
        Some(c @ 'A'..='Z') => Bucket(c as u8 - b'A' + 1),
        _ => Bucket(0),
    }
}

/// English collator: numeric ordering on, secondary strength.
pub struct Collator(CollatorBorrowed<'static>);

impl Collator {
    pub fn new() -> Collator {
        // English tailors nothing beyond the CLDR root order, so root prefs match "en".
        let mut prefs = CollatorPreferences::default();
        prefs.numeric_ordering = Some(CollationNumericOrdering::True);
        let mut options = CollatorOptions::default();
        options.strength = Some(Strength::Secondary);
        Collator(CollatorBorrowed::try_new(prefs, options).expect("compiled collation data"))
    }

    pub fn cmp(&self, a: &str, b: &str) -> Ordering {
        self.0.compare(a, b)
    }

    /// Appends the sort key of `s`: comparing two keys bytewise orders them as
    /// `cmp` does, and equal keys mean `cmp` is `Equal`.
    pub fn sort_key(&self, s: &str, out: &mut Vec<u8>) {
        let Ok(()) = self.0.write_sort_key_to(s, out);
    }
}

impl Default for Collator {
    fn default() -> Self {
        Self::new()
    }
}
