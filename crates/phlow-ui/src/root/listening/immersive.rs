//! Listening with the record first, as an experiment: the sleeve is a groove as
//! long as its album and gets its colour back as that is heard, its songs stand
//! beside it, and the queue is one key away.
//!
//! Pointing at the sleeve or walking its songs lights a song up and plays
//! nothing. Only a click, Enter or letting go of the needle does, and then there
//! is a way back to the second it was at.
//!
//! The sleeve's picture is in pieces. The needle moves on twice a second, with
//! the engine's reports, and paints the one or two pieces under it anew. No
//! frame is asked for beyond that.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, BorderStyle, Bounds, Context, Corners, CursorStyle, DispatchPhase, FocusHandle, InteractiveElement,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, RenderImage,
    Role, ScrollEvent, SharedString, StatefulInteractiveElement, Styled, Task, Window, div, fill, point, px, quad, size,
};
use image::{Frame as Picture, RgbaImage, imageops};
use phlow_audio::{AudioCmd, PlaybackStatus, QueueItem, QueueKey};
use phlow_library::{AlbumId, CoverKey, TrackId};
use phlow_theme::Tokens;

use super::Record;
use crate::art::from_render;
use crate::caption::sanitize_caption_line;
use crate::experiments::ListeningStyle;
use crate::flat::{light, rim};
use crate::glass::{HOVER_FILL, QUEUE_REST, RoomSample, SCRIM, hsla, layer, paint_bitmap, words_shade};
use crate::groove::{ASIDE, Cut, FOOT, Heard, Parts, ROW, Roll, Stage, Timeline, blank, cut, moment, spot, stage};
use crate::header::Rect;
use crate::icons::{Glyph, paint_glyph};
use crate::inlay::{FADE, ListScroll, TOP_FADE};
use crate::layout::Frame;
use crate::root::experiments::Trial;
use crate::root::header_button::paint_inner_rings;
use crate::root::inlay::{layer_with_app, wheel};
use crate::root::player::Transport;
use crate::root::queue::faded;
use crate::root::{Experiment, PhlowRoot, RoomField, Tip, hex, shadow, wake_at, white};
use crate::songs::format_duration as clock;
use crate::stack::Sprite;
use crate::state::Key;
use crate::text::{BODY_TRACKING, Line, Look, NAME_TRACKING, fit_line, full_line, two_lines};
use crate::tooltip::{HintClock, hint, place};

/// Without the pointer or a key for so long, all but the record goes.
const REST_AFTER: Duration = Duration::from_millis(4200);
const FALL_ASLEEP: Duration = Duration::from_millis(700);
const WAKE_UP: Duration = Duration::from_millis(140);
/// How long the groove takes to come and to go, and the light on a song.
const CUT_IN: Duration = Duration::from_millis(520);
const LIGHT_UP: Duration = Duration::from_millis(110);
/// The pointer stays on a song for so long before its part of the sleeve is
/// painted: across the list it would have most of the sleeve painted at every row.
const LINGER: Duration = Duration::from_millis(40);
/// Between two steps of the needle, with motion and with little of it.
const STEP: (Duration, Duration) = (Duration::from_millis(480), Duration::from_millis(980));
/// How much of the groove glows behind the needle.
const TRAIL_MS: f32 = 1_600.0;
const TRAIL: usize = 14;
/// Pieces of the sleeve painted anew in one frame at most.
const PER_FRAME: usize = 12;
/// How long the way back stays.
const BACK_FOR: Duration = Duration::from_secs(12);
/// The pointer moves so far before a press is a drag, and so far off the sleeve
/// that letting go there does nothing.
const DRAG: f32 = 6.0;
const OFF: f32 = 28.0;
const ARROW_MS: u64 = 5_000;
/// Pixels per line of a notched wheel.
const LINE: f32 = 28.0;
/// Room beside the words of a row, and the mark of the song that is lit.
const INSET: f32 = 26.0;
const MARK: f32 = 12.0;

// -------------------------------------------------------------------- state

/// Something between 0 and 1 that changes for a while.
#[derive(Clone, Copy, Debug)]
pub(super) struct Ease {
    from: f32,
    to: f32,
    since: Instant,
    takes: Duration,
}

impl Ease {
    pub(super) fn at_rest(to: f32) -> Self {
        Self { from: to, to, since: Instant::now(), takes: Duration::ZERO }
    }

    pub(super) fn at(&self, now: Instant) -> f32 {
        let t = now.saturating_duration_since(self.since).as_secs_f32() / self.takes.as_secs_f32().max(1e-3);
        self.from + (self.to - self.from) * (1.0 - (1.0 - t.min(1.0)).powi(2))
    }

    pub(super) fn moving(&self, now: Instant) -> bool {
        self.from != self.to && now < self.since + self.takes
    }

    pub(super) fn go(&mut self, to: f32, takes: Duration, full: bool, now: Instant) {
        if self.to != to {
            *self = Self { from: if full { self.at(now) } else { to }, to, since: now, takes };
        }
    }
}

/// What a groove was cut for.
#[derive(Clone, Debug, PartialEq)]
struct For {
    album: AlbumId,
    cover: Option<CoverKey>,
    /// Pixels of the cover it was cut from: a larger one may come.
    source: i32,
    side: u32,
    line: Timeline,
}

struct Sleeve {
    made: For,
    cut: Arc<Cut>,
    /// The picture of each piece, what was heard in it, and whether that is out
    /// of date.
    pictures: Vec<Arc<RenderImage>>,
    heard: Parts,
    stale: Vec<bool>,
}

/// One song lit, over the sleeve: its pieces, by their place.
struct Lit {
    song: usize,
    pictures: HashMap<usize, Arc<RenderImage>>,
    ease: Ease,
}

#[derive(Clone, Copy, Debug)]
struct Grip {
    from: (f32, f32),
    dragged: bool,
}

/// Where the music was before somebody went elsewhere.
#[derive(Clone, Debug)]
struct Back {
    key: QueueKey,
    title: SharedString,
    ms: u64,
    playing: bool,
    /// Queued only to be played, so it leaves with the way back.
    added: Option<QueueKey>,
    until: Instant,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Foot {
    Queue,
    Back,
    Plain,
}

/// Everything that decides how the words are set.
#[derive(Clone, Debug, PartialEq)]
struct Set {
    title: SharedString,
    credit: SharedString,
    album: Option<AlbumId>,
    generation: u64,
    theme_rev: u64,
    scale: f32,
    width: f32,
    compact: bool,
}

/// The song that plays, on one or two lines, and whose it is.
struct Title {
    lines: Vec<Line>,
    credit: Line,
}

impl Title {
    fn height(&self) -> f32 {
        self.lines.iter().map(Line::height).sum::<f32>() + 4.0 + self.credit.height()
    }
}

/// The album of the song that plays, as the last frame knew it.
struct Album {
    id: AlbumId,
    songs: Vec<TrackId>,
    /// None if nobody knows how long its songs are.
    line: Option<Timeline>,
    playing: Option<usize>,
}

pub(in crate::root) struct Immersive {
    active: Option<ListeningStyle>,
    /// Whether some listening view was open in the last frame.
    listened: bool,
    /// Focus of the songs: one stop, and the arrow keys walk them.
    focus: FocusHandle,
    walked: Option<usize>,
    /// The song under the pointer, in the list or on the sleeve.
    pointed: Option<usize>,
    /// Where the pointer is on the sleeve, and what that is.
    pointer: Option<((f32, f32), usize, u64)>,
    grip: Option<Grip>,
    scroll: ListScroll,
    /// What the list was last brought to.
    revealed: Option<(AlbumId, Option<usize>)>,

    heard: Heard,
    /// The cover as it is, for whoever wants only that.
    plain: bool,
    sleeve: Option<Sleeve>,
    cutting: Option<(For, Task<()>)>,
    grooved: Ease,
    lit: Option<Lit>,
    lighting: Option<(usize, Task<()>)>,
    /// When the needle was last painted.
    stepped: Option<Instant>,

    back: Option<Back>,
    back_timer: Option<Task<()>>,

    /// The record in the light of the views that have a low one.
    pub(in crate::root) place: Option<crate::ground::Place>,
    asleep: Ease,
    stirred: Instant,
    rest_timer: Option<(Instant, Task<()>)>,
    mouse: Option<(f32, f32)>,

    title: Option<(Set, Rc<Title>)>,
    rows: HashMap<usize, Rc<Line>>,
    hints: HintClock<Foot>,
    over: Option<Foot>,
    hint_timer: Option<Task<()>>,
}

impl Immersive {
    pub(in crate::root) fn new(focus: FocusHandle) -> Self {
        Self {
            active: None,
            listened: false,
            focus,
            walked: None,
            pointed: None,
            pointer: None,
            grip: None,
            scroll: ListScroll::default(),
            revealed: None,
            heard: Heard::default(),
            plain: true,
            sleeve: None,
            cutting: None,
            grooved: Ease::at_rest(0.0),
            lit: None,
            lighting: None,
            stepped: None,
            back: None,
            back_timer: None,
            place: None,
            asleep: Ease::at_rest(0.0),
            stirred: Instant::now(),
            rest_timer: None,
            mouse: None,
            title: None,
            rows: HashMap::new(),
            hints: HintClock::new(),
            over: None,
            hint_timer: None,
        }
    }

    /// Resting, or falling asleep.
    pub(in crate::root) fn rests(&self) -> bool {
        self.asleep.to > 0.0
    }

    fn aimed(&self) -> Option<usize> {
        self.pointed.or(self.walked)
    }
}

/// `image` holds a sprite's bytes already, blue first.
fn sprite(image: RgbaImage) -> Arc<RenderImage> {
    Arc::new(RenderImage::new(vec![Picture::new(image)]))
}

fn seen(id: &'static str, r: Rect) -> gpui::Stateful<gpui::Div> {
    div().id(id).absolute().left(px(r.x)).top(px(r.y)).w(px(r.w)).h(px(r.h))
}

impl PhlowRoot {
    /// Whether the listening view is open and is the one of the experiment.
    pub(in crate::root) fn immersive(&self) -> bool {
        self.listening() && self.experiment(Experiment::Listening)
    }

    pub(in crate::root) fn overtones_on(&self) -> bool {
        self.immersive() && self.listening_style() == ListeningStyle::Overtones
    }

    /// Whether the listening view is open and draws from the rows of a song.
    pub(in crate::root) fn rows_on(&self) -> bool {
        self.immersive() && self.listening_style().needs_rows()
    }

    pub(in crate::root) fn line_by_line_on(&self) -> bool {
        self.immersive() && self.listening_style() == ListeningStyle::LineByLine
    }

    pub(in crate::root) fn listening_awake(&self, now: Instant) -> f32 {
        1.0 - self.immersive.asleep.at(now)
    }

    pub(in crate::root) fn listening_interactive(&self) -> bool {
        self.immersive() && !self.immersive.rests()
            && !self.browse.queue_open && !self.browse.help_open
            && !self.searching() && !self.shows_trial(Trial::Side(true)) && !self.player.held()
    }

    /// The other listening view takes over, or this one does. The music, the
    /// queue and the place in the library are not its business.
    pub(in crate::root) fn experiment_changed_listening(&mut self, _enabled: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_sleeve();
        self.wake(cx);
        if !self.listening() {
            return;
        }
        // The list that had the keyboard may be gone.
        if self.immersive.focus.is_focused(window) || self.queue.focus.is_focused(window) && !self.browse.queue_open {
            let root = self.focus.clone();
            window.focus(&root, cx);
        }
        cx.notify();
    }

    /// Device pixels that the large cover of the listening view takes.
    pub(in crate::root) fn stage_side(&self, f: &Frame, scale: f32) -> f32 {
        if self.overtones_on() || self.line_by_line_on() {
            return (f.w.min(f.h) * scale).max(512.0);
        }
        if let Some(side) = self.scene_side(f, scale) {
            return side;
        }
        let art = if self.immersive() { stage(f).art } else { crate::listening::stage_layout(f, true).art };
        art.w * scale
    }

    /// Lets go of everything that is only for looking at it.
    fn leave_sleeve(&mut self) {
        match self.immersive.active.take() {
            Some(ListeningStyle::Overtones) => self.clear_overtones(),
            Some(ListeningStyle::LineByLine) => self.clear_line_by_line(),
            Some(ListeningStyle::StillWater | ListeningStyle::PaintedWall) => self.clear_scene(),
            Some(ListeningStyle::Sleeve) | None => {}
        }
        let i = &mut self.immersive;
        self.graveyard.extend(i.sleeve.take().into_iter().flat_map(|s| s.pictures));
        self.graveyard.extend(i.lit.take().into_iter().flat_map(|l| l.pictures.into_values()));
        (i.cutting, i.lighting, i.back_timer, i.rest_timer, i.hint_timer) = (None, None, None, None, None);
        (i.walked, i.pointed, i.pointer, i.grip, i.back) = (None, None, None, None, None);
        (i.revealed, i.title, i.stepped, i.over) = (None, None, None, None);
        i.rows.clear();
        i.hints = HintClock::new();
        i.grooved = Ease::at_rest(0.0);
        i.asleep = Ease::at_rest(0.0);
        i.stirred = Instant::now();
    }

    fn album_playing(&self) -> Option<Album> {
        let id = self.player.song()?.album_id?;
        let album = &self.snap.albums[self.snap.album_by_id(id)? as usize];
        let songs: Vec<TrackId> = album.tracks.iter().map(|t| self.snap.tracks[*t as usize].id).collect();
        let line = Timeline::new(album.tracks.iter().map(|t| self.snap.tracks[*t as usize].duration_ms));
        let playing = songs.iter().position(|t| Some(*t) == self.playing);
        Some(Album { id, songs, line, playing })
    }

    // ---------------------------------------------------------------- what is heard

    /// The engine said where the song is. What was heard is remembered in every
    /// view, so that the sleeve knows it when it is looked at.
    pub(in crate::root) fn hear(&mut self, s: &PlaybackStatus) {
        let (Some(key), Some(track), true) = (s.key, s.track, s.playing) else { return };
        let song = self.snap.track_by_id(track).map(|t| &self.snap.tracks[t as usize]);
        let length = song.map_or(s.duration_ms, |t| t.duration_ms);
        if self.immersive.heard.plays(key, track, s.position_ms, length)
            && let Some(album) = song.map(|t| &self.snap.albums[t.album as usize])
            && album.tracks.first().is_some_and(|t| self.snap.tracks[*t as usize].id == track)
        {
            let songs: Vec<TrackId> = album.tracks.iter().map(|t| self.snap.tracks[*t as usize].id).collect();
            let line = Timeline::new(album.tracks.iter().map(|t| self.snap.tracks[*t as usize].duration_ms));
            if line.is_some_and(|line| self.immersive.heard.whole(&songs, &line)) {
                // It starts again, and so does its sleeve.
                self.immersive.heard.forget(&songs);
                self.immersive.heard.plays(key, track, s.position_ms, length);
            }
        }
    }

    /// Whether the needle is to go on by now. Somebody has to be looking.
    pub(in crate::root) fn needle_due(&self, now: Instant) -> bool {
        let every = if self.still() { STEP.1 } else { STEP.0 };
        self.sounding
            && self.immersive()
            && !self.immersive.plain
            && self.immersive.sleeve.is_some()
            && self.immersive.stepped.is_none_or(|at| now.saturating_duration_since(at) >= every)
    }

    // ---------------------------------------------------------------- once a frame

    /// Brings the view up to `now`. Returns whether it needs another frame.
    pub(in crate::root) fn advance_immersive(&mut self, f: &Frame, scale: f32, window: &Window, now: Instant, cx: &mut Context<Self>) -> bool {
        let listening = self.listening();
        let came = !std::mem::replace(&mut self.immersive.listened, listening);
        let style = self.immersive().then(|| self.listening_style());
        let low = style.is_some_and(|s| s != ListeningStyle::Sleeve);
        // A window of another shape has its light elsewhere, once it is that.
        let place = if !low {
            None
        } else if self.immersive.place.is_some() && self.resizing(now) {
            self.immersive.place
        } else {
            Some(self.record_place(f))
        };
        if self.immersive.active != style || self.immersive.place != place {
            let changed = self.immersive.active != style;
            if changed {
                if !self.listening() && matches!(self.immersive.active, Some(ListeningStyle::StillWater | ListeningStyle::PaintedWall)) {
                    self.immersive.active = None;
                    self.scene_closes(now);
                }
                self.leave_sleeve();
            }
            self.immersive.active = style;
            if self.listening() && self.scene_leaves() {
                // Opened again in another view while the last scene was still on its way out.
                self.clear_scene();
            }
            if changed && self.scene_on() {
                self.scene_opens(came, now);
            }
            self.immersive.place = place;
            if self.listening() {
                // Each has its own light of the same cover.
                self.light_room(Duration::ZERO, now, cx);
            }
        }
        let Some(style) = style else { return self.advance_flight(f, scale, now) };
        if self.immersive.back.as_ref().is_some_and(|b| now >= b.until) {
            self.immersive.back = None;
        }
        if style != ListeningStyle::Sleeve {
            // The drawn playbar asks for this too, but not while it is faded out.
            self.measure_songs(self.rows_on(), cx);
            self.advance_scene(now, cx);
            let flies = self.advance_flight(f, scale, now);
            let focused = self.by_keyboard(window)
                && self.controls.iter().any(|(tip, h)| matches!(tip, Tip::Deck(_)) && h.is_focused(window));
            if focused {
                self.wake(cx);
                self.immersive.rest_timer = None;
                return flies | self.immersive.asleep.moving(now);
            }
            return flies | self.advance_rest(None, !self.still(), now, cx);
        }
        let album = self.album_playing();
        let s = stage(f);
        self.set_title(s.list.w, scale, f, window);
        let full = !self.still();

        // The song that plays is in sight when it comes, and before all else goes.
        let roll = self.roll(album.as_ref(), &s);
        self.immersive.scroll.extent(roll.height(), s.list.h);
        let at = album.as_ref().map(|a| (a.id, a.playing));
        if self.immersive.revealed != at {
            let same = self.immersive.revealed.zip(at).is_some_and(|(a, b)| a.0 == b.0);
            if !same {
                (self.immersive.walked, self.immersive.pointed) = (None, None);
            }
            self.immersive.revealed = at;
            self.show_playing(&roll, s.list.h, full && same, now);
        }

        let mut busy = self.immersive.scroll.step(now);
        busy |= self.advance_sleeve(album.as_ref(), (s.art.w * scale).round() as u32, scale, now, cx);
        busy |= self.advance_rest(Some((&roll, s.list.h)), full, now, cx);
        busy
    }

    fn roll(&self, album: Option<&Album>, s: &Stage) -> Roll {
        let title = self.immersive.title.as_ref().map_or(0.0, |(_, t)| t.height());
        Roll::new(album.map_or(0, |a| a.songs.len()), album.and_then(|a| a.playing), title, s)
    }

    fn show_playing(&mut self, roll: &Roll, view: f32, glide: bool, now: Instant) {
        let to = roll.block_top() + roll.block / 2.0 - view * 0.42;
        self.immersive.scroll.go(f64::from(to), glide, now);
    }

    fn advance_sleeve(&mut self, album: Option<&Album>, side: u32, scale: f32, now: Instant, cx: &mut Context<Self>) -> bool {
        let full = !self.still();
        let cover = self.player.cover().filter(|key| !self.covers.is_missing(*key));
        let source = cover.and_then(|key| self.covers.source(key));
        let wanted = album.and_then(|a| {
            Some(For {
                album: a.id,
                cover,
                // Without a cover there is its colour. One that is on its way is waited for.
                source: if cover.is_some() { source.as_ref()?.size(0).width.0 } else { 0 },
                side,
                line: a.line.clone()?,
            })
        });
        // One that is only sharper replaces the old one when it is there.
        let i = &mut self.immersive;
        let fits = i.sleeve.as_ref().is_some_and(|s| {
            album.is_some_and(|a| s.made.album == a.id && Some(&s.made.line) == a.line.as_ref()) && s.made.side == side
        });
        if !fits && let Some(old) = i.sleeve.take() {
            self.graveyard.extend(old.pictures);
            self.graveyard.extend(i.lit.take().into_iter().flat_map(|l| l.pictures.into_values()));
            i.lighting = None;
            i.grooved = Ease::at_rest(0.0);
        }
        let has = i.sleeve.as_ref().map(|s| &s.made) == wanted.as_ref();
        if has || i.plain {
            i.cutting = None;
        } else if let (Some(wanted), Some(album)) = (wanted, album)
            && i.cutting.as_ref().is_none_or(|(k, _)| *k != wanted)
            && !self.resizing(now)
        {
            self.cut_sleeve(wanted, album, source, scale, cx);
        }

        let shown = self.immersive.sleeve.is_some() && !self.immersive.plain;
        self.immersive.grooved.go(if shown { 1.0 } else { 0.0 }, CUT_IN, full, now);
        let mut busy = self.immersive.grooved.moving(now);
        self.immersive.stepped = Some(now);
        if let Some(album) = album.filter(|_| shown) {
            busy |= self.colour_sleeve(album);
            busy |= self.light_song(album, full, now, cx);
        } else if !shown {
            self.graveyard.extend(self.immersive.lit.take().into_iter().flat_map(|l| l.pictures.into_values()));
            self.immersive.lighting = None;
        }
        busy
    }

    /// Cuts the sleeve on a worker, with what was heard already in colour.
    fn cut_sleeve(&mut self, wanted: For, album: &Album, source: Option<Arc<RenderImage>>, scale: f32, cx: &mut Context<Self>) {
        let heard = self.immersive.heard.of(&album.songs, &wanted.line);
        let tone = self.player.song().map_or([0x35, 0x43, 0x4B], |s| s.tone);
        let (side, cuts) = (wanted.side, wanted.line.cuts());
        let job = cx.background_executor().spawn(async move {
            let art = match source.and_then(|image| from_render(&image)) {
                // Its outermost pixels are there twice, to be painted without a seam.
                Some(a) if a.width() > 8 && a.height() > 8 => {
                    imageops::crop_imm(&a, 1, 1, a.width() - 2, a.height() - 2).to_image()
                }
                _ => blank(tone),
            };
            let cut = cut(&art, side, side as f32 / scale, &cuts);
            let pictures: Vec<_> = cut.pieces.iter().map(|p| sprite(cut.compose(p, &heard, None))).collect();
            (Arc::new(cut), pictures, heard)
        });
        let made = wanted.clone();
        let task = cx.spawn(async move |this, cx| {
            let (cut, pictures, heard) = job.await;
            let _ = this.update(cx, |this, cx| {
                this.first_paints += pictures.iter().map(|p| p.bytes()).sum::<usize>();
                let stale = vec![false; pictures.len()];
                let i = &mut this.immersive;
                i.cutting = None;
                let old = i.sleeve.replace(Sleeve { made, cut, pictures, heard, stale });
                this.graveyard.extend(old.into_iter().flat_map(|s| s.pictures));
                cx.notify();
            });
        });
        self.immersive.cutting = Some((wanted, task));
    }

    /// Gives the pieces their colour in which more was heard, a few in a frame.
    /// Returns whether there are more.
    fn colour_sleeve(&mut self, album: &Album) -> bool {
        let i = &mut self.immersive;
        let Some(s) = &mut i.sleeve else { return false };
        let heard = i.heard.of(&album.songs, &s.made.line);
        if heard != s.heard {
            let changed = heard.differs(&s.heard);
            for (stale, piece) in s.stale.iter_mut().zip(&s.cut.pieces) {
                *stale |= piece.parts.meets(&changed);
            }
            s.heard = heard;
        }
        let some: Vec<usize> = (0..s.stale.len()).filter(|n| s.stale[*n]).take(PER_FRAME).collect();
        for n in some {
            let new = sprite(s.cut.compose(&s.cut.pieces[n], &s.heard, None));
            self.first_paints += new.bytes();
            self.graveyard.push(std::mem::replace(&mut s.pictures[n], new));
            s.stale[n] = false;
        }
        s.stale.contains(&true)
    }

    /// Lights the song that is pointed at. A worker paints it, and until then
    /// the one before stays.
    fn light_song(&mut self, album: &Album, full: bool, now: Instant, cx: &mut Context<Self>) -> bool {
        let i = &mut self.immersive;
        let wanted = i.aimed().filter(|n| *n < album.songs.len());
        let Some(song) = wanted else {
            i.lighting = None;
            if let Some(lit) = &mut i.lit {
                lit.ease.go(0.0, LIGHT_UP, full, now);
                if lit.ease.moving(now) {
                    return true;
                }
                let gone = i.lit.take();
                self.graveyard.extend(gone.into_iter().flat_map(|l| l.pictures.into_values()));
            }
            return false;
        };
        let there = i.lit.as_mut().filter(|l| l.song == song);
        if let Some(lit) = there {
            i.lighting = None;
            lit.ease.go(1.0, LIGHT_UP, full, now);
            return lit.ease.moving(now);
        }
        let moving = i.lit.as_ref().is_some_and(|l| l.ease.moving(now));
        if i.lighting.as_ref().is_some_and(|(n, _)| *n == song) {
            return moving;
        }
        let Some(s) = &i.sleeve else { return moving };
        let (cut, heard) = (s.cut.clone(), s.heard.clone());
        let mut band = Parts::default();
        band.add(s.made.line.band(song));
        let timer = cx.background_executor().timer(LINGER);
        let job = cx.background_executor().spawn(async move {
            timer.await;
            let its = cut.pieces.iter().enumerate().filter(|(_, p)| p.parts.meets(&band));
            its.map(|(n, p)| (n, sprite(cut.compose(p, &heard, Some(&band))))).collect::<HashMap<_, _>>()
        });
        let task = cx.spawn(async move |this, cx| {
            let pictures = job.await;
            let _ = this.update(cx, |this, cx| {
                let (now, full) = (Instant::now(), !this.still());
                let i = &mut this.immersive;
                i.lighting = None;
                this.first_paints += pictures.values().map(|p| p.bytes()).sum::<usize>();
                // From one song to the next the sleeve stays dark.
                let mut ease = i.lit.as_ref().map_or(Ease::at_rest(0.0), |l| l.ease);
                ease.go(1.0, LIGHT_UP, full, now);
                let old = i.lit.replace(Lit { song, pictures, ease });
                this.graveyard.extend(old.into_iter().flat_map(|l| l.pictures.into_values()));
                cx.notify();
            });
        });
        i.lighting = Some((song, task));
        moving
    }

    // ---------------------------------------------------------------- rest

    /// Whether all but the record may go now.
    fn may_rest(&self) -> bool {
        self.sounding
            && !self.browse.queue_open
            && !self.browse.help_open
            && !self.searching()
            && !self.player.held()
            && !self.shows_trial(Trial::Side(true))
            && self.immersive.grip.is_none()
            && !self.holding_overtones()
            && !self.holding_line_by_line()
            // Only the sleeve has a button for the way back.
            && (self.immersive.back.is_none() || self.listening_style() != ListeningStyle::Sleeve)
            && self.player.fault().is_none()
    }

    fn advance_rest(&mut self, album: Option<(&Roll, f32)>, full: bool, now: Instant, cx: &mut Context<Self>) -> bool {
        let delay = if album.is_some() { REST_AFTER } else { Duration::from_millis(2800) };
        if self.immersive.rests() {
            if !self.may_rest() {
                self.wake(cx);
            }
        } else if now < self.immersive.stirred + delay {
            // One timer, which looks again when it ends: the pointer never sets another.
            if self.immersive.rest_timer.as_ref().is_none_or(|(at, _)| now >= *at) {
                let at = self.immersive.stirred + delay;
                self.immersive.rest_timer = Some((at, wake_at(at, cx)));
            }
        } else if self.may_rest() {
            self.immersive.rest_timer = None;
            self.immersive.asleep.go(1.0, FALL_ASLEEP, full, now);
            (self.immersive.walked, self.immersive.pointed, self.immersive.pointer) = (None, None, None);
            (self.immersive.hints, self.immersive.over) = (HintClock::new(), None);
            self.hints.pointer_down();
            if let Some((roll, view)) = album {
                self.show_playing(roll, view, full, now);
            }
            return true;
        } else {
            // Something is open or held. The time counts from when it no longer is.
            self.immersive.stirred = now;
            let at = now + delay;
            self.immersive.rest_timer = self.sounding.then(|| (at, wake_at(at, cx)));
        }
        self.immersive.asleep.moving(now)
    }

    fn wake(&mut self, cx: &mut Context<Self>) {
        let (now, full) = (Instant::now(), !self.still());
        self.immersive.stirred = now;
        if self.immersive.rests() {
            self.immersive.asleep.go(0.0, WAKE_UP, full, now);
            cx.notify();
        }
    }

    /// Somebody is there: a key was pressed. It still does what it does.
    pub(in crate::root) fn stir(&mut self, cx: &mut Context<Self>) {
        if self.immersive() {
            self.wake(cx);
        }
    }

    /// The deck, which goes with the rest of the controls.
    pub(in crate::root) fn deck_at_rest(&self, deck: Vec<AnyElement>, now: Instant) -> Vec<AnyElement> {
        let asleep = self.immersive.asleep.at(now);
        if asleep <= 0.0 || !self.immersive() {
            return deck;
        }
        vec![div().absolute().size_full().opacity(1.0 - asleep).children(deck).into_any_element()]
    }

    /// Lies over everything while it rests: the first touch only wakes it.
    pub(in crate::root) fn rest_cover(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        (self.immersive() && self.immersive.rests()).then(|| {
            div()
                .id("stage-rest")
                .absolute()
                .size_full()
                .occlude()
                .on_any_mouse_down(cx.listener(|this, _, window, cx| {
                    this.wake(cx);
                    window.prevent_default();
                    cx.stop_propagation();
                }))
                .into_any_element()
        })
    }

    // ---------------------------------------------------------------- playing

    /// Goes to `ms` of the `n`th song of the record. A song of the queue is
    /// played where it stands in it, and any other is put next: nothing that
    /// was lined up goes, and nothing else comes in.
    fn play_here(&mut self, n: usize, ms: u64, cx: &mut Context<Self>) {
        let Some(album) = self.album_playing() else { return };
        let Some(track) = album.songs.get(n).copied() else { return };
        let now = Instant::now();
        let Some(mut back) = self.this_place(now) else { return };
        if album.playing == Some(n) {
            self.step_seek(|_, end| ms.min(end), cx);
        } else {
            let (items, cursor) = self.player.queue();
            let at = cursor.unwrap_or(0);
            let queued = items.iter().enumerate().filter(|(_, i)| i.track == track);
            // The nearest one that is still to come, or else the last one that was.
            let found = queued.min_by_key(|(i, _)| if *i > at { *i - at } else { items.len() + at - *i }).map(|(_, i)| i.key);
            let to = match found {
                Some(key) => key,
                None => {
                    let Some(song) = self.snap.track_by_id(track) else { return };
                    let path = self.snap.tracks[song as usize].path.clone();
                    let key = self.audio.keys().next();
                    self.send_audio(AudioCmd::Insert { items: vec![QueueItem { key, track, path }], after: None });
                    back.added = Some(key);
                    key
                }
            };
            self.jump_to(to, cx);
            if ms > 0 {
                self.send_audio(AudioCmd::SeekTo { key: to, ms, final_seek: true });
            }
        }
        self.keep_place(back, cx);
    }

    fn this_place(&self, now: Instant) -> Option<Back> {
        Some(Back {
            key: self.player.key()?,
            title: self.player.song().map(|s| s.title.clone()).unwrap_or_default(),
            ms: self.player.position(now).unwrap_or(0),
            playing: self.sounding,
            added: None,
            until: now + BACK_FOR,
        })
    }

    fn keep_place(&mut self, back: Back, cx: &mut Context<Self>) {
        self.immersive.back_timer = Some(wake_at(back.until, cx));
        self.immersive.back = Some(back);
        cx.notify();
    }

    /// Before a jump: B comes back here for a while.
    pub(in crate::root) fn remember_moment(&mut self, now: Instant, cx: &mut Context<Self>) {
        if let Some(back) = self.this_place(now) {
            self.keep_place(back, cx);
        }
    }

    /// To the second it was at before.
    fn go_back(&mut self, cx: &mut Context<Self>) {
        let Some(back) = self.immersive.back.take() else { return };
        self.immersive.back_timer = None;
        cx.notify();
        if self.player.key() == Some(back.key) {
            return self.step_seek(|_, end| back.ms.min(end), cx);
        }
        let (items, _) = self.player.queue();
        if items.iter().all(|i| i.key != back.key) {
            return;
        }
        self.jump_to(back.key, cx);
        self.send_audio(AudioCmd::SeekTo { key: back.key, ms: back.ms, final_seek: true });
        if let Some(added) = back.added {
            self.send_audio(AudioCmd::Remove(added));
        }
        if !back.playing {
            self.send_audio(AudioCmd::Pause);
        }
    }

    fn toggle_plain(&mut self, cx: &mut Context<Self>) {
        self.immersive.plain = !self.immersive.plain;
        (self.immersive.pointer, self.immersive.grip) = (None, None);
        cx.notify();
    }

    fn open_queue_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let action = self.browse.toggle_queue();
        self.act(action, window, cx);
    }

    // ---------------------------------------------------------------- keys

    /// A key while this view is open and nothing is over it. `on` is the control
    /// that has the keyboard. Returns whether the key was for the record.
    pub(in crate::root) fn immersive_key(&mut self, key: Key, on: Option<Tip>, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.immersive() || self.browse.queue_open {
            return false;
        }
        if matches!(key, Key::Char('v' | 'V')) && !e.is_held {
            self.choose_listening_style(self.listening_style().next(), window, cx);
            return true;
        }
        if self.listening_style() != ListeningStyle::Sleeve {
            match key {
                Key::Esc => return self.cancel_overtones(cx) || self.cancel_line_by_line(cx),
                Key::Left => self.step_seek(|at, _| at.saturating_sub(ARROW_MS), cx),
                Key::Right => self.step_seek(|at, _| at + ARROW_MS, cx),
                Key::Up => self.step_volume(1, cx),
                Key::Down => self.step_volume(-1, cx),
                Key::PageUp => self.step_seek(|at, _| at + 30_000, cx),
                Key::PageDown => self.step_seek(|at, _| at.saturating_sub(30_000), cx),
                Key::Home => self.step_seek(|_, _| 0, cx),
                Key::End => self.step_seek(|_, duration| duration, cx),
                Key::Char('b' | 'B') if !e.is_held && self.line_by_line_on() => self.go_back(cx),
                _ => return false,
            }
            return true;
        }
        let now = Instant::now();
        match key {
            Key::Esc if self.immersive.grip.is_some() => self.let_go_needle(cx),
            // On a button of the deck Enter is the button's.
            Key::Enter if on.is_none() && !e.is_held => {
                let playing = self.album_playing().and_then(|a| a.playing);
                match self.immersive.walked {
                    Some(n) if Some(n) != playing => self.play_here(n, 0, cx),
                    Some(_) => self.transport(Transport::Toggle, cx),
                    None => {}
                }
            }
            Key::Up | Key::Down | Key::Home | Key::End | Key::PageUp | Key::PageDown => self.walk_record(key, now, window, cx),
            Key::Left => self.step_seek(|at, _| at.saturating_sub(ARROW_MS), cx),
            Key::Right => self.step_seek(|at, _| at + ARROW_MS, cx),
            Key::Char('g' | 'G') if !e.is_held => self.toggle_plain(cx),
            Key::Char('b' | 'B') if !e.is_held => self.go_back(cx),
            _ => return false,
        }
        true
    }

    fn walk_record(&mut self, key: Key, now: Instant, window: &mut Window, cx: &mut Context<Self>) {
        let Some(album) = self.album_playing().filter(|a| !a.songs.is_empty()) else { return };
        let (w, h) = self.last_size;
        let s = stage(&self.frame_now(w, h));
        let view = s.list.h;
        let last = album.songs.len() - 1;
        let page = ((view / ROW) as usize).saturating_sub(2).max(1);
        let from = self.immersive.walked.or(album.playing);
        let to = match (key, from) {
            (Key::Home, _) => 0,
            (Key::End, _) => last,
            (Key::Up, Some(n)) => n.saturating_sub(1),
            (Key::Down, Some(n)) => n + 1,
            (Key::PageUp, Some(n)) => n.saturating_sub(page),
            (Key::PageDown, Some(n)) => n + page,
            _ => 0,
        };
        // The keys are another way to point.
        (self.immersive.pointed, self.immersive.pointer) = (None, None);
        self.immersive.walked = Some(to.min(last));
        let (top, height) = self.roll(Some(&album), &s).row(to.min(last));
        let full = !self.still();
        self.immersive.scroll.reveal(top, top + height, full, now);
        self.hints.pointer_down();
        let list = self.immersive.focus.clone();
        window.focus(&list, cx);
        cx.notify();
    }

    // ---------------------------------------------------------------- the pointer

    /// Where on the sleeve `at` is, from -1 to 1, and what of the album.
    fn under_needle(&self, at: (f32, f32)) -> Option<(usize, u64)> {
        let s = self.immersive.sleeve.as_ref().filter(|_| !self.immersive.plain)?;
        let (w, h) = self.last_size;
        let art = stage(&self.frame_now(w, h)).art;
        let (x, y) = ((at.0 - art.x) / art.w * 2.0 - 1.0, (at.1 - art.y) / art.h * 2.0 - 1.0);
        Some(s.made.line.song(moment(x, y, s.cut.turns)))
    }

    fn point_at(&mut self, at: (f32, f32), cx: &mut Context<Self>) {
        let Some((song, ms)) = self.under_needle(at) else { return };
        self.immersive.walked = None;
        self.immersive.pointed = Some(song);
        self.immersive.pointer = Some((at, song, ms));
        cx.notify();
    }

    fn leave_groove(&mut self, cx: &mut Context<Self>) {
        if self.immersive.grip.is_none() && self.immersive.pointer.take().is_some() {
            self.immersive.pointed = None;
            cx.notify();
        }
    }

    /// The needle is let go of as if nobody had touched it.
    fn let_go_needle(&mut self, cx: &mut Context<Self>) {
        (self.immersive.grip, self.immersive.pointer, self.immersive.pointed) = (None, None, None);
        cx.notify();
    }

    /// The pointer moved, wherever it is.
    fn pointer_anywhere(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        let at = (f32::from(e.position.x), f32::from(e.position.y));
        // A frame can say again where it is, without anybody moving it.
        if self.immersive.mouse.replace(at) != Some(at) {
            self.wake(cx);
        }
        let Some(grip) = &mut self.immersive.grip else { return };
        if e.pressed_button != Some(MouseButton::Left) {
            return self.let_go_needle(cx);
        }
        grip.dragged |= (at.0 - grip.from.0).hypot(at.1 - grip.from.1) > DRAG;
        self.point_at(at, cx);
    }

    fn released_anywhere(&mut self, e: &MouseUpEvent, cx: &mut Context<Self>) {
        let Some(grip) = self.immersive.grip.take() else { return };
        cx.notify();
        let at = (f32::from(e.position.x), f32::from(e.position.y));
        let (w, h) = self.last_size;
        let art = stage(&self.frame_now(w, h)).art;
        let near = Rect { x: art.x - OFF, y: art.y - OFF, w: art.w + 2.0 * OFF, h: art.h + 2.0 * OFF };
        let Some((song, ms)) = self.under_needle(at).filter(|_| near.contains(at.0, at.1)) else {
            return self.let_go_needle(cx);
        };
        let playing = self.album_playing().and_then(|a| a.playing) == Some(song);
        // A click takes a song from its start, and the one that plays from there.
        self.play_here(song, if grip.dragged || playing { ms } else { 0 }, cx);
        if !art.contains(at.0, at.1) {
            self.let_go_needle(cx);
        }
    }

    fn over_foot(&mut self, foot: Foot, over: bool, cx: &mut Context<Self>) {
        let i = &mut self.immersive;
        if over {
            i.over = Some(foot);
            i.hints.hover(foot, Instant::now());
        } else {
            i.over = i.over.filter(|f| *f != foot);
            i.hints.leave(foot);
        }
        i.hint_timer = i.hints.next_wake().map(|at| wake_at(at, cx));
        cx.notify();
    }

    // ---------------------------------------------------------------- words

    fn set_title(&mut self, width: f32, scale: f32, f: &Frame, window: &Window) {
        let Some(song) = self.player.song() else { return self.immersive.title = None };
        let credit = [&song.artist, &song.album].into_iter().filter(|s| !s.is_empty()).map(|s| s.as_ref()).collect::<Vec<_>>();
        let set = Set {
            title: song.title.clone(),
            credit: credit.join(" · ").into(),
            album: song.album_id,
            generation: self.snap.generation,
            theme_rev: self.theme_rev,
            scale,
            width,
            compact: self.compact(f),
        };
        if self.immersive.title.as_ref().is_some_and(|(k, _)| *k == set) {
            return;
        }
        let same_rows = self.immersive.title.as_ref().is_some_and(|(k, _)| {
            Set { title: set.title.clone(), credit: set.credit.clone(), ..k.clone() } == set
        });
        if !same_rows {
            self.immersive.rows.clear();
        }
        let styles = self.theme.type_scale.set(set.compact);
        let room = (width - INSET).max(1.0);
        let base = Look {
            family: self.theme.fonts.display.clone().into(),
            weight: f32::from(styles.listening_song.weight),
            size: styles.listening_song.size,
            line: styles.listening_song.line,
            tracking: NAME_TRACKING,
        };
        let sized = |k: f32| Look { size: (base.size * k).round(), line: (base.size * k * 1.1).round(), ..base.clone() };
        let fits = |text: &str, look: &Look| Some(full_line(text, look, window)).filter(|l| l.width() <= room);
        // As large as it goes on one line, then on two, and cut only after that.
        let one = [1.45, 1.2, 1.0].into_iter().find_map(|k| Some(vec![fits(&set.title, &sized(k))?]));
        let two = || {
            [1.0, 0.82].into_iter().find_map(|k| two_lines(&set.title, &sized(k), room, false, window).map(Vec::from))
        };
        let lines = one.or_else(two).unwrap_or_else(|| vec![fit_line(&set.title, &sized(0.82), room, window)]);
        let under = Look {
            family: self.theme.fonts.body.clone().into(),
            weight: f32::from(styles.listening_album.weight),
            size: styles.listening_album.size - 2.0,
            line: styles.listening_album.line,
            tracking: BODY_TRACKING,
        };
        let credit = fit_line(&set.credit, &under, room, window);
        self.immersive.title = Some((set, Rc::new(Title { lines, credit })));
    }

    fn small_look(&self, f: &Frame) -> Look {
        let style = self.theme.type_scale.set(self.compact(f)).row;
        Look {
            family: self.theme.fonts.body.clone().into(),
            weight: f32::from(style.weight),
            size: style.size,
            line: style.line,
            tracking: BODY_TRACKING,
        }
    }

    // ---------------------------------------------------------------- drawing

    /// The view for this frame, behind the deck.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn immersive_elements(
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
        let shade = if self.listening_style() == ListeningStyle::Sleeve {
            let s = stage(f);
            let band = (s.list.y / f.h.max(1.0), (s.foot.y + s.foot.h) / f.h.max(1.0));
            words_shade(&self.behind(room, held, band, tokens), band, tokens.text_secondary, 4.5)
        } else {
            0.0
        };
        let view = cx.entity();
        let mut out = vec![
            layer(move |window, b| {
                if shade > 0.0 {
                    window.paint_quad(fill(b, hsla(SCRIM.with_alpha(shade))));
                }
                let moved = view.clone();
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        moved.update(cx, |this, cx| this.pointer_anywhere(e, cx));
                    }
                });
                let released = view.clone();
                window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture && e.button == MouseButton::Left {
                        released.update(cx, |this, cx| this.released_anywhere(e, cx));
                    }
                });
            })
            .into_any_element(),
        ];
        if self.overtones_on() {
            out.extend(self.overtones_elements(f, scale, tokens, now, window, cx));
            return out;
        }
        if self.line_by_line_on() {
            out.extend(self.line_by_line_elements(f, scale, tokens, now, window, cx));
            return out;
        }
        if self.scene_on() {
            out.extend(self.scene_elements(f, scale, tokens, now, window, cx));
            return out;
        }
        let s = stage(f);
        let album = self.album_playing();
        let awake = self.listening_awake(now);
        out.extend(self.sleeve_element(&s, f, scale, now, cx));
        out.push(self.record_songs(&s, album.as_ref(), f, scale, awake, tokens, window, cx));
        if awake > 0.0 {
            let foot = self.foot_elements(&s, album.as_ref(), f, tokens, window, cx);
            out.push(div().absolute().size_full().opacity(awake).children(foot).into_any_element());
        }
        out.extend(self.stage_hint(&s, f, now, window));
        out
    }

    fn sleeve_element(&mut self, s: &Stage, f: &Frame, scale: f32, now: Instant, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (tone, name) = self.player.song().map(|song| (song.tone, song.album.clone()))?;
        let cover = self.player.cover();
        let face = Record {
            image: self.queue.art.clone(),
            tone,
            disc: cover.is_none_or(|key| self.covers.is_missing(key)),
            scale: s.art.w / f.cover.max(1.0),
        };
        let dev = |v: f32| (v * scale).round() / scale;
        let side = dev(s.art.w);
        let i = &self.immersive;
        let grooved = i.grooved.at(now);
        let mut d = seen("stage-record", Rect { x: dev(s.art.x), y: dev(s.art.y), w: side, h: side })
            .role(Role::Image)
            .accessibility_id("stage-record")
            .aria_label(name)
            .child(layer(move |window, b| face.paint(b, window)));
        if let Some(sleeve) = i.sleeve.as_ref().filter(|_| grooved > 0.0) {
            let places: Rc<Vec<(Rect, Corners<Pixels>)>> = Rc::new(
                sleeve.cut.pieces.iter().map(|p| {
                    let at = Rect { x: p.x as f32 / scale, y: p.y as f32 / scale, w: p.w as f32 / scale, h: p.h as f32 / scale };
                    let (left, top) = (p.x == 0, p.y == 0);
                    let (right, bottom) = (p.x + p.w == sleeve.cut.side, p.y + p.h == sleeve.cut.side);
                    let r = |on: bool| px(if on { super::corner() } else { 0.0 });
                    let corners = Corners {
                        top_left: r(left && top),
                        top_right: r(right && top),
                        bottom_left: r(left && bottom),
                        bottom_right: r(right && bottom),
                    };
                    (at, corners)
                }).collect(),
            );
            let on = |b: Bounds<Pixels>, r: &Rect| Bounds {
                origin: point(b.left() + px(r.x), b.top() + px(r.y)),
                size: size(px(r.w), px(r.h)),
            };
            let (pictures, at) = (sleeve.pictures.clone(), places.clone());
            let base = layer(move |window, b| {
                for ((r, corners), picture) in at.iter().zip(&pictures) {
                    let b = on(b, r);
                    paint_bitmap(window, b, b, *corners, picture);
                }
            });
            d = d.child(div().absolute().size_full().opacity(grooved).child(base));
            if let Some(lit) = &i.lit {
                let pictures = lit.pictures.clone();
                let light = layer(move |window, b| {
                    for (n, (r, corners)) in places.iter().enumerate() {
                        let b = on(b, r);
                        match pictures.get(&n) {
                            Some(picture) => paint_bitmap(window, b, b, *corners, picture),
                            None => window.paint_quad(fill(b, gpui::hsla(0.0, 0.0, 0.0, ASIDE)).corner_radii(*corners)),
                        }
                    }
                });
                d = d.child(div().absolute().size_full().opacity(lit.ease.at(now) * grooved).child(light));
            }
            if let Some(needle) = self.needle(sleeve, side, now) {
                d = d.child(div().absolute().size_full().opacity(grooved).child(layer(needle)));
            }
            d = d
                .cursor(CursorStyle::PointingHand)
                .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                    if this.immersive.grip.is_none() && !this.player.held() {
                        this.point_at((e.position.x.into(), e.position.y.into()), cx);
                    }
                }))
                .on_hover(cx.listener(|this, over: &bool, _, cx| {
                    if !over {
                        this.leave_groove(cx);
                    }
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, e: &MouseDownEvent, window, cx| {
                        let from = (f32::from(e.position.x), f32::from(e.position.y));
                        this.hints.pointer_down();
                        this.point_at(from, cx);
                        this.immersive.grip = this.immersive.pointer.map(|_| Grip { from, dragged: false });
                        window.prevent_default();
                    }),
                );
        }
        let edge = move |window: &mut Window, b: Bounds<Pixels>| {
            let line = rim(super::COVER_EDGE);
            window.paint_quad(quad(b, px(super::corner()), gpui::transparent_black(), px(1.0), line, BorderStyle::Solid));
        };
        Some(d.child(layer(edge)).into_any_element())
    }

    /// The needle, where the song is or where it is being dragged to, and the
    /// groove still warm behind it.
    fn needle(&self, sleeve: &Sleeve, side: f32, now: Instant) -> Option<impl FnOnce(&mut Window, Bounds<Pixels>) + 'static> {
        let i = &self.immersive;
        let dragged = i.grip.filter(|g| g.dragged).and(i.pointer).map(|(_, song, ms)| (song, ms));
        let album = self.album_playing()?;
        let (song, ms) = match dragged {
            Some(to) => to,
            None => (album.playing?, self.player.position(now)?),
        };
        let line = &sleeve.made.line;
        let (turns, t) = (sleeve.cut.turns, line.at(song, ms));
        let place = move |t: f32| {
            let (x, y) = spot(t, turns);
            (side * (x + 1.0) / 2.0, side * (y + 1.0) / 2.0)
        };
        let start = line.at(song, 0);
        let back = (line.at(song, ms) - line.at(song, ms.saturating_sub(TRAIL_MS as u64))) / TRAIL as f32;
        let warm = self.sounding && dragged.is_none();
        let trail: Vec<((f32, f32), f32)> = (1..=TRAIL)
            .filter(|_| warm)
            .map(|n| (t - back * n as f32, 1.0 - n as f32 / TRAIL as f32))
            .filter(|(t, _)| *t >= start)
            .map(|(t, a)| (place(t), a))
            .collect();
        let head = place(t);
        Some(move |window: &mut Window, b: Bounds<Pixels>| {
            let dot = |(x, y): (f32, f32), r: f32| Bounds {
                origin: point(b.left() + px(x - r), b.top() + px(y - r)),
                size: size(px(2.0 * r), px(2.0 * r)),
            };
            for (at, a) in trail {
                window.paint_quad(fill(dot(at, 1.5), light(0.6 * a * a)).corner_radii(px(1.5)));
            }
            let at = dot(head, 4.5);
            window.paint_drop_shadows(
                at,
                Corners::all(px(4.5)),
                &[
                    shadow(light(0.45), 0.0, 6.0, 1.0, false),
                    shadow(hex(0x000000, 0.7), 0.0, 1.0, 1.0, false),
                ],
            );
            window.paint_quad(fill(at, light(1.0)).corner_radii(px(4.5)));
        })
    }

    /// The songs of the record, with the one that plays large among them.
    #[allow(clippy::too_many_arguments)]
    fn record_songs(
        &mut self,
        s: &Stage,
        album: Option<&Album>,
        f: &Frame,
        scale: f32,
        awake: f32,
        tokens: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let dev = |v: f32| (v * scale).round() / scale;
        let list = Rect { x: dev(s.list.x), y: dev(s.list.y), w: dev(s.list.w), h: dev(s.list.h) };
        let roll = self.roll(album, s);
        let scroll = &self.immersive.scroll;
        // Beside the sleeve a short record stands in the middle.
        let down = if s.across { dev(((list.h - roll.height()) / 2.0).max(0.0)) } else { 0.0 };
        let pos = dev(scroll.pos()) - down;
        let view = (list.y, list.y + list.h);
        let fades = (dev(scroll.pos().min(TOP_FADE)), dev(scroll.below().min(FADE)));
        let shows = |(top, h): (f32, f32)| top + h > pos && top < pos + list.h;
        let look = self.small_look(f);
        let ringed = self.immersive.focus.is_focused(window) && self.by_keyboard(window);
        let (aimed, playing) = (self.immersive.aimed(), album.and_then(|a| a.playing));
        let (radius, ring) = (self.theme.radii.row, hsla(tokens.focus_ring));

        let mut rows = Vec::new();
        for (n, track) in album.map_or(&[][..], |a| &a.songs).iter().enumerate() {
            let (top, h) = roll.row(n);
            if Some(n) == playing || !shows((top, h)) || awake <= 0.0 {
                continue;
            }
            let Some(song) = self.snap.track_by_id(*track).map(|t| &self.snap.tracks[t as usize]) else { continue };
            let title: SharedString = sanitize_caption_line(&song.title).into_owned().into();
            let line = self
                .immersive
                .rows
                .entry(n)
                .or_insert_with(|| Rc::new(fit_line(&title, &look, (list.w - INSET - 12.0).max(1.0), window)))
                .clone();
            let lit = aimed == Some(n);
            let ring = (ringed && self.immersive.walked == Some(n)).then_some(ring);
            let ink = white(if lit { 1.0 } else { QUEUE_REST });
            let paint = move |b: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
                if lit {
                    window.paint_quad(fill(b, white(HOVER_FILL)).corner_radii(px(radius)));
                    let at = point(b.left() + px(8.0), b.center().y - px(MARK / 2.0));
                    paint_glyph(window, Glyph::Play, at, MARK, white(1.0));
                }
                if let Some(ring) = ring {
                    paint_inner_rings(window, b, radius, ring);
                }
                let origin = point(b.left() + px(INSET), b.center().y - px(line.height() / 2.0));
                line.paint(window.pixel_snap_point(origin), ink, window, cx);
            };
            let y = list.y + top - pos;
            let mut row = div()
                .id(("stage-row", n))
                .absolute()
                .left(px(0.0))
                .top(px(top - pos))
                .w(px(list.w))
                .h(px(h))
                .role(Role::ListBoxOption)
                .aria_label(title)
                .aria_selected(false)
                .aria_position_in_set(n + 1)
                .aria_size_of_set(roll.songs)
                .cursor(CursorStyle::PointingHand)
                .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                    if this.immersive.grip.is_some() {
                        return;
                    }
                    if *over {
                        (this.immersive.pointed, this.immersive.walked) = (Some(n), None);
                    } else if this.immersive.pointed == Some(n) {
                        this.immersive.pointed = None;
                    }
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _, _, cx| this.play_here(n, 0, cx)))
                .children(faded(paint, (y, y + h), view, fades, scale));
            if self.immersive.walked == Some(n) {
                row = row.aria_active_descendant();
            }
            rows.push(row.into_any_element());
        }

        let place = (roll.block_top(), roll.block);
        let block = self.immersive.title.as_ref().map(|(set, title)| (set.title.clone(), title.clone()));
        let block = block.filter(|_| shows(place)).map(|(name, title)| {
            let (first, second) = (hsla(tokens.text_primary), hsla(tokens.text_secondary));
            let ring = (ringed && playing.is_some() && self.immersive.walked == playing).then_some(ring);
            let paint = move |b: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
                if let Some(ring) = ring {
                    paint_inner_rings(window, b.inset(px(4.0)), radius, ring);
                }
                let mut y = b.top() + px(((place.1 - title.height()) / 2.0).round());
                for line in &title.lines {
                    line.paint(window.pixel_snap_point(point(b.left() + px(INSET), y)), first, window, cx);
                    y += px(line.height());
                }
                title.credit.paint(window.pixel_snap_point(point(b.left() + px(INSET), y + px(4.0))), second, window, cx);
            };
            let y = list.y + place.0 - pos;
            div()
                .id("stage-now")
                .absolute()
                .left(px(0.0))
                .top(px(place.0 - pos))
                .w(px(list.w))
                .h(px(place.1))
                .role(Role::ListBoxOption)
                .aria_label(name)
                .aria_selected(true)
                .children(faded(paint, (y, y + place.1), view, fades, scale))
        });

        div()
            .id("stage-songs")
            .absolute()
            .left(px(list.x))
            .top(px(list.y))
            .w(px(list.w))
            .h(px(list.h))
            .overflow_hidden()
            .track_focus(&self.immersive.focus)
            .role(Role::ListBox)
            .accessibility_id("stage-songs")
            .aria_label("Songs on this record")
            .aria_keyshortcuts("ArrowUp ArrowDown PageUp PageDown Home End Enter")
            .on_scroll(cx.listener(|this, e: &ScrollEvent, _, cx| {
                let full = !this.still();
                if !e.modifiers.control && wheel(&mut this.immersive.scroll, e, LINE, full, Instant::now()) {
                    this.wake(cx);
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.hints.pointer_down();
                    let list = this.immersive.focus.clone();
                    window.focus(&list, cx);
                    window.prevent_default();
                }),
            )
            .children((awake > 0.0).then(|| div().absolute().size_full().opacity(awake).children(rows)))
            .children(block)
            .into_any_element()
    }

    /// What comes after this record, or the way back, and the plain sleeve.
    fn foot_elements(&self, s: &Stage, album: Option<&Album>, f: &Frame, tokens: &Tokens, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let i = &self.immersive;
        let radius = self.theme.radii.row;
        let words = |foot: Foot| -> SharedString {
            match (&i.back, foot) {
                (Some(b), Foot::Back) => format!("Back to {}, {}", b.title, clock(b.ms)).into(),
                _ => {
                    let (items, cursor) = self.player.queue();
                    let own = |t: TrackId| album.is_some_and(|a| a.songs.contains(&t));
                    let after = crate::listening::upcoming(&items, cursor).iter().find(|item| !own(item.track));
                    after.map_or("Queue".into(), |item| format!("Then {}", self.queued_song(item).title).into())
                }
            }
        };
        let foot = if i.back.is_some() { Foot::Back } else { Foot::Queue };
        let text = words(foot);
        let look = self.small_look(f);
        let room = s.foot.w - FOOT - 8.0;
        let line = fit_line(&text, &look, (room - INSET - 12.0).max(1.0), window);
        // As wide as its words, so that the rest of the line is not a button.
        let first = Rect { w: (INSET + line.width() + 12.0).min(room), ..s.foot };
        let ink = move |over: bool| if over { white(1.0) } else { hsla(tokens.text_secondary) };
        let (over, color) = (i.over == Some(foot), if foot == Foot::Back { white(1.0) } else { ink(i.over == Some(foot)) });
        let glyph = if foot == Foot::Back { Glyph::Previous } else { Glyph::Queue };
        let (id, keys, label) = match foot {
            Foot::Back => ("stage-back", "B", text),
            _ => ("stage-queue", "Q", format!("Show queue. {text}").into()),
        };
        let lead = seen(id, first)
            .role(Role::Button)
            .accessibility_id(id)
            .aria_label(label)
            .aria_keyshortcuts(keys)
            .cursor(CursorStyle::PointingHand)
            .on_hover(cx.listener(move |this, over: &bool, _, cx| this.over_foot(foot, *over, cx)))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(move |this, _, window, cx| {
                this.over_foot(foot, false, cx);
                if foot == Foot::Back { this.go_back(cx) } else { this.open_queue_sheet(window, cx) }
            }))
            .child(layer_with_app(move |b, window, cx| {
                if over || foot == Foot::Back {
                    window.paint_quad(fill(b.inset(px(3.0)), white(HOVER_FILL)).corner_radii(px(radius)));
                }
                paint_glyph(window, glyph, point(b.left() + px(7.0), b.center().y - px(7.0)), 14.0, color);
                let origin = point(b.left() + px(INSET), b.center().y - px(line.height() / 2.0));
                line.paint(window.pixel_snap_point(origin), color, window, cx);
            }));

        let (plain, over) = (i.plain, i.over == Some(Foot::Plain));
        let color = ink(over || !plain);
        let sleeve = seen("stage-plain", plain_rect(s))
            .role(Role::Button)
            .accessibility_id("stage-plain")
            .aria_label(plain_words(plain))
            .aria_keyshortcuts("G")
            .cursor(CursorStyle::PointingHand)
            .on_hover(cx.listener(|this, over: &bool, _, cx| this.over_foot(Foot::Plain, *over, cx)))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(|this, _, _, cx| this.toggle_plain(cx)))
            .child(layer(move |window, b| {
                if over {
                    window.paint_quad(fill(b.inset(px(3.0)), white(HOVER_FILL)).corner_radii(px(radius)));
                }
                // A sleeve, and the groove in it while there is one.
                let square = |side: f32| Bounds { origin: b.center() - point(px(side / 2.0), px(side / 2.0)), size: size(px(side), px(side)) };
                let none = gpui::transparent_black();
                window.paint_quad(quad(square(18.0), px(2.5), none, px(2.0), color, BorderStyle::Solid));
                if !plain {
                    window.paint_quad(quad(square(9.0), px(4.5), none, px(2.0), color, BorderStyle::Solid));
                }
            }));
        vec![lead.into_any_element(), sleeve.into_any_element()]
    }

    /// Names what the pointer is on: a place in the groove, or a button.
    fn stage_hint(&self, s: &Stage, f: &Frame, now: Instant, window: &Window) -> Option<AnyElement> {
        let i = &self.immersive;
        if i.rests() || self.browse.queue_open || self.browse.help_open || self.searching() {
            return None;
        }
        let (text, key, at): (SharedString, Option<SharedString>, Rect) = if let Some(((x, y), song, ms)) = i.pointer {
            let album = self.album_playing()?;
            let title = |n: usize| {
                let song = self.snap.track_by_id(*album.songs.get(n)?)?;
                Some(sanitize_caption_line(&self.snap.tracks[song as usize].title).into_owned())
            };
            let text = if i.grip.is_some_and(|g| g.dragged) {
                format!("{} · {}", title(song)?, clock(ms))
            } else if album.playing == Some(song) {
                format!("Go to {}", clock(ms))
            } else {
                format!("Play {}", title(song)?)
            };
            // Over the pointer, or under it at the top of the window.
            let y = if y < 72.0 { y + 20.0 } else { y - 52.0 };
            (text.into(), None, Rect { x, y, w: 0.0, h: 0.0 })
        } else {
            match i.hints.visible(now)? {
                Foot::Plain => (plain_words(i.plain).into(), Some("G".into()), plain_rect(s)),
                Foot::Queue => ("Show queue".into(), Some("Q".into()), Rect { w: 100.0_f32.min(s.foot.w), ..s.foot }),
                Foot::Back => ("Go back".into(), Some("B".into()), Rect { w: 100.0_f32.min(s.foot.w), ..s.foot }),
            }
        };
        let look = Look {
            family: self.theme.fonts.body.clone().into(),
            weight: 500.0,
            size: 13.0,
            line: 18.0,
            tracking: 0.0,
        };
        let line = fit_line(&text, &look, (f.w - 48.0).clamp(1.0, 420.0), window);
        let text: SharedString = line.says(&text).to_owned().into();
        let bubble = (line.width().ceil() + 21.0 + if key.is_some() { 30.0 } else { 0.0 }, 34.0);
        let (x, y) = if i.pointer.is_some() {
            ((at.x - bubble.0 / 2.0).clamp(12.0, (f.w - bubble.0 - 12.0).max(12.0)), at.y)
        } else {
            place((at.x, at.y, at.w, at.h), bubble, (f.w, f.h))
        };
        Some(hint(text, key, x, y, self.theme.fonts.body.clone().into(), None))
    }
}

fn plain_rect(s: &Stage) -> Rect {
    Rect { x: s.foot.x + s.foot.w - FOOT, w: FOOT, ..s.foot }
}

fn plain_words(plain: bool) -> &'static str {
    if plain { "Show the groove" } else { "Show the plain sleeve" }
}

#[cfg(test)]
impl Immersive {
    /// What tests ask: whether the sleeve is cut, the song that is lit, whether
    /// it is plain, and the way back.
    pub(in crate::root) fn state(&self) -> (bool, Option<usize>, bool, Option<u64>) {
        (self.sleeve.is_some(), self.aimed(), self.plain, self.back.as_ref().map(|b| b.ms))
    }

    /// How much of the album was heard, by its parts.
    pub(in crate::root) fn parts_heard(&self) -> usize {
        self.sleeve.as_ref().map_or(0, |s| s.heard.count())
    }

    /// As if nobody had moved for long enough.
    pub(in crate::root) fn leave_alone(&mut self) {
        self.stirred = Instant::now() - REST_AFTER;
    }
}
