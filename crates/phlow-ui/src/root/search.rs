//! Search in the window: the field that grows out of the header's magnifier,
//! the glass with what was found, and the covers, which meanwhile are only the
//! records found. It keeps the keyboard while it is open. A press beside it
//! closes it and is not one on the records it lies over; the deck and the rest
//! of the header still take theirs.

use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, AnyWindowHandle, App, BorderStyle, Bounds, Context, Corners, CursorStyle, DispatchPhase, ElementId, Entity,
    FocusHandle, Focusable, Hsla, InteractiveElement, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    ParentElement, Pixels, RenderImage, Role, ScrollEvent, SharedString, StatefulInteractiveElement, Styled, Window,
    canvas, div, fill, point, px, quad, size,
};
use phlow_library::{AlbumId, CoverKey, LibraryCmd, Order, SearchHits, SearchStamp, Snapshot, TrackId, prepare_find};
use phlow_theme::{TextStyle, Tokens};

use super::header_button::focus_rings;
use super::inlay::{layer_with_app, wheel};
use super::overlays::PanelSpot;
use super::queue::faded;
use super::stack::paint_flat;
use super::{Experiment, MISSING_ART, PhlowRoot, RoomField, Tip, hex, white};
use crate::artists::{Picture, newest_cover};
use crate::caption::sanitize_caption_line;
use crate::flat::{self, rim};
use crate::glass::{
    GlassKind, HOVER_FILL, ICON_SIZE, Panel, RoomSample, SEARCH_SIGN, glass_panel, hsla, icon_white, paint_bitmap,
    radius, results_scrim,
};
use crate::header::{Control, Rect};
use crate::icons::{Glyph, icon, paint_glyph};
use crate::inlay::{FADE, ListScroll, TOP_FADE};
use crate::layout::Frame;
use crate::search::{
    EscapeOutcome, HIT_ROW_HEIGHT, Hit, HitId, NO_MATCH_LABEL, SearchMotion, SearchMotionSample, SearchSession,
    field_between, field_parts, field_rect, highlight_range, hit_id, results_drop,
};
use crate::stack::MotionStyle;
use crate::state::{Action, Focus, View};
use crate::text::{BODY_TRACKING, Line, Look, MARK_WEIGHT, PLAIN_WEIGHT, fit_line, fit_marked, full_line};
use crate::text_input::{ActiveOption, TextInput, TextInputEvent, TextInputStyle};

/// The cover in a row, or the place of the person: how far in it stands, its
/// side and its corners.
const THUMB: (f32, f32, f32) = (10.0, 32.0, 4.0);
/// The person in that place.
const PERSON: f32 = 18.0;
/// Space left of the words of a row, and right of them.
const WORDS: (f32, f32) = (54.0, 10.0);
/// The cover, and the person, of the best guess.
const BEST_THUMB: f32 = 60.0;
const BEST_PERSON: f32 = 30.0;
/// The name in it: size and line height.
const BEST_NAME: (f32, f32) = (19.0, 26.0);
/// The line under letters that were typed otherwise: colour, height, and how
/// far under the letters.
const CORRECTED: (u32, f32, f32) = (0xF2B65C, 1.5, 2.5);
const ROW_RADIUS: f32 = 8.0;
/// The white bar in the row that Enter takes: how far in it stands, its width,
/// height and corners.
const BAR: (f32, f32, f32, f32) = (4.0, 2.0, 18.0, 1.0);
/// The light edge of a cover.
const COVER_EDGE: f32 = 0x21 as f32 / 255.0;
/// The cross that closes search.
const CLOSE_ICON: f32 = 17.0;
/// The words that nothing was found: size and line height.
const NONE: (f32, f32) = (15.0, 22.0);
/// White fill of the cross while it is pressed.
const PRESSED: f32 = 0.14;
/// The line around the field while it is open.
const RING: (u32, f32) = (0xC1F5EC, 0x5C as f32 / 255.0);
/// Logical pixels per line of a notched wheel: a notch moves two rows.
const LINE: f32 = 32.0;

mod hear;
mod ranked;

pub(super) use hear::Then;

/// A row of what was found, set for the room it has.
pub(super) struct Row {
    id: ElementId,
    hit: Option<HitId>,
    /// All that it says, in one line.
    pub(super) name: SharedString,
    label: Line,
    /// The album of a song, with its artist too if it looks like another. The
    /// artist of an album that looks like another.
    pub(super) under: Option<Line>,
    /// What can be read of it.
    #[cfg(test)]
    pub(super) beneath: String,
    cover: Option<CoverKey>,
    /// Stands in for the cover while it loads.
    tone: [u8; 3],
    /// Where letters stand that were typed otherwise.
    pub(super) corrected: Vec<(f32, f32)>,
    /// A song that can be heard from here.
    song: Option<TrackId>,
}

/// What the rows were set for: the answer, theme, scale, the list's width.
type Set = (u64, u64, f32, f32, bool);

pub(super) struct Search {
    /// One for as long as the library's engine runs, which counts its queries.
    pub(super) session: SearchSession,
    pub(super) field: Entity<TextInput>,
    /// Focus of the field.
    pub(super) focus: FocusHandle,
    /// Where it is. An answer comes without a window.
    window: AnyWindowHandle,
    pub(super) scroll: ListScroll,
    motion: SearchMotion,
    /// When the results came up.
    dropped: Option<Instant>,
    /// What had the keyboard before.
    back: Option<FocusHandle>,
    /// How far the songs of a record were scrolled then, and whether they are
    /// to go there again.
    songs: Option<(AlbumId, f64)>,
    return_songs: bool,
    /// Tab led to the field, and nothing was typed since: it has a ring.
    pub(super) tabbed: bool,
    pub(super) rows: Vec<Rc<Row>>,
    /// That nothing was found, in words.
    pub(super) none: Option<Line>,
    set: Option<Set>,
    /// Counts the changes of what was found.
    version: u64,
    /// What was asked when it was found.
    found: String,
    /// What the field was dressed for: theme, compact, reduced motion.
    dressed: Option<(u64, bool, bool)>,
    pub(super) aside: hear::Aside,
    /// Every query that went to the library.
    #[cfg(test)]
    pub(super) asked: Vec<(SearchStamp, String)>,
}

impl Search {
    pub(super) fn new(field: Entity<TextInput>, generation: u64, window: &Window, cx: &App) -> Self {
        Self {
            session: SearchSession::new(generation),
            focus: field.focus_handle(cx),
            window: window.window_handle(),
            field,
            scroll: ListScroll::default(),
            motion: SearchMotion::closed(Instant::now()),
            dropped: None,
            back: None,
            songs: None,
            return_songs: false,
            tabbed: false,
            rows: Vec::new(),
            none: None,
            set: None,
            version: 0,
            found: String::new(),
            dressed: None,
            aside: hear::Aside::default(),
            #[cfg(test)]
            asked: Vec::new(),
        }
    }

    pub(super) fn sample(&self, now: Instant) -> SearchMotionSample {
        self.motion.sample(now)
    }

    /// Field and results are where they were going, at once.
    pub(super) fn arrive(&mut self, now: Instant) {
        self.motion.arrive(now);
        self.dropped = None;
    }

    /// Whether the field is more than the button in the header.
    pub(super) fn grown(&self, now: Instant) -> bool {
        self.session.is_open() || self.sample(now).width_t > 0.0
    }

    /// White alpha of the magnifier, which steps back as the field opens.
    pub(super) fn sign(&self, now: Instant) -> f32 {
        let rest = icon_white(true, false, false);
        rest + (SEARCH_SIGN - rest) * self.sample(now).width_t
    }

    /// Where the field is just now.
    pub(super) fn rect(&self, f: &Frame, now: Instant) -> Rect {
        field_between(f, self.sample(now).width_t)
    }
}

/// What `hit` says, for who cannot see it.
fn hit_name(hit: Hit, s: &Snapshot) -> SharedString {
    match hit {
        Hit::Album(a) => {
            let a = &s.albums[a as usize];
            format!("{}, album by {}", a.title, a.artist).into()
        }
        Hit::Artist(a) => format!("{}, artist", s.artists[a as usize].name).into(),
        Hit::Track(t) => {
            let t = &s.tracks[t as usize];
            format!("{}, song from {} by {}", t.title, s.albums[t.album as usize].title, t.artist).into()
        }
    }
}

/// The record whose cover stands beside `hit`.
fn hit_album(hit: Hit, s: &Snapshot) -> Option<u32> {
    match hit {
        Hit::Album(a) => Some(a),
        Hit::Artist(_) => None,
        Hit::Track(t) => Some(s.tracks[t as usize].album),
    }
}

/// The colour that is in the place of the picture beside `hit` until that is there.
fn hit_tone(hit: Hit, s: &Snapshot) -> [u8; 3] {
    let album = hit_album(hit, s).or_else(|| {
        let Hit::Artist(a) = hit else { return None };
        let artist = &s.artists[a as usize];
        let cover = newest_cover(s, artist, |_| false);
        artist.albums.iter().copied().find(|a| cover.is_some() && s.albums[*a as usize].cover == cover)
    });
    album.and_then(|a| s.albums[a as usize].palette.as_ref()).map_or(MISSING_ART, |p| p.background)
}

/// One row as it is painted.
struct Face {
    row: Rc<Row>,
    /// Height of the row.
    h: f32,
    /// The picture beside it, and that once it is made at its size.
    picture: Option<Picture>,
    thumb: Option<Arc<RenderImage>>,
    /// Its colour while Enter takes it.
    chosen: Option<Hsla>,
    label: Hsla,
    under: Hsla,
}

impl Face {
    fn paint(&self, b: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let scale = window.scale_factor();
        // Everything on whole device pixels, so that all rows are alike.
        let dev = |v: f32| (v * scale).round() / scale;
        let (left, middle) = (f32::from(b.left()), f32::from(b.center().y));
        if let Some(color) = self.chosen {
            let corners = Corners::all(px(if flat::on() { 2.0 } else { ROW_RADIUS }));
            window.paint_quad(fill(b, color).corner_radii(corners));
            let (at, w, h, r) = BAR;
            let at = point(px(dev(left + at)), px(dev(middle - h / 2.0)));
            window.paint_quad(fill(Bounds { origin: at, size: size(px(dev(w)), px(dev(h))) }, white(1.0)).corner_radii(px(r)));
        }
        let best = self.h > HIT_ROW_HEIGHT;
        let place = if best { BEST_THUMB } else { THUMB.1 };
        let square = |side: f32| {
            let (side, x) = (dev(side), left + THUMB.0 + (place - side) / 2.0);
            Bounds { origin: point(px(dev(x)), px(dev(middle - side / 2.0))), size: size(px(side), px(side)) }
        };
        if self.picture == Some(Picture::Sign) {
            let side = if best { BEST_PERSON } else { PERSON };
            paint_glyph(window, Glyph::Person, square(side).origin, side, white(SEARCH_SIGN));
        } else {
            let at = square(place);
            // A person is round among the records, as in the directory.
            let photo = matches!(self.picture, Some(Picture::Photo(_)));
            let corner = if photo { f32::from(at.size.width) / 2.0 } else { THUMB.2 };
            match &self.thumb {
                // Made for exactly these pixels.
                Some(image) => paint_bitmap(window, at, at, Corners::all(px(flat::corner(corner))), image),
                None => paint_flat(window, at, corner, 0.45, self.row.tone, self.picture.is_none().then_some([0xC6, 0xCF, 0xD1])),
            }
            window.paint_quad(quad(at, px(corner), gpui::transparent_black(), px(1.0), rim(COVER_EDGE), BorderStyle::Solid));
        }
        let under = self.row.under.as_ref();
        let mut y = middle - (self.row.label.height() + under.map_or(0.0, Line::height)) / 2.0;
        let words = left + WORDS.0 + place - THUMB.1;
        // Letters that were typed otherwise are not passed over in silence.
        let base = dev(y + self.row.label.baseline() + CORRECTED.2);
        for (from, to) in &self.row.corrected {
            let line = Bounds { origin: point(px(words + from), px(base)), size: size(px(to - from), px(dev(CORRECTED.1))) };
            window.paint_quad(fill(line, if flat::on() { self.label } else { hex(CORRECTED.0, 1.0) }).corner_radii(px(CORRECTED.1 / 2.0)));
        }
        for (line, color) in [(Some(&self.row.label), self.label), (under, self.under)] {
            let Some(line) = line else { continue };
            line.paint(window.pixel_snap_point(point(px(words), px(y))), color, window, cx);
            y += line.height();
        }
    }
}

impl PhlowRoot {
    // ------------------------------------------------------------ opening and closing

    pub(super) fn searching(&self) -> bool {
        self.search.session.is_open()
    }

    /// Opens search, or gives its field the keyboard if it is open.
    pub(super) fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.searching() {
            // It shows its records in the view.
            self.close_settings(window, cx);
            let now = Instant::now();
            self.cancel_stack(cx);
            self.let_go_ruler(cx);
            self.let_go_songs(cx);
            self.let_go_deck(cx);
            self.follow_stack();
            self.hints.pointer_down();
            let (listening, still, s) = (self.listening(), self.still(), &mut self.search);
            s.back = window.focused(cx);
            s.songs = self.inlay.turn.shown().map(|k| (k.album, self.inlay.scroll.exact()));
            s.return_songs = false;
            s.session.open(&mut self.browse, &self.snap);
            s.motion.set_open(true, now, still);
            self.sync_stack(now);
            if self.experiment(Experiment::Search) {
                // Its names are taken apart before the first letter is there.
                let snap = self.snap.clone();
                cx.background_executor().spawn(async move { prepare_find(&snap) }).detach();
            }
            if listening {
                self.light_room(Duration::ZERO, now, cx);
            }
        }
        let field = self.search.focus.clone();
        window.focus(&field, cx);
        cx.notify();
    }

    /// Escape: the first one empties the field, the next one closes it.
    pub(super) fn escape_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.stop_hearing(Then::Return, cx) {
            return;
        }
        let listening = self.listening();
        self.follow_stack();
        match self.search.session.escape(&mut self.browse, &self.snap) {
            EscapeOutcome::Ignored => {}
            EscapeOutcome::Cleared => {
                self.search.field.update(cx, |field, cx| field.set_text("", window, cx));
                self.search.return_songs = true;
                self.searched(cx);
            }
            EscapeOutcome::Closed => self.return_from_search(listening, window, cx),
        }
    }

    /// Closes search from a button or from outside, as if it had never been
    /// opened. Returns whether it was open.
    pub(super) fn leave_search(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let listening = self.listening();
        self.follow_stack();
        let left = self.search.session.cancel(&mut self.browse, &self.snap);
        if left {
            self.return_from_search(listening, window, cx);
        }
        left
    }

    /// Search closed and the place from before is there again: so is what had
    /// the keyboard.
    fn return_from_search(&mut self, listening: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.search.return_songs = true;
        self.fold_search(window, cx);
        self.searched(cx);
        if self.listening() != listening {
            self.light_room(Duration::ZERO, Instant::now(), cx);
        }
        let to = self.search.back.take();
        // The list of songs has it only with a song.
        let gone = |h: &FocusHandle| *h == self.inlay.focus && self.browse.focus != Focus::Row;
        let to = to.filter(|h| !gone(h)).unwrap_or_else(|| self.surface().clone());
        window.focus(&to, cx);
    }

    /// The field empties and folds up, and the results go.
    fn fold_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stop_hearing(Then::ReturnSoon, cx);
        self.search.tabbed = false;
        let still = self.still();
        self.search.motion.set_open(false, Instant::now(), still);
        self.search.field.update(cx, |field, cx| field.set_text("", window, cx));
        self.hints.forget(|tip| tip == Tip::CloseSearch);
        self.hovered = self.hovered.filter(|tip| *tip != Tip::CloseSearch);
    }

    /// The session changed: everything that shows what it found follows.
    fn searched(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        if !self.search.session.show_results_panel() {
            self.search.dropped = None;
            self.search.scroll.reset();
            self.search.found.clear();
            self.search.version += 1;
            if self.search.aside.is_on() {
                self.stop_hearing(Then::Return, cx);
            }
        }
        self.tell_option(cx);
        self.sync_stack(now);
        self.update_room(now, cx);
        cx.notify();
    }

    /// Tells screen readers what Enter would take.
    fn tell_option(&self, cx: &mut Context<Self>) {
        let session = &self.search.session;
        let option = session.active_hit().zip(session.selected()).map(|(hit, index)| ActiveOption {
            label: hit_name(hit, &self.snap),
            index,
            count: session.hits().len(),
        });
        self.search.field.update(cx, |field, cx| field.set_active_option(option, cx));
    }

    // ------------------------------------------------------------ asking

    /// What the field says. Once search is closed that means nothing.
    pub(super) fn on_search_field(
        &mut self,
        _: &Entity<TextInput>,
        e: &TextInputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.searching() {
            return;
        }
        match e {
            TextInputEvent::Changed(text) => {
                self.search.tabbed = false;
                self.search_for(text, cx);
            }
            TextInputEvent::Escape => self.escape_search(window, cx),
            TextInputEvent::Enter => {
                if let Some(index) = self.search.session.enter() {
                    self.choose_hit(index, window, cx);
                }
            }
            TextInputEvent::Up => self.step_hit(-1, cx),
            TextInputEvent::Down => self.step_hit(1, cx),
            TextInputEvent::Tab { back } => self.tab(*back, window, cx),
        }
    }

    pub(super) fn search_for(&mut self, text: &str, cx: &mut Context<Self>) {
        self.follow_stack();
        self.search.session.set_forgiving(self.experiment(Experiment::Search));
        let ask = self.search.session.set_query(text.to_owned(), &mut self.browse, &self.snap);
        if ask.is_none() {
            self.search.return_songs = true;
        }
        self.ask_library(ask);
        self.searched(cx);
    }

    fn ask_library(&mut self, ask: Option<LibraryCmd>) {
        let Some(ask) = ask else { return };
        #[cfg(test)]
        if let LibraryCmd::Search { stamp, query } | LibraryCmd::Find { stamp, query } = &ask {
            self.search.asked.push((*stamp, query.clone()));
        }
        self.library.send(ask);
    }

    /// The library found something. Only the answer to what is typed now counts.
    pub(super) fn search_answered(&mut self, stamp: SearchStamp, hits: &SearchHits, order: Arc<Order>, cx: &mut Context<Self>) {
        self.follow_stack();
        let up = self.search.session.show_results_panel();
        if !self.search.session.apply_results(stamp, hits, order, &mut self.browse, &self.snap) {
            return;
        }
        let s = &mut self.search;
        s.version += 1;
        s.return_songs = false;
        if !up {
            s.dropped = Some(Instant::now());
        }
        if s.session.query() == s.found {
            // The same question, asked of another library.
            self.reveal_hit();
        } else {
            s.found = s.session.query().to_owned();
            s.scroll.reset();
        }
        self.bring_hit();
        self.searched(cx);
        if self.search.session.entered() {
            let (view, window) = (cx.entity(), self.search.window);
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, cx| view.update(cx, |this, cx| this.take_entered(window, cx)));
            });
        }
    }

    /// Enter was pressed before this answer was there.
    fn take_entered(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self.search.session.take_entered() {
            self.choose_hit(index, window, cx);
        }
    }

    /// The library changed, and `browse` knows it already. What is typed is
    /// asked again.
    pub(super) fn search_adopts(&mut self, old: &Snapshot, cx: &mut Context<Self>) {
        let ask = self.search.session.on_snapshot(old, &self.snap, &mut self.browse);
        self.search.version += 1;
        if self.searching() {
            self.ask_library(ask);
            self.tell_option(cx);
        }
    }

    // ------------------------------------------------------------ choosing

    /// The keyboard goes `by` rows on.
    pub(super) fn step_hit(&mut self, by: isize, cx: &mut Context<Self>) {
        if self.search.session.step_selection(by).is_some() {
            self.reveal_hit();
            self.tell_option(cx);
            self.bring_hit();
            cx.notify();
        }
    }

    /// Shows all of the row that Enter takes.
    fn reveal_hit(&mut self) {
        let (w, h) = self.last_size;
        self.place_hits(&self.frame_now(w, h));
        if let Some(i) = self.search.session.selected() {
            let full = self.motion_style() == MotionStyle::Full;
            let rows = self.hit_layout();
            self.search.scroll.reveal(rows.top(i), rows.top(i + 1), full, Instant::now());
        }
    }

    /// Goes to what was found in row `index`. A song plays.
    fn choose_hit(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.follow_stack();
        let before = self.browse.view().clone();
        let found = self.search.session.hits().get(index).copied();
        if self.search.session.has_results() && matches!(found, Some(Hit::Track(_))) {
            // That plays instead of what played before.
            self.stop_hearing(Then::Stay, cx);
        }
        match self.search.session.activate_index(index, &mut self.browse, &self.snap) {
            Action::None => return,
            Action::PlayAlbum { album, from_track } => {
                self.play_album(album, from_track);
                if let Some(Hit::Track(t)) = found {
                    self.reveal_once_listed(self.snap.albums[album as usize].id, self.snap.tracks[t as usize].id);
                }
            }
            _ => {}
        }
        self.search.back = None;
        self.search.songs = None;
        self.fold_search(window, cx);
        self.searched(cx);
        self.arrived(&before, window, cx);
    }

    /// Where Tab goes from `at`: there are only the text and the cross.
    pub(super) fn tab_in_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let close = self.handle(Tip::CloseSearch);
        let field = close.is_focused(window);
        self.search.tabbed = field;
        window.focus(if field { &self.search.focus } else { &close }, cx);
        cx.notify();
    }

    /// A press anywhere, before anything hears it.
    fn search_pressed(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ((w, h), s) = (self.last_size, &self.search.session);
        let (x, y) = (e.position.x.into(), e.position.y.into());
        if self.on_experiments(x, y) {
            // They are compared while search is open.
            return;
        }
        let f = self.frame_now(w, h);
        // The panel of a ranked answer has a size of its own.
        let inside = s.show_results_panel() && self.search_left(&f, self.hit_layout().panel(&f)).contains(x, y);
        if !inside && s.is_open() && !self.search_left(&f, field_rect(&f, true)).contains(x, y) {
            self.leave_search(window, cx);
        }
    }

    // ------------------------------------------------------------ each frame

    /// Sizes the list for this frame.
    fn place_hits(&mut self, f: &Frame) {
        let rows = self.hit_layout();
        self.search.scroll.extent(rows.top(rows.count), rows.list(rows.panel(f)).h);
    }

    /// Advances search once a frame. Returns whether it needs another.
    pub(super) fn advance_search(&mut self, f: &Frame, now: Instant, cx: &mut Context<Self>) -> bool {
        let dress = (self.theme_rev, self.compact(f), self.still());
        if self.search.dressed != Some(dress) {
            self.search.dressed = Some(dress);
            let style = TextInputStyle::search(&self.theme, dress.1);
            self.search.field.update(cx, |field, cx| {
                field.set_style(style, cx);
                field.set_reduced_motion(dress.2, cx);
            });
        }
        if self.search.return_songs
            && let Some((album, at)) = self.search.songs
            && self.inlay.turn.live()
        {
            // The songs are those of the record from before again.
            self.search.return_songs = false;
            if self.inlay.turn.shown().is_some_and(|k| k.album == album) {
                self.inlay.scroll.place(at);
            }
        }
        self.place_hits(f);
        let rolls = self.search.scroll.step(now);
        rolls || self.search.sample(now).active || self.hits_shown(now).0 < 1.0
    }

    /// How far the results have come up: their opacity, and how far they are
    /// from their place.
    fn hits_shown(&self, now: Instant) -> (f32, f32) {
        match self.search.dropped.filter(|_| self.motion_style() == MotionStyle::Full) {
            Some(at) => results_drop(now.saturating_duration_since(at)),
            None => (1.0, 0.0),
        }
    }

    /// What stands beside a row: the cover of its record, or the picture that the artist
    /// has in the directory. Nothing for a record without a cover.
    pub(super) fn hit_picture(&self, row: &Row) -> Option<Picture> {
        match row.hit {
            Some(HitId::Artist(id)) => Some(self.snap.artist_by_id(id).map_or(Picture::Sign, |i| self.picture_at(i as usize))),
            _ => row.cover.filter(|key| !self.covers.is_missing(*key)).map(Picture::Record),
        }
    }

    /// The covers of what was found.
    pub(super) fn hit_covers(&self) -> Vec<CoverKey> {
        let mut out = Vec::new();
        for hit in self.search.session.hits() {
            let cover = match *hit {
                Hit::Artist(i) => match self.picture_at(i as usize) {
                    Picture::Photo(key) | Picture::Record(key) => Some(key),
                    Picture::Sign => None,
                },
                hit => hit_album(hit, &self.snap).and_then(|a| self.snap.albums[a as usize].cover),
            };
            out.extend(cover.filter(|key| !out.contains(key)));
        }
        out
    }

    /// The button that closes search, while there is one.
    pub(super) fn close_search_rect(&self, f: &Frame) -> Option<Rect> {
        self.searching().then(|| field_parts(f, self.search_left(f, self.search.rect(f, Instant::now()))).close)
    }

    // ------------------------------------------------------------ drawing

    /// What lies between search and the records: it lets the wheel through, and
    /// no press.
    pub(super) fn search_shield(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.searching().then(|| {
            let view = cx.entity();
            div()
                .id("search-outside")
                .absolute()
                .size_full()
                .block_mouse_except_scroll()
                // A tap on a touch screen is no press of a button.
                .on_click(cx.listener(|this, _, window, cx| {
                    this.leave_search(window, cx);
                }))
                .child(
                    canvas(
                        |_, _, _| {},
                        move |_, _, window, _| {
                            window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
                                if phase == DispatchPhase::Capture {
                                    view.update(cx, |this, cx| this.search_pressed(e, window, cx));
                                }
                            });
                        },
                    )
                    .absolute()
                    .size_0(),
                )
                .into_any_element()
        })
    }

    /// What is on the glass of the field, and the results under it.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn search_elements(
        &mut self,
        f: &Frame,
        scale: f32,
        room: &RoomSample,
        held: &[RoomField],
        tokens: &Tokens,
        now: Instant,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        // Over the listening view there is no header for it to fold into.
        if !self.search.grown(now) || self.listening() {
            return Vec::new();
        }
        let (open, t, rect) = (self.searching(), self.search.sample(now), self.search_left(f, self.search.rect(f, now)));
        let parts = field_parts(f, rect);
        let r = radius(&self.theme, GlassKind::Header, f.class);
        let place = |r: Rect| div().absolute().left(px(r.x)).top(px(r.y)).w(px(r.w)).h(px(r.h));
        let within = |r: Rect| Rect { x: r.x - rect.x, y: r.y - rect.y, ..r };
        let mut out = Vec::new();

        // Over the field, which cuts what is in it: the ring stands out of it.
        let close = self.close_search_button(parts.close, (r - 3.0).max(0.0), &t, tokens, window, cx);
        let field = place(rect).overflow_hidden().rounded(px(r)).id("search");
        let field = if self.is_flat() && open { field.bg(hsla(tokens.surface_base)) } else { field };
        if !open {
            // Only the cross is left to fade. The magnifier is the header's again.
            out.extend(close);
            return out;
        }
        let sign = place(within(parts.glyph)).flex().items_center().justify_center();
        let words = place(within(parts.text)).opacity(t.input_opacity).child(self.search.field.clone());
        out.push(
            field
                .role(Role::Search)
                .aria_label("Search")
                .occlude()
                .cursor(CursorStyle::IBeam)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        // Beside the letters it is still the field.
                        this.hints.pointer_down();
                        this.search.tabbed = false;
                        let field = this.search.focus.clone();
                        window.focus(&field, cx);
                        window.prevent_default();
                    }),
                )
                .capture_key_down(cx.listener(Self::queue_found))
                .on_key_down(cx.listener(Self::search_key))
                .child(sign.child(icon(Glyph::Search, ICON_SIZE, white(self.search.sign(now)))))
                .child(words)
                .into_any_element(),
        );
        let ring = Rect { x: rect.x - 1.0, y: rect.y - 1.0, w: rect.w + 2.0, h: rect.h + 2.0 };
        out.push(if self.is_flat() {
            // The line that one writes on.
            place(Rect { y: rect.y + rect.h - 2.0, h: 2.0, ..rect }).bg(white(1.0)).into_any_element()
        } else {
            place(ring).rounded(px(r + 1.0)).border_1().border_color(hex(RING.0, RING.1)).into_any_element()
        });
        if self.search.tabbed && self.search.focus.is_focused(window) && self.by_keyboard(window) {
            out.push(place(rect).children(focus_rings(r, hsla(tokens.focus_ring))).into_any_element());
        }
        out.extend(close);
        out.extend(self.results_panel(f, scale, room, held, tokens, now, window, cx));
        out
    }

    fn close_search_button(
        &self,
        rect: Rect,
        r: f32,
        t: &SearchMotionSample,
        tokens: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        (t.close_opacity > 0.0 || self.searching()).then_some(())?;
        let (tip, handle) = (Tip::CloseSearch, self.handle(Tip::CloseSearch));
        let color = white(icon_white(true, false, self.hovered == Some(tip)));
        let mut b = div()
            .id("search-close")
            .absolute()
            .left(px(rect.x))
            .top(px(rect.y))
            .size(px(rect.w))
            .rounded(px(r))
            .flex()
            .items_center()
            .justify_center()
            .opacity(t.close_opacity)
            .child(icon(Glyph::Close, CLOSE_ICON * t.close_scale, color));
        if self.searching() {
            b = b
                .track_focus(&handle)
                .role(Role::Button)
                .accessibility_id("search-close")
                .aria_label("Close search")
                .aria_keyshortcuts("Escape")
                .cursor(CursorStyle::Arrow)
                .hover(|s| s.bg(white(HOVER_FILL)))
                .active(|s| s.bg(white(PRESSED)))
                .on_hover(cx.listener(move |this, over: &bool, _, cx| this.hover_tip(tip, *over, cx)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        // The text keeps the keyboard.
                        this.hints.pointer_down();
                        window.prevent_default();
                        cx.stop_propagation();
                    }),
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.leave_search(window, cx);
                }));
        }
        if handle.is_focused(window) && self.by_keyboard(window) {
            b = b.children(focus_rings(r, hsla(tokens.focus_ring)));
        }
        Some(b.into_any_element())
    }

    /// The glass with what was found.
    #[allow(clippy::too_many_arguments)]
    fn results_panel(
        &mut self,
        f: &Frame,
        scale: f32,
        room: &RoomSample,
        held: &[RoomField],
        tokens: &Tokens,
        now: Instant,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.search.session.show_results_panel().then_some(())?;
        let layout = self.hit_layout();
        let (alpha, off) = self.hits_shown(now);
        let rest = self.search_left(f, layout.panel(f));
        let rect = Rect { y: rest.y + off, ..rest };
        let r = radius(&self.theme, GlassKind::Results, f.class);
        let overlay = self.overlay(&PanelSpot { kind: GlassKind::Results, rect: rest, radius: r }, scale, now, cx);
        let band = (rect.y / f.h.max(1.0), (rect.y + rect.h) / f.h.max(1.0));
        let scrim = results_scrim(&self.theme, &self.behind(room, held, band, tokens), band);
        let place = |r: Rect| div().absolute().left(px(r.x)).top(px(r.y)).w(px(r.w)).h(px(r.h));
        let glass = glass_panel(&Panel { kind: GlassKind::Results, radius: r, overlay, scrim }, room, &self.theme)
            .id("results-glass")
            .absolute()
            .left(px(rect.x))
            .top(px(rect.y))
            .w(px(rect.w))
            .h(px(rect.h));
        let list = layout.list(rect);
        let rows = self.hit_rows(list, scale, tokens, window, cx);
        let foot = layout.foot(rect).map(|at| self.hear_foot(at, tokens, now, window));
        // While an answer is waited for there is no word of it.
        let none = self.search.none.clone().filter(|_| self.search.session.is_no_match()).map(|line| {
            let color = hsla(tokens.text_secondary);
            place(list).id("no-match").role(Role::Status).aria_label(NO_MATCH_LABEL).child(layer_with_app(
                move |b, window, cx| {
                    let (x, y) = (b.center().x - px(line.width() / 2.0), b.center().y - px(line.height() / 2.0));
                    line.paint(window.pixel_snap_point(point(x, y)), color, window, cx);
                },
            ))
        });
        Some(
            div()
                .absolute()
                .size_full()
                .opacity(alpha)
                .child(glass)
                .child(
                    place(rect)
                        .id("results")
                        .role(Role::ListBox)
                        .accessibility_id("results")
                        .aria_label("Search results")
                        .occlude()
                        .on_scroll(cx.listener(|this, e: &ScrollEvent, _, cx| this.hits_scroll(e, cx)))
                        .on_any_mouse_down(cx.listener(|this, _, window, _| {
                            // The text keeps the keyboard.
                            this.hints.pointer_down();
                            window.prevent_default();
                        })),
                )
                .child(rows)
                .children(foot)
                .children(none)
                .into_any_element(),
        )
    }

    fn hits_scroll(&mut self, e: &ScrollEvent, cx: &mut Context<Self>) {
        let full = self.motion_style() == MotionStyle::Full;
        if !e.modifiers.control && wheel(&mut self.search.scroll, e, LINE, full, Instant::now()) {
            cx.notify();
        }
    }

    /// The rows in `list`.
    fn hit_rows(&mut self, list: Rect, scale: f32, tokens: &Tokens, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        self.set_hits(list.w, scale, window);
        let dev = |v: f32| (v * scale).round() / scale;
        let list = Rect { x: dev(list.x), y: dev(list.y), w: dev(list.w), h: dev(list.h) };
        let scroll = &self.search.scroll;
        let (pos, fades) = (dev(scroll.pos()), (dev(scroll.pos().min(TOP_FADE)), dev(scroll.below().min(FADE))));
        let (fresh, chosen) = (self.search.session.has_results(), self.search.session.active_hit().and(self.search.session.selected()));
        let rows = self.search.rows.clone();
        let (count, layout) = (rows.len(), self.hit_layout());
        let mut out: Vec<AnyElement> = Vec::with_capacity(count);
        for (i, row) in rows.into_iter().enumerate() {
            let (top, h) = (layout.top(i) as f32 - pos, layout.height(i));
            if top + h <= 0.0 || top >= list.h {
                continue;
            }
            let picture = self.hit_picture(&row);
            let cover = picture.and_then(|p| if let Picture::Photo(key) | Picture::Record(key) = p { Some(key) } else { None });
            let side = if h > HIT_ROW_HEIGHT { BEST_THUMB } else { THUMB.1 };
            let thumb = cover.and_then(|key| self.thumb(key, (side * scale).round() as u32, cx));
            let face = Face {
                h,
                picture,
                thumb,
                chosen: (chosen == Some(i)).then(|| hsla(tokens.selected)),
                label: hsla(tokens.text_primary),
                under: hsla(tokens.text_secondary),
                row: row.clone(),
            };
            let at = (list.y + top, list.y + top + h);
            let paint = move |b: Bounds<Pixels>, window: &mut Window, cx: &mut App| face.paint(b, window, cx);
            let mut d = div()
                .id(row.id.clone())
                .absolute()
                .left(px(0.0))
                .top(px(top))
                .w(px(list.w))
                .h(px(h))
                .role(Role::ListBoxOption)
                .aria_label(row.name.clone())
                .aria_selected(chosen == Some(i))
                .aria_position_in_set(i + 1)
                .aria_size_of_set(count)
                .children(faded(paint, at, (list.y, list.y + list.h), fades, scale));
            if fresh {
                // Until the answer is there these are rows about something else.
                let hit = row.hit;
                let row_now = move |this: &Self| this.search.session.row_of(hit?, &this.snap);
                if self.queue_tools() && chosen == Some(i) && let Some(HitId::Track(song)) = hit {
                    d = d.child(self.next_found_button(song, &row.name, row.song.is_some(), h, cx));
                }
                d = d
                    .cursor(CursorStyle::PointingHand)
                    .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
                        // With a button held it is a selection of text that passes.
                        if e.pressed_button.is_none() && row_now(this).is_some_and(|i| this.search.session.select(i)) {
                            this.tell_option(cx);
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(i) = row_now(this) {
                            this.choose_hit(i, window, cx);
                        }
                    }))
                    .children(row.song.and_then(|song| self.hear_button(song, &row.name, chosen == Some(i), h, cx)));
            }
            out.push(d.into_any_element());
        }
        div()
            .absolute()
            .left(px(list.x))
            .top(px(list.y))
            .w(px(list.w))
            .h(px(list.h))
            .overflow_hidden()
            .children(out)
            .into_any_element()
    }

    /// Sets the words of what was found, once for each answer.
    fn set_hits(&mut self, width: f32, scale: f32, window: &Window) {
        let set = Some((self.search.version, self.theme_rev, scale, width, self.queue_tools()));
        if self.search.set == set {
            return;
        }
        self.search.set = set;
        let (w, h) = self.last_size;
        let types = self.theme.type_scale.set(self.compact(&self.frame_now(w, h)));
        let look = |style: TextStyle| Look {
            family: self.theme.fonts.body.clone().into(),
            weight: style.weight as f32,
            size: style.size,
            line: style.line,
            tracking: BODY_TRACKING,
        };
        let (label, small) = (look(types.hit), look(types.hit_album));
        let plain = Look { weight: PLAIN_WEIGHT, size: NONE.0, line: NONE.1, ..label.clone() };
        self.search.none = self.search.session.is_no_match().then(|| full_line(NO_MATCH_LABEL, &plain, window));
        if self.search.session.ranked() {
            self.set_ranked(width, &label, &small, window);
            return;
        }
        let after = if self.queue_tools() { hear::BUTTON_ROOM } else { WORDS.1 };
        let room = (width - WORDS.0 - after).max(0.0);
        let s = &self.snap;
        let hits = self.search.session.hits();
        let record = |hit: Hit| hit_album(hit, s).map(|a| &s.albums[a as usize]);
        let rows = hits.iter().map(|&hit| {
            let record = record(hit);
            let (id, text, under) = match hit {
                Hit::Album(a) => (("hit-album", s.albums[a as usize].id.0), &s.albums[a as usize].title, None),
                Hit::Artist(a) => (("hit-artist", s.artists[a as usize].id.0), &s.artists[a as usize].name, None),
                Hit::Track(t) => (("hit-song", s.tracks[t as usize].id.0), &s.tracks[t as usize].title, record.map(|r| &r.title)),
            };
            Row {
                id: ElementId::NamedInteger(id.0.into(), id.1 as u64),
                hit: hit_id(hit, s),
                name: hit_name(hit, s),
                label: fit_marked(text, highlight_range(text, &self.search.found), MARK_WEIGHT, &label, room, window),
                under: under.map(|title| fit_line(title, &small, room, window)),
                #[cfg(test)]
                beneath: under.map_or(String::new(), |title| fit_line(title, &small, room, window).says(title).into()),
                cover: record.and_then(|r| r.cover),
                tone: hit_tone(hit, s),
                corrected: Vec::new(),
                song: None,
            }
        });
        let mut rows: Vec<Row> = rows.collect();
        // Rows that look the same, also where they are cut, say whose they are.
        let looks = |i: usize| {
            let title = match hits[i] {
                Hit::Album(a) => &s.albums[a as usize].title,
                Hit::Track(t) => &s.tracks[t as usize].title,
                Hit::Artist(_) => return None,
            };
            let under = rows[i].under.as_ref().zip(record(hits[i])).map(|(line, r)| line.says(&r.title));
            Some((std::mem::discriminant(&hits[i]), rows[i].label.says(title), under))
        };
        let all: Vec<_> = (0..hits.len()).map(looks).collect();
        let alike = |i: &usize| all[*i].is_some() && all.iter().filter(|look| **look == all[*i]).count() > 1;
        let alike: Vec<usize> = (0..hits.len()).filter(alike).collect();
        for i in alike {
            let Some(r) = record(hits[i]) else { continue };
            let whose = match hits[i] {
                Hit::Track(t) => format!("{} — {}", s.tracks[t as usize].artist, r.title),
                _ => r.artist.to_string(),
            };
            let whose = sanitize_caption_line(&whose);
            let line = fit_line(&whose, &small, room, window);
            #[cfg(test)]
            (rows[i].beneath = line.says(&whose).into());
            rows[i].under = Some(line);
        }
        self.search.rows = rows.into_iter().map(Rc::new).collect();
    }

    /// The controls of the header that the open field lies over.
    pub(super) fn covered_by_search(&self, c: Control, f: &Frame) -> bool {
        self.searching()
            && (c == Control::Search
                || self.compact(f) && matches!(c, Control::Back | Control::Albums | Control::Artists | Control::Songs))
    }

    /// Whether the songs, the names and the records can be pointed at: nothing
    /// stands over them.
    pub(super) fn in_reach(&self) -> bool {
        !self.browse.queue_open && !self.browse.help_open && !self.searching() && !self.settings.open
    }

    /// Whether the covers show nothing because a search found no record.
    pub(super) fn found_no_record(&self) -> bool {
        self.searching() && matches!(self.browse.view(), View::Albums { .. }) && self.browse.front(&self.snap).is_none()
    }
}
