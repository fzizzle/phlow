//! Forgiving, ranked search: from a half-remembered name to one ordered list.
//!
//! The library's distinct words are compared with what was typed first: whole,
//! as a beginning, misspelled, or alike in sound. What that gives is then looked
//! up for every name, so a query costs little more than a few table reads per
//! artist, record and song. Genres and years are clues that go with a name, or
//! stand alone: "jazz 1990s" finds records of which no title says so.
//!
//! What is exactly the name comes first, whatever else is alike.

use std::collections::HashMap;
use std::ops::Range;

use rayon::prelude::*;
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

use crate::search::{SearchHits, matching_album_order, search};
use crate::snapshot::Snapshot;
use crate::text::latin_base;

/// An index into the lists of the snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum What {
    Album(u32),
    Artist(u32),
    Track(u32),
}

/// A stretch of a title or name that was typed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mark {
    /// Bytes of the name as it is displayed.
    pub range: Range<usize>,
    /// Whether it was typed like this. Otherwise it belongs to a word that was
    /// typed with other letters here.
    pub exact: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub what: What,
    /// In order, without overlaps. Empty where the name is not what matched.
    pub marks: Vec<Mark>,
}

/// Words said around a name. They count for little, and never against it.
const FILLER: &[&str] = &[
    "the", "a", "an", "of", "and", "in", "on", "to", "is", "it", "its", "that", "this", "one", "song", "songs", "called",
    "something", "about", "by", "with", "from", "track", "album", "record", "artist", "band", "le", "la", "les", "de", "i",
    "me", "my", "you", "your", "was", "were",
];
const DECADES: &[(&str, i32)] = &[
    ("fifties", 1950),
    ("sixties", 1960),
    ("seventies", 1970),
    ("eighties", 1980),
    ("nineties", 1990),
    ("noughties", 2000),
];

const NONE: u32 = u32::MAX;
const EXACT: f32 = 1200.0;
/// The lowest score that is an answer at all.
const FLOOR: f32 = 300.0;
/// Below this much of the best score an answer is noise, unless it has all that
/// was typed.
const NEAR: f32 = 0.56;
/// How sure a word must be: to count as found at all, and to count as meant.
const HEARD: f32 = 0.5;
const SURE: f32 = 0.65;
/// The longest word that is compared letter by letter.
const LONGEST: usize = 32;

// ------------------------------------------------------------------ reading names

/// A letter as it is compared, and the bytes it was written with.
struct Letter {
    c: char,
    start: usize,
    end: usize,
}

/// Small letters and digits without accents, with one space for whatever
/// stands between words. Apostrophes join: D’Angelo is dangelo.
fn spell(text: &str) -> Vec<Letter> {
    let mut out: Vec<Letter> = Vec::with_capacity(text.len());
    for (start, ch) in text.char_indices() {
        let end = start + ch.len_utf8();
        if is_combining_mark(ch) {
            if let Some(last) = out.last_mut().filter(|l| l.end == start) {
                last.end = end;
            }
            continue;
        }
        if matches!(ch, '\'' | '’' | '‘' | '`' | '´') {
            continue;
        }
        let mut letter = false;
        let mut push = |c: char| {
            if c.is_alphanumeric() {
                letter = true;
                out.push(Letter { c, start, end });
            }
        };
        if ch.is_ascii() {
            push(ch.to_ascii_lowercase());
        } else {
            for c in ch.nfd().filter(|c| !is_combining_mark(*c)) {
                match latin_base(c) {
                    Some(r) => r.chars().for_each(&mut push),
                    None => c.to_lowercase().for_each(&mut push),
                }
            }
        }
        if !letter && out.last().is_some_and(|l| l.c != ' ') {
            out.push(Letter { c: ' ', start, end });
        }
    }
    if out.last().is_some_and(|l| l.c == ' ') {
        out.pop();
    }
    out
}

fn spelled(text: &str) -> String {
    spell(text).into_iter().map(|l| l.c).collect()
}

/// Roughly how a word sounds: its first letter and its consonants.
fn sound(word: &[char]) -> String {
    let mut w: Vec<char> = word.to_vec();
    if matches!(w[..], ['k', 'n', ..] | ['w', 'r', ..]) {
        w.remove(0);
    }
    let mut out: Vec<char> = Vec::with_capacity(w.len() + 1);
    let mut i = 0;
    while i < w.len() {
        let next = w.get(i + 1).copied();
        let (said, used): (&[char], usize) = match (w[i], next) {
            ('p', Some('h')) => (&['f'], 2),
            ('g', Some('h')) => (&[], 2),
            ('c', Some('k')) => (&['k'], 2),
            ('c', Some('e' | 'i' | 'y')) => (&['s'], 1),
            ('c' | 'q', _) => (&['k'], 1),
            ('z', _) => (&['s'], 1),
            ('x', _) => (&['k', 's'], 1),
            ('y', _) => (&['i'], 1),
            _ => (&w[i..=i], 1),
        };
        for &c in said {
            if out.last() != Some(&c) {
                out.push(c);
            }
        }
        i += used;
    }
    let mute = |c: &char| matches!(c, 'a' | 'e' | 'i' | 'o' | 'u' | 'h' | 'w');
    out.iter().enumerate().filter(|(i, c)| *i == 0 || !mute(c)).map(|(_, c)| *c).collect()
}

/// Which letters a word has, as a set.
fn letters(word: &[char]) -> u64 {
    word.iter().fold(0, |set, &c| {
        set | 1 << match c {
            'a'..='z' => c as u32 - 'a' as u32,
            '0'..='9' => 26 + c as u32 - '0' as u32,
            _ => 36 + c as u32 % 28,
        }
    })
}

/// Edits between `a` and `b`, two neighbours swapped counting once. More than
/// `max` are only said to be more.
fn edits(a: &[char], b: &[char], max: usize) -> usize {
    if a.len().abs_diff(b.len()) > max || a.len().max(b.len()) > LONGEST {
        return max + 1;
    }
    let mut rows = [[0u8; LONGEST + 1]; 3];
    for (j, v) in rows[0].iter_mut().enumerate() {
        *v = j as u8;
    }
    for i in 1..=a.len() {
        let (now, before, older) = (i % 3, (i + 2) % 3, (i + 1) % 3);
        rows[now][0] = i as u8;
        let mut low = i as u8;
        for j in 1..=b.len() {
            let mut v = (rows[before][j] + 1).min(rows[now][j - 1] + 1).min(rows[before][j - 1] + u8::from(a[i - 1] != b[j - 1]));
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                v = v.min(rows[older][j - 2] + 1);
            }
            rows[now][j] = v;
            low = low.min(v);
        }
        if usize::from(low) > max {
            return max + 1;
        }
    }
    usize::from(rows[a.len() % 3][b.len()])
}

/// Which letters of `word` are also in `typed`, in the same order.
fn kept(typed: &[char], word: &[char]) -> Vec<bool> {
    let (n, m) = (typed.len(), word.len());
    let mut t = vec![vec![0u16; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            t[i][j] = if typed[i] == word[j] { t[i + 1][j + 1] + 1 } else { t[i + 1][j].max(t[i][j + 1]) };
        }
    }
    let (mut out, mut i, mut j) = (vec![false; m], 0, 0);
    while i < n && j < m {
        if typed[i] == word[j] {
            out[j] = true;
            (i, j) = (i + 1, j + 1);
        } else if t[i + 1][j] >= t[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

/// Where `tight` begins in `text` when no space counts, by letters.
fn unspaced(text: &str, tight: &str) -> Option<usize> {
    let mut chars = text.chars().filter(|c| *c != ' ');
    let mut at = 0;
    loop {
        let mut rest = chars.clone();
        if tight.chars().all(|c| rest.next() == Some(c)) {
            return Some(at);
        }
        chars.next()?;
        at += 1;
    }
}

fn is_unspaced(text: &str, tight: &str) -> bool {
    text.chars().filter(|c| *c != ' ').eq(tight.chars())
}

// ------------------------------------------------------------------ the index

#[derive(Debug)]
struct Word {
    chars: Box<[char]>,
    sound: Box<str>,
    letters: u64,
}

type Span = (u32, u32);

fn slice<T>(all: &[T], (from, to): Span) -> &[T] {
    &all[from as usize..to as usize]
}

/// A distinct title, name or genre.
#[derive(Debug)]
struct Phrase {
    /// As it is compared.
    text: Box<str>,
    initials: Box<str>,
    /// Its words, in `Index::ids`.
    words: Span,
}

#[derive(Debug)]
struct Name {
    what: What,
    title: u32,
    /// Of a record or song.
    artist: u32,
    /// The title of a song's record.
    record: u32,
    /// In `Index::ids`: phrases, and years.
    genres: Span,
    years: Span,
}

/// Every name of a snapshot, taken apart once.
#[derive(Debug, Default)]
pub(crate) struct Index {
    words: Vec<Word>,
    phrases: Vec<Phrase>,
    ids: Vec<u32>,
    /// Artists, then records, then songs.
    names: Vec<Name>,
    /// Where the records begin in `names`.
    first_record: usize,
}

#[derive(Default)]
struct Builder<'a> {
    ix: Index,
    words: HashMap<String, u32>,
    phrases: HashMap<String, u32>,
    seen: HashMap<&'a str, u32>,
}

impl<'a> Builder<'a> {
    fn phrase(&mut self, raw: &'a str) -> u32 {
        if let Some(&id) = self.seen.get(raw) {
            return id;
        }
        let text = spelled(raw);
        let id = match self.phrases.get(&text) {
            Some(&id) => id,
            None => {
                let from = self.ix.ids.len() as u32;
                for w in text.split(' ').filter(|w| !w.is_empty()) {
                    let id = match self.words.get(w) {
                        Some(&id) => id,
                        None => {
                            let chars: Box<[char]> = w.chars().collect();
                            let id = self.ix.words.len() as u32;
                            self.ix.words.push(Word { sound: sound(&chars).into(), letters: letters(&chars), chars });
                            self.words.insert(w.to_owned(), id);
                            id
                        }
                    };
                    self.ix.ids.push(id);
                }
                let id = self.ix.phrases.len() as u32;
                self.ix.phrases.push(Phrase {
                    initials: text.split(' ').filter_map(|w| w.chars().next()).collect(),
                    words: (from, self.ix.ids.len() as u32),
                    text: text.as_str().into(),
                });
                self.phrases.insert(text, id);
                id
            }
        };
        self.seen.insert(raw, id);
        id
    }

    /// Notes `values` without repeats.
    fn note(&mut self, mut values: Vec<u32>) -> Span {
        values.sort_unstable();
        values.dedup();
        let from = self.ix.ids.len() as u32;
        self.ix.ids.extend(values);
        (from, self.ix.ids.len() as u32)
    }
}

impl Index {
    /// `order` is the default order of the songs.
    pub(crate) fn build(s: &Snapshot, order: &[u32]) -> Index {
        let mut b = Builder::default();
        for (i, a) in s.artists.iter().enumerate() {
            let title = b.phrase(&a.name);
            b.ix.names.push(Name { what: What::Artist(i as u32), title, artist: NONE, record: NONE, genres: (0, 0), years: (0, 0) });
        }
        b.ix.first_record = b.ix.names.len();
        for (i, a) in s.albums.iter().enumerate() {
            let (title, artist) = (b.phrase(&a.title), b.phrase(&a.artist));
            let tracks = || a.tracks.iter().map(|&t| &s.tracks[t as usize]);
            let genres = tracks().filter_map(|t| t.genre.as_deref()).collect::<Vec<_>>();
            let genres = genres.into_iter().map(|g| b.phrase(g)).collect();
            let genres = b.note(genres);
            let years = tracks().map(|t| t.year).chain([a.year]).flatten().filter_map(|y| u32::try_from(y).ok()).collect();
            let years = b.note(years);
            b.ix.names.push(Name { what: What::Album(i as u32), title, artist, record: NONE, genres, years });
        }
        // The same recording on two records is one answer: the one on a record
        // of its own artist, and of those the oldest.
        let mut same: HashMap<(u32, u32), ((bool, i32), usize)> = HashMap::with_capacity(order.len());
        for &i in order {
            let t = &s.tracks[i as usize];
            let album = &s.albums[t.album as usize];
            let (title, artist, record) = (b.phrase(&t.title), b.phrase(&t.artist), b.phrase(&album.title));
            let (at, year) = (b.ix.names.len(), t.year.or(album.year));
            let worth = (b.phrase(&album.artist) != artist, year.unwrap_or(i32::MAX));
            let slot = match same.get_mut(&(title, artist)) {
                Some(known) if known.0 <= worth => continue,
                Some(known) => {
                    known.0 = worth;
                    Some(known.1)
                }
                None => {
                    same.insert((title, artist), (worth, at));
                    None
                }
            };
            let genres = t.genre.as_deref().map(|g| b.phrase(g)).into_iter().collect();
            let genres = b.note(genres);
            let years = [t.year, album.year].into_iter().flatten().filter_map(|y| u32::try_from(y).ok()).collect();
            let years = b.note(years);
            let name = Name { what: What::Track(i), title, artist, record, genres, years };
            match slot {
                Some(slot) => b.ix.names[slot] = name,
                None => b.ix.names.push(name),
            }
        }
        b.ix
    }

    fn text(&self, phrase: u32) -> &str {
        self.phrases.get(phrase as usize).map_or("", |p| &p.text)
    }
}

// ------------------------------------------------------------------ reading the query

/// A word that was typed.
struct Token {
    text: String,
    chars: Vec<char>,
    weight: f32,
    /// It says something about what is wanted.
    counts: bool,
    /// The first year of a decade, which then has to be right.
    decade: Option<u32>,
    /// A year, which may be remembered wrongly.
    year: Option<u32>,
    /// How sure it is each word, and each phrase, of the library.
    words: Vec<f32>,
    phrases: Vec<f32>,
}

/// The decade that `word` names. A word that is not finished may name it too.
fn decade(word: &str, open: bool) -> Option<u32> {
    if let Some((_, year)) = DECADES.iter().find(|(name, _)| *name == word) {
        return Some(*year as u32);
    }
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit()).then(|| s.parse::<u32>().ok()).flatten();
    match (word.strip_suffix("0s"), word.len()) {
        (Some(d), 5) if d.starts_with("19") || d.starts_with("20") => digits(d).map(|d| d * 10),
        (Some(d), 3) => digits(d).map(|d| if d < 5 { 2000 } else { 1900 } + d * 10),
        (None, 3) if open && (word.starts_with("19") || word.starts_with("20")) => digits(word).map(|d| d * 10),
        _ => None,
    }
}

impl Token {
    fn new(text: String, open: bool, ix: &Index) -> Token {
        let chars: Vec<char> = text.chars().collect();
        let filler = FILLER.contains(&text.as_str());
        let year = (text.len() == 4 && (text.starts_with("19") || text.starts_with("20"))).then(|| text.parse().ok()).flatten();
        let (has, says) = (letters(&chars), sound(&chars));
        let words: Vec<f32> =
            ix.words.par_iter().with_min_len(1024).map(|w| guess(&chars, has, &says, w, open)).collect();
        let phrases = ix.phrases.par_iter().with_min_len(1024).map(|p| {
            let ids = slice(&ix.ids, p.words);
            let mut q = ids.iter().map(|&w| words[w as usize]).fold(0.0, f32::max);
            // Only the first letters, or all of them without the spaces.
            if chars.len() >= 3 && ids.len() >= 2 && q < 0.95 {
                if ids.len() >= 3 && *p.initials == *text {
                    q = q.max(if chars.len() > 3 { 0.9 } else { 0.7 });
                }
                if is_unspaced(&p.text, &text) {
                    q = 0.95;
                }
            }
            q
        });
        let phrases = phrases.collect();
        Token {
            weight: chars.len().min(8) as f32 * if filler { 0.12 } else { 1.0 },
            counts: !filler,
            decade: decade(&text, open),
            year,
            words,
            phrases,
            text,
            chars,
        }
    }

    /// How sure it is about `phrase`, which may be none.
    fn on(&self, phrase: u32) -> f32 {
        self.phrases.get(phrase as usize).copied().unwrap_or(0.0)
    }

    /// How sure it is a genre or the time of what has these.
    fn about(&self, ix: &Index, genres: Span, years: Span) -> f32 {
        let genre = slice(&ix.ids, genres).iter().map(|&g| self.on(g)).fold(0.0, f32::max);
        let genre = if genre >= SURE { genre } else { 0.0 };
        let years = slice(&ix.ids, years);
        let within = |from: u32| years.iter().any(|y| (from..from + 10).contains(y));
        if self.decade.is_some_and(within) || self.year.is_some_and(|y| years.contains(&y)) {
            return 1.0;
        }
        // On the way to 1990s.
        let nearly = self.year.is_some_and(|y| y % 10 == 0 && within(y));
        if nearly { genre.max(SURE) } else { genre }
    }
}

/// How sure it is that `typed` means the word `w`. `open`: it may go on.
fn guess(typed: &[char], has: u64, says: &str, w: &Word, open: bool) -> f32 {
    let (n, m) = (typed.len(), w.chars.len());
    let part = n as f32 / m as f32;
    if *w.chars == *typed {
        return 1.0;
    }
    if has & !w.letters == 0 && n < m {
        if w.chars.starts_with(typed) {
            return if open { 0.86 } else { 0.7 } + 0.1 * part;
        }
        if n >= 3 && w.chars.windows(n).any(|part| part == typed) {
            return HEARD + 0.1 * part;
        }
    }
    let max = match n {
        // 1990 is not 1980.
        _ if typed.iter().any(char::is_ascii_digit) => 0,
        0..4 => 0,
        4..6 => 1,
        6..9 => 2,
        _ => 3,
    };
    if max == 0 {
        return 0.0;
    }
    let mut q = 0.0f32;
    let extra = (has & !w.letters).count_ones() as usize;
    if extra <= max {
        let missing = (w.letters & !has).count_ones() as usize;
        let d = if missing <= max { edits(typed, &w.chars, max) } else { max + 1 };
        let start = if typed[0] == w.chars[0] { 0.0 } else { 0.1 };
        if d <= max {
            q = 0.84 - 0.9 * d as f32 / n.max(m) as f32 - start;
        } else if open && n >= 5 && m > n {
            let max = (max - 1).max(1);
            let d = edits(typed, &w.chars[..n], max);
            if d <= max {
                q = 0.75 - 0.9 * d as f32 / n as f32 - start;
            }
        }
    }
    if says.chars().count() >= 3 && *w.sound == *says {
        q = q.max(0.74);
    }
    if q > 0.4 { q } else { 0.0 }
}

struct Query {
    tokens: Vec<Token>,
    /// All of it, and that without spaces.
    phrase: String,
    tight: String,
    total: f32,
}

impl Query {
    fn read(query: &str, ix: &Index) -> Query {
        let phrase = spelled(query);
        let open = !query.ends_with(char::is_whitespace);
        let words: Vec<&str> = phrase.split(' ').filter(|w| !w.is_empty()).collect();
        let last = words.len().saturating_sub(1);
        let mut tokens: Vec<Token> =
            words.iter().enumerate().map(|(i, w)| Token::new((*w).to_owned(), open && i == last, ix)).collect();
        if tokens.iter().all(|t| !t.counts) {
            // Nothing but such words is a name itself.
            tokens.iter_mut().for_each(|t| (t.counts, t.weight) = (true, t.chars.len().min(8) as f32));
        }
        let total = tokens.iter().map(|t| t.weight).sum();
        Query { tokens, tight: phrase.replace(' ', ""), phrase, total }
    }
}

// ------------------------------------------------------------------ scoring

/// How a name was found.
#[derive(Clone, Copy, Debug, PartialEq)]
enum How {
    /// In one piece from this byte of its text.
    Run(usize),
    Initials,
    /// In one piece from this letter when no space counts.
    Unspaced(usize),
    Words,
}

#[derive(Clone, Copy, Debug)]
struct Hit {
    name: u32,
    score: f32,
    how: How,
    /// Everything that was typed is in it, and all of that is sure.
    complete: bool,
    sure: bool,
    /// Its own name or its artist's was typed, and not only a genre or a time.
    named: bool,
}

/// What was typed, in one piece, in a title.
fn whole(q: &Query, title: &Phrase) -> Option<(f32, How)> {
    let (t, p) = (&*title.text, q.phrase.as_str());
    let bare = if t.starts_with("the ") { 4 } else { 0 };
    let ratio = (p.len() as f32 / (t.len() - bare).max(1) as f32).min(1.0);
    let mut best = if t == p {
        Some((EXACT, How::Run(0)))
    } else if bare > 0 && &t[bare..] == p {
        Some((EXACT - 10.0, How::Run(bare)))
    } else if t.starts_with(p) {
        Some((800.0 + 130.0 * ratio, How::Run(0)))
    } else {
        // At the start of a word if there is one.
        let words = t.match_indices(p).map(|(at, _)| at);
        let at = words.clone().find(|&at| t.as_bytes()[at - 1] == b' ');
        match (at, words.clone().next()) {
            (Some(at), _) => Some((if at == bare { 800.0 } else { 700.0 } + 100.0 * ratio, How::Run(at))),
            (None, Some(at)) if p.len() > 2 => Some((430.0 + 120.0 * ratio, How::Run(at))),
            _ => None,
        }
    };
    let typed = q.tight.chars().count();
    if q.tokens.len() == 1 && typed >= 3 && title.initials.starts_with(p) && title.words.1 - title.words.0 >= 3 {
        let score = match (*title.initials == *p, typed > 3) {
            (true, true) => 960.0,
            (true, false) => 640.0,
            (false, true) => 700.0,
            (false, false) => 380.0,
        };
        if best.is_none_or(|(s, _)| score > s) {
            best = Some((score, How::Initials));
        }
    }
    if best.is_none() && typed >= 3 {
        if is_unspaced(t, &q.tight) {
            best = Some((940.0, How::Unspaced(0)));
        } else if typed >= 5
            && let Some(at) = unspaced(t, &q.tight)
        {
            best = Some((560.0 + 200.0 * ratio, How::Unspaced(at)));
        }
    }
    best
}

/// Whether `phrase` is exactly `a` and `b`, one after the other.
fn is_both(phrase: &str, a: &str, b: &str) -> bool {
    !a.is_empty() && !b.is_empty() && phrase.len() == a.len() + b.len() + 1 && {
        let pair = |x: &str, y: &str| phrase.starts_with(x) && phrase.ends_with(y) && phrase.as_bytes()[x.len()] == b' ';
        pair(a, b) || pair(b, a)
    }
}

fn score(q: &Query, ix: &Index, at: u32, genres: Span, years: Span) -> Option<Hit> {
    let name = &ix.names[at as usize];
    let title = &ix.phrases[name.title as usize];
    let song = matches!(name.what, What::Track(_));
    let mut hit = Hit { name: at, score: 0.0, how: How::Words, complete: true, sure: true, named: false };
    let (mut sum, mut own) = (0.0, false);
    for t in &q.tokens {
        let (mine, theirs, record) = (t.on(name.title), t.on(name.artist), t.on(name.record));
        let about = t.about(ix, genres, years);
        if t.decade.is_some() && mine.max(theirs).max(about) < SURE {
            return None;
        }
        let worth = mine.max(0.82 * theirs).max(0.6 * record).max(0.8 * about);
        sum += t.weight * worth;
        if t.counts {
            let said = mine.max(theirs).max(record).max(about);
            hit.complete &= said >= HEARD;
            hit.sure &= said >= SURE;
            own |= mine > 0.0 && mine >= 0.82 * theirs;
            hit.named |= mine.max(theirs) >= HEARD;
        }
    }
    let cover = sum / q.total;
    // Of a song its own title has to be meant: an artist's name does not give
    // all of their songs.
    if cover > 0.46 && (own || !song) {
        hit.score = 720.0 * cover;
    }
    if name.artist != NONE && is_both(&q.phrase, &title.text, ix.text(name.artist)) {
        hit.score = EXACT - 50.0;
    }
    if let Some((s, how)) = whole(q, title)
        && s > hit.score
    {
        (hit.score, hit.how, hit.named, hit.complete) = (s, how, true, true);
        hit.sure = s >= 700.0 || how == How::Initials && s >= 640.0;
    }
    if hit.score < FLOOR {
        return None;
    }
    hit.score += match name.what {
        What::Artist(_) if hit.named => 55.0,
        What::Artist(_) => -60.0,
        What::Album(_) => 22.0,
        What::Track(_) => 0.0,
    };
    hit.score -= (title.text.len() as f32 * 0.4).min(40.0);
    Some(hit)
}

/// What `name` scores. An artist is about the genres and times of any one of
/// their records.
fn judge(q: &Query, s: &Snapshot, ix: &Index, at: usize) -> Option<Hit> {
    let name = &ix.names[at];
    let What::Artist(artist) = name.what else {
        return score(q, ix, at as u32, name.genres, name.years);
    };
    let albums = s.artists[artist as usize].albums.iter().map(|&a| &ix.names[ix.first_record + a as usize]);
    let better = |a: &Hit, b: &Hit| (a.complete, a.sure).cmp(&(b.complete, b.sure)).then(a.score.total_cmp(&b.score));
    albums.filter_map(|a| score(q, ix, at as u32, a.genres, a.years)).max_by(better)
}

/// The marks on the title of `hit`.
fn marks(q: &Query, ix: &Index, hit: &Hit, raw: &str) -> Vec<Mark> {
    let name = &ix.names[hit.name as usize];
    let title = &ix.phrases[name.title as usize];
    let letters = spell(raw);
    // 1: as it was typed. 2: in the word, but typed otherwise.
    let mut m = vec![0u8; letters.len()];
    // Where each word begins.
    let starts: Vec<usize> = (0..letters.len()).filter(|&i| i == 0 || letters[i - 1].c == ' ').collect();
    match hit.how {
        How::Run(at) => {
            let from = title.text[..at].chars().count();
            m[from..from + q.phrase.chars().count()].fill(1);
        }
        How::Initials => starts.iter().take(q.tight.chars().count()).for_each(|&i| m[i] = 1),
        How::Unspaced(from) => {
            let on: Vec<usize> = (0..letters.len()).filter(|&i| letters[i].c != ' ').collect();
            let on = &on[from..from + q.tight.chars().count()];
            m[on[0]..=on[on.len() - 1]].fill(1);
        }
        How::Words => {
            let ids = slice(&ix.ids, title.words);
            for t in &q.tokens {
                let mine = t.on(name.title);
                if mine == 0.0 || 0.82 * t.on(name.artist) > mine {
                    continue;
                }
                let sure = |i: &usize| t.words[ids[*i] as usize];
                let Some(best) = (0..ids.len()).rev().max_by(|a, b| sure(a).total_cmp(&sure(b))) else { continue };
                if sure(&best) < mine {
                    // It was the whole title: its first letters, or without spaces.
                    if *title.initials == *t.text {
                        starts.iter().for_each(|&i| m[i] = 1);
                    } else {
                        m.fill(1);
                    }
                    continue;
                }
                let word = &ix.words[ids[best] as usize].chars;
                let from = starts[best];
                match word.windows(t.chars.len()).position(|part| part == t.chars) {
                    Some(at) => m[from + at..from + at + t.chars.len()].fill(1),
                    None => {
                        for (i, kept) in kept(&t.chars, word).into_iter().enumerate() {
                            m[from + i] = if kept { 1 } else { 2 };
                        }
                    }
                }
            }
        }
    }
    let mut out: Vec<Mark> = Vec::new();
    for (i, l) in letters.iter().enumerate().filter(|(i, _)| m[*i] != 0) {
        let exact = m[i] == 1;
        match out.last_mut() {
            Some(last) if i > 0 && m[i - 1] == m[i] => last.range.end = l.end,
            // One letter that is compared as two.
            Some(last) if last.range.end >= l.end => last.exact &= exact,
            _ => out.push(Mark { range: l.start..l.end, exact }),
        }
    }
    out
}

// ------------------------------------------------------------------ finding

fn index(s: &Snapshot) -> &Index {
    s.search.names(s)
}

/// Prepares `s` for [`find`], which otherwise does so the first time.
pub fn prepare_find(s: &Snapshot) {
    index(s);
}

/// What `query` may mean, best first and at most `limit`, in [`SearchHits::best`].
/// The other lists hold the same by kind. With it come the records that all
/// answers are about, also those beyond the limit, in display order.
pub fn find(s: &Snapshot, query: &str, limit: usize) -> (SearchHits, Vec<u32>) {
    if spell(query).is_empty() {
        // Signs only, as in “÷”: names that have them.
        let mut hits = search(s, query, limit);
        let albums = hits.albums.iter().map(|&a| What::Album(a));
        let artists = hits.artists.iter().map(|&a| What::Artist(a));
        let all = artists.chain(albums).chain(hits.tracks.iter().map(|&t| What::Track(t)));
        hits.best = Some(all.take(limit).map(|what| Found { what, marks: Vec::new() }).collect());
        return (hits, matching_album_order(s, query));
    }
    let ix = index(s);
    let q = Query::read(query, ix);
    let mut hits: Vec<Hit> =
        (0..ix.names.len()).into_par_iter().with_min_len(1024).filter_map(|at| judge(&q, s, ix, at)).collect();
    // Where something has all that was typed, what has a part of it is noise.
    let complete = hits.iter().any(|h| h.complete);
    hits.retain(|h| h.complete || !complete);
    let top = hits.iter().map(|h| h.score).fold(0.0, f32::max).min(1000.0);
    hits.retain(|h| h.sure || h.score > NEAR * top);

    let mut wanted = vec![false; s.albums.len()];
    for h in &hits {
        match ix.names[h.name as usize].what {
            What::Album(a) => wanted[a as usize] = true,
            What::Track(t) => wanted[s.tracks[t as usize].album as usize] = true,
            // Of an artist who has some jazz, only the jazz.
            What::Artist(a) if h.named && h.how != How::Words || q.tokens.len() == 1 && h.named => {
                s.artists[a as usize].albums.iter().for_each(|&a| wanted[a as usize] = true);
            }
            What::Artist(_) => {}
        }
    }
    let order = (0..wanted.len() as u32).filter(|&a| wanted[a as usize]).collect();

    let better = |a: &Hit, b: &Hit| b.score.total_cmp(&a.score).then(a.name.cmp(&b.name));
    if hits.len() > limit && limit > 0 {
        hits.select_nth_unstable_by(limit - 1, better);
    }
    hits.truncate(limit);
    hits.sort_unstable_by(better);
    let mut out = SearchHits::default();
    let best = hits.iter().map(|h| {
        let what = ix.names[h.name as usize].what;
        let raw = match what {
            What::Album(a) => {
                out.albums.push(a);
                &s.albums[a as usize].title
            }
            What::Artist(a) => {
                out.artists.push(a);
                &s.artists[a as usize].name
            }
            What::Track(t) => {
                out.tracks.push(t);
                &s.tracks[t as usize].title
            }
        };
        Found { what, marks: marks(&q, ix, h, raw) }
    });
    let best = best.collect();
    out.best = Some(best);
    (out, order)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chars(s: &str) -> Vec<char> {
        s.chars().collect()
    }

    #[test]
    fn edits_count_swaps_once_and_give_up() {
        for (a, b, max, d) in [
            ("abba", "abba", 2, 0),
            ("abab", "abba", 2, 1),
            ("stromay", "stromae", 2, 1),
            ("rapsody", "rhapsody", 2, 1),
            ("abc", "xyz", 1, 2),
            ("", "ab", 2, 2),
        ] {
            assert_eq!(edits(&chars(a), &chars(b), max), d, "{a} {b}");
        }
    }

    #[test]
    fn words_that_sound_alike_sound_the_same() {
        for (a, b) in [("phish", "fish"), ("knights", "nites"), ("jackson", "jaxon"), ("bizkit", "biscuit")] {
            assert_eq!(sound(&chars(a)), sound(&chars(b)), "{a} {b}");
        }
        assert_ne!(sound(&chars("queen")), sound(&chars("green")));
    }

    #[test]
    fn decades_are_read_as_they_are_written() {
        for (word, open, year) in [
            ("1990s", false, Some(1990)),
            ("90s", false, Some(1990)),
            ("00s", false, Some(2000)),
            ("10s", false, Some(2010)),
            ("nineties", false, Some(1990)),
            ("199", true, Some(1990)),
            ("199", false, None),
            ("1990", true, None),
            ("x0s", false, None),
            ("é0s", false, None),
        ] {
            assert_eq!(decade(word, open), year, "{word}");
        }
    }

    #[test]
    fn spelling_keeps_track_of_the_bytes() {
        assert_eq!(spelled("  D’Angelo — Voodoo!"), "dangelo voodoo");
        assert_eq!(spelled("Björk / Sigur Rós"), "bjork sigur ros");
        assert_eq!(spelled("Æther"), "aether");
        let l = spell("Bjo\u{308}rk");
        assert_eq!((l[2].c, l[2].start, l[2].end), ('o', 2, 5));
    }
}
