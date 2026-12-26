//! Which view shows, how to get to another, and what moves along: the
//! keyboard, the place in a list, and the light of the room.

use std::time::{Duration, Instant};

use gpui::{Context, FocusHandle, Window};
use phlow_theme::{Rgba, Tokens};

use super::{DEFAULT_ROOM_BG, PhlowRoot, RoomField, Tip};
use crate::artists::first_with_art;
use crate::header::Control;
use crate::ground::{self, Tinge};
use crate::light::Art;
use crate::room::SETTLE_DELAY;
use crate::state::{Action, Key, KeyPress, View};

/// What is left of the room light behind a list.
const BEHIND_LISTS: f32 = 0.62;
/// How long the keyboard rests on a name before its record lights the room.
const NAME_DELAY: Duration = Duration::from_millis(140);

impl PhlowRoot {
    /// Whether a header control shows as pressed: the view it opens is showing.
    /// One artist's records are a part of the directory.
    pub(super) fn pressed(&self, c: Control) -> bool {
        if self.settings.open || c == Control::Settings {
            // The view under the page is not what is seen.
            return self.settings.open && c == Control::Settings;
        }
        if c == Control::Keyboard && self.help.board.is_open() {
            return true;
        }
        match self.browse.view() {
            View::Albums { scope: None } => c == Control::Albums,
            View::Albums { scope: Some(_) } | View::Artists => c == Control::Artists,
            View::Songs => c == Control::Songs,
            View::Listening { .. } => false,
        }
    }

    /// What has the keyboard while no control does: the covers or a list.
    pub(super) fn surface(&self) -> &FocusHandle {
        if self.browse.help_open {
            return &self.help.focus;
        }
        if self.searching() {
            return &self.search.focus;
        }
        if self.browse.queue_open {
            return &self.queue.focus;
        }
        if self.settings.open {
            return &self.settings.page;
        }
        match self.browse.view() {
            View::Albums { .. } => &self.rail_focus,
            View::Artists => &self.names.focus,
            View::Songs => &self.songs.focus,
            View::Listening { .. } => &self.focus,
        }
    }

    /// What has the keyboard in a view that draws nothing yet, because there is no music. A
    /// focused handle that is in no frame gets no keys, not even those of the window. The covers
    /// or the list take over the same handle when they come.
    pub(super) fn nothing_to_draw(&self) -> Option<&FocusHandle> {
        match self.browse.view() {
            View::Albums { .. } => self.stack.is_empty().then_some(&self.rail_focus),
            View::Artists => self.snap.artists.is_empty().then_some(&self.names.focus),
            View::Songs => (!self.shows_table()).then_some(&self.songs.focus),
            View::Listening { .. } => None,
        }
    }

    /// Goes where a header control leads: the same way as its key.
    pub(super) fn activate(&mut self, c: Control, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_search(window, cx);
        let key = match c {
            Control::Back => Key::Esc,
            Control::Albums => Key::Digit(1),
            Control::Artists => Key::Digit(2),
            Control::Songs => Key::Digit(3),
            Control::Search => return self.open_search(window, cx),
            Control::Keyboard => Key::Question,
            Control::Settings => return self.toggle_settings(window, cx),
        };
        self.go(KeyPress::new(key), window, cx);
    }

    /// A key that leads to another view, or back.
    pub(super) fn go(&mut self, press: KeyPress, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(press.key, Key::Digit(_)) && !press.repeat {
            // Also where that view is the one under the page.
            self.close_settings(window, cx);
        }
        let before = self.browse.view().clone();
        let leads = matches!(press.key, Key::Digit(_)) || before != (View::Albums { scope: None });
        if leads && !press.repeat {
            // Other views open from the record that the covers are going to.
            self.cancel_stack(cx);
            self.let_go_ruler(cx);
            if matches!(before, View::Albums { .. }) {
                self.stack.arrive();
                self.follow_stack();
            }
        }
        self.carry_heading(press);
        match self.browse.handle_key(press, &self.snap) {
            Action::SetView(_) => self.arrived(&before, window, cx),
            action => {
                self.act(action, window, cx);
            }
        }
    }

    /// Another view shows than `before`, and gets the keyboard.
    pub(super) fn arrived(&mut self, before: &View, window: &mut Window, cx: &mut Context<Self>) {
        let now = Instant::now();
        self.leave_settings();
        self.queue.forget_back();
        self.leave_inlay();
        self.let_go_songs(cx);
        self.hints.pointer_down();
        self.hovered = self.hovered.filter(|tip| matches!(tip, Tip::Header(_) | Tip::Deck(_)));
        self.sync_stack(now);
        match self.browse.view() {
            View::Artists if *before != View::Artists => {
                self.enter_names(matches!(before, View::Albums { scope: Some(_) }) || self.keeps_place());
                self.light_room(Duration::ZERO, now, cx);
            }
            View::Songs if *before != View::Songs => {
                self.enter_songs();
                self.light_room(Duration::ZERO, now, cx);
            }
            _ => self.update_room(now, cx),
        }
        let surface = self.surface().clone();
        window.focus(&surface, cx);
        cx.notify();
    }

    // ------------------------------------------------------------ room

    /// The cover that lights the room, and its palette: the one in front, the
    /// first one of the artist the keyboard is on, or the one that plays.
    pub(super) fn room_art(&self) -> Option<Art> {
        let album = &self.snap.albums[self.room_album()? as usize];
        let key = album.cover?;
        let (bg, light) = album.palette.as_ref().map_or((DEFAULT_ROOM_BG, false), |p| (p.background, p.light));
        let low = (self.overtones_on() || self.line_by_line_on()).then_some(self.immersive.place).flatten();
        let tinge = self.tinged().then(|| Tinge::new(album.palette.as_ref(), &self.theme.tokens, low));
        Some(Art { key, bg, light, tinge })
    }

    /// Whether the room is that of a listening view, which is dark and never black.
    pub(super) fn tinged(&self) -> bool {
        self.listening() && !self.is_flat() && ground::dark(&self.theme.tokens)
    }

    /// The room without a cover.
    pub(super) fn bare_room(&self, tokens: &Tokens) -> Rgba {
        if self.tinged() { ground::bare(tokens) } else { tokens.surface_base }
    }

    /// The record that gives the window its colour.
    pub(super) fn room_album(&self) -> Option<u32> {
        let album = match self.browse.view() {
            View::Artists => self.record_with_art().or_else(|| first_with_art(&self.snap, self.browse.artist_focus))?,
            View::Listening { .. } => self.snap.album_by_id(self.player.song()?.album_id?)?,
            _ => self.browse.front(&self.snap)?,
        };
        Some(album)
    }

    /// How strongly the room shows in this view.
    pub(super) fn room_strength(&self) -> f32 {
        if self.settings.open || matches!(self.browse.view(), View::Artists | View::Songs) { BEHIND_LISTS } else { 1.0 }
    }

    /// Selects the field of what the view is about. Its cover comes from the
    /// stack or with the next batch.
    pub(super) fn update_room(&mut self, now: Instant, cx: &mut Context<Self>) {
        let wait = if *self.browse.view() == View::Artists { NAME_DELAY } else { SETTLE_DELAY };
        self.light_room(wait, now, cx);
    }

    pub(super) fn light_room(&mut self, wait: Duration, now: Instant, cx: &mut Context<Self>) {
        // A search that finds no record leaves the light as it was.
        if self.snap.albums.is_empty() || self.found_no_record() {
            return;
        }
        // Flat takes only its colour, and nothing is blurred.
        let art = if self.is_flat() { None } else { self.room_art() };
        let _ = self.room.select_after(art, RoomField::Flat, now, wait);
        self.feed_room(cx);
        self.schedule_room(cx);
    }
}
