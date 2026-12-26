//! The facts of a record, and the order of all records by one of them. Without a
//! window.
//!
//! A record in front has a year, a genre, a colour and a length. Each of them can
//! file the whole collection around it: its neighbours are then the records of
//! that year, or the other blue covers. Titles from A to Z are the order there
//! always was, and need nothing from here.

use std::collections::HashMap;
use std::f32::consts::PI;
use std::sync::Arc;

use phlow_library::{AlbumRow, CoverKey, CoverPalette, Order, Snapshot, fold};

use crate::layout::{Frame, SizeClass};

/// What the records are in order of.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Filing {
    /// Titles from A to Z, as the library has them.
    #[default]
    Title,
    Year,
    Genre,
    Colour,
    Length,
}

impl Filing {
    /// In the order they stand in under a record.
    pub const ALL: [Self; 5] = [Self::Title, Self::Year, Self::Genre, Self::Colour, Self::Length];

    /// What the records are sorted by, in words.
    pub fn word(self) -> &'static str {
        match self {
            Self::Title => "title",
            Self::Year => "year",
            Self::Genre => "genre",
            Self::Colour => "cover colour",
            Self::Length => "length",
        }
    }

    /// What stands there for a record of which the fact is not known.
    fn unknown(self) -> &'static str {
        match self {
            Self::Title => "",
            Self::Year => "No year",
            Self::Genre => "No genre",
            Self::Colour => "No cover",
            Self::Length => "No length",
        }
    }
}

// ---------------------------------------------------------------- colour

/// A colour that people have a word for, in the order of the strip.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Hue {
    Black,
    Grey,
    White,
    Red,
    Brown,
    Orange,
    Yellow,
    Green,
    Teal,
    Blue,
    Purple,
    Pink,
}

const HUES: usize = 12;

impl Hue {
    pub fn word(self) -> &'static str {
        match self {
            Self::Black => "Black",
            Self::Grey => "Grey",
            Self::White => "White",
            Self::Red => "Red",
            Self::Brown => "Brown",
            Self::Orange => "Orange",
            Self::Yellow => "Yellow",
            Self::Green => "Green",
            Self::Teal => "Teal",
            Self::Blue => "Blue",
            Self::Purple => "Purple",
            Self::Pink => "Pink",
        }
    }
}

/// Lightness, chroma and hue angle in degrees, in Oklab.
fn lch(rgb: [f32; 3]) -> [f32; 3] {
    let [r, g, b] = rgb.map(|c| if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) });
    let l = (0.4122 * r + 0.5363 * g + 0.0515 * b).cbrt();
    let m = (0.2119 * r + 0.6807 * g + 0.1074 * b).cbrt();
    let s = (0.0883 * r + 0.2817 * g + 0.6300 * b).cbrt();
    let a = 1.9780 * l - 2.4286 * m + 0.4506 * s;
    let b = 0.0259 * l + 0.7828 * m - 0.8087 * s;
    let light = 0.2105 * l + 0.7936 * m - 0.0041 * s;
    [light, a.hypot(b), b.atan2(a).to_degrees().rem_euclid(360.0)]
}

/// The word for a colour of that lightness, chroma and hue.
fn hue_of([l, c, h]: [f32; 3]) -> Hue {
    let faint = c < 0.06 && (l < 0.36 || h > 40.0 && h < 130.0 && l > 0.55);
    if c < 0.035 || l < 0.24 || faint {
        return if l < 0.36 { Hue::Black } else if l < 0.78 { Hue::Grey } else { Hue::White };
    }
    match h {
        h if !(12.0..345.0).contains(&h) => Hue::Pink,
        h if h < 40.0 => Hue::Red,
        h if h < 72.0 => if l < 0.55 || c < 0.075 { Hue::Brown } else { Hue::Orange },
        h if h < 112.0 => if l < 0.5 { Hue::Brown } else { Hue::Yellow },
        h if h < 170.0 => Hue::Green,
        h if h < 215.0 => Hue::Teal,
        h if h < 285.0 => Hue::Blue,
        _ => Hue::Purple,
    }
}

/// The colour one would name a cover by.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lead {
    pub rgb: [u8; 3],
    pub hue: Hue,
    light: f32,
}

impl Lead {
    fn new(rgb: [f32; 3]) -> Self {
        let lch = lch(rgb);
        Self { rgb: rgb.map(|c| (c * 255.0).round() as u8), hue: hue_of(lch), light: lch[0] }
    }
}

/// Points looked at along each side of a cover.
const POINTS: usize = 8;

/// The colours of a cover at 8 by 8 points, from its thumbhash. That holds only
/// the slow changes of a picture, so more points would say no more, and to
/// decode the usual 32 by 32 would take sixteen times as long for every record.
fn points(hash: &[u8]) -> Option<Vec<[f32; 3]>> {
    let head = hash.get(..5)?;
    let of = |v: u32, shift: u32, bits: u32| ((v >> shift) & ((1 << bits) - 1)) as f32;
    let first = u32::from(head[0]) | u32::from(head[1]) << 8 | u32::from(head[2]) << 16;
    let second = u32::from(head[3]) | u32::from(head[4]) << 8;
    let (l, p, q) = (of(first, 0, 6) / 63.0, of(first, 6, 6) / 31.5 - 1.0, of(first, 12, 6) / 31.5 - 1.0);
    let seen_through = first >> 23 & 1 == 1;
    let (long, short) = (if seen_through { 5 } else { 7 }, (second & 7) as usize);
    let wide = second >> 15 & 1 == 1;
    let (lx, ly) = if wide { (long, short.max(3)) } else { (short.max(3), long) };

    let mut at = if seen_through { 12 } else { 10 };
    let mut waves = |nx: usize, ny: usize, scale: f32| -> Option<Vec<(usize, usize, f32)>> {
        let mut out = Vec::with_capacity(nx * ny);
        for cy in 0..ny {
            for cx in (usize::from(cy == 0)..).take_while(|cx| cx * ny < nx * (ny - cy)) {
                let bits = hash.get(at / 2)? >> (4 * (at % 2)) & 15;
                at += 1;
                out.push((cx, cy, (f32::from(bits) / 7.5 - 1.0) * scale));
            }
        }
        Some(out)
    };
    let l_waves = waves(lx, ly, of(first, 18, 5) / 31.0)?;
    // What thumbhash itself adds for what it rounds away.
    let p_waves = waves(3, 3, of(second, 3, 6) / 63.0 * 1.25)?;
    let q_waves = waves(3, 3, of(second, 9, 6) / 63.0 * 1.25)?;

    let cos: [[f32; 7]; POINTS] =
        std::array::from_fn(|x| std::array::from_fn(|c| (PI / POINTS as f32 * (x as f32 + 0.5) * c as f32).cos()));
    let sum = |start: f32, waves: &[(usize, usize, f32)], x: usize, y: usize| {
        waves.iter().fold(start, |v, &(cx, cy, f)| v + f * cos[x][cx] * cos[y][cy] * 2.0)
    };
    let mut out = Vec::with_capacity(POINTS * POINTS);
    for y in 0..POINTS {
        for x in 0..POINTS {
            let (l, p, q) = (sum(l, &l_waves, x, y), sum(p, &p_waves, x, y), sum(q, &q_waves, x, y));
            let b = l - 2.0 / 3.0 * p;
            let r = (3.0 * l - b + q) / 2.0;
            out.push([r, r - q, b].map(|c| c.clamp(0.0, 1.0)));
        }
    }
    Some(out)
}

/// The colour one would name this cover by. The most common one calls a blue
/// cover with a dark sky black, so here a strong colour counts for more than the
/// room it takes.
pub fn lead(palette: &CoverPalette) -> Lead {
    let Some(points) = points(&palette.thumbhash) else {
        return Lead::new(palette.background.map(|c| f32::from(c) / 255.0));
    };
    let mut hues = [(0.0f32, 0.0f32, [0.0f32; 3]); HUES];
    for rgb in points {
        let tone = lch(rgb);
        let (weight, count, sum) = &mut hues[hue_of(tone) as usize];
        *weight += 0.22 + 9.0 * tone[1].min(0.16);
        *count += 1.0;
        (0..3).for_each(|i| sum[i] += rgb[i]);
    }
    let best = hues.iter().max_by(|a, b| a.0.total_cmp(&b.0)).expect("there are hues");
    Lead::new(best.2.map(|c| c / best.1))
}

// ---------------------------------------------------------------- genre

/// Genres that belong together, by words in their names. The first that fits
/// has it, so what is told from a word of another stands before that.
const FAMILIES: [(&str, &[&str]); 16] = [
    ("Soundtrack", &["soundtrack", "score", "musical", "film", "game"]),
    ("Metal", &["metal", "djent"]),
    ("Alternative", &["alternative", "indie", "shoegaze", "grunge"]),
    ("New Wave", &["new wave", "post-punk", "post punk"]),
    ("Punk", &["punk", "hardcore"]),
    ("Reggae", &["reggae", "ska", "dancehall"]),
    ("Electronic", &["electro", "techno", "house", "trance", "ambient", "trip-hop", "trip hop", "synth", "idm", "dance", "dubstep", "drum & bass", "drum and bass", "downtempo"]),
    ("Hip-Hop", &["hip-hop", "hip hop", "rap", "trap"]),
    ("Jazz", &["jazz", "fusion", "swing", "bebop", "big band"]),
    ("Soul & Funk", &["soul", "funk", "r&b", "rnb", "rhythm and blues", "motown", "disco"]),
    ("Blues", &["blues"]),
    ("Classical", &["classical", "baroque", "opera", "orchestral", "chamber"]),
    ("Folk & Country", &["folk", "country", "americana", "bluegrass", "singer/songwriter", "singer-songwriter"]),
    ("World", &["world", "latin", "bossa", "samba", "afro", "celtic"]),
    ("Rock", &["rock", "psychedelic"]),
    ("Pop", &["pop", "easy listening", "vocal"]),
];
const OTHER: &str = "Other";

/// The place of a genre's family. `name` is folded. Every word has to begin where
/// a word does: "rap" is not in "therapy".
fn family(name: &str) -> usize {
    let begins = |word: &str| {
        name.match_indices(word).any(|(i, _)| !name[..i].chars().next_back().is_some_and(char::is_alphanumeric))
    };
    FAMILIES.iter().position(|(_, words)| words.iter().any(|w| begins(w))).unwrap_or(FAMILIES.len())
}

/// What most songs of a record are, by the first genre of each.
fn genre(album: &AlbumRow, s: &Snapshot) -> Option<Arc<str>> {
    let mut counts: Vec<(Arc<str>, usize)> = Vec::new();
    for name in album.tracks.iter().filter_map(|&t| s.tracks[t as usize].genre.as_ref()) {
        let first = name.split([';', '\0']).next().unwrap_or_default().trim();
        if first.is_empty() || first.eq_ignore_ascii_case("unknown") {
            continue;
        }
        match counts.iter_mut().find(|(g, _)| g.eq_ignore_ascii_case(first)) {
            Some((_, n)) => *n += 1,
            None if first.len() == name.len() => counts.push((name.clone(), 1)),
            None => counts.push((first.into(), 1)),
        }
    }
    let most = counts.iter().map(|(_, n)| *n).max()?;
    counts.into_iter().find(|(_, n)| *n == most).map(|(g, _)| g)
}

// ---------------------------------------------------------------- facts

/// The year a record is filed by: when the music first came out.
pub fn year(album: &AlbumRow) -> Option<i32> {
    album.original_year.or(album.year).filter(|y| *y > 0)
}

fn minutes(ms: u64) -> u64 {
    ((ms + 30_000) / 60_000).max(1)
}

/// One fact of a record, as it stands under it.
#[derive(Clone, Debug, PartialEq)]
pub struct Fact {
    pub by: Filing,
    pub text: Arc<str>,
    /// The colour to show before its name.
    pub swatch: Option<[u8; 3]>,
}

/// The facts of `album`, and first of all its place in the alphabet. What is not
/// known of it is left out, unless the records are in order of just that: the
/// way back must not go away.
pub fn facts(album: &AlbumRow, s: &Snapshot, by: Filing) -> Vec<Fact> {
    let lead = album.palette.as_ref().map(lead);
    let text = |fact: Filing| -> Option<Arc<str>> {
        match fact {
            Filing::Title => Some("A–Z".into()),
            Filing::Year => year(album).map(|y| y.to_string().into()),
            Filing::Genre => genre(album, s),
            Filing::Colour => lead.map(|l| l.hue.word().into()),
            Filing::Length => (album.length_ms > 0).then(|| format!("{} min", minutes(album.length_ms)).into()),
        }
    };
    let known = |fact| {
        let text = text(fact).or_else(|| (fact == by).then(|| fact.unknown().into()))?;
        Some(Fact { by: fact, text, swatch: lead.filter(|_| fact == Filing::Colour).map(|l| l.rgb) })
    };
    Filing::ALL.into_iter().filter_map(known).collect()
}

// ---------------------------------------------------------------- order

/// Records that stand together, and the word for them on the ruler.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub name: Arc<str>,
    pub first: usize,
    pub len: usize,
}

/// The ruler counts its marks in a byte.
const MAX_GROUPS: usize = 250;

/// Where each length begins, in minutes, and its word.
const LENGTHS: [(u64, &str); 9] = [
    (0, "Under 15 min"),
    (15, "15 min"),
    (30, "30 min"),
    (45, "45 min"),
    (60, "1 hour"),
    (75, "75 min"),
    (90, "90 min"),
    (120, "2 hours"),
    (180, "3 hours"),
];

/// All records in order of a fact, for one state of the library.
#[derive(Clone, Debug)]
pub struct Filed {
    pub by: Filing,
    pub generation: u64,
    pub order: Arc<Order>,
    pub groups: Arc<[Group]>,
    /// By album, the colour that each was filed by.
    colours: Option<Arc<[Option<Lead>]>>,
    /// The same by its cover, for the next state of the library: to look at
    /// thousands of covers takes several frames.
    leads: HashMap<CoverKey, Lead>,
}

impl Filed {
    /// `None` for the order that the library has already.
    pub fn new(by: Filing, s: &Snapshot) -> Option<Self> {
        Self::knowing(HashMap::new(), by, s)
    }

    /// The same order of another state of the library.
    pub fn renew(self, s: &Snapshot) -> Option<Self> {
        Self::knowing(self.leads, self.by, s)
    }

    fn knowing(known: HashMap<CoverKey, Lead>, by: Filing, s: &Snapshot) -> Option<Self> {
        let mut colours = None;
        let mut covers = HashMap::new();
        // Whatever is not known comes last, and what is the same stays in the
        // order of the titles: the sorts are stable.
        let mut rows: Vec<u32> = (0..s.albums.len() as u32).collect();
        let names: Vec<(usize, Arc<str>)> = match by {
            Filing::Title => return None,
            Filing::Year => {
                rows.sort_by_key(|&a| year(&s.albums[a as usize]).map_or((true, 0), |y| (false, y)));
                let decade = |a: &AlbumRow| year(a).map(|y| y.div_euclid(10) * 10);
                let name = |d: Option<i32>| d.map_or(by.unknown().into(), |d| format!("{d}s").into());
                runs(&rows, |a| decade(&s.albums[a as usize]), name)
            }
            Filing::Genre => {
                let mut known: HashMap<Arc<str>, (usize, Arc<str>)> = HashMap::new();
                let keys: Vec<Option<(usize, Arc<str>)>> = s
                    .albums
                    .iter()
                    .map(|a| {
                        let place = |g: &Arc<str>| {
                            let folded = fold(g);
                            (family(&folded), folded.into())
                        };
                        genre(a, s).map(|g| known.entry(g).or_insert_with_key(place).clone())
                    })
                    .collect();
                let key = |a: u32| keys[a as usize].as_ref();
                rows.sort_by(|&a, &b| match (key(a), key(b)) {
                    // By the names of the families, and any others after them.
                    (Some(x), Some(y)) => family_name(x.0).cmp(&family_name(y.0)).then_with(|| x.1.cmp(&y.1)),
                    (x, y) => x.is_none().cmp(&y.is_none()),
                });
                let name = |f: Option<usize>| f.map_or(by.unknown(), |f| family_name(f).1).into();
                runs(&rows, |a| key(a).map(|k| k.0), name)
            }
            Filing::Colour => {
                let mut of = |a: &AlbumRow| {
                    let palette = a.palette.as_ref()?;
                    let Some(cover) = a.cover else { return Some(lead(palette)) };
                    let lead = known.get(&cover).copied().unwrap_or_else(|| lead(palette));
                    covers.insert(cover, lead);
                    Some(lead)
                };
                let leads: Arc<[Option<Lead>]> = s.albums.iter().map(&mut of).collect();
                rows.sort_by(|&a, &b| match (&leads[a as usize], &leads[b as usize]) {
                    (Some(x), Some(y)) => x.hue.cmp(&y.hue).then(x.light.total_cmp(&y.light)),
                    (x, y) => x.is_none().cmp(&y.is_none()),
                });
                let name = |h: Option<Hue>| h.map_or(by.unknown(), Hue::word).into();
                let names = runs(&rows, |a| leads[a as usize].map(|l| l.hue), name);
                colours = Some(leads);
                names
            }
            Filing::Length => {
                rows.sort_by_key(|&a| (s.albums[a as usize].length_ms == 0, s.albums[a as usize].length_ms));
                let step = |a: u32| {
                    let ms = s.albums[a as usize].length_ms;
                    // As it reads under the record, so 59:40 is an hour.
                    (ms > 0).then(|| LENGTHS.iter().rposition(|(from, _)| minutes(ms) >= *from).unwrap_or(0))
                };
                let name = |l: Option<usize>| l.map_or(by.unknown(), |l| LENGTHS[l].1).into();
                runs(&rows, step, name)
            }
        };
        let mut groups: Vec<Group> = Vec::new();
        for (first, name) in names {
            if let Some(last) = groups.last_mut() {
                last.len = first - last.first;
            }
            if groups.len() < MAX_GROUPS {
                groups.push(Group { name, first, len: 0 });
            }
        }
        if let Some(last) = groups.last_mut() {
            last.len = rows.len() - last.first;
        }
        let order = Arc::new(Order::from_rows(rows, s));
        Some(Self { by, generation: s.generation, order, groups: groups.into(), colours, leads: covers })
    }

    /// The group that the record at `slot` is in.
    pub fn group(&self, slot: usize) -> Option<usize> {
        self.groups.partition_point(|g| g.first <= slot).checked_sub(1)
    }

    /// The colour of `album` on the ruler, if that is what it is filed by.
    pub fn colour(&self, album: u32) -> Option<[u8; 3]> {
        Some((*self.colours.as_ref()?.get(album as usize)?)?.rgb)
    }

    /// What a press on the mark of a group does.
    pub fn hint(&self, group: usize) -> Option<String> {
        let name = &self.groups.get(group)?.name;
        Some(if **name == *self.by.unknown() {
            match self.by {
                Filing::Colour => "First album without a cover".into(),
                by => format!("First album without a {}", by.word()),
            }
        } else {
            match self.by {
                Filing::Year => format!("First album of the {name}"),
                Filing::Colour => format!("First {} cover", name.to_lowercase()),
                Filing::Length if group == 0 && name.starts_with("Under") => "Shortest album".into(),
                Filing::Length => format!("First album of {name} or more"),
                _ => format!("First album under {name}"),
            }
        })
    }
}

/// A family's name after whether it is a real one, for the order.
fn family_name(family: usize) -> (bool, &'static str) {
    FAMILIES.get(family).map_or((true, OTHER), |(name, _)| (false, name))
}

/// Where in `rows` the key changes, and the name that `name` has for it.
fn runs<K: PartialEq + Copy>(rows: &[u32], key: impl Fn(u32) -> K, name: impl Fn(K) -> Arc<str>) -> Vec<(usize, Arc<str>)> {
    let mut out = Vec::new();
    let mut last = None;
    for (slot, &row) in rows.iter().enumerate() {
        let k = key(row);
        if last != Some(k) {
            out.push((slot, name(k)));
            last = Some(k);
        }
    }
    out
}

// ---------------------------------------------------------------- places

/// Room around the word of a fact, and between two facts.
pub const FACT_PAD: (f32, f32) = (10.0, 6.0);
const FACT_GAP: f32 = 2.0;
/// The square of colour, and the room after it.
pub const SWATCH: (f32, f32) = (12.0, 7.0);

/// Height of the facts, which is that of their targets, and the space that they
/// take from the songs with the room above them.
pub fn facts_height(class: SizeClass) -> (f32, f32) {
    match class {
        SizeClass::Wide => (32.0, 34.0),
        SizeClass::Compact => (40.0, 40.0),
    }
}

/// A single cycling sort button replaces the facts in short windows.
pub const SHORT_SORT: f32 = 28.0;

/// Give the track list three rows before spending space on the facts.
pub fn with_facts(mut f: Frame) -> Option<Frame> {
    let tall = f.song_h + (f.cover - 144.0).max(0.0) >= 3.0 * f.row + facts_height(f.class).1;
    let space = if tall { facts_height(f.class).1 } else { SHORT_SORT };
    f.song_top += space;
    let end = f.index_top - f.index_gap_above();
    // On short windows the native drag region can cost part of the third
    // row. Only there shrink below 84, and only for complete rows, never
    // for extra padding.
    let least = if crate::layout::DRAG_HEIGHT > 0.0 { 64.0 } else { 84.0 };
    let missing = 3.0 * f.row - (end - f.song_top);
    let preferred = (missing + 6.0).min(f.cover - 84.0);
    let required = if !tall && f.class == SizeClass::Compact {
        missing.min(f.cover - least)
    } else {
        0.0
    };
    let short = preferred.max(required).max(0.0).ceil();
    if short > 0.0 {
        f.cover -= short;
        f.cap_top -= short;
        f.song_top -= short;
        f.ref_h = f.ref_h.min((0.10 * f.cover).round());
    }
    f.song_h = end - f.song_top;
    (f.song_h >= 3.0 * f.row).then_some(f)
}

/// Left edge and width of each fact in the middle of a column at `left` that is
/// `room` wide, for facts of these `widths`. The fact at `gives` is cut if they
/// do not all fit.
pub fn place_facts(widths: &[f32], gives: Option<usize>, left: f32, room: f32, class: SizeClass) -> Vec<(f32, f32)> {
    let pad = if class == SizeClass::Wide { FACT_PAD.0 } else { FACT_PAD.1 };
    let mut boxes: Vec<f32> = widths.iter().map(|w| w.ceil() + 2.0 * pad).collect();
    let gaps = FACT_GAP * boxes.len().saturating_sub(1) as f32;
    let over = boxes.iter().sum::<f32>() + gaps - room;
    if let Some(i) = gives.filter(|_| over > 0.0) {
        boxes[i] = (boxes[i] - over).max(2.0 * pad + 20.0);
    }
    let mut x = left + (room - boxes.iter().sum::<f32>() - gaps) / 2.0;
    boxes
        .into_iter()
        .map(|w| {
            let at = (x, w);
            x += w + FACT_GAP;
            at
        })
        .collect()
}

/// Which marks of the ruler show and where each begins, for targets of `widths`
/// that begin at `starts`. The ones in `always` come first, then the largest
/// groups; what would lie over one of those is left out. A mark never stands
/// anywhere but at its records, except to stay inside `left..right`.
pub fn place_marks(widths: &[f32], starts: &[f32], groups: &[Group], always: &[usize], (left, right): (f32, f32)) -> Vec<(usize, f32)> {
    let mut wanted: Vec<usize> = (0..groups.len()).collect();
    wanted.sort_by_key(|i| (always.iter().position(|a| a == i).unwrap_or(usize::MAX), std::cmp::Reverse(groups[*i].len)));
    let mut out: Vec<(usize, f32)> = Vec::new();
    for i in wanted {
        let x = starts[i].min(right - widths[i]).max(left);
        if out.iter().all(|&(k, at)| x + widths[i] <= at || at + widths[k] <= x) {
            out.push((i, x));
        }
    }
    out.sort_unstable_by_key(|(i, _)| *i);
    out
}
