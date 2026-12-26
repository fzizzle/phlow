//! Which control a hint belongs to, what it says and where it goes.

use std::time::Instant;

use gpui::{AnyElement, Context, SharedString, TextRun, Window, font, px};

use phlow_audio::QueueKey;
use phlow_library::{Bucket, Column};

use super::experiments::{CLOSE_EXPERIMENTS, Trial};
use super::player::Part;
use super::ruler::LETTERS;
use super::wall::WallPart;
use super::{PhlowRoot, wake_at, white};
use crate::artists::{Directory, credit_text};
use crate::caption::{CAPTION_BUTTON_FACE, caption_layout, sanitize_caption_line};
use crate::filing::Filing;
use crate::header::{Control, HeaderLayout, Rect};
use crate::layout::Frame;
use crate::songs::format_duration as clock;
use crate::state::View;
use crate::tooltip::{MAX_TEXT, even_digits, hint, place};

/// Everything that has a hint and can take focus by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tip {
    Header(Control),
    /// The person under the cover, or the stack icon once the artist's records show.
    Artist,
    /// The album title, while it is cut.
    Title,
    /// The artist line, while it is cut.
    ArtistLine,
    Append,
    /// A fact under the caption, which files the records.
    Fact(Filing),
    /// A song of the album in front, by its place.
    Song(usize),
    /// A name in the directory, by its place, while it is cut.
    Name(usize),
    /// The photo beside a name, which says who made it.
    Photo(usize),
    /// The credit of that photo at the records that are open, which opens its page.
    Credit,
    /// A header of the Songs table.
    Sort(Column),
    /// A song of the table, by its row, while a word of it is cut.
    Row(usize),
    /// The colour strip: the name of the album under its playhead.
    Strip,
    /// A letter of the index, by its bucket.
    Letter(u8),
    /// The arrows beside the compact letters.
    Earlier,
    Later,
    /// Something in the deck.
    Deck(Part),
    /// An entry of the queue, and the button at the end of its row.
    Queued(QueueKey),
    Unqueue(QueueKey),
    /// The buttons that put an entry, or only one song of a list, next.
    QueueNext(QueueKey),
    PlayNext(usize),
    /// The button that takes the last change of the queue back.
    UndoQueue,
    /// The sign that nothing comes after the playing song.
    QueueEnd,
    /// The button that closes the queue over the deck.
    CloseQueue,
    /// The button that closes search.
    CloseSearch,
    /// The button that closes the sheet of shortcuts.
    CloseHelp,
    /// Something in the panel of the experiments.
    Trial(Trial),
    /// Something on the wall over the Songs table.
    Wall(WallPart),
    /// The song and the album of the listening view, while they are cut.
    StageSong,
    StageAlbum,
}

/// What the buttons that close a sheet say.
pub(super) const CLOSE_QUEUE: &str = "Close queue";
pub(super) const CLOSE_HELP: &str = "Close shortcuts";

/// The controls under the cover, in tab order.
pub(super) const CAPTION_TIPS: [Tip; 4] = [Tip::Artist, Tip::Title, Tip::ArtistLine, Tip::Append];

/// The control that a `hint` pose focuses as if by Tab.
pub(super) fn posed(pose: &str) -> Option<Tip> {
    Some(match pose {
        "hint" => Tip::Header(Control::Albums),
        "hint-artist" => Tip::Artist,
        "hint-title" => Tip::Title,
        "hint-append" => Tip::Append,
        "hint-song" => Tip::Song(0),
        "hint-strip" => Tip::Strip,
        "hint-letter" => Tip::Letter(0),
        _ => return None,
    })
}

/// Top-left corner of the `bubble` for `tip`, which stands at `at`. `index` is
/// whether the strip and the letters show.
pub(super) fn spot(tip: Tip, at: Rect, bubble: (f32, f32), f: &Frame, index: bool) -> (f32, f32) {
    let (x, y) = place((at.x, at.y, at.w, at.h), bubble, (f.w, f.h));
    match tip {
        // Under the picture, from where the name begins: both stay to be seen.
        Tip::Name(_) | Tip::Photo(_) => {
            let d = Directory::new(f);
            let (row, foot) = if matches!(tip, Tip::Name(_)) { (at.x, at.y + d.picture().y + d.photo) } else { (at.x - d.inset.0, at.y + at.h) };
            let x = (row + d.text).min(f.w - bubble.0 - 12.0).max(12.0);
            (x, (foot + 6.0).min(f.h - bubble.1 - 12.0).max(12.0))
        }
        Tip::Song(_) | Tip::Row(_) | Tip::Queued(_) => {
            let x = (at.x + 24.0).clamp(12.0, (f.w - bubble.0 - 12.0).max(12.0));
            (x, (at.y - bubble.1 - 6.0).max(12.0))
        }
        // Clear of the whole caption, and of the strip over the letters.
        Tip::Artist | Tip::Title | Tip::ArtistLine | Tip::Append | Tip::Fact(_) => (x, f.cap_top - bubble.1 - 8.0),
        Tip::Letter(_) | Tip::Earlier | Tip::Later => (x, f.index_top - bubble.1 - 8.0),
        // The volume at the head of the queue.
        Tip::Deck(_) if at.y + at.h <= f.player_top => (x, y),
        // In place of the letters, from the top of their row: any lower it would cut
        // through them.
        Tip::Deck(part) if part.is_rail() && index => (x, f.index_top + LETTERS.0),
        // In the sheet's header beside it. Under it, it would hide the first row.
        Tip::CloseHelp | Tip::Trial(_) => (at.x - bubble.0 - 8.0, at.y + (at.h - bubble.1) / 2.0),
        // Clear of the whole deck: a rail is dragged without covering a button.
        Tip::Deck(_) => (x, f.player_top - bubble.1 - 8.0),
        _ => (x, y),
    }
}

impl PhlowRoot {
    pub(super) fn schedule_hint(&mut self, cx: &mut Context<Self>) {
        self.hint_timer = self.hints.next_wake().map(|at| wake_at(at, cx));
    }

    /// The pointer came over `tip`, or left it.
    pub(super) fn hover_tip(&mut self, tip: Tip, over: bool, cx: &mut Context<Self>) {
        if over && (self.ruler.held() || self.player.held()) {
            // What the pointer passes while it holds the index or a rail says nothing.
            return;
        }
        if over {
            self.hovered = Some(tip);
            self.hints.hover(tip, Instant::now());
            self.schedule_hint(cx);
        } else {
            if self.hovered == Some(tip) {
                self.hovered = None;
            }
            self.hints.leave(tip);
        }
        cx.notify();
    }

    /// What `tip` says now: the control's name, or the whole of a cut line.
    pub(super) fn tip_text(&self, tip: Tip) -> Option<SharedString> {
        let album = || self.browse.front(&self.snap).map(|a| &self.snap.albums[a as usize]);
        Some(match tip {
            Tip::Header(c) => self.header_tip(c).unwrap_or_else(|| c.tip().into()),
            Tip::Artist if self.browse.active_scope().is_some() => "Show all albums".into(),
            Tip::Artist => format!("Show albums by {}", sanitize_caption_line(&album()?.artist)).into(),
            Tip::Append => self.append_tip(),
            Tip::Fact(by) => self.fact_tip(by)?,
            Tip::Title => {
                self.caption.cut().0.then_some(())?;
                sanitize_caption_line(&album()?.title).into_owned().into()
            }
            Tip::ArtistLine => {
                self.caption.cut().1.then_some(())?;
                sanitize_caption_line(&album()?.artist).into_owned().into()
            }
            Tip::Song(i) if let Some(says) = self.play_from_tip(i) => says,
            Tip::Song(i) => {
                let song = &self.snap.tracks[*album()?.tracks.get(i)? as usize];
                let verb = if self.sounding && self.playing == Some(song.id) { "Pause" } else { "Play" };
                let text = format!("{verb} {} · {} · {}", song.title, song.artist, clock(song.duration_ms));
                sanitize_caption_line(&text).into_owned().into()
            }
            Tip::Strip => sanitize_caption_line(&album()?.title).into_owned().into(),
            Tip::Name(i) => self.cut_name(i)?,
            Tip::Photo(i) => sanitize_caption_line(&credit_text(self.credit_of(i)?)).into_owned().into(),
            Tip::Credit => self.credit_tip()?,
            Tip::Sort(column) => self.sort_tip(column),
            Tip::Wall(part) => self.wall_tip(part)?,
            Tip::Row(i) => self.row_tip(i)?,
            Tip::Letter(b) if *self.browse.view() != View::Artists && self.browse.filed().is_some() => {
                self.browse.filed()?.hint(b as usize)?.into()
            }
            Tip::Letter(b) => {
                let first = if *self.browse.view() == View::Artists { "artist" } else { "album" };
                format!("First {first} under {}", Bucket(b).glyph()).into()
            }
            Tip::Earlier => "Earlier letters".into(),
            Tip::Later => "Later letters".into(),
            Tip::Deck(part) => self.trip_tip(part).or_else(|| self.deck_tip(part, Instant::now()))?,
            Tip::Queued(key) => self.queued_tip(key)?,
            Tip::Unqueue(key) => self.unqueue_tip(key)?,
            Tip::QueueNext(key) => self.queue_next_tip(key)?,
            Tip::PlayNext(i) => self.play_next_tip(i)?,
            Tip::UndoQueue => self.undo_tip()?,
            Tip::QueueEnd => "End of queue".into(),
            Tip::CloseQueue => CLOSE_QUEUE.into(),
            Tip::CloseSearch => "Close search".into(),
            Tip::CloseHelp => CLOSE_HELP.into(),
            // Everything else in there says what it is.
            Tip::Trial(Trial::Close) => CLOSE_EXPERIMENTS.into(),
            Tip::Trial(_) => return None,
            Tip::StageSong => self.words.cut().0.then(|| self.player.song().map(|s| s.title.clone()))??,
            Tip::StageAlbum => self.words.cut().1.then(|| self.player.song().map(|s| s.album.clone()))??,
        })
    }

    /// The rectangle `tip` belongs to, in window coordinates.
    pub(super) fn tip_rect(&self, tip: Tip, f: &Frame, hl: &HeaderLayout) -> Option<Rect> {
        let c = caption_layout(f);
        let face = |(x, y): (f32, f32)| Rect { x, y, w: CAPTION_BUTTON_FACE, h: CAPTION_BUTTON_FACE };
        let line = |y: f32, h: f32| Rect { x: c.text_left, y, w: c.text_width, h };
        match tip {
            Tip::Header(c) => hl.controls.iter().find(|(k, _)| *k == c).map(|(_, r)| *r),
            Tip::Artist => Some(face(c.artist_button)),
            Tip::Append => Some(face(c.append_button)),
            Tip::Fact(by) => self.album_facts.rect(by),
            Tip::Title => Some(line(f.cap_top, f.title_line)),
            Tip::ArtistLine => Some(line(f.cap_top + f.title_line, f.artist_line())),
            Tip::Song(i) => self.song_rect(i, f),
            Tip::Name(i) => Some(self.name_rect(i, f)),
            Tip::Photo(i) => {
                let (row, at) = (self.name_rect(i, f), self.directory_in(f).picture());
                Some(Rect { x: row.x + at.x, y: row.y + at.y, ..at })
            }
            Tip::Credit => self.credit_rect(),
            Tip::Sort(column) => self.head_rect(column, f),
            Tip::Wall(part) => self.wall_rect(part, f),
            Tip::Row(i) => Some(self.row_rect(i, f)),
            Tip::Strip | Tip::Letter(_) | Tip::Earlier | Tip::Later => self.ruler_tip_rect(tip),
            Tip::Deck(part) => self.deck_tip_rect(part, Instant::now()),
            Tip::Queued(key) => self.queued_rect(key, f),
            Tip::Unqueue(key) => self.unqueue_rect(key, f),
            Tip::QueueNext(key) => self.unqueue_rect(key, f).map(|r| Rect { x: r.x - r.w, ..r }),
            Tip::PlayNext(i) if *self.browse.view() == View::Songs => Some(self.row_rect(i, f)).map(|r| Rect { w: r.w.min(44.0), ..r }),
            Tip::PlayNext(i) => self.song_rect(i, f).map(|r| Rect { x: r.x + r.w - 40.0, w: 40.0, ..r }),
            Tip::UndoQueue => self.undo_rect(f),
            Tip::QueueEnd => self.queue_end_rect(f),
            Tip::CloseQueue => self.close_rect(f),
            Tip::CloseSearch => self.close_search_rect(f),
            Tip::CloseHelp => self.close_help_rect(f),
            Tip::Trial(trial) => self.trial_rect(trial, f),
            Tip::StageSong | Tip::StageAlbum => self.stage_tip_rect(tip, f),
        }
    }

    pub(super) fn hint_element(&self, tip: Tip, f: &Frame, hl: &HeaderLayout, window: &mut Window) -> Option<AnyElement> {
        if tip == Tip::Deck(Part::Seek) && self.ribbon_points(f) {
            // It is said with the time there.
            return None;
        }
        let (text, at) = (self.tip_text(tip)?, self.tip_rect(tip, f, hl)?);
        if let Tip::Deck(part @ (Part::Previous | Part::Play | Part::Next | Part::Speaker | Part::Volume | Part::Queue | Part::Expand)) = tip
            && let Some(slot) = self.key_slot(f)
        {
            return Some(self.key_hint(part, text, slot));
        }
        let key: Option<SharedString> = match tip {
            Tip::Header(c) => Some(c.key().into()),
            Tip::Deck(part) if self.trips(part) => Some(".".into()),
            Tip::Fact(Filing::Title) if self.browse.filed().is_some() => Some("Esc".into()),
            Tip::Deck(part) => part.key().map(|(key, _)| key.into()),
            Tip::Unqueue(_) => Some("Del".into()),
            Tip::Wall(WallPart::Back) => Some("Esc".into()),
            Tip::QueueNext(_) => Some("N".into()),
            Tip::PlayNext(_) => Some("Shift Enter".into()),
            Tip::UndoQueue => Some("Ctrl Z".into()),
            Tip::CloseQueue | Tip::CloseSearch | Tip::CloseHelp | Tip::Trial(_) => Some("Esc".into()),
            _ => None,
        };
        let body: SharedString = self.theme.fonts.body.clone().into();
        let mut face = font(body.clone());
        face.weight = gpui::FontWeight(500.0);
        face.features = even_digits();
        let run = TextRun {
            len: text.len(),
            font: face,
            color: white(1.0),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        // A long name wraps, so its hint is as tall as its lines.
        let lines = window.text_system().shape_text(text.clone(), px(13.0), &[run], Some(px(MAX_TEXT)), None).ok()?;
        let rows: usize = lines.iter().map(|l| l.wrap_boundaries().len() + 1).sum();
        let wide: f32 = lines.iter().map(|l| f32::from(l.width())).fold(0.0, f32::max);
        let text_w = if rows > 1 { MAX_TEXT } else { wide.ceil() };
        let chip = key.as_ref().map_or(0.0, |k| 8.0 + (k.chars().count() as f32 * 7.5 + 10.0).max(20.0));
        let bubble = (text_w + 20.0 + chip, if rows > 1 { 16.0 + 18.0 * rows as f32 } else { 34.0 });
        let (x, mut y) = spot(tip, at, bubble, f, self.shown_index());
        if matches!(tip, Tip::Letter(_) | Tip::Earlier | Tip::Later) && !self.shown_strip() {
            // There is no strip over them to stay clear of.
            y += LETTERS.0;
        }
        Some(hint(text, key, x, y, body, (rows > 1).then_some(text_w)))
    }
}
