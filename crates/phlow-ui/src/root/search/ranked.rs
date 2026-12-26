//! The forgiving search in the window: one list with the best guess first and
//! larger, each row saying what it is and whose. The covers go along with the
//! row that Enter takes.

use std::rc::Rc;
use std::time::Instant;

use gpui::{Context, ElementId, KeyDownEvent, Window};

use super::{BEST_NAME, BEST_THUMB, Row, THUMB, WORDS, hear, hit_album, hit_name, hit_tone};
use crate::caption::sanitize_caption_line;
use crate::root::{Experiment, PhlowRoot};
use crate::search::{Hit, Rows, hit_id};
use crate::text::{Look, MARK_WEIGHT, fit_line, fit_marks};

/// Weight of the marked letters in the best guess, whose name is heavy itself,
/// and of the others.
const BEST_WEIGHTS: (f32, f32) = (500.0, 700.0);

impl PhlowRoot {
    /// The forgiving search was turned on, or off: what is typed is asked again,
    /// and nothing else changes.
    pub(in crate::root) fn experiment_changed_search(&mut self, enabled: bool, _: &mut Window, cx: &mut Context<Self>) {
        self.search.session.set_forgiving(enabled);
        if !enabled {
            self.stop_hearing(hear::Then::Return, cx);
        }
        self.follow_stack();
        let ask = self.search.session.ask_again(&self.snap);
        if ask.is_some() {
            self.ask_library(ask);
            self.searched(cx);
        }
    }

    /// How the rows stand that there are now.
    pub(in crate::root) fn hit_layout(&self) -> Rows {
        let session = &self.search.session;
        let ranked = session.ranked();
        let songs = || session.hits().iter().any(|hit| matches!(hit, Hit::Track(_)));
        Rows { count: session.hits().len(), ranked, foot: ranked && (self.search.aside.is_on() || (self.can_hear() || self.queue_tools()) && songs()) }
    }

    /// Sends the covers to the record that Enter takes, if they show what was
    /// found.
    pub(super) fn bring_hit(&mut self) {
        let session = &self.search.session;
        if !session.ranked() || !session.leads_covers() {
            return;
        }
        let order = self.browse.order(&self.snap);
        let slot = session.active_hit().and_then(|hit| match hit {
            Hit::Artist(a) => self.snap.artists[a as usize].albums.iter().find_map(|&a| order.slot(a)),
            hit => order.slot(hit_album(hit, &self.snap)?),
        });
        let Some(slot) = slot else { return };
        let travels = self.stack.rev() == self.browse.order_rev;
        if !travels {
            // The covers are others now, and do not travel.
            self.browse.album_id = order.album(slot).map(|a| self.snap.albums[a as usize].id);
            self.browse.song_focus = None;
            self.browse.track_focus_id = None;
        }
        let elsewhere = self.browse.album_target != slot as u32;
        self.browse.album_target = slot as u32;
        if travels && elsewhere {
            self.stack.go_to(slot, self.motion_style(), Instant::now());
        }
    }

    /// A key that the text has no use for.
    pub(super) fn search_key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let m = e.keystroke.modifiers;
        let free = m.control && !m.shift && !m.alt && !m.platform && !m.function;
        if e.keystroke.key != "enter" || !free || !self.experiment(Experiment::Search) {
            return;
        }
        cx.stop_propagation();
        if e.is_held {
            return;
        }
        match self.search.session.active_hit() {
            Some(Hit::Track(t)) => self.hear_song(self.snap.tracks[t as usize].id, cx),
            _ => drop(self.stop_hearing(hear::Then::Return, cx)),
        }
    }

    /// Sets the rows of a ranked answer. `small` is the line under the names.
    pub(super) fn set_ranked(&mut self, width: f32, label: &Look, small: &Look, window: &Window) {
        let (s, session, can_hear) = (&self.snap, &self.search.session, self.can_hear());
        let best = Look { size: BEST_NAME.0, line: BEST_NAME.1, weight: BEST_WEIGHTS.0, ..label.clone() };
        let rows = session.hits().iter().enumerate().map(|(i, &hit)| {
            let record = hit_album(hit, s).map(|a| &s.albums[a as usize]);
            let (kind, id, text, about) = match hit {
                Hit::Album(a) => {
                    let a = &s.albums[a as usize];
                    let year = a.year.map(|y| format!(" · {y}")).unwrap_or_default();
                    ("hit-album", a.id.0, &a.title, format!("Album · {}{year}", a.artist))
                }
                Hit::Artist(a) => {
                    let a = &s.artists[a as usize];
                    let n = a.albums.len();
                    ("hit-artist", a.id.0, &a.name, format!("Artist · {n} {}", if n == 1 { "album" } else { "albums" }))
                }
                Hit::Track(t) => {
                    let t = &s.tracks[t as usize];
                    ("hit-song", t.id.0, &t.title, format!("Song · {} · {}", t.artist, s.albums[t.album as usize].title))
                }
            };
            let song = match hit {
                Hit::Track(t) if can_hear => Some(s.tracks[t as usize].id),
                _ => None,
            };
            let large = i == 0;
            let before = WORDS.0 + if large { BEST_THUMB - THUMB.1 } else { 0.0 };
            let next = self.queue_tools() && matches!(hit, Hit::Track(_));
            let after = match (song.is_some(), next) {
                (true, true) => hear::BUTTON_ROOM + hear::NEXT_OFFSET,
                (true, _) | (_, true) => hear::BUTTON_ROOM,
                _ => WORDS.1,
            };
            let room = (width - before - after).max(0.0);
            let marks = session.marks(i);
            let ranges: Vec<_> = marks.iter().map(|m| m.range.clone()).collect();
            let (look, weight) = if large { (&best, BEST_WEIGHTS.1) } else { (label, MARK_WEIGHT) };
            let label = fit_marks(text, &ranges, weight, look, room, window);
            let corrected = marks.iter().filter(|m| !m.exact).filter_map(|m| label.stretch(&m.range)).collect();
            let about = sanitize_caption_line(&about);
            let under = fit_line(&about, small, room, window);
            Rc::new(Row {
                id: ElementId::NamedInteger(kind.into(), id as u64),
                hit: hit_id(hit, s),
                name: hit_name(hit, s),
                #[cfg(test)]
                beneath: under.says(&about).into(),
                under: Some(under),
                label,
                cover: record.and_then(|r| r.cover),
                tone: hit_tone(hit, s),
                corrected,
                song,
            })
        });
        self.search.rows = rows.collect();
    }
}
