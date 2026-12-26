//! The Songs table without a window: the keys its headers sort by, the one
//! order it shows, the selection in that order, and where rows and columns
//! stand.
//!
//! Nothing sorts here on its own. [`SongsState::sort`] hands out a job for a
//! worker, and [`SongsState::finish`] takes its result, unless a newer job is
//! out. An order and the way back from a song to its row are one immutable
//! [`SongsTable`] over the library it was sorted from, so what is on screen
//! always belongs together.

use std::collections::HashSet;
use std::ops::Range;
use std::sync::Arc;

use phlow_audio::{QueueItem, QueueKey};
use phlow_library::{AlbumRow, Column, DEFAULT_SONGS_ORDER, Snapshot, SortKey, TrackId, TrackRow};

use crate::header::Rect;
use crate::layout::{Frame, SizeClass};
use crate::state::Key;
use crate::wall::{Part, colour_key, parts};

/// The columns of the table, from the left.
pub const COLUMNS: [Column; 5] = [Column::Title, Column::Artist, Column::Album, Column::Year, Column::Duration];

/// Headers that can sort together.
pub const MOST_KEYS: usize = 4;

/// Narrower windows show a song in two lines.
pub const TWO_LINES_BELOW: f32 = 640.0;

/// `m:ss`, or `h:mm:ss` from an hour on.
pub fn format_duration(ms: u64) -> String {
    let s = ms / 1000;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// A click on the header of `column`. It sorts by that column, the other way
/// round if it was the first key already. With `shift` it comes after the keys
/// there are, or turns around in its place.
pub fn click_header(keys: &mut Vec<SortKey>, column: Column, shift: bool) {
    let at = keys.iter().position(|k| k.column == column);
    match at {
        Some(i) if shift => keys[i].descending = !keys[i].descending,
        None if shift && keys.len() < MOST_KEYS => keys.push(SortKey { column, descending: false }),
        _ if shift => {}
        _ => *keys = vec![SortKey { column, descending: at == Some(0) && !keys[0].descending }],
    }
}

/// `keys`, and then the library's own order for songs that are equal in them.
fn with_ties(keys: &[SortKey]) -> Vec<SortKey> {
    let rest = DEFAULT_SONGS_ORDER.iter().filter(|d| keys.iter().all(|k| k.column != d.column));
    keys.iter().chain(rest).copied().collect()
}

// ---------------------------------------------------------------- order

/// The songs of one library in one order.
#[derive(Debug)]
pub struct SongsTable {
    snap: Arc<Snapshot>,
    /// Songs by row, and rows by song, as places in `snap.tracks`.
    order: Vec<u32>,
    /// [`NOWHERE`] for a song that the table was narrowed to leave out.
    rows: Vec<u32>,
    /// For the wall over the table: what the order is divided into, and how many
    /// records the songs are from. Empty without a wall.
    parts: Vec<Part>,
    records: usize,
    /// Which sort this came from.
    rev: u64,
}

const NOWHERE: u32 = u32::MAX;

/// What a table shows besides the order of its headers.
#[derive(Clone, Debug, Default)]
struct Sight {
    /// There is a wall over it.
    wall: bool,
    /// By the colours of the covers, and not by the headers.
    by_colour: bool,
    /// Only these songs.
    only: Option<Arc<HashSet<TrackId>>>,
}

impl SongsTable {
    /// Sorts the songs of `snap`. For a worker.
    pub fn sorted(snap: Arc<Snapshot>, keys: &[SortKey]) -> Self {
        Self::seen(snap, keys, &Sight::default(), 0)
    }

    fn seen(snap: Arc<Snapshot>, keys: &[SortKey], sight: &Sight, rev: u64) -> Self {
        let mut order = snap.sorted_tracks(&with_ties(keys));
        if let Some(only) = &sight.only {
            order.retain(|song| only.contains(&snap.tracks[*song as usize].id));
        }
        if sight.by_colour {
            let colours: Vec<_> = snap.albums.iter().map(colour_key).collect();
            order.sort_by_key(|song| colours[snap.tracks[*song as usize].album as usize]);
        }
        let mut rows = vec![NOWHERE; snap.tracks.len()];
        for (row, &song) in order.iter().enumerate() {
            rows[song as usize] = row as u32;
        }
        let mut table = Self { snap, order, rows, parts: Vec::new(), records: 0, rev };
        if sight.wall {
            let albums: HashSet<u32> = table.order.iter().map(|song| table.snap.tracks[*song as usize].album).collect();
            table.records = albums.len();
            table.parts = parts(&table, keys, sight.by_colour);
        }
        table
    }

    /// The named stretches of the order, for the wall.
    pub fn parts(&self) -> &[Part] {
        &self.parts
    }

    /// How many records the songs are from, for the wall.
    pub fn records(&self) -> usize {
        self.records
    }

    /// Songs in the library, of which the table may show only some.
    pub fn of(&self) -> usize {
        self.snap.tracks.len()
    }

    /// Which sort this came from: no two tables of a run have the same.
    pub fn rev(&self) -> u64 {
        self.rev
    }

    /// For every row the place of its song on its record, from 0.
    pub fn places(&self) -> Vec<u32> {
        let mut places = vec![0; self.snap.tracks.len()];
        for album in &self.snap.albums {
            for (place, song) in album.tracks.iter().enumerate() {
                places[*song as usize] = place as u32;
            }
        }
        self.order.iter().map(|song| places[*song as usize]).collect()
    }

    pub fn len(&self) -> usize {
        self.order.len()
    }

    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    pub fn song(&self, row: usize) -> &TrackRow {
        &self.snap.tracks[self.order[row] as usize]
    }

    pub fn album(&self, row: usize) -> &AlbumRow {
        &self.snap.albums[self.song(row).album as usize]
    }

    /// Stamp of the library the songs are from.
    pub fn generation(&self) -> u64 {
        self.snap.generation
    }

    /// Where the song stands, if it is in the library.
    pub fn row(&self, id: TrackId) -> Option<usize> {
        self.snap.track_by_id(id).map(|song| self.rows[song as usize]).filter(|row| *row != NOWHERE).map(|row| row as usize)
    }

    /// The whole table as a queue, with `keys` that were reserved for it. For a
    /// worker.
    pub fn queue(&self, keys: impl Iterator<Item = QueueKey>) -> Vec<QueueItem> {
        let songs = self.order.iter().map(|&song| &self.snap.tracks[song as usize]);
        songs.zip(keys).map(|(t, key)| QueueItem { key, track: t.id, path: t.path.clone() }).collect()
    }
}

/// A sort to run on a worker.
#[derive(Debug)]
pub struct SortJob {
    rev: u64,
    snap: Arc<Snapshot>,
    keys: Vec<SortKey>,
    sight: Sight,
}

impl SortJob {
    pub fn run(self) -> Sorted {
        Sorted { rev: self.rev, table: SongsTable::seen(self.snap, &self.keys, &self.sight, self.rev) }
    }
}

/// What a [`SortJob`] came to.
#[derive(Debug)]
pub struct Sorted {
    rev: u64,
    table: SongsTable,
}

/// A stretch of the table that somebody kept, leaving out the rest.
#[derive(Clone, Debug)]
pub struct Kept {
    pub label: Arc<str>,
    songs: Arc<HashSet<TrackId>>,
    /// Where the table was before, to go back to.
    pub before: Stand,
}

/// A place in the table: how far it was scrolled, in what order, and the
/// selected song.
#[derive(Clone, Debug, PartialEq)]
pub struct Stand {
    pub scroll: f64,
    pub selected: Option<TrackId>,
    keys: Vec<SortKey>,
    by_colour: bool,
    generation: u64,
}

/// What the Songs view shows and what is selected in it.
#[derive(Clone, Debug, Default)]
pub struct SongsState {
    /// What the headers ask for. None is the library's own order.
    pub keys: Vec<SortKey>,
    pub selected: Option<TrackId>,
    /// The first whole row in view, and how many rows a page has.
    pub first: usize,
    pub page: usize,
    table: Option<Arc<SongsTable>>,
    /// Which sort is the newest.
    rev: u64,
    /// Whether a wall is over the table. The rest is empty without one.
    pub wall: bool,
    /// While the covers' colours sort: what the headers asked for before.
    colour: Option<Vec<SortKey>>,
    /// What was kept, each out of the one before it.
    kept: Vec<Kept>,
}

impl SongsState {
    /// The order on screen.
    pub fn table(&self) -> Option<&Arc<SongsTable>> {
        self.table.as_ref()
    }

    /// A header was clicked; see [`click_header`]. Needs a sort.
    pub fn click(&mut self, column: Column, shift: bool) {
        self.colour = None;
        click_header(&mut self.keys, column, shift);
    }

    /// Whether the colours of the covers sort.
    pub fn by_colour(&self) -> bool {
        self.colour.is_some()
    }

    /// Sorts by the colours of the covers, or as before. Needs a sort.
    pub fn turn_colour(&mut self) {
        match self.colour.take() {
            Some(keys) => self.keys = keys,
            None => self.colour = Some(std::mem::take(&mut self.keys)),
        }
    }

    /// What was kept, each out of the one before it.
    pub fn kept(&self) -> &[Kept] {
        &self.kept
    }

    /// Keeps only the songs of `ranges`, which are called `label`. The table was
    /// scrolled to `scroll`. Needs a sort. Returns whether that leaves anything
    /// out, and anything over.
    pub fn keep(&mut self, label: &str, ranges: &[Range<usize>], scroll: f64) -> bool {
        let Some(table) = &self.table else { return false };
        let rows = ranges.iter().cloned().flatten().filter(|row| *row < table.len());
        let songs: HashSet<TrackId> = rows.map(|row| table.song(row).id).collect();
        if songs.is_empty() || songs.len() == table.len() {
            return false;
        }
        let before = self.stand(table.generation(), scroll);
        self.kept.push(Kept { label: label.into(), songs: Arc::new(songs), before });
        true
    }

    /// Takes back the last of what was kept, or all of it. Needs a sort. Returns
    /// where the table was before.
    pub fn widen(&mut self, all: bool) -> Option<Stand> {
        let to = if all { 0 } else { self.kept.len().checked_sub(1)? };
        self.kept.drain(to..).next().map(|kept| kept.before)
    }

    /// Whether the table on screen has the rows that it had at `stand`.
    pub fn stands_as(&self, stand: &Stand) -> bool {
        let generation = self.table.as_ref().map_or(0, |t| t.generation());
        self.stand(generation, stand.scroll) == Stand { selected: self.selected, ..stand.clone() }
    }

    fn stand(&self, generation: u64, scroll: f64) -> Stand {
        let (keys, by_colour) = (self.keys.clone(), self.by_colour());
        Stand { scroll, selected: self.selected, keys, by_colour, generation }
    }

    /// The table without a wall: all songs, by the headers.
    pub fn forget_wall(&mut self) {
        self.wall = false;
        self.kept.clear();
        if self.by_colour() {
            self.turn_colour();
        }
    }

    /// The sort of `snap` by the keys there are now. Results of earlier ones do
    /// not count any more.
    pub fn sort(&mut self, snap: &Arc<Snapshot>) -> SortJob {
        self.rev += 1;
        let only = self.kept.last().map(|kept| kept.songs.clone());
        let sight = Sight { wall: self.wall, by_colour: self.by_colour(), only };
        SortJob { rev: self.rev, snap: snap.clone(), keys: self.keys.clone(), sight }
    }

    /// Shows what a worker sorted, if nothing newer was asked for. Returns
    /// whether it does, and the table that is of no more use: freeing a large
    /// one takes time.
    pub fn finish(&mut self, done: Sorted) -> (bool, Option<Arc<SongsTable>>) {
        let table = Arc::new(done.table);
        if done.rev != self.rev {
            return (false, Some(table));
        }
        self.selected = self.selected.filter(|id| table.row(*id).is_some());
        (true, self.table.replace(table))
    }

    /// Selects a song that is on screen. Any other leaves things as they are.
    pub fn select(&mut self, id: TrackId) {
        if self.table.as_ref().is_some_and(|t| t.row(id).is_some()) {
            self.selected = Some(id);
        }
    }

    /// The row of the selected song.
    pub fn selected_row(&self) -> Option<usize> {
        self.table.as_ref()?.row(self.selected?)
    }

    /// Moves the selection by a key, from the first row in view if there is
    /// none. Returns whether it moved.
    pub fn step(&mut self, key: Key) -> bool {
        let Some(last) = self.table.as_ref().and_then(|t| t.len().checked_sub(1)) else { return false };
        let from = self.selected_row();
        let page = self.page.max(1);
        let to = match (key, from) {
            (Key::Home, _) => 0,
            (Key::End, _) => last,
            (Key::Up | Key::Down | Key::PageUp | Key::PageDown, None) => self.first.min(last),
            (Key::Up, Some(row)) => row.saturating_sub(1),
            (Key::Down, Some(row)) => (row + 1).min(last),
            (Key::PageUp, Some(row)) => row.saturating_sub(page),
            (Key::PageDown, Some(row)) => (row + page).min(last),
            _ => return false,
        };
        self.selected = self.table.as_ref().map(|t| t.song(to).id);
        from != Some(to)
    }
}

// ---------------------------------------------------------------- places

/// A column that sorts and has no header, with what its word and its sign take.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Want {
    pub column: Column,
    /// Its place among the keys. With too little room the later ones give way.
    pub rank: usize,
    pub word: f32,
    pub sign: f32,
}

/// Where the value of a column stands in a row, from the table's left edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cell {
    pub column: Column,
    pub x: f32,
    pub w: f32,
    /// Figures stand at the right end.
    pub right: bool,
    /// The line of the row, from the top.
    pub line: u8,
}

/// Where everything of the table stands in a window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sheet {
    pub two_lines: bool,
    /// The raised surface, in window coordinates.
    pub panel: Rect,
    /// Height of the headers at its top.
    pub head: f32,
    /// What the rows are seen through, under the headers.
    pub list: Rect,
    pub row: f32,
    /// The sign of the song that plays: its left edge and its size.
    pub sign: (f32, f32),
}

/// Space over the first row.
const ABOVE: f32 = 4.0;
/// Space between columns.
const GAP: f32 = 20.0;
/// Width of a header over rows of two lines.
const HEAD: f32 = 68.0;
/// Widths of the columns of figures.
const FIGURES: [f32; 2] = [56.0, 60.0];
/// What titles, artists and albums take of the rest.
const SHARES: [f32; 3] = [0.42, 0.28, 0.30];
/// What is clear at the right of every row, for the thumb beside it.
const THUMB_ROOM: f32 = 24.0;
/// From the surface's edges to the mark of the selected row, and at the right
/// when a thumb stands there.
const INSET: f32 = 6.0;
const INSET_THUMB: f32 = 14.0;
/// Lengths of the fades at both ends of the rows.
const FADES: (f32, f32) = (12.0, 20.0);
/// Between a header's word and its sort sign.
pub const SIGN_GAP: f32 = 5.0;
/// Least space beside a header that was squeezed in.
const TIGHT: f32 = 10.0;

/// The fades at the ends of rows that are scrolled to `pos`, with `below` more
/// to come.
pub fn fades(pos: f64, below: f32) -> (f32, f32) {
    (pos.min(f64::from(FADES.0)) as f32, below.min(FADES.1))
}

impl Sheet {
    pub fn new(f: &Frame) -> Self {
        let wide = f.class == SizeClass::Wide;
        let two_lines = f.w < TWO_LINES_BELOW;
        // As wide as the deck where that is enough for five columns.
        let side = match () {
            _ if wide => 32.0,
            _ if two_lines => 12.0,
            _ => 16.0,
        };
        let w = (f.w - 2.0 * side).clamp(0.0, 1216.0);
        let (top, under) = if wide { (84.0, 16.0) } else { (72.0, 12.0) };
        let top = f32::max(top, f.header_top() + f.header_button() + 14.0);
        let (head, row) = (36.0, if two_lines { 56.0 } else { 32.0 });
        let panel = Rect { x: (f.w - w) / 2.0, y: top, w, h: (f.player_top - f.apart - under - top).max(head + row + 8.0) };
        // Off the rounded corners, so that the selection never crosses them.
        let list = Rect { y: top + head, h: panel.h - head - 8.0, ..panel };
        let sign = if two_lines { (10.0, 14.0) } else { (14.0, 16.0) };
        Self { two_lines, panel, head, list, row, sign }
    }

    /// The same table, `by` pixels shorter at its end. One row always stays.
    pub fn shortened(self, by: f32) -> Self {
        let by = by.min(self.list.h - self.row).max(0.0);
        let cut = |r: Rect| Rect { h: r.h - by, ..r };
        Self { panel: cut(self.panel), list: cut(self.list), ..self }
    }

    /// The same table, starting `by` pixels lower.
    pub fn lowered(self, by: f32) -> Self {
        let down = |r: Rect| Rect { y: r.y + by, h: r.h - by, ..r };
        Self { panel: down(self.panel), list: down(self.list), ..self }
    }

    /// From the surface's left and right edge to the mark of the selected row.
    pub fn mark(&self, thumb: bool) -> (f32, f32) {
        (INSET, if thumb { INSET_THUMB } else { INSET })
    }

    /// Headers for `wants`, which have none, in the free space from `from` to
    /// `to`, and whether each has its word. With too little room the words go
    /// first, the ones of later keys before others, and then the later keys.
    pub fn squeezed(&self, from: f32, to: f32, wants: &[Want]) -> Vec<(Cell, bool)> {
        let mut heads: Vec<(Want, bool)> = wants.iter().map(|w| (*w, true)).collect();
        let width = |(w, word): &(Want, bool)| w.sign + if *word { w.word + SIGN_GAP } else { 0.0 };
        let taken = |heads: &[(Want, bool)]| heads.iter().map(width).sum::<f32>();
        while !heads.is_empty() && taken(&heads) + (heads.len() + 1) as f32 * TIGHT > to - from {
            match heads.iter_mut().filter(|(_, word)| *word).max_by_key(|(w, _)| w.rank) {
                Some((_, word)) => *word = false,
                None => {
                    let last = heads.iter().map(|(w, _)| w.rank).max();
                    heads.retain(|(w, _)| Some(w.rank) != last);
                }
            }
        }
        let gap = ((to - from - taken(&heads)) / (heads.len() + 1) as f32).min(GAP);
        let mut x = from;
        let mut place = |head: &(Want, bool)| {
            let cell = Cell { column: head.0.column, x: x + gap, w: width(head), right: false, line: 0 };
            x = cell.x + cell.w;
            (cell, head.1)
        };
        heads.iter().map(&mut place).collect()
    }

    /// The headers. Over rows of two lines there is one for each thing that shows.
    pub fn heads(&self) -> Vec<Cell> {
        let mut cells = self.cells();
        if self.two_lines {
            let [title, artist, time] = &mut cells[..] else { unreachable!("a title, an artist and a time") };
            title.w = HEAD;
            (artist.x, artist.w) = (title.x + HEAD + GAP, HEAD);
            time.line = 0;
            artist.line = 0;
        }
        cells
    }

    /// The columns that show, from the left.
    pub fn cells(&self) -> Vec<Cell> {
        let w = self.panel.w;
        let left = self.sign.0 + self.sign.1 + if self.two_lines { 8.0 } else { 12.0 };
        let right = THUMB_ROOM;
        let [title, artist, album, year, time] = COLUMNS;
        let time = Cell { column: time, x: w - right - FIGURES[1], w: FIGURES[1], right: true, line: 0 };
        let text = |column, x, w| Cell { column, x, w, right: false, line: 0 };
        if self.two_lines {
            let time = Cell { line: 1, ..time };
            let artist = Cell { line: 1, ..text(artist, left, (time.x - GAP / 2.0 - left).max(0.0)) };
            return vec![text(title, left, (w - right - left).max(0.0)), artist, time];
        }
        let year = Cell { column: year, x: time.x - GAP - FIGURES[0], w: FIGURES[0], right: true, line: 0 };
        let rest = (year.x - left - 3.0 * GAP).max(0.0);
        let mut x = left;
        let mut next = |column, share: f32| {
            let cell = text(column, x, rest * share);
            x += cell.w + GAP;
            cell
        };
        vec![next(title, SHARES[0]), next(artist, SHARES[1]), next(album, SHARES[2]), year, time]
    }

    /// Height of `n` rows.
    pub fn height(&self, n: usize) -> f64 {
        f64::from(ABOVE) + n as f64 * f64::from(self.row)
    }

    /// Top and bottom of row `i` in the content.
    pub fn span(&self, i: usize) -> (f64, f64) {
        (self.height(i), self.height(i + 1))
    }

    /// The rows of `n` that are in sight from `pos` on.
    pub fn visible(&self, pos: f64, n: usize) -> Range<usize> {
        let at = |y: f64| ((y - f64::from(ABOVE)) / f64::from(self.row)).max(0.0);
        let end = (at(pos + f64::from(self.list.h)).ceil() as usize).min(n);
        (at(pos).floor() as usize).min(end)..end
    }

    /// The first row that is whole with the list at `pos`.
    pub fn whole(&self, pos: f64) -> usize {
        ((pos - f64::from(ABOVE)) / f64::from(self.row) - 0.01).ceil().max(0.0) as usize
    }

    /// The row of `n` that `y` of the content is on.
    pub fn at(&self, y: f64, n: usize) -> Option<usize> {
        let row = (y - f64::from(ABOVE)) / f64::from(self.row);
        (row >= 0.0 && row < n as f64).then_some(row as usize)
    }

    /// Where the list scrolls to for row `i` in its middle.
    pub fn centre(&self, i: usize) -> f64 {
        let (top, bottom) = self.span(i);
        (top + bottom - f64::from(self.list.h)) / 2.0
    }
}
