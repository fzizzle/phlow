//! The deck: the song that plays, its transport, and the seek and volume rails.
//! It shows what the engine says and the library knows, whatever record is in
//! front, and keys and buttons go through the same few functions.

use std::collections::HashSet;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::Sender;
use gpui::{
    AccessibleAction, AnyElement, App, BorderStyle, Bounds, Context, Corners, CursorStyle, FocusHandle, Hsla,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels,
    RenderImage, Role, SharedString, Stateful, StatefulInteractiveElement, Styled, Task, Window, canvas, div, fill,
    point, px, quad, size,
};
use image::imageops::{FilterType, resize};
use phlow_audio::{AudioCmd, PlaybackStatus, QueueItem, QueueKey};
use phlow_library::{AlbumId, ArtistId, CoverKey, Snapshot, TrackId};
use phlow_theme::Tokens;

mod drawn;
pub(super) use drawn::Measurement;
pub(super) mod key;

use super::header_button::{focus_rings, inner_rings, paint_inner_rings};
use crate::songs::format_duration as clock;
use super::overlays::PanelSpot;
use super::stack::paint_flat;
use super::{Experiment, MISSING_ART, PhlowRoot, RoomField, Tip, hex, shadow, wake_at, white};
use crate::art::{from_render, to_render};
use crate::caption::sanitize_caption_line;
use crate::flat::{self, lifted, light};
use crate::glass::{
    GlassKind, HOVER_FILL, ICON_SIZE, Panel, RoomSample, glass_panel, hsla, layer, paint_bitmap, player_scrim, radius,
};
use crate::header::Rect;
use crate::icons::{Glyph, icon, paint_glyph};
use crate::layout::{Frame, SizeClass};
use crate::player::{
    EDGE, PLAY_ICON, Parts, Pixel, SKIP_ICON, SavedVolume, Seek, SeekTo, Tick, Ticker, Volume, band, beat, deck, extrapolate,
    fault_is_of_the_file, fault_words, filled, links, next_beat, next_pixel, next_second, rail_level, seek_ms,
};
use crate::stack::{MotionStyle, Sprite};
use crate::state::{Action, Key, ScopeOrigin, View};
use crate::text::{BODY_TRACKING, Line, Look, SONG_TRACKING, fit_line, full_line};

/// Corner radius of a button's face and of the record's.
const FACE_RADIUS: f32 = 9.0;
const FLAT_RADIUS: f32 = 4.0;
const THUMB_RADIUS: (f32, f32) = (4.0, 6.0);
/// White fill of a button while it is pressed.
const PRESSED: f32 = 0.14;
/// What is left of a control that has nothing to do.
const DISABLED: f32 = 0.38;
/// What is left of the song's name and cover under the pointer.
const POINTED: f32 = 0.78;
/// Height of a rail, and while it is held.
const TRACK: (f32, f32) = (4.0, 8.0);
/// The same in flat.
const FLAT_TRACK: (f32, f32) = (6.0, 12.0);
/// How far the edge of the band rises while it is held, and the end of what was
/// heard on it: its width, and how far it stands out above and below.
const EDGE_RISE: f32 = 8.0;
/// How much of that it does while the pointer is only over it.
const EDGE_OVER: f32 = 0.5;
const EDGE_END: (f32, f32) = (4.0, 4.0);
/// The mark on a rail.
const THUMB: (f32, f32) = (4.0, 14.0);
/// Height of the keyboard's ring around a rail.
const RAIL_RING: f32 = 24.0;
/// The thumb and its dark edge of 1 px are clear of the ring's 4.
const _: () = assert!(THUMB.1 + 2.0 <= RAIL_RING - 8.0);
/// How long a rail takes to grow and to shrink.
const SWELL: Duration = Duration::from_millis(100);
/// How long a rail's digits stay after it was let go.
const DIGITS_FOR: Duration = Duration::from_millis(700);
/// How long the volume is left alone before it is remembered.
const SAVE_AFTER: Duration = Duration::from_millis(500);
/// Volume keys that follow each other this closely are one change. It is longer
/// than a key has to be held before it repeats.
const ONE_RUN: Duration = Duration::from_secs(1);
/// One press of an arrow key on the song's rail.
const STEP_MS: u64 = 5_000;
/// Up and Down on the drawn ribbon, and Page Up and Page Down.
const FINE_STEP_MS: u64 = 1_000;
const PAGE_MS: u64 = 30_000;
/// The sign for "muted" where the deck has no speaker, and the space after it.
const MUTED_MARK: (f32, f32) = (14.0, 5.0);
/// The same sign over the cover, where the song has no line under it either.
const MUTED_ON_COVER: f32 = 18.0;
/// Where Back leads from the records the artist's name opened.
const ARTIST_BACK: ScopeOrigin = ScopeOrigin::Directory;

/// Everything in the deck that can be pointed at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Part {
    Thumb,
    Title,
    Artist,
    Album,
    Previous,
    Play,
    Next,
    Seek,
    Speaker,
    Volume,
    Queue,
    Expand,
}

impl Part {
    /// In tab order.
    pub(super) const ALL: [Part; 12] = [
        Part::Thumb,
        Part::Title,
        Part::Artist,
        Part::Album,
        Part::Previous,
        Part::Play,
        Part::Next,
        Part::Seek,
        Part::Speaker,
        Part::Volume,
        Part::Queue,
        Part::Expand,
    ];

    fn id(self) -> &'static str {
        match self {
            Part::Thumb => "deck-record",
            Part::Title => "deck-song",
            Part::Artist => "deck-artist",
            Part::Album => "deck-album",
            Part::Previous => "deck-previous",
            Part::Play => "deck-play",
            Part::Next => "deck-next",
            Part::Seek => "deck-seek",
            Part::Speaker => "deck-speaker",
            Part::Volume => "deck-volume",
            Part::Queue => "deck-queue",
            Part::Expand => "deck-expand",
        }
    }

    /// Whether Tab stops here. The record does what the song's name beside it
    /// does, so the keyboard needs only one of them.
    pub(super) fn tab_stop(self) -> bool {
        self != Part::Thumb
    }

    pub(super) fn is_rail(self) -> bool {
        matches!(self, Part::Seek | Part::Volume)
    }

    /// The key on its hint, and the same for a screen reader.
    pub(super) fn key(self) -> Option<(&'static str, &'static str)> {
        Some(match self {
            Part::Previous => ("Shift ←", "Shift+ArrowLeft"),
            Part::Play => ("Space", "Space"),
            Part::Next => ("Shift →", "Shift+ArrowRight"),
            Part::Speaker => ("M", "M"),
            Part::Queue => ("Q", "Q"),
            Part::Expand => ("F", "F"),
            // Up and Down too, and Home and End go all the way.
            Part::Seek | Part::Volume => ("← →", "ArrowLeft ArrowRight Home End"),
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Transport {
    Toggle,
    Next,
    Previous,
}

// -------------------------------------------------------------------- the song

/// The song in the deck, as last known: it can outlive the library's record.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Song {
    pub(super) track: TrackId,
    pub(super) title: SharedString,
    /// The album's artist, whose records the link opens.
    pub(super) artist: SharedString,
    pub(super) album: SharedString,
    pub(super) album_id: Option<AlbumId>,
    artist_id: Option<ArtistId>,
    pub(super) cover: Option<CoverKey>,
    /// Stands in for the cover while it loads.
    pub(super) tone: [u8; 3],
    pub(super) duration_ms: u64,
}

fn name(s: &str) -> SharedString {
    sanitize_caption_line(s).into_owned().into()
}

impl Song {
    fn of(snap: &Snapshot, track: TrackId) -> Option<Self> {
        let song = &snap.tracks[snap.track_by_id(track)? as usize];
        let album = &snap.albums[song.album as usize];
        let artist = &snap.artists[album.artist_idx as usize];
        Some(Self {
            track,
            title: name(&song.title),
            artist: name(&artist.name),
            album: name(&album.title),
            album_id: Some(album.id),
            artist_id: Some(artist.id),
            cover: album.cover,
            tone: album.palette.as_ref().map_or(MISSING_ART, |p| p.background),
            duration_ms: song.duration_ms,
        })
    }

    /// A song the library never had, called like its file.
    fn unknown(track: TrackId, path: Option<&Path>) -> Self {
        let stem = path.and_then(Path::file_stem).map(|s| s.to_string_lossy());
        Self {
            track,
            title: stem.map_or("Unknown song".into(), |s| name(&s)),
            artist: SharedString::default(),
            album: SharedString::default(),
            album_id: None,
            artist_id: None,
            cover: None,
            tone: MISSING_ART,
            duration_ms: 0,
        }
    }
}

// -------------------------------------------------------------------- state

/// How the pointer's hold on a rail ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ending {
    /// Where the pointer left it.
    Kept,
    /// As if nothing had happened.
    Escaped,
    /// The pointer went elsewhere. The song goes back to its place; the volume
    /// stays where it was last heard.
    Lost,
    /// Another song plays, or the rail is gone.
    Passed,
}

/// The pointer on a rail.
#[derive(Clone, Copy, Debug)]
struct Grip {
    part: Part,
    /// The volume when it was pressed.
    before: Volume,
}

/// A rail growing under the pointer, or shrinking back.
#[derive(Clone, Copy, Debug)]
struct Swell {
    part: Part,
    from: f32,
    to: f32,
    since: Instant,
}

impl Swell {
    fn at(&self, now: Instant) -> f32 {
        let t = now.saturating_duration_since(self.since).as_secs_f32() / SWELL.as_secs_f32();
        self.from + (self.to - self.from) * t.min(1.0)
    }
}

/// Everything that decides how the words are set.
#[derive(Clone, Debug, PartialEq)]
struct LabelKey {
    song: Song,
    fault: Option<(&'static str, &'static str)>,
    theme_rev: u64,
    scale: f32,
    class: SizeClass,
    title: f32,
    under: Option<f32>,
}

/// The song's name, and under it the artist with the album or what went wrong.
struct Labels {
    title: Line,
    artist: Option<Line>,
    dash: Option<Line>,
    album: Option<Line>,
    fault: Option<(Line, &'static str)>,
}

/// Where the last frame put everything that can be pointed at.
#[derive(Clone, Debug)]
struct Placed {
    parts: Parts,
    title: Option<Rect>,
    /// Says that it is muted, where there is no speaker button to say it.
    mark: Option<Rect>,
    artist: Option<Rect>,
    album: Option<Rect>,
    /// What stands over the dimmed cover, and its size.
    sign: Option<(Glyph, f32)>,
}

/// The cover in the deck, scaled once to the pixels it has there.
#[derive(Default)]
struct Thumb {
    made: Option<((CoverKey, u32), Arc<RenderImage>)>,
    making: Option<(CoverKey, u32)>,
}

/// A song to bring into sight once the list is that of its album.
#[derive(Clone, Copy)]
struct Reveal {
    album: AlbumId,
    song: TrackId,
    glide: bool,
}

pub(super) struct Player {
    status: Option<PlaybackStatus>,
    items: Arc<[QueueItem]>,
    cursor: Option<usize>,
    song: Option<Song>,
    /// What went wrong, by the occurrence it happened to.
    faults: Vec<(QueueKey, SharedString)>,
    seek: Seek,
    seek_timer: Option<Task<()>>,
    pub(super) volume: Volume,
    /// The volume that is remembered for the next start, and who does that.
    saved: SavedVolume,
    saver: Sender<SavedVolume>,
    save_timer: Option<Task<()>>,
    /// When a key last changed the volume.
    stepped: Option<Instant>,
    grip: Option<Grip>,
    swell: Option<Swell>,
    /// Takes a rail's digits away.
    digits_timer: Option<Task<()>>,
    /// What the pointer or a key went down on. Another song may play before it
    /// comes up.
    pressed: Option<Song>,
    /// The album whose playing song is to be shown once its songs are there,
    /// and whether the list glides to it.
    reveal: Option<Reveal>,
    labels: Option<(LabelKey, Rc<Labels>)>,
    thumb: Thumb,
    placed: Option<Placed>,
    /// What the last frame showed of the time.
    painted: Option<Pixel>,
    /// What the bar goes on by where that is not its pixels.
    beat: Option<u64>,
    ticker: Ticker,
    tick: Option<Task<()>>,
    /// The window is out of sight: minimised, or on another workspace.
    hidden: bool,
    /// The drawn playbar's own.
    ribbon: drawn::Ribbon,
}

impl Player {
    pub(super) fn new(hidden: bool, saved: SavedVolume, saver: Sender<SavedVolume>) -> Self {
        Self {
            status: None,
            items: Arc::default(),
            cursor: None,
            song: None,
            faults: Vec::new(),
            seek: Seek::default(),
            seek_timer: None,
            volume: Volume::restored(saved),
            saved,
            saver,
            save_timer: None,
            stepped: None,
            grip: None,
            swell: None,
            digits_timer: None,
            pressed: None,
            reveal: None,
            labels: None,
            thumb: Thumb::default(),
            placed: None,
            painted: None,
            beat: None,
            ticker: Ticker::default(),
            tick: None,
            hidden,
            ribbon: drawn::Ribbon::default(),
        }
    }

    /// Hands the volume over to be remembered, unless it already is. While the
    /// slider is held, that is what it was before.
    pub(super) fn save_volume(&mut self) {
        self.save_timer = None;
        let held = self.grip.filter(|g| g.part == Part::Volume);
        let now = held.map_or(self.volume, |g| g.before).to_save();
        if now != self.saved {
            self.saved = now;
            let _ = self.saver.send(now);
        }
    }

    /// The occurrence in the deck.
    pub(super) fn key(&self) -> Option<QueueKey> {
        self.status.as_ref().filter(|s| s.track.is_some()).and_then(|s| s.key)
    }

    pub(super) fn song(&self) -> Option<&Song> {
        self.song.as_ref()
    }

    /// Everything that is queued, and where in it the playing song is.
    pub(super) fn queue(&self) -> (Arc<[QueueItem]>, Option<usize>) {
        (self.items.clone(), self.cursor)
    }

    pub(super) fn cover(&self) -> Option<CoverKey> {
        self.song.as_ref().and_then(|s| s.cover)
    }

    pub(super) fn duration(&self) -> u64 {
        self.status.as_ref().map_or(0, |s| s.duration_ms)
    }

    /// Where the bar stands: at the song's place, or where it was sent.
    pub(super) fn position(&self, now: Instant) -> Option<u64> {
        let key = self.key()?;
        self.seek.shown(key).or_else(|| self.status.as_ref().map(|s| extrapolate(s, now)))
    }

    /// Seconds into the song as heard now, later than where the bar stands. For the scenes.
    pub(super) fn heard(&self, now: Instant) -> Option<f64> {
        let key = self.key()?;
        self.status.as_ref().map(|s| crate::player::heard(s, self.seek.shown(key), now))
    }

    /// Whether the engine still has to get to where `key` was sent.
    pub(super) fn seeking(&self, key: QueueKey) -> bool {
        self.seek.shown(key).is_some()
    }

    /// Whether a song comes after this one.
    fn has_next(&self) -> bool {
        self.cursor.is_some_and(|at| at + 1 < self.items.len())
    }

    /// The engine's word on why this occurrence does not play.
    pub(super) fn fault(&self) -> Option<&SharedString> {
        let key = self.key()?;
        self.faults.iter().find(|(k, _)| *k == key).map(|(_, message)| message)
    }

    /// The words the deck has for a failure now.
    #[cfg(test)]
    pub(super) fn fault_shown(&self) -> Option<&'static str> {
        self.labels.as_ref()?.1.fault.as_ref().map(|(_, words)| *words)
    }

    /// Whether those words are there in full, if any are.
    #[cfg(test)]
    pub(super) fn fault_whole(&self) -> Option<bool> {
        self.labels.as_ref()?.1.fault.as_ref().map(|(line, _)| !line.cut)
    }

    #[cfg(test)]
    pub(super) fn sign(&self) -> Option<(Glyph, f32)> {
        self.placed.as_ref()?.sign
    }

    #[cfg(test)]
    pub(super) fn mark_width(&self) -> Option<f32> {
        self.placed.as_ref()?.mark.map(|r| r.w)
    }

    #[cfg(test)]
    pub(super) fn mark_shown(&self) -> bool {
        self.placed.as_ref().is_some_and(|p| p.mark.is_some())
    }

    /// Whether the pointer holds a rail.
    pub(super) fn held(&self) -> bool {
        self.grip.is_some()
    }

    /// A rail has the height it was going to, and the list will not glide to the
    /// song that plays.
    pub(super) fn arrive(&mut self) {
        if let Some(swell) = &mut self.swell {
            swell.from = swell.to;
        }
        if let Some(reveal) = &mut self.reveal {
            reveal.glide = false;
        }
    }

    pub(super) fn swelling(&self, now: Instant) -> bool {
        self.swell.is_some_and(|s| now < s.since + SWELL && s.from != s.to)
    }

    fn swollen(&self, part: Part, now: Instant) -> f32 {
        self.swell.filter(|s| s.part == part).map_or(0.0, |s| s.at(now))
    }

    /// Whether a timer waits for the bar to grow.
    #[cfg(test)]
    pub(super) fn ticking(&self) -> bool {
        self.tick.is_some()
    }

    /// What a bar of `rail` device pixels shows of the time at `now`.
    fn reading(&self, rail: u32, digits: bool, now: Instant) -> Option<Pixel> {
        let (key, ms) = (self.key()?, self.position(now)?);
        let pixel = self.beat.map_or_else(|| filled(ms, self.duration(), rail), |beat| ms / beat);
        Some(Pixel { key, rail, pixel, second: digits.then_some(ms / 1000) })
    }

    /// Where `part` was in the last frame, if it was there.
    pub(super) fn rect(&self, part: Part) -> Option<Rect> {
        let p = self.placed.as_ref()?;
        match part {
            Part::Thumb => p.title.map(|_| p.parts.thumb),
            Part::Title => p.title,
            Part::Artist => p.artist,
            Part::Album => p.album,
            Part::Previous => p.parts.previous,
            Part::Play => Some(p.parts.play),
            Part::Next => Some(p.parts.next),
            Part::Seek => Some(p.parts.seek),
            Part::Speaker => p.parts.speaker,
            Part::Volume => p.parts.volume,
            Part::Queue => Some(p.parts.queue),
            Part::Expand => Some(p.parts.expand),
        }
    }
}

// -------------------------------------------------------------------- painting

/// How a rail looks in this frame.
#[derive(Clone, Copy)]
struct RailFace {
    /// Device pixels filled, or `None` when there is nothing to move.
    fill: Option<u64>,
    /// How far it has grown under the pointer.
    swell: f32,
    rest: Hsla,
    done: Hsla,
    ring: Option<Hsla>,
}

/// The device pixels a rail is long.
fn rail_px(rail: Rect, scale: f32) -> u32 {
    (rail.w * scale).round().max(0.0) as u32
}

fn paint_rail(window: &mut Window, b: Bounds<Pixels>, face: RailFace) {
    let scale = window.scale_factor();
    let dev = |v: f32| (v * scale).round();
    // Everything is given in whole device pixels, so nothing is rounded twice.
    let rect = |x: f32, y: f32, w: f32, h: f32| Bounds {
        origin: point(px(x / scale), px(y / scale)),
        size: size(px(w / scale), px(h / scale)),
    };
    let (left, width) = (dev(b.left().into()), dev(b.size.width.into()));
    let middle = f32::from(b.center().y) * scale;
    // An even number either side of the same line, so that growing moves nothing.
    let track = if flat::on() { FLAT_TRACK } else { TRACK };
    let half = ((track.0 + (track.1 - track.0) * face.swell) * scale / 2.0).round();
    let (middle, h) = (middle.round(), 2.0 * half);
    let top = middle - half;
    let r = px(2.0);
    let done = face.fill.map_or(0.0, |n| n as f32).min(width);
    let (start, end) = (
        Corners { top_left: r, bottom_left: r, ..Corners::default() },
        Corners { top_right: r, bottom_right: r, ..Corners::default() },
    );
    if done > 0.0 {
        let corners = if done < width { start } else { Corners::all(r) };
        window.paint_quad(fill(rect(left, top, done, h), face.done).corner_radii(corners));
    }
    if done < width {
        let corners = if done > 0.0 { end } else { Corners::all(r) };
        window.paint_quad(fill(rect(left + done, top, width - done, h), face.rest).corner_radii(corners));
    }
    if let Some(ring) = face.ring {
        // The thumb stands in it whole, with its own dark edge.
        let half = dev(RAIL_RING / 2.0);
        let at = rect(left - dev(5.0), middle - half, width + dev(10.0), 2.0 * half);
        paint_inner_rings(window, at, 7.0, ring);
    }
    if face.fill.is_some() {
        let (w, half) = (dev(THUMB.0), dev(THUMB.1 / 2.0));
        let x = (left + done - (w / 2.0).round()).clamp(left, (left + width - w).max(left));
        let at = rect(x, middle - half, w, 2.0 * half);
        window.paint_drop_shadows(
            at,
            Corners::all(px(1.0)),
            &lifted(vec![
                shadow(hex(0x000000, 0x55 as f32 / 255.0), 1.0, 2.0, 0.0, false),
                shadow(hex(0x060B12, 0x99 as f32 / 255.0), 0.0, 0.0, 1.0, false),
            ]),
        );
        window.paint_quad(fill(at, white(1.0)).corner_radii(px(1.0)));
    }
}

/// The song along the upper edge of the band, all across the window. Under the
/// pointer it grows out of the band, and its end stands up to be taken.
fn paint_edge(window: &mut Window, b: Bounds<Pixels>, face: RailFace, ground: Hsla) {
    let scale = window.scale_factor();
    let dev = |v: f32| (v * scale).round();
    let rect = |x: f32, y: f32, w: f32, h: f32| Bounds {
        origin: point(px(x / scale), px(y / scale)),
        size: size(px(w / scale), px(h / scale)),
    };
    let (left, width) = (dev(b.left().into()), dev(b.size.width.into()));
    let edge = dev(b.center().y.into());
    let (top, foot) = (edge - dev(EDGE_RISE * face.swell), edge + dev(EDGE));
    let done = face.fill.map_or(0.0, |n| n as f32).min(width);
    window.paint_quad(fill(rect(left, top, width, foot - top), ground));
    window.paint_quad(fill(rect(left + done, top, width - done, foot - top), face.rest));
    window.paint_quad(fill(rect(left, top, done, foot - top), face.done));
    if face.fill.is_some() && face.swell > 0.0 {
        let (w, out) = (dev(EDGE_END.0), dev(EDGE_END.1 * face.swell));
        let x = (left + done - (w / 2.0).round()).clamp(left, (left + width - w).max(left));
        window.paint_quad(fill(rect(x, top - out, w, foot - top + 2.0 * out), face.done));
    }
    if let Some(ring) = face.ring {
        paint_inner_rings(window, b, 0.0, ring);
    }
}

/// The record in the deck: its cover, or what stands in for one.
struct Record {
    image: Option<Arc<RenderImage>>,
    tone: [u8; 3],
    /// No cover, ever.
    disc: bool,
    /// What stands over it, and its size.
    sign: Option<(Glyph, f32)>,
    radius: f32,
    opacity: f32,
}

fn paint_record(window: &mut Window, b: Bounds<Pixels>, face: &Record) {
    let r = Corners::all(px(face.radius));
    window.paint_drop_shadows(b, r, &lifted(vec![shadow(hex(0x070415, 0x45 as f32 / 255.0), 2.0, 2.5, 0.0, false)]));
    match &face.image {
        // Made for exactly these pixels.
        Some(image) => paint_bitmap(window, b, b, r, image),
        None => paint_flat(window, b, face.radius, 0.5, face.tone, face.disc.then_some([0xC6, 0xCF, 0xD1])),
    }
    if let Some((glyph, side)) = face.sign {
        window.paint_quad(fill(b, hex(0x0B0E14, 0.66)).corner_radii(r));
        // A triangle looks centred a little above its middle.
        let up = if glyph == Glyph::Alert { 1.0 } else { 0.0 };
        let at = b.center() - point(px(side / 2.0), px(side / 2.0 + up));
        paint_glyph(window, glyph, at, side, light(1.0));
    }
    if flat::on() {
        return;
    }
    window.paint_quad(quad(
        b,
        px(face.radius),
        gpui::transparent_black(),
        px(1.0),
        white(0x26 as f32 / 255.0),
        BorderStyle::Solid,
    ));
}

/// `b` on whole device pixels.
fn snapped(b: Bounds<Pixels>, window: &Window) -> Bounds<Pixels> {
    let scale = window.scale_factor();
    let whole = |v: Pixels| px((f32::from(v) * scale).round() / scale);
    Bounds { origin: point(whole(b.left()), whole(b.top())), size: size(whole(b.size.width), whole(b.size.height)) }
}

fn at(d: Stateful<gpui::Div>, r: Rect) -> Stateful<gpui::Div> {
    d.absolute().left(px(r.x)).top(px(r.y)).w(px(r.w)).h(px(r.h))
}

impl PhlowRoot {
    /// The drawn playbar was turned on, or off. What plays goes on.
    pub(super) fn experiment_changed_playbar(&mut self, _enabled: bool, _: &mut Window, cx: &mut Context<Self>) {
        self.change_bar(cx);
    }

    // ---------------------------------------------------------------- delivery

    /// The engine's regular word on what plays and where it is. Most say what
    /// the window already shows, and wake nothing.
    pub(super) fn on_status(&mut self, mut s: PlaybackStatus, now: Instant, cx: &mut Context<Self>) {
        let glance = |p: &Player| p.status.as_ref().map(|s| (s.key, s.track, s.playing, s.duration_ms));
        let before = glance(&self.player);
        if self.experiment(Experiment::Pulse) && self.experiment(Experiment::Playbar) && !self.still()
            && s.key.is_some() && self.player.key() == s.key && s.playing != self.sounding
        {
            self.player.pulse(now);
        }
        self.sounding = s.playing;
        if self.playing != s.track {
            self.playing = s.track;
            self.learn_song(s.key);
            if self.listening() {
                self.update_room(now, cx);
            }
        }
        // Between two songs the engine does not know the length yet.
        if s.duration_ms == 0
            && let Some(song) = &self.player.song
        {
            s.duration_ms = song.duration_ms;
        }
        if self.player.key() != s.key.filter(|_| s.track.is_some()) {
            self.forget_replaced();
        }
        self.player.seek.heard(&s);
        self.hear(&s);
        self.player.status = Some(s);
        if self.player.seek.held() {
            self.arm_seek(cx);
        }
        if self.player.grip.is_some_and(|g| g.part == Part::Seek) && !self.player.seek.held() {
            // The rail was held for a song that has passed.
            self.let_go(Ending::Passed, cx);
        }
        let player = &self.player;
        let moved = !player.hidden
            && player.painted.is_some_and(|p| player.reading(p.rail, p.second.is_some(), now) != Some(p));
        let moved = moved || !player.hidden && self.needle_due(now);
        if moved || glance(&self.player) != before {
            cx.notify();
        }
    }

    pub(super) fn on_queue(&mut self, items: Arc<[QueueItem]>, cursor: Option<usize>, cx: &mut Context<Self>) {
        let before = self.player.has_next();
        let old = std::mem::replace(&mut self.player.items, items);
        let was = std::mem::replace(&mut self.player.cursor, cursor);
        self.follow_queue(&old, was, cx);
        self.queue_changed(&old, was, cx);
        // A whole library takes time to let go of.
        cx.background_executor().spawn(async move { drop(old) }).detach();
        // With a drive that is not there every song of a long queue may have failed,
        // so the queue is gone through once and not for each of them.
        let mut failed: Vec<QueueKey> = self.player.faults.iter().map(|(key, _)| *key).chain(self.skipped()).collect();
        failed.sort_unstable();
        let keys = self.player.items.iter().map(|i| i.key).filter(|_| !failed.is_empty());
        let here: HashSet<QueueKey> = keys.filter(|key| failed.binary_search(key).is_ok()).collect();
        self.player.faults.retain(|(key, _)| here.contains(key));
        if self.forget_skips(|key| !here.contains(&key)) || self.player.has_next() != before {
            cx.notify();
        }
    }

    /// An occurrence is heard: whatever was wrong with it is over.
    pub(super) fn on_started(&mut self, key: QueueKey, cx: &mut Context<Self>) {
        if self.pose.is_some() {
            let item = self.player.items.iter().find(|i| i.key == key);
            let name = item.and_then(|i| i.path.file_name()).unwrap_or_default();
            println!("started: {}", name.to_string_lossy());
        }
        let faults = self.player.faults.len();
        self.player.faults.retain(|(k, _)| *k != key);
        if self.forget_skips(|k| k == key) || self.player.faults.len() != faults {
            cx.notify();
        }
    }

    pub(super) fn on_seeked(&mut self, key: QueueKey, ms: u64, cx: &mut Context<Self>) {
        self.player.seek.confirmed(key, ms);
        self.arm_seek(cx);
        cx.notify();
    }

    pub(super) fn on_fault(&mut self, key: QueueKey, message: &str, cx: &mut Context<Self>) {
        self.player.faults.retain(|(k, _)| *k != key);
        self.player.faults.push((key, message.to_owned().into()));
        self.player.seek.drop_key(key);
        self.note_skip(key, message, cx);
        cx.notify();
    }

    /// What the song of a queued occurrence is called.
    pub(super) fn queued_name(&self, key: QueueKey) -> SharedString {
        let item = self.player.items.iter().find(|i| i.key == key);
        item.map_or("Unknown song".into(), |item| self.queued_song(item).title)
    }

    /// The song of a queued occurrence.
    pub(super) fn queued_song(&self, item: &QueueItem) -> Song {
        Song::of(&self.snap, item.track).unwrap_or_else(|| Song::unknown(item.track, Some(&item.path)))
    }

    /// Looks the playing song up. What the library has forgotten keeps its names.
    pub(super) fn learn_song(&mut self, key: Option<QueueKey>) {
        let Some(track) = self.playing else {
            self.player.song = None;
            return;
        };
        if let Some(song) = Song::of(&self.snap, track) {
            self.player.song = Some(song);
        } else if self.player.song.as_ref().is_none_or(|s| s.track != track) {
            let path = self.player.items.iter().find(|i| Some(i.key) == key).map(|i| i.path.clone());
            self.player.song = Some(Song::unknown(track, path.as_deref()));
        }
    }

    // ---------------------------------------------------------------- transport

    /// Play or pause, next, previous: from a button or a key.
    pub(super) fn transport(&mut self, action: Transport, cx: &mut Context<Self>) {
        let Some(key) = self.player.key() else { return };
        if action == Transport::Next && !self.player.has_next() {
            return;
        }
        if action != Transport::Toggle {
            self.end_seek(cx);
        }
        self.try_again(Some(key));
        self.send_audio(match action {
            Transport::Toggle => AudioCmd::Toggle,
            Transport::Next => AudioCmd::Next,
            Transport::Previous => AudioCmd::Previous,
        });
        cx.notify();
    }

    /// A command from a media key or another program, which the engine has
    /// already. Here it only counts as what the same press in the window would:
    /// nothing is sent again, and a seek that is being made goes on.
    pub(super) fn on_media(&mut self, cmd: &AudioCmd, cx: &mut Context<Self>) {
        let Some(key) = self.player.key() else { return };
        match cmd {
            AudioCmd::Play | AudioCmd::Toggle | AudioCmd::Next | AudioCmd::Previous => {
                self.intend();
                self.try_again(Some(key));
            }
            AudioCmd::Pause => {
                self.intend();
                self.stop_hearing(super::search::Then::Stay, cx);
            }
            AudioCmd::Seek(_) | AudioCmd::SeekTo { .. } => self.browse.mark_explicit_playback(),
            _ => return,
        }
        cx.notify();
    }

    /// Plays the entry `key` of the queue.
    pub(super) fn jump_to(&mut self, key: QueueKey, cx: &mut Context<Self>) {
        self.end_seek(cx);
        self.try_again(self.player.key());
        self.send_audio(AudioCmd::Jump(key));
        cx.notify();
    }

    /// A seek that is not finished ends before its song does.
    pub(super) fn end_seek(&mut self, cx: &mut Context<Self>) {
        self.let_go(Ending::Lost, cx);
        if let Some(key) = self.player.key() {
            self.player.seek.drop_key(key);
        }
    }

    /// Someone who has seen what the deck says about the song `key` plays or
    /// goes on.
    fn try_again(&mut self, key: Option<QueueKey>) {
        self.browse.mark_explicit_playback();
        self.player.faults.clear();
        self.forget_skips(|k| Some(k) == key);
    }

    /// Changes the volume and tells the engine what is different.
    fn change_volume(&mut self, change: impl FnOnce(&mut Volume), cx: &mut Context<Self>) {
        let before = self.player.volume;
        change(&mut self.player.volume);
        let now = self.player.volume;
        if now.level() != before.level() {
            self.send_audio(AudioCmd::SetVolume(now.level()));
        }
        if now.muted() != before.muted() {
            self.send_audio(AudioCmd::SetMuted(now.muted()));
        }
        if now != before {
            cx.notify();
        }
        let held = self.player.grip.is_some_and(|g| g.part == Part::Volume);
        self.player.save_timer = (!held && now.to_save() != self.player.saved).then(|| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SAVE_AFTER).await;
                let _ = this.update(cx, |this, _| this.player.save_volume());
            })
        });
    }

    /// A key turns the volume by `by` percent. The speaker undoes a whole run of
    /// them, not only the last.
    pub(super) fn step_volume(&mut self, by: i32, cx: &mut Context<Self>) {
        let now = Instant::now();
        let before = self.player.stepped.replace(now);
        let runs = before.is_some_and(|at| now.saturating_duration_since(at) < ONE_RUN);
        self.change_volume(
            |v| {
                if !runs {
                    v.settle();
                }
                v.step(by);
            },
            cx,
        );
    }

    pub(super) fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        self.change_volume(Volume::toggle, cx);
    }

    // ---------------------------------------------------------------- seeking

    fn send_seek(&mut self, to: Option<SeekTo>, cx: &mut Context<Self>) {
        if let Some(SeekTo { key, ms, last }) = to {
            self.browse.mark_explicit_playback();
            self.send_audio(AudioCmd::SeekTo { key, ms, final_seek: last });
        }
        self.arm_seek(cx);
    }

    /// One timer for whatever the seek has to do next.
    fn arm_seek(&mut self, cx: &mut Context<Self>) {
        self.player.seek_timer = self.player.seek.next_wake().map(|at| {
            let delay = at.saturating_duration_since(Instant::now());
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(delay).await;
                let _ = this.update(cx, |this, cx| {
                    let due = this.player.seek.tick(Instant::now());
                    this.send_seek(due, cx);
                    cx.notify();
                });
            })
        });
    }

    /// Goes to a place found from where the bar stands and where the song ends.
    pub(super) fn step_seek(&mut self, to: impl FnOnce(u64, u64) -> u64, cx: &mut Context<Self>) {
        let now = Instant::now();
        let player = &self.player;
        let (Some(key), Some(at), duration @ 1..) = (player.key(), player.position(now), player.duration()) else {
            return;
        };
        let due = self.player.seek.step(key, to(at, duration).min(duration), now);
        self.send_seek(due, cx);
        cx.notify();
    }

    /// A key on a rail that has the keyboard. Returns whether it was the rail's.
    pub(super) fn rail_key(&mut self, part: Part, key: Key, cx: &mut Context<Self>) -> bool {
        if part == Part::Seek && self.experiment(Experiment::Playbar) && matches!(key, Key::PageUp | Key::PageDown) {
            let up = key == Key::PageUp;
            self.step_seek(|at, _| if up { at + PAGE_MS } else { at.saturating_sub(PAGE_MS) }, cx);
            return true;
        }
        let up = match key {
            Key::Right | Key::Up => Some(true),
            Key::Left | Key::Down => Some(false),
            Key::Home | Key::End => None,
            _ => return false,
        };
        let step = if self.experiment(Experiment::Playbar) && matches!(key, Key::Up | Key::Down) { FINE_STEP_MS } else { STEP_MS };
        match (part, up) {
            (Part::Seek, Some(true)) => self.step_seek(|at, _| at + step, cx),
            (Part::Seek, Some(false)) => self.step_seek(|at, _| at.saturating_sub(step), cx),
            (Part::Seek, None) => self.step_seek(|_, end| if key == Key::End { end } else { 0 }, cx),
            (_, Some(up)) => self.step_volume(if up { 1 } else { -1 }, cx),
            (_, None) => self.step_volume(if key == Key::End { 100 } else { -100 }, cx),
        }
        self.hints.focus(Tip::Deck(part), true, Instant::now());
        true
    }

    // ---------------------------------------------------------------- the pointer on a rail

    /// The pointer is at `x`, and holds the rail of `part`. Where that stands is
    /// asked anew each time: the window can be resized under the pointer.
    fn slide(&mut self, part: Part, Rect { x: left, w, .. }: Rect, x: f32, now: Instant, cx: &mut Context<Self>) {
        if part == Part::Seek {
            if let Some(ms) = seek_ms(x, left, w, self.player.duration()) {
                let due = self.player.seek.drag(ms, now);
                self.send_seek(due, cx);
            }
        } else if let Some(level) = rail_level(x, left, w) {
            self.change_volume(|v| v.set(level), cx);
        }
        cx.notify();
    }

    fn press_rail(&mut self, part: Part, rail: Rect, x: f32, window: &mut Window, cx: &mut Context<Self>) {
        self.hints.pointer_down();
        self.keep_keyboard(window, cx);
        let now = Instant::now();
        if part == Part::Seek {
            let place = seek_ms(x, rail.x, rail.w, self.player.duration());
            let (Some(key), Some(at), Some(ms)) = (self.player.key(), self.player.position(now), place) else { return };
            self.player.seek.press(key, ms, at, self.player.duration(), self.sounding, now);
            self.arm_seek(cx);
        }
        self.player.grip = Some(Grip { part, before: self.player.volume });
        self.swell(part, 1.0, now);
        self.player.digits_timer = None;
        self.hints.focus(Tip::Deck(part), true, now);
        if part == Part::Volume {
            // The speaker brings back what was there before the slide.
            self.player.volume.settle();
            self.player.stepped = None;
            self.slide(part, rail, x, now, cx);
        }
    }

    fn holds(&self, part: Part) -> bool {
        self.player.grip.is_some_and(|g| g.part == part)
    }

    fn rail_moved_to(&mut self, part: Part, rail: Rect, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        if !self.holds(part) {
            return;
        }
        if e.pressed_button == Some(MouseButton::Left) {
            if let Some(ms) = self.pull_ribbon(part, rail, e.position) {
                let due = self.player.seek.drag(ms, Instant::now());
                self.send_seek(due, cx);
                cx.notify();
                return;
            }
            self.slide(part, rail, e.position.x.into(), Instant::now(), cx);
        } else {
            // The release went somewhere else.
            self.let_go(Ending::Lost, cx);
        }
    }

    fn rail_let_go_at(&mut self, part: Part, rail: Rect, e: &MouseUpEvent, cx: &mut Context<Self>) {
        if !self.holds(part) {
            return;
        }
        let (x, now) = (f32::from(e.position.x), Instant::now());
        if part == Part::Seek {
            let pulled = self.pull_ribbon(part, rail, e.position);
            let ms = pulled.or_else(|| seek_ms(x, rail.x, rail.w, self.player.duration()));
            let due = ms.and_then(|ms| self.player.seek.release(ms, now));
            self.send_seek(due, cx);
        } else {
            self.slide(part, rail, x, now, cx);
        }
        self.let_go(Ending::Kept, cx);
    }

    fn let_go(&mut self, how: Ending, cx: &mut Context<Self>) {
        let Some(Grip { part, before }) = self.player.grip.take() else { return };
        self.player.ribbon.drop_pull();
        let now = Instant::now();
        // No longer held, the volume is remembered as it is after this.
        if part == Part::Volume && how == Ending::Escaped {
            self.change_volume(|v| *v = before, cx);
        } else if part == Part::Volume {
            self.change_volume(Volume::settle, cx);
        } else if matches!(how, Ending::Escaped | Ending::Lost) {
            let due = self.player.seek.cancel(now);
            self.send_seek(due, cx);
        }
        self.swell(part, 0.0, now);
        // The drawn song always says its times, and its hint would teach what the hand has just done.
        let told = part == Part::Seek && self.experiment(Experiment::Playbar);
        if how == Ending::Kept && !told {
            self.digits_for_a_moment(part, cx);
        } else {
            self.hints.blur(Tip::Deck(part));
        }
        cx.notify();
    }

    /// The window lost the pointer.
    pub(super) fn let_go_deck(&mut self, cx: &mut Context<Self>) {
        self.let_go(Ending::Lost, cx);
    }

    /// Escape while a rail is held: as if it had not been touched.
    pub(super) fn escape_rail(&mut self, cx: &mut Context<Self>) -> bool {
        let held = self.player.held();
        self.let_go(Ending::Escaped, cx);
        held
    }

    fn digits_for_a_moment(&mut self, part: Part, cx: &mut Context<Self>) {
        self.player.digits_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DIGITS_FOR).await;
            let _ = this.update(cx, |this, cx| {
                this.hints.blur(Tip::Deck(part));
                cx.notify();
            });
        }));
    }

    /// The edge of the band rises a little to the pointer, which finds it sooner.
    fn hover_edge(&mut self, over: bool, cx: &mut Context<Self>) {
        let edge = self.is_flat() && !self.experiment(Experiment::Playbar) && self.player.key().is_some();
        if edge && !self.player.held() {
            self.swell(Part::Seek, if over { EDGE_OVER } else { 0.0 }, Instant::now());
            cx.notify();
        }
    }

    fn swell(&mut self, part: Part, to: f32, now: Instant) {
        let from = if self.motion_style() == MotionStyle::Full { self.player.swollen(part, now) } else { to };
        self.player.swell = Some(Swell { part, from, to, since: now });
    }

    // ---------------------------------------------------------------- links

    /// Brings the record of `song` to the front among all of them, and shows
    /// the song in its list. The queue and the place in the song stay.
    pub(super) fn show_song(&mut self, song: &Song, cx: &mut Context<Self>) {
        let Some((id, album)) = song.album_id.and_then(|id| Some((id, self.snap.album_by_id(id)?))) else { return };
        self.cancel_stack(cx);
        self.let_go_ruler(cx);
        let now = Instant::now();
        self.browse.clear_search_order(&self.snap);
        self.browse.set_view(View::Albums { scope: None }, &self.snap);
        self.sync_stack(now);
        if let Some(slot) = self.browse.order(&self.snap).slot(album) {
            self.stack.go_to(slot, self.motion_style(), now);
        }
        let there = self.inlay.turn.live() && self.inlay.turn.shown().is_some_and(|k| k.album == id);
        let glide = there && self.motion_style() == MotionStyle::Full;
        self.player.reveal = self.playing.map(|song| Reveal { album: id, song, glide });
        self.update_room(now, cx);
        cx.notify();
    }

    /// Opens the records of the artist of `song`, at its own.
    fn show_artist(&mut self, song: &Song, cx: &mut Context<Self>) {
        let album = song.album_id.and_then(|id| self.snap.album_by_id(id));
        let Some(artist) = song.artist_id.filter(|id| self.snap.artist_by_id(*id).is_some()) else { return };
        self.cancel_stack(cx);
        self.let_go_ruler(cx);
        self.browse.clear_search_order(&self.snap);
        self.browse.set_view(View::Albums { scope: None }, &self.snap);
        if let Some(slot) = album.and_then(|a| self.browse.order(&self.snap).slot(a)) {
            self.browse.set_front(slot, &self.snap);
        }
        self.browse.open_artist(artist, ARTIST_BACK, &self.snap);
        self.show_order(cx);
    }

    /// The covers go to `album`, whose `song` is to be in sight then.
    pub(super) fn reveal_once_listed(&mut self, album: AlbumId, song: TrackId) {
        self.player.reveal = Some(Reveal { album, song, glide: false });
    }

    /// Once the songs of the album that was called for are listed, scrolls to
    /// the one that is wanted.
    pub(super) fn reveal_wanted(&mut self, now: Instant) {
        let Some(Reveal { album, song, glide }) = self.player.reveal else { return };
        let order = self.browse.order(&self.snap);
        let going = order.album(self.browse.album_target as usize).map(|a| self.snap.albums[a as usize].id);
        if going != Some(album) {
            // The covers were sent somewhere else meanwhile.
            self.player.reveal = None;
        } else if self.inlay.turn.live() && self.inlay.turn.shown().is_some_and(|k| k.album == album) {
            self.player.reveal = None;
            self.inlay.reveal_song(song, glide, now);
        }
    }

    // ---------------------------------------------------------------- words

    /// What the hint of `part` says now.
    pub(super) fn deck_tip(&self, part: Part, now: Instant) -> Option<SharedString> {
        let song = self.player.song.as_ref();
        let (album, artist) = self.links_alive();
        let fault = self.player.fault().map(|message| {
            let words = fault_words(message).0.trim_end_matches('.');
            SharedString::from(format!("{words} ({})", sanitize_caption_line(message)))
        });
        Some(match part {
            Part::Thumb | Part::Artist if fault.is_some() => fault?,
            Part::Title if self.player.labels.as_ref().is_some_and(|(_, l)| l.title.cut) => song?.title.clone(),
            Part::Thumb | Part::Title if album => "Show playing album".into(),
            Part::Thumb | Part::Title => song?.title.clone(),
            Part::Artist if artist => format!("Show albums by {}", song?.artist).into(),
            Part::Artist => song?.artist.clone(),
            Part::Album if album => format!("Show {}", song?.album).into(),
            Part::Album => song?.album.clone(),
            Part::Previous => "Previous song".into(),
            Part::Play if self.sounding => "Pause".into(),
            Part::Play => "Play".into(),
            Part::Next => "Next song".into(),
            Part::Seek => {
                let at = clock(self.player.position(now)?);
                match self.player.duration() {
                    // Nowhere to seek to without an end.
                    0 => at.into(),
                    _ if self.experiment(Experiment::Playbar) => drawn::FINER_HINT.into(),
                    end => format!("Seek · {at} / {}", clock(end)).into(),
                }
            }
            Part::Speaker if self.player.volume.silent() => "Unmute".into(),
            Part::Speaker => "Mute".into(),
            Part::Volume => format!("Volume · {}%", self.player.volume.percent()).into(),
            Part::Queue if self.listening() && !self.immersive() => "Focus queue".into(),
            Part::Queue => "Show queue".into(),
            Part::Expand if self.listening() => "Leave listening mode".into(),
            Part::Expand => "Open listening mode".into(),
        })
    }

    /// Whether the record and the artist of the song in the deck can be shown.
    fn links_alive(&self) -> (bool, bool) {
        let song = self.player.song.as_ref();
        (
            song.and_then(|s| s.album_id).is_some_and(|id| self.snap.album_by_id(id).is_some()),
            song.and_then(|s| s.artist_id).is_some_and(|id| self.snap.artist_by_id(id).is_some()),
        )
    }

    /// Whether `part` cannot have the keyboard in this frame.
    pub(super) fn deck_lost(&self, part: Part) -> bool {
        let (album, artist) = self.links_alive();
        let alive = match part {
            Part::Thumb | Part::Title | Part::Album => album,
            Part::Artist => artist && self.player.fault().is_none(),
            _ => true,
        };
        !alive || self.player.rect(part).is_none()
    }

    /// What the hint of `part` points at. The digits of a rail go with its mark, and the hint of
    /// the drawn song with the pointer that asked for it.
    pub(super) fn deck_tip_rect(&self, part: Part, now: Instant) -> Option<Rect> {
        let r = self.player.rect(part)?;
        let along = match part {
            Part::Seek if self.experiment(Experiment::Playbar) && self.holds(part) => return None,
            // There is no mark to go with.
            Part::Seek if self.player.duration() == 0 => return Some(r),
            Part::Seek => match self.player.ribbon.aim().filter(|_| !self.hints.by_keyboard()) {
                Some(x) => rail_level(x, r.x, r.w)? as f64,
                None => self.player.position(now)? as f64 / self.player.duration() as f64,
            },
            Part::Volume => self.player.volume.level() as f64,
            _ => return Some(r),
        };
        Some(Rect { x: r.x + r.w * along.min(1.0) as f32, w: 0.0, ..r })
    }

    /// Sets the words for this frame, from the last one if nothing changed.
    fn deck_labels(&mut self, f: &Frame, scale: f32, p: &Parts, mark: f32, window: &Window) -> Option<Rc<Labels>> {
        let song = self.player.song.clone()?;
        let key = LabelKey {
            fault: self.player.fault().map(|m| fault_words(m)),
            theme_rev: self.theme_rev,
            scale,
            class: f.class,
            title: p.title.w,
            under: p.subtitle.map(|r| (r.w - mark).max(0.0)),
            song,
        };
        if let Some((k, labels)) = &self.player.labels
            && *k == key
        {
            return Some(labels.clone());
        }
        let set = self.theme.type_scale.set(f.class == SizeClass::Compact);
        let look = |family: &str, style: phlow_theme::TextStyle, tracking| Look {
            family: family.to_owned().into(),
            weight: style.weight as f32,
            size: style.size,
            line: style.line,
            tracking,
        };
        let title = look(&self.theme.fonts.display, set.player_title, SONG_TRACKING);
        let under = look(&self.theme.fonts.body, set.player_subtitle, BODY_TRACKING);
        let title = fit_line(&key.song.title, &title, key.title, window);
        let mut labels = Labels { title, artist: None, dash: None, album: None, fault: None };
        match (key.under, key.fault) {
            (None, _) => {}
            (Some(room), Some((words, word))) => {
                // Half a word says nothing that the sign on the cover does not.
                let whole = [words, word].map(|w| (full_line(w, &under, window), w));
                labels.fault = whole.into_iter().find(|(line, _)| line.width() <= room);
            }
            (Some(room), None) if !key.song.artist.is_empty() => {
                let width = |text: &str| full_line(text, &under, window).width().ceil();
                let dash = full_line(" — ", &under, window);
                let (artist, album) = (&key.song.artist, &key.song.album);
                let share = links(f.class, room, width(artist), dash.width(), width(album), under.size);
                labels.artist = Some(fit_line(artist, &under, share.artist, window));
                if let Some(room) = share.album {
                    labels.album = Some(fit_line(album, &under, room, window));
                    labels.dash = Some(dash);
                }
            }
            (Some(_), None) => {}
        }
        let labels = Rc::new(labels);
        self.player.labels = Some((key, labels.clone()));
        Some(labels)
    }

    // ---------------------------------------------------------------- the record

    /// The cover scaled to `side` device pixels, once a worker has made it.
    fn deck_thumb(&mut self, side: u32, cx: &mut Context<Self>) -> Option<Arc<RenderImage>> {
        let key = self.player.cover().filter(|k| !self.covers.is_missing(*k));
        let wanted = key.map(|k| (k, side));
        let thumb = &mut self.player.thumb;
        if thumb.made.as_ref().map(|(k, _)| k.0) != key
            && let Some((_, old)) = thumb.made.take()
        {
            self.graveyard.push(old);
        }
        let wanted = wanted?;
        if thumb.made.as_ref().is_none_or(|(k, _)| *k != wanted)
            && thumb.making != Some(wanted)
            && let Some(source) = self.covers.source(wanted.0)
        {
            thumb.making = Some(wanted);
            let task = cx.background_executor().spawn(async move {
                let cover = from_render(&source)?;
                Some(to_render(resize(&cover, side, side, FilterType::CatmullRom)))
            });
            cx.spawn(async move |this, cx| {
                let image = task.await;
                let _ = this.update(cx, |this, cx| {
                    if this.player.thumb.making != Some(wanted) {
                        return;
                    }
                    this.player.thumb.making = None;
                    let Some(image) = image else { return };
                    this.first_paints += image.bytes();
                    if let Some((_, old)) = this.player.thumb.made.replace((wanted, image)) {
                        this.graveyard.push(old);
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        self.player.thumb.made.as_ref().map(|(_, image)| image.clone())
    }

    /// Whether the deck shows the cover it is going to show.
    pub(super) fn thumb_settled(&self) -> bool {
        let key = self.player.cover().filter(|k| !self.covers.is_missing(*k));
        let thumb = &self.player.thumb;
        key.is_none() || (thumb.making.is_none() && thumb.made.as_ref().map(|(k, _)| k.0) == key && self.player.ribbon.settled())
    }

    // ---------------------------------------------------------------- drawing

    /// The deck for this frame: its glass, the song, the transport and the
    /// rails. `moving` says that another frame follows anyway.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_player(
        &mut self,
        f: &Frame,
        scale: f32,
        room: &RoomSample,
        held: &[RoomField],
        tokens: &Tokens,
        moving: bool,
        now: Instant,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let bar = self.bar_place(f);
        let p = self.deck_parts(f);
        // Keep the last focus geometry. The wake cover owns the first
        // press and the deck is laid out again as soon as the fade starts.
        if (self.overtones_on() || self.line_by_line_on() || self.scene_on()) && self.immersive.rests()
            && self.listening_awake(now) <= 0.0 && self.player.grip.is_none()
        {
            // Another song may have started. Its cover and its lines are made
            // now, so that they are there when the deck comes back.
            let _ = self.deck_thumb((p.thumb.w * scale).round() as u32, cx);
            match &bar {
                Some(bar) => _ = self.prepare_lines(bar, scale, tokens, now, cx),
                // An edge that nobody asks for is let go of.
                None => _ = self.overlay(&self.deck_spot(f), scale, now, cx),
            }
            // The song goes on, and the needle comes back where it is by then.
            self.player.ribbon.forget_place();
            // Without motion the deck goes in one frame, and a control that
            // goes under the pointer never says that the pointer left it.
            self.hovered = self.hovered.filter(|tip| !matches!(tip, Tip::Deck(_)));
            self.keys.crossing = None;
            self.tick_next(0, false, moving, now, cx);
            return Vec::new();
        }
        let mut out = match &bar {
            Some(bar) => self.ribbon_elements(f, bar, scale, room, held, tokens, now, window, cx),
            None if self.is_flat() => vec![self.deck_band(band(f), tokens)],
            None => vec![self.deck_glass(f, scale, &p, room, held, tokens, now, cx)],
        };

        let under = out.len();

        // Without a speaker in the deck, the artist's line says that it is muted,
        // and without that line the cover does.
        let fault = self.player.fault().map(|message| fault_is_of_the_file(message));
        let muted = p.speaker.is_none() && self.player.volume.silent() && fault.is_none();
        let mark = if muted && p.subtitle.is_some() { MUTED_MARK.0 + MUTED_MARK.1 } else { 0.0 };
        let half = p.thumb.w * 0.5;
        let sign = match fault {
            Some(true) => Some((Glyph::Alert, half)),
            Some(false) => Some((Glyph::NoSound, half)),
            None => (muted && p.subtitle.is_none()).then_some((Glyph::Muted, MUTED_ON_COVER)),
        };
        let labels = self.deck_labels(f, scale, &p, mark, window);
        let mut placed = Placed { sign, ..place_labels(p, labels.as_deref(), mark) };
        if let Some((speaker, rail)) = self.queue_volume(f) {
            // They are at the head of the queue instead.
            placed.parts.speaker = p.speaker.or(speaker);
            placed.parts.volume = p.volume.or(Some(rail));
        }
        self.player.placed = Some(placed);
        if self.player.grip.is_some_and(|g| self.player.rect(g.part).is_none()) {
            // The window has become too narrow for the rail, and with it goes
            // whatever would hear of the release.
            self.let_go(Ending::Passed, cx);
        }
        if let Some(labels) = labels {
            out.extend(self.song_elements(f, scale, &labels, tokens, now, window, cx));
        }

        let playable = self.player.key().is_some();
        if self.one_key() {
            out.extend(self.key_elements(&p, now, window, cx));
        }
        let transport = [
            (Part::Previous, Glyph::Previous, SKIP_ICON, playable),
            (Part::Play, if self.sounding { Glyph::Pause } else { Glyph::Play }, PLAY_ICON, playable),
            (Part::Next, Glyph::Next, SKIP_ICON, playable && self.player.has_next()),
        ];
        for (part, glyph, icon, enabled) in transport {
            if let Some(rect) = self.player.rect(part) {
                let face = (glyph, icon, hsla(tokens.text_primary));
                out.push(self.deck_button(part, rect, face, enabled, tokens, window, cx));
            }
        }
        let seek = self.seek_element(p.seek, scale, tokens, now, window, cx);
        // The ribbon can be taken from under the row of buttons, but not over them.
        out.insert(if bar.is_some() { under } else { out.len() }, seek);
        out.extend(self.render_volume(p.speaker, p.volume, scale, tokens, now, window, cx));
        let expand = if self.listening() { Glyph::Collapse } else { Glyph::Expand };
        for (part, glyph, enabled) in [(Part::Queue, Glyph::Queue, self.can_queue()), (Part::Expand, expand, self.can_listen())] {
            if let Some(rect) = self.player.rect(part) {
                let face = (glyph, ICON_SIZE, hsla(tokens.text_primary));
                out.push(self.deck_button(part, rect, face, enabled, tokens, window, cx));
            }
        }
        match &bar {
            Some(bar) => {
                out.extend(self.ribbon_times(f, bar, tokens, now, window));
                // The whole window moves with it, so it goes on by logical pixels, or
                // by a beat where those pass quickly.
                let rail = rail_px(p.seek, 1.0);
                self.player.beat = beat(self.player.duration(), rail);
                self.tick_next(rail, true, moving, now, cx);
            }
            None => {
                // In flat the song is as wide as the window too.
                self.player.beat = beat(self.player.duration(), rail_px(p.seek, 1.0)).filter(|_| self.is_flat());
                self.tick_next(rail_px(p.seek, scale), false, moving, now, cx);
            }
        }
        out
    }

    /// Starts the timer for the next pixel of the bar, or lets it run.
    fn tick_next(&mut self, rail: u32, digits: bool, moving: bool, now: Instant, cx: &mut Context<Self>) {
        // A running frame of either artwork will advance the playhead. When it
        // has faded the controls out, keep focus and status updates
        // but stop both the timer and the status-driven pixel notifications.
        if self.overtones_animating() || self.line_by_line_animating() || self.scene_animating()
            || ((self.overtones_on() || self.line_by_line_on() || self.scene_on()) && self.listening_awake(now) <= 0.0)
        {
            self.player.painted = None;
            (self.player.ticker, self.player.tick) = (Ticker::default(), None);
            return;
        }
        let digits = digits || self.hints.visible(now) == Some(Tip::Deck(Part::Seek));
        self.player.painted = self.player.reading(rail, digits, now);
        let player = &self.player;
        // While the rail is held, a frame follows anyway or nobody looks, nothing
        // has to wake.
        let still = moving || player.hidden || player.key().is_none_or(|key| player.seeking(key));
        let status = player.status.as_ref().filter(|_| !still);
        let wanted = status.zip(player.painted).and_then(|(s, painted)| {
            let pixel = player.beat.map_or_else(|| next_pixel(s, rail, now), |beat| next_beat(s, beat, now));
            // These go on without a bar, for a song of unknown length.
            let second = digits.then(|| next_second(s, now)).flatten();
            Some((painted, pixel.into_iter().chain(second).map(|(_, at)| at).min()?))
        });
        match self.player.ticker.next(wanted, now) {
            Tick::Keep => {}
            Tick::Arm(at) => self.player.tick = Some(wake_at(at, cx)),
            Tick::Stop => self.player.tick = None,
        }
    }

    /// The window went out of sight, or came back.
    pub(super) fn deck_seen(&mut self, seen: bool, cx: &mut Context<Self>) {
        self.player.hidden = !seen;
        if seen {
            cx.notify();
        } else {
            (self.player.ticker, self.player.tick) = (Ticker::default(), None);
        }
    }

    /// The deck in flat, in the colour of what is heard, from edge to edge.
    pub(super) fn deck_band(&self, at: Rect, tokens: &Tokens) -> AnyElement {
        self::at(div().id("deck"), at).bg(hsla(tokens.surface_base)).into_any_element()
    }

    /// Where the glass of the deck is.
    fn deck_spot(&self, f: &Frame) -> PanelSpot {
        let d = deck(f);
        PanelSpot {
            kind: GlassKind::Player,
            rect: Rect { x: d.left, y: d.top, w: d.width, h: d.height },
            radius: radius(&self.theme, GlassKind::Player, f.class),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn deck_glass(
        &mut self,
        f: &Frame,
        scale: f32,
        p: &Parts,
        room: &RoomSample,
        held: &[RoomField],
        tokens: &Tokens,
        now: Instant,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let spot = self.deck_spot(f);
        let overlay = self.overlay(&spot, scale, now, cx);
        let PanelSpot { rect: panel, radius: r, .. } = spot;
        let band = (panel.y / f.h.max(1.0), (panel.y + panel.h) / f.h.max(1.0));
        let fields = self.behind(room, held, band, tokens);
        let words = [Some(p.title), p.subtitle].map(|r| r.unwrap_or(p.title));
        let buttons = [p.previous.unwrap_or(p.play), p.play, p.next, p.speaker.unwrap_or(p.play), p.queue, p.expand];
        let scrim = player_scrim(&self.theme, panel, &words, &buttons, &fields, band);
        let glass = Panel { kind: GlassKind::Player, radius: r, overlay, scrim };
        glass_panel(&glass, room, &self.theme)
            .id("deck")
            .absolute()
            .left(px(panel.x))
            .top(px(panel.y))
            .w(px(panel.w))
            .h(px(panel.h))
            .into_any_element()
    }

    /// The corners of the small cover: on the band it reaches the edges of the window.
    pub(super) fn thumb_radius(&self, f: &Frame) -> f32 {
        match f.class {
            _ if self.is_flat() => 0.0,
            SizeClass::Compact => THUMB_RADIUS.0,
            SizeClass::Wide => THUMB_RADIUS.1,
        }
    }

    /// The record, the song's name, and its artist and album or what went wrong.
    #[allow(clippy::too_many_arguments)]
    fn song_elements(
        &mut self,
        f: &Frame,
        scale: f32,
        labels: &Labels,
        tokens: &Tokens,
        now: Instant,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some((song, placed)) = self.player.song.clone().zip(self.player.placed.clone()) else { return Vec::new() };
        let image = self.deck_thumb((placed.parts.thumb.w * scale).round() as u32, cx);
        let (album, artist) = self.links_alive();
        let pointed = |part: Part| self.hovered == Some(Tip::Deck(part));
        let (full, quiet) = (hsla(tokens.text_primary), hsla(tokens.text_secondary));
        let mut out = Vec::with_capacity(6);

        let face = Record {
            image,
            tone: song.tone,
            disc: self.player.cover().is_none_or(|k| self.covers.is_missing(k)),
            sign: placed.sign,
            radius: self.thumb_radius(f),
            opacity: if album && pointed(Part::Thumb) { POINTED } else { 1.0 },
        };
        let rect = placed.parts.thumb;
        out.push(
            self.deck_link(Part::Thumb, rect, &song, song.album.clone(), album, tokens, window, cx)
                .opacity(face.opacity * self.bar_cover(now))
                .child(layer(move |w, b| paint_record(w, snapped(b, w), &face)))
                .into_any_element(),
        );

        let mut words = |part: Part, rect: Option<Rect>, line: &Line, text: &SharedString, enabled: bool, color: Hsla| {
            let Some(rect) = rect else { return };
            let d = self.deck_link(part, rect, &song, text.clone(), enabled, tokens, window, cx);
            out.push(d.child(words_layer(line.clone(), color)).into_any_element());
        };
        let title = if album && pointed(Part::Title) { full.opacity(POINTED) } else { full };
        words(Part::Title, placed.title, &labels.title, &song.title, album, title);
        if let Some(line) = &labels.artist {
            let color = if artist && pointed(Part::Artist) { white(1.0) } else { quiet };
            words(Part::Artist, placed.artist, line, &song.artist, artist, color);
        }
        if let Some(line) = &labels.album {
            let color = if album && pointed(Part::Album) { white(1.0) } else { quiet };
            words(Part::Album, placed.album, line, &song.album, album, color);
        }
        if let (Some(dash), Some(artist)) = (&labels.dash, placed.artist) {
            let rect = Rect { x: artist.x + artist.w, w: dash.width(), ..artist };
            out.push(at(div().id("deck-dash"), rect).child(words_layer(dash.clone(), quiet)).into_any_element());
        }
        // A sign on the cover alone still has its words for a screen reader.
        if let Some(text) = self.player.fault() {
            let tip = Tip::Deck(Part::Artist);
            let alert = div().id("deck-fault").role(Role::Alert).aria_label(fault_words(text).0);
            out.push(match (&labels.fault, placed.artist) {
                (Some((line, _)), Some(rect)) => at(alert, rect)
                    .on_hover(cx.listener(move |this, over: &bool, _, cx| this.hover_tip(tip, *over, cx)))
                    .child(words_layer(line.clone(), full))
                    .into_any_element(),
                _ => alert.absolute().size_0().into_any_element(),
            });
        }
        let muted = || div().id("deck-muted").role(Role::Status).aria_label("Muted");
        if let Some(rect) = placed.mark {
            out.push(at(muted(), rect).child(icon(Glyph::Muted, rect.w, quiet)).into_any_element());
        } else if placed.sign.is_some_and(|(glyph, _)| glyph == Glyph::Muted) {
            out.push(muted().absolute().size_0().into_any_element());
        }
        out
    }

    /// A name or the record: a press shows what it stands for.
    #[allow(clippy::too_many_arguments)]
    fn deck_link(
        &self,
        part: Part,
        rect: Rect,
        song: &Song,
        label: SharedString,
        enabled: bool,
        tokens: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<gpui::Div> {
        let tip = Tip::Deck(part);
        let handle = self.handle(tip);
        let mut d = at(div().id(part.id()), rect)
            .accessibility_id(part.id())
            .aria_label(label)
            .on_hover(cx.listener(move |this, over: &bool, _, cx| this.hover_tip(tip, *over, cx)));
        if !enabled {
            // Something that plays and is no longer in the library.
            return d.role(Role::Label);
        }
        let (pressed, pressed_key) = (song.clone(), song.clone());
        d = d
            .role(Role::Button)
            .aria_description(self.tip_text(tip).unwrap_or_default())
            .track_focus(&handle)
            .cursor(CursorStyle::PointingHand)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    this.hints.pointer_down();
                    this.player.pressed = Some(pressed.clone());
                    this.keep_keyboard(window, cx);
                }),
            )
            .on_key_down(cx.listener(move |this, e: &KeyDownEvent, _, _| {
                // GPUI clicks when the key comes up. Repeats are still this press.
                if !e.is_held && matches!(e.keystroke.key.as_str(), "enter" | "space") {
                    this.player.pressed = Some(pressed_key.clone());
                }
            }))
            .on_click(cx.listener(move |this, _, window, cx| {
                // A finger presses like the mouse does.
                let song = this.player.pressed.take();
                let (before, listening) = (this.browse.view().clone(), this.listening());
                // It leads to a record.
                this.close_settings(window, cx);
                match song {
                    Some(song) if part == Part::Artist => this.show_artist(&song, cx),
                    Some(song) if this.trips(part) && this.trip_from_deck(&song, window, cx) => return,
                    Some(song) => this.show_song(&song, cx),
                    None => {}
                }
                if listening && !this.listening() {
                    this.arrived(&before, window, cx);
                }
            }));
        if handle.is_focused(window) && self.by_keyboard(window) {
            let ring = hsla(tokens.focus_ring);
            // Outside a cover that reaches the edge of the window there is no room.
            d = d.children(match part {
                Part::Thumb if self.is_flat() && !self.experiment(Experiment::Playbar) => inner_rings(0.0, ring),
                Part::Thumb => focus_rings(THUMB_RADIUS.1, ring),
                _ => focus_rings(4.0, ring),
            });
        }
        d
    }

    /// One 44 px button of the deck.
    #[allow(clippy::too_many_arguments)]
    fn deck_button(
        &self,
        part: Part,
        rect: Rect,
        (glyph, size, color): (Glyph, f32, Hsla),
        enabled: bool,
        tokens: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tip = Tip::Deck(part);
        let handle = self.deck_stop(part);
        // Play is the one thing on the band that is not only a sign.
        let keyed = self.one_key();
        let block = !keyed && self.is_flat() && part == Part::Play && enabled;
        let color = if block { hsla(tokens.surface_base) } else { color };
        let corner = if keyed { flat::corner(super::controls::RADIUS) } else if self.is_flat() { FLAT_RADIUS } else { FACE_RADIUS };
        let mut b = at(div().id(part.id()), rect)
            .rounded(px(corner))
            .flex()
            .items_center()
            .justify_center()
            .track_focus(&handle)
            .role(Role::Button)
            .accessibility_id(part.id())
            .aria_label(self.tip_text(tip).unwrap_or_default())
            .on_hover(cx.listener(move |this, over: &bool, _, cx| this.hover_tip(tip, *over, cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.hints.pointer_down();
                    this.keep_keyboard(window, cx);
                }),
            )
            .child(if keyed {
                self.key_glyph(part, glyph, enabled, tokens)
            } else {
                icon(glyph, size, if enabled { color } else { color.opacity(DISABLED) }).into_any_element()
            });
        if let Some((_, keys)) = part.key() {
            b = b.aria_keyshortcuts(keys);
        }
        if enabled {
            b = if keyed {
                b.active(|s| s.bg(hex(0x040712, 0.14)))
            } else if block {
                // It gives way all around under a press.
                b.bg(white(1.0)).hover(|s| s.bg(white(0.88))).active(move |s| s.bg(white(1.0)).border_2().border_color(color))
            } else {
                b.hover(|s| s.bg(white(HOVER_FILL))).active(|s| s.bg(white(PRESSED)))
            };
            b = b.on_click(cx.listener(
                move |this, _, window, cx| {
                    let action = match part {
                        Part::Previous => Action::PreviousSong,
                        Part::Next => Action::NextSong,
                        Part::Speaker => Action::ToggleMute,
                        Part::Queue => this.browse.toggle_queue(),
                        Part::Expand => this.browse.toggle_listening(),
                        _ => Action::TogglePlay,
                    };
                    this.act(action, window, cx);
                },
            ));
        } else {
            b = b.aria_description(match part {
                Part::Queue => "Nothing is queued",
                Part::Next if self.player.key().is_some() => "This is the last song",
                _ => "Nothing is playing",
            });
        }
        if handle.is_focused(window) && self.by_keyboard(window) {
            b = b.children(focus_rings(corner, hsla(tokens.focus_ring)));
        }
        b.into_any_element()
    }

    /// The speaker button and the volume rail, wherever they are wanted: in the
    /// deck, or with a longer rail where the deck has no room for one.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_volume(
        &self,
        speaker: Option<Rect>,
        rail: Option<Rect>,
        scale: f32,
        tokens: &Tokens,
        now: Instant,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let v = self.player.volume;
        let mut out = Vec::with_capacity(2);
        if let Some(rect) = speaker {
            let glyph = if v.silent() { Glyph::Muted } else { Glyph::Speaker };
            let face = (glyph, ICON_SIZE, hsla(tokens.text_primary));
            out.push(self.deck_button(Part::Speaker, rect, face, true, tokens, window, cx));
        }
        if let Some(rect) = rail {
            let fill = (v.level() * rail_px(rect, scale) as f32).round() as u64;
            let d = self
                .rail_element(Part::Volume, rect, Some(fill), tokens, now, window, cx)
                .aria_label("Volume")
                .aria_min_numeric_value(0.0)
                .aria_max_numeric_value(100.0)
                .aria_numeric_value_step(1.0)
                .aria_numeric_value(v.percent() as f64)
                .aria_value(SharedString::from(format!("{}%", v.percent())));
            let d = if self.experiment(Experiment::Playbar) { self.volume_wheel(d, cx) } else { d };
            out.push(d.into_any_element());
        }
        out
    }

    fn seek_element(
        &self,
        rect: Rect,
        scale: f32,
        tokens: &Tokens,
        now: Instant,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (at, duration) = (self.player.position(now), self.player.duration());
        let fill = at.filter(|_| duration > 0).map(|ms| filled(ms, duration, rail_px(rect, scale)));
        let mut d = self.rail_element(Part::Seek, rect, fill, tokens, now, window, cx).aria_label("Place in the song");
        if self.experiment(Experiment::Playbar) {
            d = self.ribbon_hand(d, duration > 0, cx);
        }
        let Some(ms) = at else { return d.aria_description("Nothing is playing").into_any_element() };
        if duration == 0 {
            return d.aria_value(SharedString::from(format!("{}, length unknown", clock(ms)))).into_any_element();
        }
        d.aria_min_numeric_value(0.0)
            .aria_max_numeric_value(duration as f64 / 1000.0)
            .aria_numeric_value_step(STEP_MS as f64 / 1000.0)
            .aria_numeric_value((ms / 1000) as f64)
            .aria_value(SharedString::from(format!("{} of {}", clock(ms), clock(duration))))
            .into_any_element()
    }

    /// Focus of something in the deck. Where the volume stands at the head of the
    /// queue, Tab comes to it there: right before the queue.
    fn deck_stop(&self, part: Part) -> FocusHandle {
        let handle = self.handle(Tip::Deck(part));
        let after_seek = match part {
            Part::Speaker => 1,
            Part::Volume => 2,
            _ => return handle,
        };
        // Every copy of a handle shares its place, so it is said each time.
        let (w, h) = self.last_size;
        handle.tab_index(match self.queue_volume(&self.frame_now(w, h)) {
            Some(_) => self.queue.focus.tab_index,
            None => self.handle(Tip::Deck(Part::Seek)).tab_index + after_seek,
        })
    }

    /// A rail in its 24 px target. `fill` is the part left of its mark.
    #[allow(clippy::too_many_arguments)]
    fn rail_element(
        &self,
        part: Part,
        rect: Rect,
        fill: Option<u64>,
        tokens: &Tokens,
        now: Instant,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<gpui::Div> {
        let tip = Tip::Deck(part);
        let handle = self.deck_stop(part);
        let face = RailFace {
            fill,
            swell: self.player.swollen(part, now),
            rest: hsla(tokens.playback_track),
            done: hsla(tokens.playback_fill),
            ring: (handle.is_focused(window) && self.by_keyboard(window)).then(|| hsla(tokens.focus_ring)),
        };
        let drawn = self.experiment(Experiment::Playbar);
        let edge = (self.is_flat() && part == Part::Seek).then(|| hsla(tokens.surface_base));
        let view = cx.entity();
        let step = |key: Key| {
            let view = view.clone();
            move |_: Option<&_>, _: &mut Window, cx: &mut App| {
                view.update(cx, |this, cx| {
                    this.rail_key(part, key, cx);
                });
            }
        };
        let (down, up) = (step(Key::Left), step(Key::Right));
        at(div().id(part.id()), rect)
            .track_focus(&handle)
            .role(Role::Slider)
            .accessibility_id(part.id())
            .aria_keyshortcuts(part.key().map_or("", |(_, keys)| keys))
            .on_a11y_action(AccessibleAction::Decrement, down)
            .on_a11y_action(AccessibleAction::Increment, up)
            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                this.hover_tip(tip, *over, cx);
                if part == Part::Seek {
                    this.hover_edge(*over, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    this.press_rail(part, rect, e.position.x.into(), window, cx);
                    this.take_ribbon(part, e.position, cx);
                }),
            )
            .child(
                canvas(
                    |_, _, _| {},
                    move |b, _, window, _| {
                        match (drawn, part) {
                            (false, _) => match edge {
                                Some(ground) => paint_edge(window, b, face, ground),
                                None => paint_rail(window, b, face),
                            },
                            (true, Part::Seek) => drawn::paint_ring(window, b, face),
                            (true, _) => drawn::paint_wedge(window, b, face),
                        }
                        // As for the covers: moves and releases count wherever
                        // the pointer is, and only while it holds this rail.
                        let moved = view.clone();
                        window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                            if phase == gpui::DispatchPhase::Capture {
                                moved.update(cx, |this, cx| this.rail_moved_to(part, rect, e, cx));
                            }
                        });
                        let released = view.clone();
                        window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                            if phase == gpui::DispatchPhase::Capture && e.button == MouseButton::Left {
                                released.update(cx, |this, cx| this.rail_let_go_at(part, rect, e, cx));
                            }
                        });
                    },
                )
                .absolute()
                .size_full(),
            )
    }
}

/// Gives each of the words the room it takes, `mark` after the start of the
/// second line.
fn place_labels(parts: Parts, labels: Option<&Labels>, mark: f32) -> Placed {
    let mut placed = Placed { parts, title: None, mark: None, artist: None, album: None, sign: None };
    let Some(labels) = labels else { return placed };
    let wide = |line: &Line, r: Rect| Rect { w: line.width().ceil().min(r.w), ..r };
    placed.title = Some(wide(&labels.title, parts.title));
    let Some(under) = parts.subtitle else { return placed };
    let (size, _) = MUTED_MARK;
    placed.mark = (mark > 0.0).then(|| Rect { y: under.y + (under.h - size) / 2.0, w: size, h: size, ..under });
    let under = Rect { x: under.x + mark, w: (under.w - mark).max(0.0), ..under };
    let fault = labels.fault.as_ref().map(|(line, _)| line);
    placed.artist = labels.artist.as_ref().or(fault).map(|line| wide(line, under));
    placed.album = labels.album.as_ref().zip(labels.dash.as_ref()).zip(placed.artist).map(|((line, dash), artist)| {
        let x = artist.x + artist.w + dash.width();
        wide(line, Rect { x, w: (under.x + under.w - x).max(0.0), ..under })
    });
    placed
}

/// A line of words filling its place.
fn words_layer(line: Line, color: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |b, _, window, cx| {
            let origin = window.pixel_snap_point(b.origin);
            line.paint(origin, color, window, cx);
        },
    )
    .absolute()
    .size_full()
}
