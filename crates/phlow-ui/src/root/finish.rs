//! What the window is made of: glass, or the solid colours of [`crate::flat`].
//! F8 goes from one to the other, and so does the panel of the experiments, which
//! are something else: either finish has them, on or off. A change of finish
//! touches nothing but how things look.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::Sender;
use gpui::Context;
use phlow_theme::{Rgba, Theme, deck_seed, page_seed};

use super::PhlowRoot;
use crate::fade::TokenFade;
use crate::flat::{Finish, Grounds, Surfaces};

/// The finish of this run.
pub(super) struct Finishing {
    now: Finish,
    saver: Sender<Finish>,
    /// The theme as it was loaded. The one in use is made from it for the finish.
    loaded: Arc<Theme>,
    grounds: Grounds,
    /// What the page was last taken from; it stays while a search finds nothing.
    seen: Option<Rgba>,
}

impl Finishing {
    pub(super) fn new(now: Finish, saver: Sender<Finish>, loaded: Arc<Theme>) -> Self {
        Self { now, saver, loaded, grounds: Grounds::default(), seen: None }
    }

    /// The theme as it was loaded, whatever the finish makes of it.
    pub(super) fn loaded(&self) -> &Theme {
        &self.loaded
    }
}

/// `loaded` as `finish` shows it.
pub(super) fn dressed(loaded: &Arc<Theme>, finish: Finish) -> Arc<Theme> {
    let mut theme = Theme::clone(loaded);
    match finish {
        Finish::Glass => theme.make_glass(),
        Finish::Flat => theme.make_flat(),
    }
    Arc::new(theme)
}

fn colour(c: [u8; 3]) -> Rgba {
    Rgba::rgb8(c[0], c[1], c[2], 1.0)
}

impl PhlowRoot {
    pub(super) fn finish_now(&self) -> Finish {
        self.finishing.now
    }

    pub(super) fn is_flat(&self) -> bool {
        self.theme.flat
    }

    /// The one way that the finish changes.
    pub(super) fn set_finish(&mut self, finish: Finish, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.finishing.now, finish) == finish {
            return;
        }
        let _ = self.finishing.saver.send(finish);
        self.dress(self.finishing.loaded.clone());
        // At once, so that the two can be compared.
        let now = Instant::now();
        self.fade = TokenFade::steady(self.theme.tokens, now);
        self.finishing.grounds = Grounds::default();
        self.light_room(Duration::ZERO, now, cx);
        cx.notify();
    }

    /// Puts on `loaded` as the finish shows it. Whatever was set in the old one
    /// is set again.
    pub(super) fn dress(&mut self, loaded: Arc<Theme>) {
        self.theme = dressed(&loaded, self.finishing.now);
        self.finishing.loaded = loaded;
        self.theme_rev += 1;
    }

    /// The deck in flat once it has the colour of the record that is heard.
    pub(super) fn heard_ground(&self) -> Option<Rgba> {
        let song = self.player.song()?;
        let album = song.album_id.and_then(|id| self.snap.album_by_id(id));
        let palette = album.and_then(|a| self.snap.albums.get(a as usize)?.palette.as_ref());
        Some(self.theme.deck(palette.map_or(colour(song.tone), |p| deck_seed(colour(p.background), colour(p.accent)))))
    }

    /// The colours of this frame, and whether they are on their way to others.
    pub(super) fn surfaces(&mut self, now: Instant) -> (Surfaces, bool) {
        if !self.is_flat() {
            return (Surfaces::glass(self.fade.at(now)), false);
        }
        let base = self.finishing.loaded.tokens.surface_base;
        let palette = |album: u32| self.snap.albums.get(album as usize).and_then(|a| a.palette.as_ref());
        let deck = self.heard_ground();
        let page = if let Some(deck) = deck.filter(|_| self.listening()) {
            // Nothing is there but what is heard, so the deck is all of it.
            deck
        } else {
            if !self.found_no_record() {
                let seed = |p: &phlow_library::CoverPalette| page_seed(colour(p.background), colour(p.accent));
                self.finishing.seen = Some(self.room_album().and_then(palette).map_or(base, seed));
            }
            self.theme.page(self.finishing.seen.unwrap_or(base))
        };
        let deck = deck.unwrap_or_else(|| self.theme.sheet_on(page));
        let (page, deck, moving) = self.finishing.grounds.go(page, deck, self.still(), now);
        (Surfaces::flat(&self.theme, page, deck), moving)
    }
}
