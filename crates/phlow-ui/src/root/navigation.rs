//! Keeping one's place: the three views are about the same artist, record and
//! song, and what plays is one key away, and the same key leads back.
//!
//! What a view is about is its [`Heading`]. A change of view hands it on. A jump
//! to the playing record leaves a [`Trail`]: everything it takes to stand again
//! exactly where it began. Records, artists and songs are kept by their ids and
//! never by their places, since the order and the library can change meanwhile.

use std::time::Instant;

use gpui::{Context, FocusHandle, SharedString, Window};
use phlow_library::{AlbumId, ArtistId, Snapshot, SortKey, TrackId};

use super::player::{Part, Song};
use super::{Experiment, PhlowRoot, Tip};
use crate::caption::sanitize_caption_line;
use crate::state::{Key, KeyPress, Place, View};

pub(super) mod header;

/// What a view is about, as places in the library: a song only of the record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Heading {
    pub(super) artist: u32,
    pub(super) album: u32,
    pub(super) song: Option<u32>,
}

/// The way back from the record that plays.
struct Trail {
    place: Place,
    /// The record it led to. While that is still in front, nobody went on.
    landed: AlbumId,
    selected: Option<TrackId>,
    sort: Vec<SortKey>,
    /// The first row in view, and how much of it is over the edge: for songs in
    /// pixels, for names in rows.
    songs_at: Option<(TrackId, f64)>,
    names_at: Option<(ArtistId, f64)>,
    /// The song under the cover that had the keyboard, or else what had it.
    walked: Option<TrackId>,
    focus: Option<FocusHandle>,
    list: Option<(AlbumId, f64)>,
}

/// What the songs under the cover of `album` do once they are listed.
struct Landing {
    album: AlbumId,
    at: Option<f64>,
    show: Option<TrackId>,
    walk: Option<TrackId>,
}

/// Where the key and the playing cover lead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Trip {
    /// Nothing plays that could be shown.
    Nowhere,
    /// It is in front, and there is no way back.
    There,
    /// To the playing record.
    Out,
    /// Along the trail.
    Back,
}

#[derive(Default)]
pub(super) struct Navigation {
    trail: Option<Trail>,
    landing: Option<Landing>,
    /// The song that the table is to open on.
    song: Option<TrackId>,
    /// How far the songs under a cover were scrolled when the view was left.
    list: Option<(AlbumId, f64)>,
    header: header::Labels,
}

/// The same three views, whatever is over them or narrows them.
fn kind(view: &View) -> u8 {
    match view {
        View::Albums { .. } => 1,
        View::Artists => 2,
        View::Songs => 3,
        View::Listening { origin } => kind(origin),
    }
}

impl PhlowRoot {
    pub(super) fn experiment_changed_navigation(&mut self, enabled: bool, _: &mut Window, cx: &mut Context<Self>) {
        if !enabled {
            self.navigation = Navigation::default();
        }
        cx.notify();
    }

    pub(super) fn keeps_place(&self) -> bool {
        self.experiment(Experiment::Navigation)
    }

    /// The library changed from `old`, and `browse` knows it already.
    pub(super) fn navigation_adopts(&mut self, old: &Snapshot) {
        if let Some(trail) = &mut self.navigation.trail {
            trail.place.rebase(old, &self.snap);
        }
    }

    // ------------------------------------------------------------ one place in three views

    /// The record the covers are going to.
    fn album_ahead(&self) -> Option<u32> {
        self.browse.order(&self.snap).album(self.browse.album_target as usize)
    }

    /// What browsing is about, also under the listening view.
    pub(super) fn heading(&self) -> Option<Heading> {
        let s = &self.snap;
        let chosen = self.browse.songs.selected.and_then(|id| s.track_by_id(id));
        let album = match self.browse.browsing() {
            View::Songs => chosen.map(|t| s.tracks[t as usize].album).or_else(|| self.browse.front(s)),
            View::Artists => {
                let whose = self.browse.artist_focus;
                let theirs = |a: &u32| s.albums[*a as usize].artist_idx == whose;
                let front = self.browse.front(s).filter(theirs);
                front
                    .or_else(|| chosen.map(|t| s.tracks[t as usize].album).filter(theirs))
                    .or_else(|| s.artists.get(whose as usize)?.albums.first().copied())
            }
            _ => self.album_ahead().or_else(|| self.browse.front(s)),
        }?;
        let row = s.albums.get(album as usize)?;
        let on_it = |id: Option<TrackId>| s.track_by_id(id?).filter(|t| s.tracks[*t as usize].album == album);
        let song = chosen.filter(|_| *self.browse.browsing() == View::Songs)
            .or_else(|| on_it(self.browse.track_focus_id))
            .or_else(|| on_it(self.browse.songs.selected))
            .or_else(|| on_it(self.playing))
            .or_else(|| row.tracks.first().copied());
        Some(Heading { artist: row.artist_idx, album, song })
    }

    /// `press` is about to lead to another view: it will be about the same.
    pub(super) fn carry_heading(&mut self, press: KeyPress) {
        self.navigation.landing = None;
        self.navigation.song = None;
        if !self.keeps_place() || press.repeat {
            return;
        }
        let from = kind(self.browse.browsing());
        let to = match press.key {
            Key::Digit(d) => d,
            // Over a view it closes what is there, and one artist's records have a way back of their own.
            Key::Esc if from != 1 && !self.browse.queue_open && !self.listening() => 1,
            _ => return,
        };
        let Some(heading) = self.heading().filter(|_| from != to) else { return };
        let album = self.snap.albums[heading.album as usize].id;
        let song = heading.song.map(|t| self.snap.tracks[t as usize].id);
        if from == 1 {
            self.navigation.list = self.list_left_at();
        } else {
            self.bring_at_once(album);
        }
        match to {
            1 => {
                let at = self.navigation.list.filter(|(a, _)| *a == album).map(|(_, at)| at);
                self.navigation.landing = Some(Landing { album, at, show: song.filter(|_| from == 3), walk: None });
            }
            3 => self.navigation.song = song,
            _ => {}
        }
    }

    /// Puts a record in front without a flight: another view shows, or will.
    fn bring_at_once(&mut self, album: AlbumId) {
        self.sync_stack(Instant::now());
        let slot = self.snap.album_by_id(album).and_then(|a| self.browse.order(&self.snap).slot(a));
        if let Some(slot) = slot {
            self.stack.scrub_to(slot);
            self.follow_stack();
        }
    }

    /// How far the songs under the cover are scrolled, and whose they are.
    fn list_left_at(&self) -> Option<(AlbumId, f64)> {
        self.inlay.turn.shown().filter(|_| self.inlay.turn.live()).map(|k| (k.album, self.inlay.scroll.target()))
    }

    /// The table opens on the song that the last view was about. Returns whether
    /// it does; it waits if the table is not sorted yet. A song that is selected
    /// already leaves the table where it was.
    pub(super) fn enter_carried_song(&mut self) -> bool {
        let (Some(id), Some(table)) = (self.navigation.song, self.browse.songs.table().cloned()) else { return false };
        let Some(row) = table.row(id) else {
            if table.generation() == self.snap.generation {
                // The table leaves it out. It must not come up much later.
                self.navigation.song = None;
            }
            return false;
        };
        self.navigation.song = None;
        let as_it_was = self.songs.opened && self.browse.songs.selected == Some(id);
        self.songs.opened = true;
        if !as_it_was {
            let (w, h) = self.last_size;
            let sheet = self.sheet_in(&self.frame_now(w, h));
            self.browse.songs.select(id);
            self.place_table(&sheet);
            self.songs.scroll.place(sheet.centre(row));
        }
        true
    }

    /// Looks once a frame, after the songs under the cover, whether those that
    /// are waited for are there.
    pub(super) fn advance_navigation(&mut self, window: &mut Window, now: Instant, cx: &mut Context<Self>) {
        let Some(album) = self.navigation.landing.as_ref().map(|l| l.album) else { return };
        let ahead = self.album_ahead().map(|a| self.snap.albums[a as usize].id);
        if !matches!(self.browse.view(), View::Albums { .. }) || ahead != Some(album) {
            // Somebody went on meanwhile.
            self.navigation.landing = None;
            return;
        }
        if !self.inlay.turn.live() || self.inlay.turn.shown().is_none_or(|k| k.album != album) {
            return;
        }
        let Some(landing) = self.navigation.landing.take() else { return };
        if let Some(at) = landing.at {
            self.inlay.scroll.place(at);
        }
        if let Some(song) = landing.show {
            self.inlay.reveal_song(song, false, now);
        }
        if let Some(song) = landing.walk
            && self.rail_focus.is_focused(window)
            && self.walk_again(song)
        {
            let list = self.inlay.focus.clone();
            window.defer(cx, move |window, cx| window.focus(&list, cx));
        }
    }

    // ------------------------------------------------------------ there and back

    /// The record in front among all of them, if that is what shows.
    fn here(&self) -> Option<AlbumId> {
        let all = *self.browse.view() == View::Albums { scope: None } && !self.browse.has_search_order();
        all.then(|| self.album_ahead().map(|a| self.snap.albums[a as usize].id)).flatten()
    }

    /// Where a press leads now, with `song` playing.
    fn trip(&self, song: Option<&Song>) -> Trip {
        let home = song.and_then(|s| s.album_id).filter(|id| self.snap.album_by_id(*id).is_some());
        let here = self.here();
        let trail = self.navigation.trail.as_ref();
        match home {
            Some(home) if here == Some(home) => if trail.is_some() { Trip::Back } else { Trip::There },
            Some(_) => Trip::Out,
            // What played is gone. The way back is not.
            None if trail.is_some_and(|t| here == Some(t.landed)) => Trip::Back,
            None => Trip::Nowhere,
        }
    }

    /// The period: to the playing record, and back. Returns whether it was heard.
    pub(super) fn trip_key(&mut self, held: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.keeps_place() {
            return false;
        }
        let naming = matches!(self.browse.view(), View::Albums { .. }) && self.browse.type_jump_active(Instant::now());
        if !held && self.in_reach() && !naming {
            let song = self.player.song().cloned();
            self.take_trip(song, window, cx);
        }
        true
    }

    /// The cover or the name of `song` was pressed in the deck. Returns false if
    /// they are to do what they always did.
    pub(super) fn trip_from_deck(&mut self, song: &Song, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.keeps_place() || !self.in_reach() {
            return false;
        }
        self.take_trip(Some(song.clone()), window, cx);
        true
    }

    fn take_trip(&mut self, song: Option<Song>, window: &mut Window, cx: &mut Context<Self>) {
        match (self.trip(song.as_ref()), song) {
            (Trip::Out, Some(song)) => self.go_to_playing(&song, window, cx),
            // Its song comes into view, if it had been scrolled away.
            (Trip::There, Some(song)) => self.show_song(&song, cx),
            (Trip::Back, _) => self.go_back_on_trail(window, cx),
            _ => {}
        }
    }

    /// What has the keyboard, if it is in the deck: it stays there, or the next
    /// Enter would be about something else.
    fn held_by_deck(&self, window: &Window) -> Option<FocusHandle> {
        self.controls.iter().find(|(tip, h)| matches!(tip, Tip::Deck(_)) && h.is_focused(window)).map(|(_, h)| h.clone())
    }

    fn go_to_playing(&mut self, song: &Song, window: &mut Window, cx: &mut Context<Self>) {
        let Some(album) = song.album_id else { return };
        let (before, held, here) = (self.browse.view().clone(), self.held_by_deck(window), self.here());
        let trail = match self.navigation.trail.take() {
            // Another record plays by now, and nobody went on: the way back is still the first one.
            Some(trail) if here == Some(trail.landed) => Trail { landed: album, ..trail },
            _ => self.trail(album, window, cx),
        };
        self.navigation.trail = Some(trail);
        (self.navigation.landing, self.navigation.song) = (None, None);
        self.show_song(song, cx);
        if !matches!(before, View::Albums { .. }) {
            self.bring_at_once(album);
        }
        self.arrived(&before, window, cx);
        if let Some(held) = held {
            window.focus(&held, cx);
        }
    }

    /// Where browsing stands now.
    fn trail(&mut self, landed: AlbumId, window: &Window, cx: &mut Context<Self>) -> Trail {
        let walked = self.walked_song(window);
        self.cancel_stack(cx);
        self.let_go_ruler(cx);
        self.let_go_songs(cx);
        // A record on its way to the front is where one wanted to be.
        self.stack.arrive();
        self.follow_stack();
        let (w, h) = self.last_size;
        let f = self.frame_now(w, h);
        let songs_at = self.browse.songs.table().filter(|t| !t.is_empty()).map(|table| {
            let (sheet, pos) = (self.sheet_in(&f), self.songs.scroll.target());
            let row = sheet.visible(pos, table.len()).start.min(table.len() - 1);
            (table.song(row).id, pos - sheet.span(row).0)
        });
        let rows = self.directory().rows_to(self.names.scroll.target());
        let row = rows.max(0.0) as usize;
        let names_at = self.snap.artists.get(row).map(|a| (a.id, rows - row as f64));
        Trail {
            place: self.browse.place(),
            landed,
            selected: self.browse.songs.selected,
            sort: self.browse.songs.keys.clone(),
            songs_at,
            names_at,
            walked,
            focus: window.focused(cx),
            list: self.list_left_at(),
        }
    }

    fn go_back_on_trail(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(trail) = self.navigation.trail.take() else { return };
        let (before, held, now) = (self.browse.view().clone(), self.held_by_deck(window), Instant::now());
        self.cancel_stack(cx);
        self.let_go_ruler(cx);
        self.leave_inlay();
        let album = trail.place.to_save().album_id;
        if before == *trail.place.view() {
            // Only the record is another: the covers go there.
            let slot = album.and_then(|id| self.snap.album_by_id(id)).and_then(|a| self.browse.order(&self.snap).slot(a));
            if let Some(slot) = slot {
                self.stack.go_to(slot, self.motion_style(), now);
                self.browse.album_target = slot as u32;
            }
        } else {
            self.browse.go_back(&trail.place, &self.snap);
            if self.listening() && self.player.key().is_none() {
                // There is nothing to listen to any more.
                self.browse.set_view(self.browse.browsing().clone(), &self.snap);
            }
            if let Some(album) = album {
                self.bring_at_once(album);
            }
        }
        self.browse.songs.selected = trail.selected.filter(|id| self.snap.track_by_id(*id).is_some());
        self.arrived(&before, window, cx);
        self.put_lists_back(&trail);
        self.navigation.landing = album.map(|album| Landing {
            album,
            at: trail.list.filter(|(a, _)| *a == album).map(|(_, at)| at),
            show: None,
            walk: trail.walked,
        });
        // The songs under the cover get it once they are there. The window has it
        // only until something else does.
        let own = trail.focus.filter(|h| *h != self.inlay.focus && *h != self.focus);
        if let Some(focus) = held.or(own) {
            window.focus(&focus, cx);
        }
    }

    /// Scrolls the table and the directory to where they were.
    fn put_lists_back(&mut self, trail: &Trail) {
        let (w, h) = self.last_size;
        let sheet = self.sheet_in(&self.frame_now(w, h));
        if let Some(table) = self.browse.songs.table().cloned() {
            let chosen = self.browse.songs.selected_row();
            let to = match trail.songs_at.and_then(|(id, off)| Some((table.row(id)?, off))) {
                Some((row, off)) if trail.sort == self.browse.songs.keys => Some(sheet.span(row).0 + off),
                // In another order the rows around it are others.
                _ => chosen.map(|row| sheet.centre(row)),
            };
            if let Some(to) = to {
                self.place_table(&sheet);
                self.songs.scroll.place(to);
            }
        }
        if let Some((row, off)) = trail.names_at.and_then(|(id, off)| Some((self.snap.artist_by_id(id)?, off))) {
            let names = self.directory();
            self.names.scroll.extent(names.height(self.snap.artists.len()), names.list.h);
            self.names.scroll.place(names.at(f64::from(row) + off));
        }
    }

    // ------------------------------------------------------------ words

    /// What the hint of `part` says while a press on it leads back.
    pub(super) fn trip_tip(&self, part: Part) -> Option<SharedString> {
        let ours = self.trips(part) && self.player.fault().is_none();
        if !ours || self.trip(self.player.song()) != Trip::Back {
            return None;
        }
        let (trail, s) = (self.navigation.trail.as_ref()?, &self.snap);
        let place = trail.place.to_save();
        let name: &str = match trail.place.view() {
            View::Albums { .. } => &s.albums[s.album_by_id(place.album_id?)? as usize].title,
            View::Artists => &s.artists[s.artist_by_id(place.artist_id?)? as usize].name,
            View::Songs => trail.selected.and_then(|id| s.track_by_id(id)).map_or("Songs", |t| &s.tracks[t as usize].title),
            View::Listening { .. } => "Listening",
        };
        Some(format!("Back to {}", sanitize_caption_line(name)).into())
    }

    /// Whether `part` does what the period does.
    pub(super) fn trips(&self, part: Part) -> bool {
        self.keeps_place() && matches!(part, Part::Thumb | Part::Title)
    }
}
