//! The poses about a list: `--pose artists` for the directory, `artist` for the
//! records of one artist, the one with the most of them, and `songs` for the
//! table.
//!
//! `-focus` shows the keyboard's ring, `-scrolled` the middle of the list,
//! `-long` the longest name, `-sorted` the table by year and title, and
//! `-playing` plays a song (see `probe`). `fling-artists` and `fling-songs`
//! flick the list on a touchpad for ten seconds. `scrub-songs` drags the thumb
//! of the table from end to end for as long.
//!
//! The poses about what stands over a view: `listening`, and `queue` for the
//! sheet over the deck, while a song plays. `-focus` has the keyboard on the
//! second song to come, `-scrolled` shows the middle of the queue and `-end` a
//! queue whose last song plays. `fling-queue` flicks 10,000 entries beside the
//! record, and `fling-under-queue` the covers under the open sheet.
//!
//! `keys` is the sheet of shortcuts, with nothing playing. `keys-focus` has the
//! keyboard's ring on its button, `keys-scrolled` shows the middle of its rows in
//! a window too low for them, and `keys-queue` has it over the open queue.
//!
//! The poses about search: `search:dune` types that, and `search` a word that
//! many names begin with. `search-last` has the keyboard on the last row, and `search-none`
//! finds nothing. `fling-under-search` flicks the covers under the results, and
//! `type-search` measures the typing (see `typing`).

use std::sync::Arc;
use std::time::Duration;

use gpui::{Context, Modifiers, PlatformInput, ScrollDelta, ScrollEvent, TouchPhase, Window, point, px};
use phlow_library::Column;

use super::PhlowRoot;
use super::songs::thumb_track;
use crate::artists::Directory;
use crate::header::Rect;
use crate::layout::Frame;
use crate::listening::stage_layout;
use crate::state::{Action, Key, KeyPress, View};

/// What a pose is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Posed {
    Artists,
    /// The records of one artist.
    Artist,
    Songs,
}

/// What the list shows in a pose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Part {
    Rest,
    Focus,
    Scrolled,
    Long,
    Sorted,
    Playing,
    Fling,
    Scrub,
    /// The names with photos, made up from the covers of the library.
    Photos,
}

pub(super) fn posed(pose: &str) -> Option<(Posed, Part)> {
    let measured = ["fling", "scrub"].into_iter().find_map(|how| Some((pose.strip_prefix(how)?.strip_prefix('-')?, how)));
    let (view, part) = measured.unwrap_or_else(|| pose.split_once('-').unwrap_or((pose, "")));
    let view = match view {
        "artists" => Posed::Artists,
        "artist" => Posed::Artist,
        "songs" => Posed::Songs,
        _ => return None,
    };
    Some(match (view, part) {
        (_, "") => (view, Part::Rest),
        (_, "focus") => (view, Part::Focus),
        (_, "playing") => (view, Part::Playing),
        (Posed::Artists | Posed::Songs, "scrolled") => (view, Part::Scrolled),
        (Posed::Artists, "long") => (view, Part::Long),
        (Posed::Artists, "photos") => (view, Part::Photos),
        (Posed::Songs, "sorted") => (view, Part::Sorted),
        (Posed::Artists | Posed::Songs, "fling") => (view, Part::Fling),
        (Posed::Songs, "scrub") => (view, Part::Scrub),
        _ => return None,
    })
}

/// What stands over the view in a pose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Over {
    Listening,
    Queue,
    /// The sheet of shortcuts.
    Keys,
}

/// What a pose about one of them shows, or measures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum OverPart {
    Rest,
    Focus,
    Scrolled,
    /// Nothing comes after the song that plays.
    End,
    /// Its list is flung.
    Fling,
    /// The covers are, under it.
    Under,
    /// The queue is open under it.
    Queue,
}

pub(super) fn posed_over(pose: &str) -> Option<(Over, OverPart)> {
    Some(match pose {
        "listening" => (Over::Listening, OverPart::Rest),
        "listening-focus" => (Over::Listening, OverPart::Focus),
        "listening-scrolled" => (Over::Listening, OverPart::Scrolled),
        "listening-end" => (Over::Listening, OverPart::End),
        "queue" => (Over::Queue, OverPart::Rest),
        "queue-focus" => (Over::Queue, OverPart::Focus),
        "queue-scrolled" => (Over::Queue, OverPart::Scrolled),
        "queue-end" => (Over::Queue, OverPart::End),
        "keys" => (Over::Keys, OverPart::Rest),
        "keys-focus" => (Over::Keys, OverPart::Focus),
        "keys-scrolled" => (Over::Keys, OverPart::Scrolled),
        "keys-queue" => (Over::Keys, OverPart::Queue),
        "fling-queue" => (Over::Listening, OverPart::Fling),
        "fling-under-queue" => (Over::Queue, OverPart::Under),
        _ => return None,
    })
}

/// What a pose about search shows, or measures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Sought {
    Rest,
    /// The last row is the one that Enter takes.
    Last,
    /// The covers are flung under the results.
    Under,
    Typing,
}

/// What a pose about search types, and what it is about.
pub(super) fn posed_search(pose: &str) -> Option<(&str, Sought)> {
    let (name, query) = pose.split_once(':').unwrap_or((pose, "the"));
    Some(match name {
        "search" => (query, Sought::Rest),
        "search-last" => (query, Sought::Last),
        "search-none" => ("zzzz", Sought::Rest),
        "fling-under-search" => (query, Sought::Under),
        "type-search" => ("", Sought::Typing),
        _ => return None,
    })
}

/// How fast the fingers of a fling go, in logical pixels a second.
const SPEED: f32 = 8000.0;

/// What the fingers did in one frame of a fling, over the middle of `list`.
pub(super) fn flick(list: Rect, up: bool, took: Duration, lift: bool) -> PlatformInput {
    let way = SPEED * took.as_secs_f32().min(0.05) * if up { 1.0 } else { -1.0 };
    PlatformInput::Scroll(ScrollEvent {
        position: point(px(list.x + list.w / 2.0), px(list.y + list.h / 2.0)),
        delta: ScrollDelta::Pixels(point(px(0.0), px(if lift { 0.0 } else { way }))),
        modifiers: Modifiers::default(),
        touch_phase: if lift { TouchPhase::Ended } else { TouchPhase::Moved },
        ..ScrollEvent::default()
    })
}

impl PhlowRoot {
    /// The pose about a list, if this run has one.
    pub(super) fn list_pose(&self) -> Option<(Posed, Part)> {
        self.pose.as_deref().and_then(posed)
    }

    /// For the poses about a list: whether it shows as the pose wants it. Takes
    /// the next step towards that if not.
    pub(super) fn pose_list(&mut self, f: &Frame, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((about, part)) = self.list_pose() else { return true };
        let wanted = match about {
            Posed::Artists => View::Artists,
            Posed::Artist => {
                let most = self.snap.artists.iter().rev().max_by_key(|a| a.albums.len());
                View::Albums { scope: most.map(|a| a.id) }
            }
            Posed::Songs => View::Songs,
        };
        if *self.browse.view() != wanted {
            cx.defer_in(window, move |this, window, cx| match (wanted, this.browse.view()) {
                (View::Albums { scope: Some(id) }, View::Artists) => this.open_name(id, window, cx),
                (View::Songs, _) => this.go(KeyPress::new(Key::Digit(3)), window, cx),
                _ => this.go(KeyPress::new(Key::Digit(2)), window, cx),
            });
            window.request_animation_frame();
            return false;
        }
        if about == Posed::Artists {
            let d = Directory::new(f);
            let longest = || (0..self.snap.artists.len()).max_by_key(|i| self.snap.artists[*i].name.chars().count());
            let there = match part {
                Part::Photos => {
                    self.pose_photos();
                    true
                }
                Part::Scrolled => {
                    let to = (d.height(self.snap.artists.len()) - d.list.h).max(0.0) * 0.45;
                    let there = (self.names.scroll.pos() - to).abs() < 1.0;
                    self.names.scroll.place(to);
                    there
                }
                Part::Long => longest().is_none_or(|row| {
                    let there = self.browse.artist_focus as usize == row;
                    if !there {
                        self.pick_name(row as u32, cx);
                    }
                    there
                }),
                _ => true,
            };
            if !there {
                window.request_animation_frame();
                return false;
            }
        }
        if about == Posed::Songs {
            let by = |r: &Self, i: usize| r.browse.songs.keys.get(i).map(|k| k.column);
            match part {
                // Not shown yet.
                _ if self.browse.songs.table().is_none() => return false,
                Part::Scrolled => {
                    let scroll = &mut self.songs.scroll;
                    let to = (scroll.exact() + f64::from(scroll.below())) * 0.45;
                    if (scroll.exact() - to).abs() >= 1.0 {
                        scroll.place(to);
                        window.request_animation_frame();
                        return false;
                    }
                }
                Part::Sorted if by(self, 0) != Some(Column::Year) => {
                    self.sort_by(Column::Year, false, cx);
                    self.sort_by(Column::Year, false, cx);
                    self.sort_by(Column::Title, true, cx);
                    return false;
                }
                Part::Sorted => return self.sorted(),
                _ => {}
            }
        }
        true
    }

    /// Gives every artist but each third the cover of another one's record as a
    /// photo, and every second of those a credit: what the engine will send.
    fn pose_photos(&mut self) {
        let covers: Vec<_> = self.snap.albums.iter().filter_map(|a| a.cover).collect();
        if !self.photos.photos.is_empty() || covers.is_empty() {
            return;
        }
        let photos = self.snap.artists.iter().enumerate().filter(|(i, _)| i % 3 != 2).map(|(i, a)| {
            let credit = (i % 2 == 0).then(|| phlow_library::PhotoCredit {
                author: if i % 4 == 0 { "A. Painter" } else { "Photographic Archive of the Municipal Concert Halls, Rotterdam" }.into(),
                licence: "CC BY-SA 4.0".into(),
                page: "https://example.org/photo".into(),
            });
            // One of them cannot be read.
            let cover = if i % 9 == 4 { phlow_library::CoverKey(i as u128) } else { covers[(i * 7 + 3) % covers.len()] };
            (a.id, phlow_library::ArtistPhoto { cover, credit })
        });
        self.photos = Arc::new(phlow_library::ArtistPhotos { photos: photos.collect(), search: phlow_library::PhotoSearch::Done });
    }

    /// The pose about what stands over the view, if this run has one.
    pub(super) fn over_pose(&self) -> Option<(Over, OverPart)> {
        self.pose.as_deref().and_then(posed_over)
    }

    /// For the poses about it: whether it is open and shows what the pose wants.
    /// Takes the next step towards that if not.
    pub(super) fn pose_over(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((over, part)) = self.over_pose() else { return true };
        let open = match over {
            Over::Listening => self.listening(),
            Over::Queue => self.browse.queue_open,
            Over::Keys => self.browse.help_open,
        };
        let (items, cursor) = self.player.queue();
        let walk = over != Over::Keys && part == OverPart::Focus && self.queue.on.visible_index(&items, cursor).is_none_or(|row| row < 2);
        let scroll = if over == Over::Keys { &mut self.help.scroll } else { &mut self.queue.scroll };
        let (exact, below) = (scroll.exact(), f64::from(scroll.below()));
        let to = (exact + below) * 0.45;
        if open && part == OverPart::Scrolled && (exact - to).abs() >= 1.0 {
            scroll.place(to);
        } else if open && !walk {
            return true;
        } else {
            cx.defer_in(window, move |this, window, cx| {
                let action = match over {
                    _ if open => Action::WalkQueue(Key::Down),
                    Over::Listening => this.browse.toggle_listening(),
                    Over::Queue => this.browse.toggle_queue(),
                    Over::Keys if part == OverPart::Queue && !this.browse.queue_open => this.browse.toggle_queue(),
                    Over::Keys => this.browse.handle_key(KeyPress::new(Key::Question), &this.snap),
                };
                this.act(action, window, cx);
            });
        }
        window.request_animation_frame();
        false
    }

    /// What the pose about search is about, if this run has one.
    pub(super) fn search_pose(&self) -> Option<Sought> {
        self.pose.as_deref().and_then(posed_search).map(|(_, part)| part)
    }

    /// For the poses about search: whether it is open and has found what the
    /// pose types. Takes the next step towards that if not.
    pub(super) fn pose_search(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((query, part)) = self.pose.as_deref().and_then(posed_search) else { return true };
        let query = query.to_owned();
        let last = self.search.session.hits().len().checked_sub(1);
        if !self.searching() {
            cx.defer_in(window, |this, window, cx| this.open_search(window, cx));
        } else if part == Sought::Typing {
            return true;
        } else if self.search.session.query() != query {
            cx.defer_in(window, move |this, window, cx| {
                let field = this.search.field.clone();
                field.update(cx, |field, cx| field.set_text(&query, window, cx));
                this.search_for(&query, cx);
            });
        } else if !query.is_empty() && !self.search.session.has_results() {
            // The answer asks for a frame.
            return false;
        } else if part == Sought::Last && self.search.session.selected() != last {
            self.step_hit(isize::MAX, cx);
        } else {
            return true;
        }
        window.request_animation_frame();
        false
    }

    /// Plays a song in view in the table, one that is long enough to stand still
    /// for a picture. Returns whether there is one.
    pub(super) fn play_in_view(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(table) = self.browse.songs.table().cloned() else { return false };
        let rows = self.browse.songs.first + 3..table.len();
        let Some(row) = rows.into_iter().find(|row| table.song(*row).duration_ms > 60_000) else { return false };
        self.play_songs(row, cx);
        true
    }

    /// The list that a fling is over, and where it is in it: whether it is at
    /// its top, and whether at its end.
    pub(super) fn flung_list(&self, f: &Frame) -> Option<(Rect, bool, bool)> {
        if let Some((_, OverPart::Fling)) = self.over_pose() {
            let scroll = &self.queue.scroll;
            return Some((stage_layout(f, true).queue.list, scroll.pos() <= 0.0, scroll.below() <= 0.0));
        }
        let (about, Part::Fling) = self.list_pose()? else { return None };
        let (list, scroll) = match about {
            Posed::Artists | Posed::Artist => (Directory::new(f).list, &self.names.scroll),
            Posed::Songs => (self.sheet_in(f).list, &self.songs.scroll),
        };
        Some((list, scroll.pos() <= 0.0, scroll.below() <= 0.0))
    }

    /// The way of the pointer that drags the thumb of the table from its top to
    /// its end.
    pub(super) fn scrubbed_list(&self, f: &Frame) -> Option<Rect> {
        let (Posed::Songs, Part::Scrub) = self.list_pose()? else { return None };
        let (thumb, track) = (self.songs_thumb(f)?, thumb_track(self.sheet_in(f).list));
        let half = thumb.h / 2.0;
        Some(Rect { x: thumb.x + thumb.w / 2.0, y: track.y + half, w: 0.0, h: track.h - thumb.h })
    }

    /// The list of a pose goes to its top, to be measured from there.
    pub(super) fn list_to_top(&mut self) {
        self.names.scroll.reset();
        self.songs.scroll.reset();
        self.queue.scroll.reset();
    }

    /// Where the list that was measured ended up.
    pub(super) fn list_place(&self) -> String {
        let (n, what, scroll) = match self.list_pose() {
            None => (self.player.queue().0.len(), "entries", &self.queue.scroll),
            Some((Posed::Songs, _)) => (self.snap.tracks.len(), "songs", &self.songs.scroll),
            _ => (self.snap.artists.len(), "artists", &self.names.scroll),
        };
        format!("{n} {what}, at {:.0} of {:.0} px", scroll.pos(), scroll.exact() + f64::from(scroll.below()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn poses_name_a_view_and_a_part() {
        assert_eq!(posed("artists"), Some((Posed::Artists, Part::Rest)));
        assert_eq!(posed("artist-focus"), Some((Posed::Artist, Part::Focus)));
        assert_eq!(posed("fling-artists"), Some((Posed::Artists, Part::Fling)));
        assert_eq!(posed("scrub-songs"), Some((Posed::Songs, Part::Scrub)));
        assert_eq!(posed("songs-sorted"), Some((Posed::Songs, Part::Sorted)));
        for other in ["rest", "fling", "fling-playing", "hint-artist", "artist-scrolled", "artists-x", "scrub", "scrub-artists", "fling-artist"] {
            assert_eq!(posed(other), None, "{other}");
        }
        assert_eq!(posed_over("queue-focus"), Some((Over::Queue, OverPart::Focus)));
        assert_eq!(posed_over("fling-under-queue"), Some((Over::Queue, OverPart::Under)));
        assert_eq!(posed_over("keys"), Some((Over::Keys, OverPart::Rest)));
        assert_eq!(posed_over("keys-queue"), Some((Over::Keys, OverPart::Queue)));
        for other in ["rest", "songs", "fling", "queue-x", "keys-x"] {
            assert_eq!(posed_over(other), None, "{other}");
        }
        assert_eq!(posed_search("search:dune 3"), Some(("dune 3", Sought::Rest)));
        assert_eq!(posed_search("fling-under-search"), Some(("the", Sought::Under)));
        for other in ["rest", "searches", "fling-search:a"] {
            assert_eq!(posed_search(other), None, "{other}");
        }
    }
}
