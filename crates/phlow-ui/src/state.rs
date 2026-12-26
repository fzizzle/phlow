//! Headless browse state, key routing, and snapshot rebasing.
//!
//! Keeps three concepts strictly separate:
//! 1. The **visible record** (`Browse::album_id` / `Browse::front`), which drives
//!    the track list, caption, and `Enter` playback.
//! 2. The **browse destination** (`Browse::album_target`), a local slot in the
//!    active `Order` updated by navigation keys while motion is in flight.
//! 3. The **playing occurrence** (each `QueueItem` gets its own monotonic key).

use std::borrow::Cow;
use std::sync::Arc;
use std::time::{Duration, Instant};

use phlow_audio::{AudioCmd, QueueItem, QueueKey};
use phlow_library::{AlbumId, ArtistId, Order, Snapshot, TrackId, fold};
use serde::{Deserialize, Serialize};

use crate::filing::{Filed, Filing};
use crate::songs::SongsState;

const TYPE_JUMP_TIMEOUT: Duration = Duration::from_secs(1);
const PAGE_STEP: usize = 10;

/// Active top-level view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum View {
    Albums { scope: Option<ArtistId> },
    Artists,
    Songs,
    Listening { origin: Box<View> },
}

/// Where an artist-scoped Albums view was entered from, determining where Back/Esc returns.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ScopeOrigin {
    /// Entered from an album caption or search hit: Back restores Albums at the visible record.
    Albums,
    /// Entered from the Artists directory or player artist link: Back restores the artist row.
    Directory,
}

/// Logical keyboard keys (UI-framework agnostic).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Digit(u8),
    Left,
    Right,
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
    Enter,
    Space,
    Esc,
    Slash,
    Question,
    Char(char),
    ShiftLeft,
    ShiftRight,
}

impl Key {
    /// Movement keys that remain active on key auto-repeat.
    pub fn is_movement(self) -> bool {
        matches!(
            self,
            Key::Left
                | Key::Right
                | Key::Up
                | Key::Down
                | Key::PageUp
                | Key::PageDown
                | Key::Home
                | Key::End
        )
    }

    /// Keys for the rows of a list: they move over them, and Enter takes one.
    fn walks_a_list(self) -> bool {
        self == Key::Enter || self.is_movement() && !matches!(self, Key::Left | Key::Right)
    }
}

/// A logical key press with Shift and key-repeat flags.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct KeyPress {
    pub key: Key,
    pub shift: bool,
    pub repeat: bool,
}

impl KeyPress {
    pub const fn new(key: Key) -> Self {
        Self {
            key,
            shift: false,
            repeat: false,
        }
    }

    pub const fn shifted(key: Key) -> Self {
        Self {
            key,
            shift: true,
            repeat: false,
        }
    }

    pub const fn repeated(key: Key) -> Self {
        Self {
            key,
            shift: false,
            repeat: true,
        }
    }
}

impl From<Key> for KeyPress {
    fn from(key: Key) -> Self {
        Self::new(key)
    }
}

/// Focused interactive control, routed before global shortcuts.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum Focus {
    #[default]
    Surface,
    Modal,
    Input,
    Button,
    Row,
    Slider,
}

/// Intent returned from key handling.
///
/// `ShowAlbum` and `PlayAlbum.album` always carry global `Snapshot::albums` indices;
/// `PlayAlbum.from_track` is a zero-based offset into that album's `tracks`, and
/// `PlaySongs.start` a row of the Songs table as it shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    None,
    ShowAlbum(u32),
    PlayAlbum { album: u32, from_track: usize },
    PlaySongs { start: usize },
    TogglePlay,
    NextSong,
    PreviousSong,
    SetView(View),
    OpenSearch,
    /// Esc, while a search is open.
    CloseSearch,
    ToggleHelp,
    ToggleQueue,
    ToggleListening,
    /// The queue is there already: its playing song takes the keyboard.
    FocusQueue,
    /// A key for the rows of the queue, which this state knows nothing of.
    WalkQueue(Key),
    ToggleMute,
    TypeJump(char),
}

#[derive(Clone, Debug)]
struct SearchOrder {
    ids: Vec<AlbumId>,
    generation: u64,
    order: Arc<Order>,
}

/// One of the views on the library, as it is remembered.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SavedView {
    Albums,
    Artists,
    Songs,
}

/// Where browsing was when the app was closed, for the next run to open there:
/// by the IDs of the library, which a scan keeps.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedBrowse {
    pub view: SavedView,
    /// The record in front.
    pub album_id: Option<AlbumId>,
    /// Whose records these are, or the name that the directory is on.
    pub artist_id: Option<ArtistId>,
}

/// Where browsing was: the view, the records it was about, and what had the
/// keyboard. Nothing of the music, nor of what stands over the view.
#[derive(Clone, Debug)]
pub struct Place(Box<Browse>);

impl Place {
    /// Keeps to the same records in another library; see [`Browse::adopt`].
    pub fn rebase(&mut self, old: &Snapshot, new: &Snapshot) {
        self.0.adopt(old, new);
    }

    /// The view that shows there.
    pub fn view(&self) -> &View {
        self.0.view()
    }

    /// What to remember of it.
    pub fn to_save(&self) -> SavedBrowse {
        self.0.to_save()
    }
}

/// Browse state for all views.
#[derive(Clone, Debug)]
pub struct Browse {
    /// Private so every view change keeps the scoped-order cache in step; see `set_view`.
    view: View,
    /// Requested destination as a local slot in the active `Order`.
    pub album_target: u32,
    /// Currently visible album ID (decoupled from `album_target` during motion).
    pub album_id: Option<AlbumId>,
    pub artist_focus: u32,
    /// Stable ID of the focused artist row in the directory.
    pub artist_focus_id: Option<ArtistId>,
    pub song_focus: Option<usize>,
    /// Stable ID of the focused track within the visible album.
    pub track_focus_id: Option<TrackId>,
    /// The Songs table: its sort, what it shows and the selection. A new library
    /// or another sort shows once a worker has sorted it.
    pub songs: SongsState,
    /// Whether a search has the keyboard; see `search::SearchSession`.
    pub search_open: bool,
    pub help_open: bool,
    pub queue_open: bool,
    pub scope_origin: ScopeOrigin,
    /// Incremented whenever the active album `Order` changes so motion/gestures reset.
    pub order_rev: u64,
    pub focus: Focus,
    scoped_order: Option<(u64, ArtistId, Arc<Order>)>,
    search_order: Option<SearchOrder>,
    /// All records in another order than that of the titles; see `file`.
    filed: Option<Filed>,
    type_prefix: String,
    type_prefix_at: Option<Instant>,
    opening_cued: bool,
    explicit_playback: bool,
    /// Whether a library with albums has been seen; see `adopt`.
    populated: bool,
    /// Where the last run was, for the first library with albums.
    remembered: Option<SavedBrowse>,
}

impl Browse {
    /// Creates browse state opened on `s.opening` (if any).
    pub fn new(s: &Snapshot) -> Browse {
        Self::restored(s, None)
    }

    /// Creates browse state where the last run was. What is not in `s` any more
    /// is left out, and the record is then `s.opening`. Before there are any
    /// albums only the view is; see `adopt`. Nothing is played.
    pub fn restored(s: &Snapshot, saved: Option<SavedBrowse>) -> Browse {
        let mut b = Self::on_album(s, saved.and_then(|p| p.album_id));
        b.remembered = saved;
        let Some(place) = saved else { return b };
        let has_albums = |&i: &u32| !s.artists[i as usize].albums.is_empty();
        let artist = place.artist_id.and_then(|id| s.artist_by_id(id)).filter(has_albums).map(|row| (s.artists[row as usize].id, row));
        match (place.view, artist) {
            (SavedView::Albums, None) => {}
            (SavedView::Albums, Some((id, _))) => b.open_artist(id, ScopeOrigin::Albums, s),
            (SavedView::Artists, artist) => {
                b.set_view(View::Artists, s);
                if let Some((id, row)) = artist {
                    (b.artist_focus, b.artist_focus_id) = (row, Some(id));
                }
            }
            (SavedView::Songs, _) => b.set_view(View::Songs, s),
        }
        b
    }

    /// What to remember of where browsing is, for the next run.
    pub fn to_save(&self) -> SavedBrowse {
        let (view, artist_id) = match self.browsing() {
            View::Artists => (SavedView::Artists, self.artist_focus_id),
            View::Songs => (SavedView::Songs, None),
            View::Albums { .. } | View::Listening { .. } => (SavedView::Albums, self.active_scope()),
        };
        SavedBrowse { view, album_id: self.album_id, artist_id }
    }

    fn on_album(s: &Snapshot, album: Option<AlbumId>) -> Browse {
        let initial_idx = album.and_then(|id| s.album_by_id(id)).or(s.opening);
        let (album_id, album_target) = match initial_idx {
            Some(idx) => {
                let slot = s.album_order.slot(idx).unwrap_or(0) as u32;
                (Some(s.albums[idx as usize].id), slot)
            }
            None => (None, 0),
        };
        let artist_focus_id = s.artists.first().map(|a| a.id);
        Browse {
            view: View::Albums { scope: None },
            album_target,
            album_id,
            artist_focus: 0,
            artist_focus_id,
            song_focus: None,
            track_focus_id: None,
            songs: SongsState::default(),
            search_open: false,
            help_open: false,
            queue_open: false,
            scope_origin: ScopeOrigin::Albums,
            order_rev: 0,
            focus: Focus::Surface,
            scoped_order: None,
            search_order: None,
            filed: None,
            type_prefix: String::new(),
            type_prefix_at: None,
            opening_cued: false,
            explicit_playback: false,
            populated: !s.albums.is_empty(),
            remembered: None,
        }
    }

    /// The active view.
    pub fn view(&self) -> &View {
        &self.view
    }

    /// Switches to `view`, keeping the scoped-order cache in step so `order` and `front`
    /// never rebuild an artist order per call. Prefer `open_artist` to enter an artist
    /// scope, since it also records the scope origin; this keeps the current one.
    pub fn set_view(&mut self, view: View, s: &Snapshot) {
        let old_scope = self.active_scope();
        let new_scope = Self::scope_of(&view);
        self.view = view;
        if new_scope.is_some() {
            self.search_order = None;
        }
        self.refresh_scoped_order(s);
        if old_scope != new_scope {
            self.order_rev = self.order_rev.wrapping_add(1);
            self.clear_type_prefix();
            self.song_focus = None;
            self.track_focus_id = None;
            if self.focus == Focus::Row {
                self.focus = Focus::Surface;
            }
            self.sync_target_to_front(s);
        }
    }

    /// Rebuilds the cached artist order for the active scope against `s`, or drops it.
    fn refresh_scoped_order(&mut self, s: &Snapshot) {
        self.scoped_order = self.active_scope().map(|aid| {
            if let Some((generation, cached, ord)) = &self.scoped_order
                && *generation == s.generation
                && *cached == aid
            {
                return (*generation, aid, Arc::clone(ord));
            }
            let ord = match s.artist_by_id(aid) {
                Some(ai) => s.artist_order(ai),
                None => Order::from_rows(Vec::new(), s),
            };
            (s.generation, aid, Arc::new(ord))
        });
    }

    fn scope_of(view: &View) -> Option<ArtistId> {
        match view {
            View::Albums { scope } => *scope,
            View::Listening { origin } => Self::scope_of(origin),
            View::Artists | View::Songs => None,
        }
    }

    /// Active artist scope, including the underlying scope preserved under Listening.
    pub fn active_scope(&self) -> Option<ArtistId> {
        Self::scope_of(&self.view)
    }

    /// Active type-jump prefix (for tests and prefix hint UI).
    pub fn type_prefix(&self) -> &str {
        &self.type_prefix
    }

    /// Whether a letter typed at `now` continues a type-jump prefix.
    pub fn type_jump_active(&self, now: Instant) -> bool {
        self.type_prefix_at.is_some_and(|at| now.saturating_duration_since(at) < TYPE_JUMP_TIMEOUT)
    }

    /// Whether the user has started playback themselves.
    pub fn explicit_playback(&self) -> bool {
        self.explicit_playback
    }

    /// Marks that explicit user playback has occurred so opening cue will never fire.
    pub fn mark_explicit_playback(&mut self) {
        self.explicit_playback = true;
    }

    /// Returns whether a temporary search album order is currently active.
    pub fn has_search_order(&self) -> bool {
        self.search_order.is_some()
    }

    /// Active album `Order`: temporary search order, scoped artist order, or full display order.
    ///
    /// Scoped and search orders are cached per snapshot generation; a fresh `Order` is built
    /// only for a snapshot this state has not been rebased onto.
    pub fn order(&self, s: &Snapshot) -> Arc<Order> {
        if let Some(so) = &self.search_order {
            if so.generation == s.generation {
                return Arc::clone(&so.order);
            }
            let rows: Vec<u32> = so.ids.iter().filter_map(|&id| s.album_by_id(id)).collect();
            return Arc::new(Order::from_rows(rows, s));
        }
        if let Some(artist_id) = self.active_scope() {
            if let Some((generation, cached_artist, ord)) = &self.scoped_order
                && *generation == s.generation
                && *cached_artist == artist_id
            {
                return Arc::clone(ord);
            }
            if let Some(ai) = s.artist_by_id(artist_id) {
                return Arc::new(s.artist_order(ai));
            }
            return Arc::new(Order::from_rows(Vec::new(), s));
        }
        match &self.filed {
            Some(filed) if filed.generation == s.generation => Arc::clone(&filed.order),
            Some(filed) => Filed::new(filed.by, s).map_or_else(|| Arc::clone(&s.album_order), |f| f.order),
            None => Arc::clone(&s.album_order),
        }
    }

    /// What all records are in order of, whether or not they show.
    pub fn filing(&self) -> Filing {
        self.filed.as_ref().map_or(Filing::Title, |f| f.by)
    }

    /// The order that shows, if it is that of all records and not of their titles.
    pub fn filed(&self) -> Option<&Filed> {
        self.filed.as_ref().filter(|_| self.search_order.is_none() && self.active_scope().is_none())
    }

    /// Puts all records in another order. The one in front stays there.
    pub fn file(&mut self, by: Filing, s: &Snapshot) {
        if by == self.filing() {
            return;
        }
        self.filed = Filed::new(by, s);
        self.order_rev = self.order_rev.wrapping_add(1);
        self.clear_type_prefix();
        self.sync_target_to_front(s);
    }

    /// Compatibility helper borrowing full or artist rows directly; stays out of the paint loop.
    pub fn album_ids_in_scope<'a>(&self, s: &'a Snapshot) -> Cow<'a, [u32]> {
        if self.search_order.is_some() || self.filed().is_some() {
            return Cow::Owned(self.order(s).rows().to_vec());
        }
        if let Some(artist_id) = self.active_scope() {
            return match s.artist_by_id(artist_id) {
                Some(ai) => Cow::Borrowed(&s.artists[ai as usize].albums),
                None => Cow::Borrowed(&[]),
            };
        }
        Cow::Borrowed(s.album_order.rows())
    }

    /// Global `Snapshot::albums` index of the currently visible album in the active order.
    ///
    /// Checks membership directly and never builds an `Order`.
    pub fn front(&self, s: &Snapshot) -> Option<u32> {
        let id = self.album_id?;
        let idx = s.album_by_id(id)?;
        let in_order = if let Some(so) = &self.search_order {
            if so.generation == s.generation {
                so.order.slot(idx).is_some()
            } else {
                so.ids.contains(&id)
            }
        } else if let Some(artist_id) = self.active_scope() {
            s.artist_by_id(artist_id) == Some(s.albums[idx as usize].artist_idx)
        } else {
            true
        };
        in_order.then_some(idx)
    }

    /// Updates the currently visible album to local `slot` in the active `Order`.
    pub fn set_front(&mut self, slot: usize, s: &Snapshot) {
        let ord = self.order(s);
        if ord.is_empty() {
            self.album_id = None;
            self.song_focus = None;
            self.track_focus_id = None;
            return;
        }
        let clamped = slot.min(ord.len() - 1);
        if let Some(album_idx) = ord.album(clamped) {
            let new_id = s.albums[album_idx as usize].id;
            if self.album_id != Some(new_id) {
                self.album_id = Some(new_id);
                self.song_focus = None;
                self.track_focus_id = None;
                if self.focus == Focus::Row && matches!(self.view, View::Albums { .. }) {
                    self.focus = Focus::Surface;
                }
            }
        }
    }

    /// Enters artist-scoped Albums view for `id`, preserving `origin` for Back/Esc.
    pub fn open_artist(&mut self, id: ArtistId, origin: ScopeOrigin, s: &Snapshot) {
        let Some(ai) = s.artist_by_id(id) else {
            return;
        };
        self.view = View::Albums { scope: Some(id) };
        self.scope_origin = origin;
        self.search_order = None;
        let ord = Arc::new(s.artist_order(ai));
        self.scoped_order = Some((s.generation, id, Arc::clone(&ord)));
        self.order_rev = self.order_rev.wrapping_add(1);
        self.clear_type_prefix();
        self.song_focus = None;
        self.track_focus_id = None;
        self.focus = Focus::Surface;
        self.artist_focus = ai;
        self.artist_focus_id = Some(id);

        if let Some(slot) = self
            .album_id
            .and_then(|aid| s.album_by_id(aid))
            .and_then(|a| ord.slot(a))
        {
            self.album_target = slot as u32;
        } else if let Some(first) = ord.album(0) {
            self.album_id = Some(s.albums[first as usize].id);
            self.album_target = 0;
        } else {
            self.album_id = None;
            self.album_target = 0;
        }
    }

    /// Shows only the records of `order`, which a search found. The same records
    /// as before leave the covers where they are, and the record in front stays
    /// there if it is one of them.
    pub fn set_search_order(&mut self, order: Arc<Order>, s: &Snapshot) {
        let same = self.search_order.as_ref().is_some_and(|so| so.generation == s.generation && so.order.rows() == order.rows());
        let ids = order.rows().iter().filter_map(|&a| s.albums.get(a as usize).map(|r| r.id)).collect();
        self.search_order = Some(SearchOrder { ids, generation: s.generation, order: Arc::clone(&order) });
        if same {
            return;
        }
        self.scoped_order = None;
        self.view = View::Albums { scope: None };
        self.order_rev = self.order_rev.wrapping_add(1);
        self.clear_type_prefix();

        let front = self.album_id.and_then(|id| s.album_by_id(id)).and_then(|a| order.slot(a));
        if front.is_none() {
            self.album_id = order.album(0).map(|a| s.albums[a as usize].id);
            self.song_focus = None;
            self.track_focus_id = None;
        }
        self.album_target = front.unwrap_or(0) as u32;
    }

    /// Where browsing is now, to go back to from a search.
    pub fn place(&self) -> Place {
        Place(Box::new(Browse {
            songs: SongsState::default(),
            search_open: false,
            help_open: false,
            queue_open: false,
            order_rev: 0,
            scoped_order: None,
            search_order: None,
            type_prefix: String::new(),
            type_prefix_at: None,
            ..self.clone()
        }))
    }

    /// Goes back to `place`. Only the place changes: what has been cued and
    /// played since then still counts.
    pub fn go_back(&mut self, place: &Place, s: &Snapshot) {
        let was = &place.0;
        let others = self.search_order.take().is_some() || self.active_scope() != was.active_scope();
        self.view = was.view.clone();
        self.scope_origin = was.scope_origin;
        self.album_id = was.album_id;
        self.album_target = was.album_target;
        self.artist_focus = was.artist_focus;
        self.artist_focus_id = was.artist_focus_id;
        self.song_focus = was.song_focus;
        self.track_focus_id = was.track_focus_id;
        self.focus = was.focus;
        self.refresh_scoped_order(s);
        if others {
            self.order_rev = self.order_rev.wrapping_add(1);
            self.clear_type_prefix();
        }
        if self.filing() != was.filing() {
            // The place of its destination was one in another order.
            self.sync_target_to_front(s);
        }
    }

    /// Leaves the temporary search order and restores full Albums at the visible record.
    pub fn clear_search_order(&mut self, s: &Snapshot) {
        if self.search_order.take().is_none() {
            return;
        }
        self.order_rev = self.order_rev.wrapping_add(1);
        self.clear_type_prefix();
        self.sync_target_to_front(s);
    }

    /// Cues the visible opening album's second song (or first if single-track) paused.
    ///
    /// Fires at most once when the first usable selection arrives; returns `None` on
    /// empty selections, on subsequent calls or refreshes, and after explicit playback.
    pub fn initial_queue(&mut self, s: &Snapshot, next: &mut u64) -> Option<AudioCmd> {
        if self.opening_cued || self.explicit_playback {
            return None;
        }
        let album = self.front(s)?;
        let items = queue_for_album(s, album, next);
        if items.is_empty() {
            return None;
        }
        self.opening_cued = true;
        let start = if items.len() > 1 { 1 } else { 0 };
        Some(AudioCmd::Replace {
            items,
            start,
            play: false,
        })
    }

    /// Handles a logical key at the current wall-clock time.
    pub fn key(&mut self, k: Key, s: &Snapshot) -> Action {
        self.key_at(k, s, Instant::now())
    }

    /// Handles a logical key at an injected timestamp (for prefix timeout testing).
    pub fn key_at(&mut self, k: Key, s: &Snapshot, now: Instant) -> Action {
        self.handle_key_at(KeyPress::from(k), s, now)
    }

    /// Handles a key press with modifier/repeat flags at the current wall-clock time.
    pub fn handle_key(&mut self, press: KeyPress, s: &Snapshot) -> Action {
        self.handle_key_at(press, s, Instant::now())
    }

    /// Handles a key press with modifier/repeat flags at an injected timestamp.
    pub fn handle_key_at(&mut self, press: KeyPress, s: &Snapshot, now: Instant) -> Action {
        // Shift+Left/Right and the dedicated keys mean the same thing: previous/next song.
        let press = match press {
            KeyPress {
                key: Key::Left,
                shift: true,
                ..
            } => KeyPress {
                key: Key::ShiftLeft,
                ..press
            },
            KeyPress {
                key: Key::Right,
                shift: true,
                ..
            } => KeyPress {
                key: Key::ShiftRight,
                ..press
            },
            other => other,
        };

        // 0. Keep key repeats for movement keys only.
        if press.repeat && !press.key.is_movement() {
            return Action::None;
        }

        // 1. Esc: search -> help -> queue -> listening -> artist/search scope.
        if press.key == Key::Esc {
            self.clear_type_prefix();
            return self.handle_esc(s);
        }

        // 2. Every other key is the text field's, which hears it first.
        if self.focus == Focus::Input || self.search_open {
            return Action::None;
        }

        // 3. Focused/open modal blocks global shortcuts except its own toggle key.
        if self.help_open {
            if press.key == Key::Question {
                self.help_open = false;
                if self.focus == Focus::Modal && !self.queue_open {
                    self.focus = Focus::Surface;
                }
                return Action::ToggleHelp;
            }
            return Action::None;
        }
        if self.queue_open {
            return match press.key {
                Key::Char('q' | 'Q') if !press.shift => self.toggle_queue(),
                key if key.walks_a_list() => Action::WalkQueue(key),
                // The deck under it goes on playing, and has its keys.
                Key::Space => Action::TogglePlay,
                Key::ShiftLeft => Action::PreviousSong,
                Key::ShiftRight => Action::NextSong,
                Key::Char('m' | 'M') if !press.shift => Action::ToggleMute,
                // The shortcuts open over it, and leave it as it is.
                Key::Question => {
                    self.help_open = true;
                    Action::ToggleHelp
                }
                _ => Action::None,
            };
        }
        if self.focus == Focus::Modal {
            return Action::None;
        }

        // 4. Focused button swallows Space and Enter before globals.
        if self.focus == Focus::Button && matches!(press.key, Key::Space | Key::Enter) {
            return Action::None;
        }

        // 5. Focused slider swallows navigation arrows/Home/End/Page before globals.
        //    With Shift the arrows skip songs, there as everywhere.
        if self.focus == Focus::Slider
            && matches!(
                press.key,
                Key::Left
                    | Key::Right
                    | Key::Up
                    | Key::Down
                    | Key::Home
                    | Key::End
                    | Key::PageUp
                    | Key::PageDown
            )
        {
            return Action::None;
        }

        // 6. Expire stale type-jump prefix; handle Albums type-jump before M/Q/F shortcuts
        //    when a prefix is active or Shift+letter begins one.
        self.expire_type_prefix(now);
        if matches!(self.view, View::Albums { .. })
            && self.focus == Focus::Surface
            && let Key::Char(c) = press.key
            && c.is_alphabetic()
        {
            let lower = c.to_lowercase().next().unwrap_or(c);
            let reserved = matches!(lower, 'm' | 'q' | 'f');
            let prefix_active = !self.type_prefix.is_empty();
            if !reserved || prefix_active || press.shift {
                return self.handle_type_jump(c, lower, s, now);
            }
        }

        // 7. Global shortcuts.
        match press.key {
            Key::Space => {
                self.clear_type_prefix();
                return Action::TogglePlay;
            }
            Key::ShiftLeft => {
                self.clear_type_prefix();
                return Action::PreviousSong;
            }
            Key::ShiftRight => {
                self.clear_type_prefix();
                return Action::NextSong;
            }
            Key::Slash => {
                self.clear_type_prefix();
                // The session remembers what this is now, also while listening.
                return Action::OpenSearch;
            }
            Key::Question => {
                self.clear_type_prefix();
                self.help_open = true;
                self.focus = Focus::Modal;
                return Action::ToggleHelp;
            }
            Key::Char(c) if !press.shift => {
                let lower = c.to_ascii_lowercase();
                match lower {
                    'm' => {
                        self.clear_type_prefix();
                        return Action::ToggleMute;
                    }
                    'q' => return self.toggle_queue(),
                    'f' => return self.toggle_listening(),
                    _ => {}
                }
            }
            Key::Digit(d @ 1..=3) => {
                self.clear_type_prefix();
                return self.switch_view_digit(d, s);
            }
            _ => {}
        }

        // 8. View-specific navigation and Enter.
        self.clear_type_prefix();
        match &self.view {
            View::Albums { .. } => self.handle_albums_key(press.key, s),
            View::Artists => self.handle_artists_key(press.key, s),
            View::Songs => self.handle_songs_key(press.key),
            View::Listening { .. } if press.key.walks_a_list() => Action::WalkQueue(press.key),
            View::Listening { .. } => Action::None,
        }
    }

    fn handle_esc(&mut self, s: &Snapshot) -> Action {
        if self.search_open {
            // Its session clears the text first, and knows what to go back to.
            return Action::CloseSearch;
        }
        if self.help_open {
            self.help_open = false;
            if self.focus == Focus::Modal && !self.queue_open {
                self.focus = Focus::Surface;
            }
            return Action::ToggleHelp;
        }
        if self.queue_open {
            return self.toggle_queue();
        }
        if matches!(self.view, View::Listening { .. }) {
            return self.toggle_listening();
        }
        if matches!(self.view, View::Artists | View::Songs) {
            // As in the draft, Esc in the directory returns to Albums at the selected record.
            self.view = View::Albums { scope: None };
            self.focus = Focus::Surface;
            self.sync_target_to_front(s);
            return Action::SetView(self.view.clone());
        }
        if let View::Albums {
            scope: Some(artist_id),
        } = self.view
        {
            self.scoped_order = None;
            self.order_rev = self.order_rev.wrapping_add(1);
            self.song_focus = None;
            self.track_focus_id = None;
            self.focus = Focus::Surface;
            match self.scope_origin {
                ScopeOrigin::Albums => {
                    self.view = View::Albums { scope: None };
                    self.sync_target_to_front(s);
                }
                ScopeOrigin::Directory => {
                    self.view = View::Artists;
                    self.sync_target_to_front(s);
                    if let Some(ai) = s.artist_by_id(artist_id) {
                        self.artist_focus = ai;
                        self.artist_focus_id = Some(artist_id);
                    }
                }
            }
            return Action::SetView(self.view.clone());
        }
        if self.search_order.is_some() && matches!(self.view, View::Albums { scope: None }) {
            self.clear_search_order(s);
            return Action::SetView(self.view.clone());
        }
        if self.filed().is_some() {
            self.file(Filing::Title, s);
            self.focus = Focus::Surface;
            return Action::SetView(self.view.clone());
        }
        Action::None
    }

    /// Opens the queue over the deck, or closes it. While listening it is there
    /// already, and gets the keyboard.
    pub fn toggle_queue(&mut self) -> Action {
        self.clear_type_prefix();
        if !self.queue_open && matches!(self.view, View::Listening { .. }) {
            return Action::FocusQueue;
        }
        self.queue_open = !self.queue_open;
        if self.queue_open {
            self.focus = Focus::Modal;
        } else if self.focus == Focus::Modal {
            self.focus = Focus::Surface;
        }
        Action::ToggleQueue
    }

    /// Shows the playing record over whatever view this is, or that view again.
    pub fn toggle_listening(&mut self) -> Action {
        self.clear_type_prefix();
        if let View::Listening { origin } = self.view.clone() {
            self.view = *origin;
        } else {
            let origin = Box::new(self.view.clone());
            self.view = View::Listening { origin };
        }
        Action::ToggleListening
    }

    /// The view that shows the records, the artists or the songs: this one, or
    /// the one under the listening view.
    pub fn browsing(&self) -> &View {
        match &self.view {
            View::Listening { origin } => origin,
            view => view,
        }
    }

    fn switch_view_digit(&mut self, d: u8, s: &Snapshot) -> Action {
        // Pressing 1-3 in Listening leaves Listening first.
        if let View::Listening { origin } = self.view.clone() {
            self.view = *origin;
        }
        if d == 2 && self.view != View::Artists {
            self.focus_artist_in_front(s);
        }
        let had_non_full_order = self.active_scope().is_some() || self.search_order.is_some();
        self.scoped_order = None;
        self.search_order = None;
        self.focus = Focus::Surface;
        self.view = match d {
            1 => View::Albums { scope: None },
            2 => View::Artists,
            3 => View::Songs,
            _ => unreachable!(),
        };
        if had_non_full_order {
            self.order_rev = self.order_rev.wrapping_add(1);
        }
        if matches!(self.view, View::Albums { scope: None }) {
            self.sync_target_to_front(s);
        }
        Action::SetView(self.view.clone())
    }

    /// Puts the directory's keyboard on the artist of the active scope, or else of
    /// the record in front. A row it was on stays without either.
    fn focus_artist_in_front(&mut self, s: &Snapshot) {
        let scoped = self.active_scope().and_then(|id| s.artist_by_id(id));
        let front = || Some(s.albums[self.front(s)? as usize].artist_idx);
        if let Some(ai) = scoped.or_else(front) {
            self.artist_focus = ai;
            self.artist_focus_id = Some(s.artists[ai as usize].id);
        }
    }

    /// Moves the directory's keyboard to row `row`.
    pub fn focus_artist(&mut self, row: u32, s: &Snapshot) {
        if let Some(artist) = s.artists.get(row as usize) {
            self.artist_focus = row;
            self.artist_focus_id = Some(artist.id);
        }
    }

    fn sync_target_to_front(&mut self, s: &Snapshot) {
        let ord = self.order(s);
        if ord.is_empty() {
            self.album_id = None;
            self.album_target = 0;
            return;
        }
        if let Some(slot) = self
            .album_id
            .and_then(|id| s.album_by_id(id))
            .and_then(|a| ord.slot(a))
        {
            self.album_target = slot as u32;
        } else if let Some(first) = ord.album(0) {
            self.album_id = Some(s.albums[first as usize].id);
            self.album_target = 0;
        }
    }

    fn expire_type_prefix(&mut self, now: Instant) {
        if let Some(at) = self.type_prefix_at
            && now.saturating_duration_since(at) >= TYPE_JUMP_TIMEOUT
        {
            self.clear_type_prefix();
        }
    }

    fn clear_type_prefix(&mut self) {
        self.type_prefix.clear();
        self.type_prefix_at = None;
    }

    fn handle_type_jump(&mut self, raw: char, lower: char, s: &Snapshot, now: Instant) -> Action {
        for ch in raw.to_lowercase() {
            self.type_prefix.push(ch);
        }
        self.type_prefix_at = Some(now);
        let needle = fold(&self.type_prefix);
        let ord = self.order(s);
        if !needle.is_empty()
            && let Some((slot, _)) = ord
                .rows()
                .iter()
                .enumerate()
                .find(|&(_, &a)| fold(&s.albums[a as usize].title).starts_with(&needle))
        {
            self.album_target = slot as u32;
        }
        Action::TypeJump(lower)
    }

    fn handle_albums_key(&mut self, key: Key, s: &Snapshot) -> Action {
        // Focused song row routes Up/Down/Home/End/Enter and blocks album rail arrows.
        // Row focus is explicit: `song_focus` may be set without it.
        if self.focus == Focus::Row {
            let front = self.front(s);
            let tracks = front.map(|a| s.albums[a as usize].tracks.as_slice());
            let count = tracks.map_or(0, |t| t.len());
            return match key {
                Key::Up => {
                    if let Some(row) = self.song_focus {
                        if row == 0 {
                            self.song_focus = None;
                            self.track_focus_id = None;
                            self.focus = Focus::Surface;
                        } else {
                            let next = row - 1;
                            self.song_focus = Some(next);
                            self.track_focus_id = tracks
                                .and_then(|t| t.get(next))
                                .map(|&ti| s.tracks[ti as usize].id);
                        }
                    }
                    Action::None
                }
                Key::Down => {
                    if count > 0 {
                        let next = self.song_focus.map_or(0, |r| (r + 1).min(count - 1));
                        self.song_focus = Some(next);
                        self.track_focus_id = tracks
                            .and_then(|t| t.get(next))
                            .map(|&ti| s.tracks[ti as usize].id);
                        self.focus = Focus::Row;
                    }
                    Action::None
                }
                Key::Home => {
                    if count > 0 {
                        self.song_focus = Some(0);
                        self.track_focus_id = tracks
                            .and_then(|t| t.first())
                            .map(|&ti| s.tracks[ti as usize].id);
                    }
                    Action::None
                }
                Key::End => {
                    if count > 0 {
                        let last = count - 1;
                        self.song_focus = Some(last);
                        self.track_focus_id = tracks
                            .and_then(|t| t.get(last))
                            .map(|&ti| s.tracks[ti as usize].id);
                    }
                    Action::None
                }
                Key::Enter => {
                    if let Some(album) = front
                        && count > 0
                    {
                        let from_track = self.song_focus.unwrap_or(0).min(count - 1);
                        self.mark_explicit_playback();
                        return Action::PlayAlbum { album, from_track };
                    }
                    Action::None
                }
                _ => Action::None,
            };
        }

        let ord = self.order(s);
        if ord.is_empty() {
            return Action::None;
        }
        let max = ord.len() - 1;
        let cur = (self.album_target as usize).min(max);
        let new_slot = match key {
            Key::Left => Some(cur.saturating_sub(1)),
            Key::Right => Some((cur + 1).min(max)),
            Key::PageUp => Some(cur.saturating_sub(PAGE_STEP)),
            Key::PageDown => Some((cur + PAGE_STEP).min(max)),
            Key::Home => Some(0),
            Key::End => Some(max),
            Key::Down => {
                if let Some(album) = self.front(s)
                    && let Some(&first_track) = s.albums[album as usize].tracks.first()
                {
                    self.song_focus = Some(0);
                    self.track_focus_id = Some(s.tracks[first_track as usize].id);
                    self.focus = Focus::Row;
                }
                return Action::None;
            }
            Key::Enter => {
                if let Some(album) = self.front(s)
                    && !s.albums[album as usize].tracks.is_empty()
                {
                    self.mark_explicit_playback();
                    return Action::PlayAlbum {
                        album,
                        from_track: 0,
                    };
                }
                return Action::None;
            }
            _ => None,
        };
        if let Some(slot) = new_slot {
            self.album_target = slot as u32;
            if let Some(global_album) = ord.album(slot) {
                return Action::ShowAlbum(global_album);
            }
        }
        Action::None
    }

    fn handle_artists_key(&mut self, key: Key, s: &Snapshot) -> Action {
        if s.artists.is_empty() {
            return Action::None;
        }
        let max = s.artists.len() - 1;
        let cur = (self.artist_focus as usize).min(max);
        let moved = match key {
            Key::Up => Some(cur.saturating_sub(1)),
            Key::Down => Some((cur + 1).min(max)),
            Key::PageUp => Some(cur.saturating_sub(PAGE_STEP)),
            Key::PageDown => Some((cur + PAGE_STEP).min(max)),
            Key::Home => Some(0),
            Key::End => Some(max),
            Key::Enter => {
                let artist_id = s.artists[cur].id;
                self.open_artist(artist_id, ScopeOrigin::Directory, s);
                return Action::SetView(self.view.clone());
            }
            _ => None,
        };
        if let Some(next) = moved {
            self.artist_focus = next as u32;
            self.artist_focus_id = Some(s.artists[next].id);
        }
        Action::None
    }

    fn handle_songs_key(&mut self, key: Key) -> Action {
        if key == Key::Enter {
            if let Some(start) = self.songs.selected_row() {
                self.mark_explicit_playback();
                return Action::PlaySongs { start };
            }
        } else {
            self.songs.step(key);
        }
        Action::None
    }

    /// Takes a new snapshot: the first one with albums opens where the last run was,
    /// or on its opening album, and every other one rebases. A library that empties and comes back keeps its
    /// view and is not cued again. Returns whether it opened.
    pub fn adopt(&mut self, old: &Snapshot, new: &Snapshot) -> bool {
        if !self.populated && !new.albums.is_empty() {
            // A sort of the library before may still be out.
            let songs = std::mem::take(&mut self.songs);
            // Whoever reads the shortcuts meanwhile goes on reading.
            let (help_open, focus) = (self.help_open, self.focus);
            *self = Self { songs, help_open, ..Self::restored(new, self.wanted()) };
            if help_open {
                self.focus = focus;
            }
            return true;
        }
        self.rebase(old, new);
        false
    }

    /// Where to open once there is a library: where the last run was, unless
    /// the user has gone to another view meanwhile.
    fn wanted(&self) -> Option<SavedBrowse> {
        let view = self.to_save().view;
        match self.remembered {
            Some(place) if place.view == view => Some(place),
            place => Some(SavedBrowse { view, album_id: place.and_then(|p| p.album_id), artist_id: None }),
        }
    }

    /// Rebases all browse selections, focus, scope, and listening origin by stable ID
    /// when `old` is replaced by `new`. Never emits audio or queue commands.
    pub fn rebase(&mut self, old: &Snapshot, new: &Snapshot) {
        // Snapshot the previous order and IDs before mutating.
        let old_order = self.order(old);
        let old_order_ids: Vec<AlbumId> = old_order
            .rows()
            .iter()
            .filter_map(|&a| old.albums.get(a as usize).map(|r| r.id))
            .collect();
        let old_front_slot = self
            .album_id
            .and_then(|id| old.album_by_id(id))
            .and_then(|a| old_order.slot(a));
        let old_target_slot = self.album_target as usize;
        let old_target_id = old_order
            .album(old_target_slot)
            .and_then(|a| old.albums.get(a as usize))
            .map(|r| r.id);
        let old_artist_id = self
            .artist_focus_id
            .or_else(|| old.artists.get(self.artist_focus as usize).map(|a| a.id));
        let old_artist_slot = self.artist_focus as usize;
        let old_track_focus = self.track_focus_id.or_else(|| {
            let front = self.front(old)?;
            let row = self.song_focus?;
            let &ti = old.albums.get(front as usize)?.tracks.get(row)?;
            Some(old.tracks[ti as usize].id)
        });

        // 1. Rebase view & listening origin, leaving any vanished artist scope.
        let scope_vanished = Self::rebase_view(&mut self.view, new);

        // 2. Rebase temporary search order (if active).
        let mut search_vanished = false;
        if let Some(so) = &mut self.search_order {
            let mut surviving_ids = Vec::with_capacity(so.ids.len());
            let mut rows = Vec::with_capacity(so.ids.len());
            for &id in &so.ids {
                if let Some(idx) = new.album_by_id(id) {
                    surviving_ids.push(id);
                    rows.push(idx);
                }
            }
            if surviving_ids.is_empty() && !so.ids.is_empty() {
                self.search_order = None;
                search_vanished = true;
            } else {
                so.ids = surviving_ids;
                so.generation = new.generation;
                so.order = Arc::new(Order::from_rows(rows, new));
            }
        }

        // 3. Refresh cached scoped order for `new`.
        self.refresh_scoped_order(new);
        self.filed = self.filed.take().and_then(|filed| filed.renew(new));

        let new_order = self.order(new);
        let new_order_ids: Vec<AlbumId> = new_order
            .rows()
            .iter()
            .filter_map(|&a| new.albums.get(a as usize).map(|r| r.id))
            .collect();
        let order_changed = scope_vanished || search_vanished || new_order_ids != old_order_ids;
        if order_changed {
            self.order_rev = self.order_rev.wrapping_add(1);
            self.clear_type_prefix();
        }

        // 4. Rebase visible front album (`album_id`) and destination (`album_target`).
        if new_order.is_empty() {
            self.album_id = None;
            self.album_target = 0;
        } else {
            let new_front_slot = match self.album_id {
                Some(id) => Self::rebase_album_slot(
                    id,
                    old_front_slot,
                    &old_order_ids,
                    new,
                    &new_order,
                    scope_vanished || search_vanished,
                ),
                None => new.opening.and_then(|a| new_order.slot(a)).or(Some(0)),
            };
            self.album_id = new_front_slot
                .and_then(|sl| new_order.album(sl))
                .map(|a| new.albums[a as usize].id);

            let new_target_slot = match old_target_id {
                Some(tid) => Self::rebase_album_slot(
                    tid,
                    Some(old_target_slot),
                    &old_order_ids,
                    new,
                    &new_order,
                    scope_vanished || search_vanished,
                ),
                None => new_front_slot,
            };
            self.album_target = new_target_slot.unwrap_or(0) as u32;
        }

        // 5. Rebase artist focus by ID; clear vanished focus and clamp index.
        match old_artist_id.and_then(|id| new.artist_by_id(id)).map(|idx| (new.artists[idx as usize].id, idx)) {
            Some((id, idx)) => {
                self.artist_focus = idx;
                self.artist_focus_id = Some(id);
            }
            None => {
                self.artist_focus_id = None;
                if new.artists.is_empty() {
                    self.artist_focus = 0;
                } else {
                    self.artist_focus = old_artist_slot.min(new.artists.len() - 1) as u32;
                    // If `old` was completely empty, pick the first artist.
                    if old.artists.is_empty() {
                        self.artist_focus = 0;
                        self.artist_focus_id = Some(new.artists[0].id);
                    }
                }
                if self.view == View::Artists && self.focus == Focus::Row {
                    self.focus = Focus::Surface;
                }
            }
        }

        // 6. Rebase per-album track focus by ID; clear if track vanished or left the front album.
        let rebased_track = old_track_focus.and_then(|tid| {
            let front = self.front(new)?;
            let pos = new.albums[front as usize]
                .tracks
                .iter()
                .position(|&ti| new.tracks[ti as usize].id == tid)?;
            Some((tid, pos))
        });
        match rebased_track {
            Some((tid, pos)) => {
                self.track_focus_id = Some(tid);
                self.song_focus = Some(pos);
            }
            None => {
                self.track_focus_id = None;
                self.song_focus = None;
                if matches!(self.view, View::Albums { .. }) && self.focus == Focus::Row {
                    self.focus = Focus::Surface;
                }
            }
        }
    }

    fn rebase_view(view: &mut View, new: &Snapshot) -> bool {
        match view {
            View::Albums { scope } => {
                if let Some(artist_id) = *scope {
                    let now = new.artist_by_id(artist_id).map(|ai| &new.artists[ai as usize]);
                    // Its ID is another one if it was joined with who has a MusicBrainz ID.
                    *scope = now.filter(|a| !a.albums.is_empty()).map(|a| a.id);
                    return scope.is_none();
                }
                false
            }
            View::Listening { origin } => Self::rebase_view(origin, new),
            View::Artists | View::Songs => false,
        }
    }

    fn rebase_album_slot(
        id: AlbumId,
        old_slot: Option<usize>,
        old_ids: &[AlbumId],
        new: &Snapshot,
        new_order: &Order,
        scope_changed: bool,
    ) -> Option<usize> {
        if new_order.is_empty() {
            return None;
        }
        // Keep the exact album ID if it still exists in the active order.
        if let Some(idx) = new.album_by_id(id)
            && let Some(slot) = new_order.slot(idx)
        {
            return Some(slot);
        }
        // Otherwise choose the nearest surviving neighbour in scope.
        if let Some(slot) = old_slot
            && !old_ids.is_empty()
        {
            let max_d = old_ids.len();
            for d in 1..max_d {
                if let Some(&cand) = old_ids.get(slot.wrapping_add(d))
                    && let Some(idx) = new.album_by_id(cand)
                    && let Some(sl) = new_order.slot(idx)
                {
                    return Some(sl);
                }
                if let Some(prev) = slot.checked_sub(d)
                    && let Some(&cand) = old_ids.get(prev)
                    && let Some(idx) = new.album_by_id(cand)
                    && let Some(sl) = new_order.slot(idx)
                {
                    return Some(sl);
                }
            }
        }
        if scope_changed {
            return new.opening.and_then(|a| new_order.slot(a)).or(Some(0));
        }
        Some(old_slot.unwrap_or(0).min(new_order.len() - 1))
    }
}

/// Builds one `QueueItem` occurrence per track of `album` with fresh monotonic keys.
pub fn queue_for_album(s: &Snapshot, album: u32, next_key: &mut u64) -> Vec<QueueItem> {
    let Some(row) = s.albums.get(album as usize) else {
        return Vec::new();
    };
    row.tracks
        .iter()
        .map(|&ti| {
            let t = &s.tracks[ti as usize];
            let key = QueueKey(*next_key);
            *next_key += 1;
            QueueItem {
                key,
                track: t.id,
                path: Arc::clone(&t.path),
            }
        })
        .collect()
}
