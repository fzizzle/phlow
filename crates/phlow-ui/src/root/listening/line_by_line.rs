//! Line by Line: the song raises itself out of its own cover. The cover is drawn
//! as lines, all of it from the first second on, and each line is a stretch of
//! the recording that starts on a beat. So the drums stand under each other and
//! make ridges down the whole sleeve. Progress is movement: the lines around the
//! music stand higher, and every drum lifts its ridge.
//!
//! While the music rests, the ridges on the cover go over into the cover itself with
//! every line lying flat on it, and only those beside it stay.
//!
//! It is touched as Overtones is: a click pauses, and a drag takes the wave along
//! to another moment. Only letting go there sends anything to the engine. A point
//! of light on the crest says where the music is.
//!
//! A worker paints a [`Sheet`] once. The window uploads each piece on first
//! use and only places it thereafter. There are no frames while nothing moves.

use std::panic::AssertUnwindSafe;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};

use futures::FutureExt;
use gpui::{
    AnyElement, AnyWindowHandle, Bounds, ClickEvent, ContentMask, Context, Corners, CursorStyle, DispatchPhase, Hsla, InteractiveElement, IntoElement,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, ParentElement, PathBuilder, Pixels, Point, RenderImage, Role, SharedString,
    StatefulInteractiveElement, Styled, Task, Window, div, fill, linear_color_stop, linear_gradient, point, px, size,
};
use phlow_audio::QueueKey;
use phlow_library::{CoverKey, TrackId};
use phlow_theme::{Rgba, Tokens};

use super::paint_sprite;
use crate::cost;
use crate::flat;
use crate::glass::{hsla, layer};
use crate::ground;
use crate::layout::Frame;
use crate::root::inlay::layer_with_app;
use crate::root::player::{Measurement, Transport};
use crate::root::{PhlowRoot, shadow, wake_at};
use crate::songs::format_duration as clock;
use crate::text::{BODY_TRACKING, Line, Look, NAME_TRACKING, fit_figures, fit_line, full_line};

mod pulse;
mod sheet;
mod work;

use pulse::{Ear, Song, even};
use sheet::{Cover, Ground, PIECES, Plan, Ridge, Sheet, bare, blank, paint, step};
use work::{Off, Studio};

/// Listening to a file: so long at a time, with a rest in between. The song after
/// this one has more time.
const WORK: Duration = Duration::from_millis(8);
const REST: (Duration, Duration) = (Duration::from_millis(5), Duration::from_millis(24));
/// Songs that are remembered.
const SONGS: usize = 6;
/// What decides over the picture has to stay the same for so long.
const SETTLED: Duration = Duration::from_millis(60);
/// A new sheet comes line by line, from the music outwards: so long until the
/// furthest line begins, and so long for each. In seconds.
const SPREAD: f32 = 0.42;
const FADE: f32 = 0.30;
/// How much sooner it is done when another one waits behind it.
const HURRY: f32 = 3.0;
/// The steps that the light of a coming sheet is drawn in, at most.
const STEPS: usize = 40;
/// So long without a frame, and nobody looks: a change of sheets ends without them.
const UNSEEN: Duration = Duration::from_secs(1);
/// Pictures of a sheet that is gone that are let go of in a frame. All at once would take
/// longer than the frame has.
const GIVEN: usize = 8;
/// Between two frames while music plays, before that is made whole refreshes of the
/// display: every second one of a fast display, and fewer where nothing has been
/// heard for a while or the machine is slow.
const PACE: Duration = Duration::from_micros(13_300);
const QUIET: Duration = Duration::from_millis(25);
const SLOW: Duration = Duration::from_millis(30);
/// Seconds without a sound before the frames become fewer.
const CALM: f32 = 1.0;
/// A frame that was to come after `SLOW` and came so soon was in time, on any display.
const TIMELY: f32 = 0.042;
/// Seconds that a slow machine has to be in time for before it gets everything
/// again. If that was too much for it, twice as long the next time, up to the last.
const AGAIN: (f32, f32) = (10.0, 320.0);
/// Seconds without trouble after which it is not a slow machine at all.
const WELL: f32 = 60.0;
/// How far the lines have come up while the music rests or their song is over. With the
/// music it is 1. Up to here come those beside the cover, and from here on those on it.
const LOW: f32 = 0.5;
/// How fast the wave goes to another place, and how fast it comes to the hand.
const TRAVEL: f32 = 12.0;
const CATCH: f32 = 22.0;
/// How much higher it is in the hand.
const HELD: f32 = 0.25;
/// The pointer moves so far before a press is a drag.
const DRAG: f32 = 5.0;
/// The pointer may leave the picture so far and still hold a place in it.
const OFF: f32 = 28.0;
/// A pointer slower than this, in pixels in a second, for so long is looking at
/// something. A faster one is only on its way across.
const CROSSING: f32 = 1100.0;
const LINGER: Duration = Duration::from_millis(90);
/// Seconds that a line stays warm behind the music, and that the light takes to go at
/// the end of a line and to come at the start of the next, and the most that each may
/// be of a line.
const WARM: (f32, f32) = (0.6, 0.35);
const ENDS: (f32, f32) = (0.2, 0.08);
/// The ridges near the music that light up with it, the least light that is seen, and that
/// of a wave in the hand.
const LIT: f32 = 9.0;
const DIM: f32 = 0.05;
const GRASP: f32 = 0.5;
/// How fast the wave and the warm line behind the music give way to a long way, and come back.
const GIVE: f32 = 22.0;
/// How far the time is over the pointer, and at least over the point of light.
const LABEL: (f32, f32) = (30.0, 22.0);

// ------------------------------------------------------------------ how calm
// What moves by itself, and how fast and how far. All of it is here.

/// Seconds that the point of light takes to cross a line of a song of usual length.
const LINE: f32 = 7.5;
/// The fewest lines of a song with room for them: with fewer the cover falls apart. So
/// a short song has shorter lines than `LINE`.
const FEWEST: usize = 40;
/// A ridge and the light on it swell for a drum: from so many seconds before it, for
/// so long, and then down again at this rate, which takes about 2.5 s.
const AHEAD: f32 = 0.4;
const SWELL: f32 = 0.8;
const FADES: f32 = 1.2;
/// How loud it is at the point of light, which lifts the ridges near it: how fast it
/// follows upwards, in about 0.8 s, and downwards, in about 2.5 s.
const LOUD: (f32, f32) = (2.9, 0.92);
/// How much a drum lifts its ridge, and how much louder music lifts those near it.
const DRUM: f32 = 0.25;
const LOUDER: f32 = 0.07;
/// How bright a drum lights the ridges near the music, and how warm its own line is behind it.
const STRUCK: f32 = 0.31;
const TRAIL: f32 = 0.25;
/// How fast the point of light takes to what is under it, a ring on a bright cover.
const HALO: f32 = 3.0;
/// How the lines stand up, how they lie down, and how they do when their song is over:
/// the pull of each line's spring, and what holds it back. None goes past where it goes.
const RISE: (f32, f32) = (65.0, 16.2);
const SINK: (f32, f32) = (15.0, 7.75);
const LEAVE: (f32, f32) = (47.5, 13.8);
/// Seconds later for each line further from the music, up and down.
const UP: f32 = 0.01;
const DOWN: f32 = 0.005;

// -------------------------------------------------------------------- the lines

/// How high each line stands, against what the song says. Each rides a spring of
/// its own, and a change travels from line to line.
struct Lines {
    at: Vec<f32>,
    speed: Vec<f32>,
    to: Vec<f32>,
    /// Where each goes next, and in how many seconds. Until then it does what it did.
    next: Vec<f32>,
    wait: Vec<f32>,
    pull: (f32, f32),
    busy: bool,
}

impl Lines {
    fn new(n: usize, at: f32) -> Self {
        let all = |v: f32| vec![v; n];
        Self { at: all(at), speed: all(0.0), to: all(at), next: all(at), wait: all(0.0), pull: RISE, busy: false }
    }

    /// Sends every line to `to`, each after its `wait`.
    fn go(&mut self, to: f32, wait: impl Fn(usize) -> f32, pull: (f32, f32)) {
        self.pull = pull;
        self.next.fill(to);
        self.wait.iter_mut().enumerate().for_each(|(i, w)| *w = wait(i));
        self.busy = true;
    }

    fn arrive(&mut self) {
        self.at.clone_from(&self.next);
        self.to.clone_from(&self.next);
        self.speed.fill(0.0);
        self.wait.fill(0.0);
        self.busy = false;
    }

    fn step(&mut self, dt: f32) {
        if !std::mem::take(&mut self.busy) {
            return;
        }
        let (pull, hold) = self.pull;
        for i in 0..self.at.len() {
            self.wait[i] -= dt;
            if self.wait[i] <= 0.0 {
                self.to[i] = self.next[i];
            } else {
                self.busy = true;
            }
            for _ in 0..2 {
                self.speed[i] += ((self.to[i] - self.at[i]) * pull - self.speed[i] * hold) * dt / 2.0;
                self.at[i] += self.speed[i] * dt / 2.0;
            }
            if (self.to[i] - self.at[i]).abs() > 0.0015 || self.speed[i].abs() > 0.01 {
                self.busy = true;
            } else {
                (self.at[i], self.speed[i]) = (self.to[i], 0.0);
            }
        }
    }
}

/// How far something still is from where it belongs. What belongs to the music or to
/// the hand is followed exactly, and only a jump is made up for in time, which hardly
/// takes longer for a far one.
#[derive(Clone, Copy, Debug, Default)]
struct Glide {
    off: f32,
    speed: f32,
}

impl Glide {
    /// Comes closer for `dt` seconds, at `rate`, until what is left is less than
    /// `least`. Returns whether it is still on its way.
    fn step(&mut self, dt: f32, rate: f32, least: f32) -> bool {
        // A critically damped spring, exactly: no frame is too long for it.
        let push = self.speed + rate * self.off;
        let left = (-rate * dt).exp();
        self.off = (self.off + push * dt) * left;
        self.speed = (self.speed - rate * push * dt) * left;
        if self.off.abs() < least && self.speed.abs() < least * rate {
            *self = Self::default();
        }
        self.off != 0.0 || self.speed != 0.0
    }

    /// How much of the wave is there on this way, and of the warm line behind the music.
    /// A wave that travels far lies low until it is there.
    fn shares(self) -> (f32, f32) {
        (1.0 - step(4.0, 90.0, self.speed.abs()), if self.off == 0.0 { 1.0 } else { 0.0 })
    }
}

/// A part of something, which is all of it unless some has been taken away.
#[derive(Clone, Copy, Debug)]
struct Share(f32);

impl Default for Share {
    fn default() -> Self {
        Self(1.0)
    }
}

// -------------------------------------------------------------------- state

/// How much of a cover is bare, and the colour in it.
type Face = (f32, Option<ground::Spot>);

/// What a sheet was painted for.
#[derive(Clone, Debug, PartialEq)]
struct For {
    track: TrackId,
    cover: Option<CoverKey>,
    /// Pixels of the cover: a larger one may come.
    source: i32,
    /// Whether the song was listened to by then.
    heard: bool,
    plan: Plan,
    ground: Ground,
}

impl For {
    /// Whether the same song is drawn on the same cover in the same way, only
    /// elsewhere, sharper or on another ground.
    fn same(&self, other: &Self) -> bool {
        let all = |f: &Self| (f.track, f.cover, f.heard);
        all(self) == all(other)
    }
}

/// A sheet on its way. Without this nobody waits for it, and the worker stops: a
/// task that has begun does not end by itself when it is dropped.
struct Painting {
    made: For,
    off: Arc<Off>,
    _task: Task<()>,
}

impl Drop for Painting {
    fn drop(&mut self) {
        self.off.store(true, Relaxed);
    }
}

/// Whether the machine keeps up with the music.
#[derive(Debug)]
struct Load {
    /// It gets fewer frames, and no light on the ridges.
    slow: bool,
    /// Frames that came late.
    late: u32,
    /// Seconds that all has been well for, and how many a slow machine needs.
    well: f32,
    needs: f32,
}

impl Default for Load {
    fn default() -> Self {
        Self { slow: false, late: 0, well: 0.0, needs: AGAIN.0 }
    }
}

impl Load {
    /// A frame came `passed` seconds after the last, which had asked for it after
    /// `asked`. `loud` is whether anything was to be seen in it.
    fn frame(&mut self, passed: f32, asked: Option<Duration>, loud: bool) {
        if self.slow {
            // Only a frame that was timed for a slow machine says how it does as one.
            if asked != Some(SLOW) {
                return;
            }
            self.well = if passed <= TIMELY { self.well + passed } else { (self.well - 1.0).max(0.0) };
            if self.well >= self.needs {
                *self = Self { needs: (self.needs * 2.0).min(AGAIN.1), ..Self::default() };
            }
            return;
        }
        self.late = match passed {
            p if p > 0.1 => self.late + 8,
            p if p > 0.045 && loud => self.late + 3,
            p if p > 0.029 && loud => self.late + 1,
            _ => self.late.saturating_sub(1),
        };
        self.well = if self.late == 0 { self.well + passed } else { 0.0 };
        if self.well >= WELL {
            self.needs = AGAIN.0;
        }
        if self.late >= 60 {
            (self.slow, self.late, self.well) = (true, 0, 0.0);
        }
    }
}

/// A sheet in the window.
struct Shown {
    made: For,
    sheet: Rc<Sheet>,
    lines: Lines,
    /// How high its lines are to stand.
    level: f32,
    /// Where its song is, in lines.
    here: f32,
    /// Where the wave is: there, or on its way, or at the pointer that holds it.
    around: f32,
    /// The place that the drums are taken from, and how much they move. After a jump
    /// they fade where they were, and come back where the music is.
    drums: f32,
    energy: f32,
}

/// A new sheet on its way into the window, from a line outwards.
#[derive(Clone, Copy, Debug)]
struct Turn {
    from: f32,
    /// Seconds of it that are over, and how fast they go.
    gone: f32,
    rate: f32,
}

impl Turn {
    /// When `line` of `lines` begins to come, in seconds.
    fn begins(&self, line: f32, lines: usize) -> f32 {
        let furthest = self.from.max(lines as f32 - self.from).max(1.0);
        SPREAD * ((line - self.from).abs() / furthest).min(1.0)
    }

    /// How much of `line` is there.
    fn seen(&self, line: f32, lines: usize) -> f32 {
        step(0.0, FADE, self.gone - self.begins(line, lines))
    }
}

/// The pointer is down on the picture, or holds a place of the song.
#[derive(Clone, Copy, Debug)]
struct Grip {
    key: QueueKey,
    /// Where it went down.
    at: (f32, f32),
    /// Whether it is a drag. It stays one when it comes back.
    moved: bool,
    active: bool,
    window: (f32, f32),
}

/// The point of light where the music is, in device pixels.
#[derive(Clone, Copy, Debug, Default)]
struct Mark {
    at: (f32, f32),
    /// The line it is on.
    line: f32,
    /// After a jump it glides across the cover.
    off: (Glide, Glide),
    seen: f32,
    /// How bright what is around it is, from 0 to 1. On white it is seen by its shade.
    bright: f32,
}

/// Everything that decides how the name is set.
#[derive(Clone, Debug, PartialEq)]
struct Named {
    title: SharedString,
    artist: SharedString,
    theme_rev: u64,
    scale: f32,
    size: (f32, f32),
}

/// The song and whose it is, large.
struct Name {
    lines: Vec<Line>,
    artist: Line,
}

#[derive(Default)]
pub(in crate::root) struct LineByLine {
    /// None for a file that cannot be listened to.
    songs: Vec<(TrackId, Option<Arc<Song>>)>,
    hearing: Option<(TrackId, Task<()>)>,
    /// The song whose loudness was tried instead.
    guessed: Option<TrackId>,
    /// The cover last looked at, how much of it is bare, and the colour in it.
    face: Option<(CoverKey, i32, Face)>,

    wanted: Option<(For, Instant)>,
    /// Where all sheets are painted, once there was one.
    studio: Option<Studio>,
    painting: Option<Painting>,
    shown: Option<Shown>,
    before: Option<Shown>,
    turn: Option<Turn>,
    /// Ends that change if no frame does.
    watch: Option<Task<()>>,
    /// The next sheet, until the one before it has come.
    coming: Option<(For, Sheet)>,
    /// What is left of the last sheet that went.
    gone: Vec<Arc<RenderImage>>,
    /// The view was left, and its sheets go with the next frame.
    left: bool,

    last: Option<Instant>,
    /// Seconds that this frame is long.
    dt: f32,
    /// Whether anything moved in the last frame.
    moving: bool,
    /// What the wave is still away from its place, and whether that has just changed.
    travel: Glide,
    jumped: bool,
    /// How much of the wave is there, and of the warm line behind the music. Both follow
    /// what its way says, or taking hold of the picture would be a blink.
    wave: Share,
    warm: Share,
    holding: bool,
    /// How much of the picture has given way to the wave in the hand.
    grasp: f32,
    /// How loud it is now, and for how many seconds nothing has been heard.
    loud: f32,
    calm: f32,
    mark: Mark,

    aim: Option<(f32, f32)>,
    /// Since when the pointer is slow enough to look, and when it last moved.
    slow_since: Option<Instant>,
    aimed: Option<Instant>,
    lens: f32,
    /// Where the last label was, while it goes.
    label: Option<(f32, f32, u64)>,
    /// How far it makes way for the point of light, while that is under the pointer.
    way: f32,
    grip: Option<Grip>,

    name: Option<(Named, Rc<Name>, Instant)>,
    timer: Option<Task<()>>,
    /// How long after the last frame the next was to come, if the music asked for it.
    asked: Option<Duration>,
    /// When the frame that is waited for is due. A newer one takes its place.
    due: Option<Instant>,
    load: Load,
}

struct Analysis {
    song: Option<Arc<Song>>,
    measurement: Option<Measurement>,
}

impl LineByLine {
    /// On a cache miss the beat analysis will also supply the playbar.
    /// A failed analysis is cached as None, allowing the simpler meter to try.
    pub(in crate::root) fn will_measure(&self, track: TrackId) -> bool {
        self.song(track).is_none()
    }

    fn song(&self, track: TrackId) -> Option<&Option<Arc<Song>>> {
        self.songs.iter().find(|(t, _)| *t == track).map(|(_, song)| song)
    }

    /// Forgets the one that was heard longest ago, but never the one that is `playing`.
    fn remember(&mut self, track: TrackId, song: Option<Arc<Song>>, playing: Option<TrackId>) {
        self.songs.retain(|(t, _)| *t != track);
        if self.songs.len() >= SONGS
            && let Some(oldest) = self.songs.iter().position(|(t, _)| Some(*t) != playing)
        {
            self.songs.remove(oldest);
        }
        self.songs.push((track, song));
    }

    /// What is around the sheet: its own ground, or `own` before there is one. That of
    /// the sheet before fades to it with the last line of the new one.
    fn ground(&self, own: [f32; 3]) -> [f32; 3] {
        let Some(shown) = &self.shown else { return own };
        let to = shown.made.ground.color;
        let Some((before, turn)) = self.before.as_ref().zip(self.turn) else { return to };
        let (from, n) = (before.made.ground.color, shown.lines.at.len());
        let t = turn.seen(n as f32, n);
        std::array::from_fn(|k| from[k] + (to[k] - from[k]) * t)
    }

    /// The pointer, while it holds the wave.
    fn hand(&self) -> Option<(f32, f32)> {
        self.aim.filter(|_| self.grip.is_some_and(|g| g.moved))
    }

    /// How high every line of the sheet in the window stands now, and what moves it.
    fn stance(&self) -> Option<(Vec<f32>, Beat)> {
        let s = self.shown.as_ref()?;
        let n = s.lines.at.len();
        let of = |(i, at): (usize, &f32)| {
            let line = i as f32 + 0.5;
            // The wave in the hand is all that stands on the cover.
            let held = LOW + (1.0 - LOW) * swell(line - s.around);
            (at + (held - at) * self.grasp) * self.turn.map_or(1.0, |t| t.seen(line, n))
        };
        let lines = s.lines.at.iter().enumerate().map(of).collect();
        let wave = self.wave.0;
        let light = !self.load.slow;
        Some((lines, Beat { here: s.drums, around: s.around, wave, held: self.grasp, energy: s.energy, loud: self.loud, light }))
    }

    /// How many refreshes of a display make a frame that is to come after about `target`.
    fn ticks(target: Duration, tick: Duration) -> u32 {
        (target.as_secs_f64() / tick.as_secs_f64()).round().max(1.0) as u32
    }

    /// When the frame after this one is due, `ticks` refreshes on. Counted from when this
    /// one was due and not from when it came: a timer is always a little late, and that
    /// would add up until a frame is shown for a refresh longer than the others.
    fn next_due(due: Option<Instant>, now: Instant, ticks: u32, tick: Duration) -> Instant {
        due.filter(|due| now >= *due && now - *due < tick / 2).unwrap_or(now) + tick * ticks
    }
}

// -------------------------------------------------------------------- placing

/// One picture of a sheet, somewhere in the window, in device pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Stroke {
    line: usize,
    face: usize,
    /// Where its picture goes, left, top, right and bottom, and what of it shows.
    place: [f32; 4],
    shows: [f32; 4],
}

/// What moves the lines in a frame.
#[derive(Clone, Copy, Debug, Default)]
struct Beat {
    /// Where the music is, in lines.
    here: f32,
    /// And where the ridges are high, which can still be on its way there.
    around: f32,
    /// How much of that is there, and how much of it the hand has.
    wave: f32,
    held: f32,
    energy: f32,
    loud: f32,
    /// Whether ridges light up.
    light: bool,
}

/// How far a ridge has swollen, `seconds` after it began to.
fn swollen(seconds: f32) -> f32 {
    step(0.0, SWELL, seconds) * (-FADES * (seconds - SWELL).max(0.0)).exp()
}

/// How far the drum at `peak` along a line has swollen, for a song that is at
/// `here` with `pace` seconds to a line.
fn struck(here: f32, peak: f32, pace: f32) -> f32 {
    let gone = (here - peak + AHEAD / pace).rem_euclid(1.0);
    // Down before it begins again.
    swollen(gone * pace) * (1.0 - step(0.7, 1.0, gone))
}

/// `loud` on its way to `to`, for `dt` seconds.
fn louder(loud: f32, to: f32, dt: f32) -> f32 {
    let rate = if to > loud { LOUD.0 } else { LOUD.1 };
    let next = loud + (to - loud) * (1.0 - (-rate * dt).exp());
    if (next - to).abs() < 0.004 { to } else { next }
}

/// How high the music lifts the line `away` from it, against the one that plays.
fn swell(away: f32) -> f32 {
    (-away * away / 30.0).exp()
}

/// How high a ridge stands that has come up to `level`, and how much of it is seen. One
/// that `lies` down at rest goes over into the cover on the way: pressed flat, it would
/// show in a few rows what belongs in many, and tear every outline. The others only come
/// and go flat, and are not all seen there either.
fn stand(lies: bool, level: f32) -> (f32, f32) {
    // In steps, so that lines that are as far as each other are painted together.
    let seen = |to: f32, up: f32| (step(0.0, to, up) * 48.0).round() / 48.0;
    if lies {
        let up = ((level - LOW) / (1.0 - LOW)).max(0.0);
        (0.6 + 0.4 * up, seen(0.8, up))
    } else if level < LOW {
        let up = level.max(0.0) / LOW;
        (0.9 * up, seen(0.6, up))
    } else {
        (0.9 + 0.1 * (level - LOW) / (1.0 - LOW), 1.0)
    }
}

/// How hard each piece of a line is hit now, and how much of that the whole line takes.
fn hits(sheet: &Sheet, beat: &Beat) -> ([f32; PIECES], f32) {
    let pace = sheet.ruled.pace();
    let hits = sheet.peaks.map(|peak| if beat.energy > 0.0 { struck(beat.here, peak, pace) * beat.energy } else { 0.0 });
    (hits, 0.45 * hits.into_iter().fold(0.0, f32::max))
}

/// How high the picture of a ridge of the line `i` is now, in device pixels, and how
/// much of it is seen. `level` is how far that line has come up.
fn lift(sheet: &Sheet, (i, level): (usize, f32), r: &Ridge, beat: &Beat, (hits, all): &([f32; PIECES], f32), fit: f32) -> (f32, f32) {
    let near = beat.wave * swell(i as f32 + 0.5 - beat.around);
    let rest = sheet.plan.rest();
    let (up, seen) = stand(r.lies, level);
    let hit = all + (hits[r.piece] - all) * r.give;
    let drum = 1.0 + DRUM * hit * (0.34 + 0.66 * near);
    let high = up * (rest + (1.0 - rest) * near) * (1.0 + (LOUDER * beat.loud * beat.energy + HELD * beat.held) * near) * drum;
    ((r.tall * high / r.drawn * fit).round(), seen)
}

/// Places the ridges of `sheet`, stretched by `fit`: the window may have another
/// size by now than the one it was painted for. With each goes how much of it is seen.
fn raise(sheet: &Sheet, lines: &[f32], beat: &Beat, fit: (f32, f32)) -> Vec<(Stroke, f32)> {
    let (pace, hits) = (sheet.ruled.pace(), hits(sheet, beat));
    let wide = sheet.size.0 / sheet.cols as f32 * fit.0;
    let x = |col: f32| (col * wide).round();
    let mut out = Vec::with_capacity(sheet.rows.iter().map(|r| r.ridges.len()).sum());
    let mut lit = Vec::new();
    // No ridge on the cover meets one beside it, so those that are all seen come first.
    for lies in [false, true] {
        for (i, (row, at)) in sheet.rows.iter().zip(lines).enumerate() {
            if *at <= if lies { LOW } else { 0.0 } {
                continue;
            }
            let away = i as f32 + 0.5 - beat.around;
            // Behind the music its own line is still warm, and the end of the one before.
            let behind = beat.here - i as f32;
            let trails = (0.0..2.0).contains(&behind);
            let light = beat.light && (away.abs() < LIT || trails);
            let foot = (row.foot * fit.1).round();
            for r in row.ridges.iter().filter(|r| r.lies == lies) {
                let (high, seen) = lift(sheet, (i, *at), r, beat, &hits, fit.1);
                if high < 1.0 || seen <= 0.0 {
                    continue;
                }
                let (from, to) = (x(r.cols.0 as f32), x(r.cols.1 as f32));
                let below = r.below * high / r.tall;
                let place = [x(r.cols.0 as f32 - 1.0), foot - high, x(r.cols.1 as f32 + 1.0), foot + below];
                // Its topmost row is empty, and next to that is another picture of the atlas.
                let stroke = Stroke { line: i, face: r.face, place, shows: [from, foot - high + below.ceil(), to, foot] };
                out.push((stroke, seen));
                if !light {
                    continue;
                }
                let gone = (behind - sheet.peaks[r.piece]) * pace;
                let warm = if trails { swollen(gone) * beat.energy } else { 0.0 };
                let near = if away.abs() < LIT { swell(away) } else { 0.0 };
                let much = (near * (STRUCK * hits.0[r.piece] + GRASP * beat.held) + TRAIL * warm).min(0.9) * seen;
                if much > DIM {
                    lit.push((Stroke { face: r.glow, ..stroke }, (much * 64.0).round() / 64.0));
                }
            }
            // The light lies on its own ridges, and under those in front of them.
            out.append(&mut lit);
        }
    }
    out
}

/// The point in the window on the drawn crest at `line`, whose fraction is how far along it.
fn crest(sheet: &Sheet, lines: &[f32], beat: &Beat, fit: (f32, f32), line: f32) -> (f32, f32) {
    let line = line.clamp(0.0, sheet.ruled.lines() as f32 - 0.001);
    let (i, plan) = (line as usize, &sheet.plan);
    let x = (plan.span.0 + plan.span.1 * line.fract()) * plan.scale * fit.0;
    let row = &sheet.rows[i];
    let foot = (row.foot * fit.1).round();
    let flat = sheet.thread() * fit.1;
    let col = (x / (sheet.size.0 / sheet.cols as f32 * fit.0)).max(0.0) as u32;
    let Some(r) = row.ridges.iter().find(|r| (r.cols.0..r.cols.1).contains(&col)) else { return (x, foot - flat) };
    let (high, seen) = lift(sheet, (i, lines[i]), r, beat, &hits(sheet, beat), fit.1);
    // The thread is stretched with its ridge, but where it lies flat the next piece has none.
    let stretched = flat * high / (r.tall * fit.1);
    let up = (high * sheet.crest(r, line) - stretched).max(0.0);
    let more = (stretched - flat) * (up / (3.0 * flat)).min(1.0);
    (x, foot - flat - (up + more).max(0.0) * seen)
}

fn on([left, top, right, bottom]: [f32; 4], scale: f32) -> Bounds<Pixels> {
    Bounds { origin: point(px(left / scale), px(top / scale)), size: size(px((right - left) / scale), px((bottom - top) / scale)) }
}

/// Paints a picture where only `shows` of it is seen.
fn place(window: &mut Window, image: &Arc<RenderImage>, face: usize, place: [f32; 4], shows: [f32; 4], scale: f32) {
    if shows[2] <= shows[0] || shows[3] <= shows[1] {
        return;
    }
    // A mask is rounded outwards, so it stays clear of the next pixel.
    let mask = on([shows[0] + 0.02, shows[1] + 0.02, shows[2] - 0.02, shows[3] - 0.02], scale);
    let at = on(place, scale);
    window.with_content_mask(Some(ContentMask { bounds: mask }), |window| {
        let _ = cost::image(|| window.paint_image(at, at, Corners::default(), image.clone(), face, false));
    });
}

fn strokes(sheet: Rc<Sheet>, strokes: Vec<Stroke>, scale: f32) -> impl IntoElement {
    layer(move |window, _| {
        for s in &strokes {
            if let Some(image) = &sheet.rows[s.line].image {
                place(window, image, s.face, s.place, s.shows, scale);
            }
        }
    })
}

/// Sample one extra row on either side during a resize, but always use the
/// very same rounded device row as the join for both neighbours.
fn bed_parts(sheet: &Sheet, from: f32, to: f32, fit: (f32, f32)) -> impl Iterator<Item = (usize, [f32; 4], [f32; 4])> {
    let (right, bottom) = ((sheet.size.0 * fit.0).round(), (sheet.size.1 * fit.1).round());
    let rows = sheet.bed_rows() as f32;
    let y = move |row: usize| (row as f32 * bottom / rows).round();
    sheet.strips().enumerate().filter_map(move |(face, strip)| {
        let start = y(strip.body.start).max(from.round());
        let end = y(strip.body.end).min(to.round());
        (start < end).then(|| {
            let at = [0.0, y(strip.stored.start), right, y(strip.stored.end)];
            (face, at, [0.0, start, right, end])
        })
    })
}

/// The soft edge can straddle two strips. GPUI caches each frame separately,
/// so only the strips that the wipe actually reaches enter the atlas.
fn bed(sheet: &Rc<Sheet>, from: f32, to: f32, fit: (f32, f32), scale: f32) -> impl IntoElement + use<> {
    let sheet = sheet.clone();
    layer(move |window, _| {
        for (face, at, shows) in bed_parts(&sheet, from, to, fit) {
            place(window, &sheet.bed, face, at, shows, scale);
        }
    })
}

/// Everything of a sheet above the bed, from the top line down.
fn stack(sheet: &Rc<Sheet>, raised: &[(Stroke, f32)], scale: f32) -> impl Iterator<Item = AnyElement> {
    raised.chunk_by(|a, b| a.1 == b.1).map(move |run| {
        let all = strokes(sheet.clone(), run.iter().map(|(s, _)| *s).collect(), scale);
        if run[0].1 == 1.0 { all.into_any_element() } else { div().absolute().size_full().opacity(run[0].1).child(all).into_any_element() }
    })
}

fn color(c: [f32; 3]) -> Hsla {
    gpui::Rgba { r: c[0], g: c[1], b: c[2], a: 1.0 }.into()
}

impl PhlowRoot {
    // ---------------------------------------------------------------- contract

    /// Lets go of everything that is only for looking at it. What was heard of
    /// the songs stays: it is small, and took a while. So does the studio, which is
    /// a waiting thread: another one would not find the memory that this one left.
    pub(in crate::root) fn clear_line_by_line(&mut self) {
        let l = &mut self.line_by_line;
        let left = l.left || l.shown.is_some() || l.painting.is_some();
        let kept = LineByLine { songs: std::mem::take(&mut l.songs), studio: l.studio.take(), left, ..LineByLine::default() };
        let old = std::mem::replace(l, kept);
        self.graveyard.extend(old.gone);
        for s in [old.shown, old.before].into_iter().flatten() {
            self.graveyard.extend(s.sheet.images());
        }
    }

    /// The pictures of the frame before are gone. If that were the last ones, so is the
    /// memory that is kept for the next.
    pub(in crate::root) fn tidy_lines(&mut self) {
        let l = &mut self.line_by_line;
        if std::mem::take(&mut l.left)
            && let Some(studio) = &l.studio
        {
            studio.tidy();
        }
    }

    /// The window is out of sight, and no frame comes that would end a change of sheets.
    /// So it is over now, or both would be kept until somebody looks again.
    pub(in crate::root) fn hide_lines(&mut self, window: &mut Window) {
        let l = &mut self.line_by_line;
        (l.painting, l.coming) = (None, None);
        if l.turn.take().is_some()
            && let Some(s) = &mut l.shown
        {
            s.lines.arrive();
        }
        l.gone.extend(l.before.take().into_iter().flat_map(|s| s.sheet.images().collect::<Vec<_>>()));
        self.graveyard.append(&mut l.gone);
        self.graveyard.drain(..).for_each(|image| _ = window.drop_image(image));
        if let Some(studio) = &l.studio {
            studio.tidy();
        }
    }

    /// Not every desktop says when a window is out of sight: it only asks for no more
    /// frames. This looks whether any still come, until the change of sheets is over and
    /// the old one is gone.
    fn watch_turn(&self, window: AnyWindowHandle, cx: &Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(UNSEEN).await;
                let over = window.update(cx, |_, window, cx| {
                    this.update(cx, |this, _| {
                        let l = &this.line_by_line;
                        // The old sheet goes a few pictures a frame, also after the turn.
                        let going = l.turn.is_some() || !l.gone.is_empty();
                        if going && l.last.is_none_or(|last| last.elapsed() >= UNSEEN) {
                            this.hide_lines(window);
                        }
                        let l = &mut this.line_by_line;
                        let over = l.turn.is_none() && l.gone.is_empty();
                        // This is the task that ends here.
                        if over && let Some(done) = l.watch.take() {
                            done.detach();
                        }
                        over
                    })
                });
                if !matches!(over, Ok(Ok(false))) {
                    return;
                }
            }
        })
    }

    /// The player can borrow this clock while the picture moves with the music.
    pub(in crate::root) fn line_by_line_animating(&self) -> bool {
        self.line_by_line_on() && self.sounding && !self.still() && self.line_by_line.due.is_some() && self.line_by_line.grip.is_none()
    }

    /// Escape, or anything else that takes the pointer's place away. Returns
    /// whether it held one.
    pub(in crate::root) fn cancel_line_by_line(&mut self, cx: &mut Context<Self>) -> bool {
        let held = self.line_by_line.grip.take().is_some();
        if held {
            self.line_by_line.aim = None;
            cx.notify();
        }
        held
    }

    pub(in crate::root) fn holding_line_by_line(&self) -> bool {
        self.line_by_line.grip.is_some()
    }

    // ---------------------------------------------------------------- listening

    /// Listens to the song that plays, and then to the one after it, on a worker.
    fn hear_lines(&mut self, track: TrackId, cx: &mut Context<Self>) {
        let (items, cursor) = self.player.queue();
        let l = &self.line_by_line;
        if let Some(None) = l.song(track)
            && l.guessed != Some(track)
            && let Some(levels) = self.listening_levels()
        {
            // The file says no more, but it is known how loud it is.
            let job = async move { Some(Analysis { song: Song::from_levels(&levels, 20.0).map(Arc::new), measurement: None }) };
            self.line_by_line.guessed = Some(track);
            self.line_by_line.hearing = Some((track, self.heard_lines(track, job, cx)));
            return;
        }
        let next = || cursor.and_then(|at| items.get(at + 1)).filter(|_| self.sounding).map(|i| i.track);
        let Some(wanted) = Some(track).filter(|t| l.song(*t).is_none()).or_else(|| next().filter(|t| l.song(*t).is_none())) else {
            return;
        };
        if l.hearing.as_ref().is_some_and(|(t, _)| *t == wanted || *t == track) {
            return;
        }
        let queued = items.iter().find(|i| i.track == wanted).map(|i| i.path.clone());
        let known = || self.snap.track_by_id(wanted).map(|t| self.snap.tracks[t as usize].path.clone());
        let Some(path) = queued.or_else(known) else {
            return self.line_by_line.remember(wanted, None, Some(track));
        };
        let rest = if wanted == track { REST.0 } else { REST.1 };
        let timer = cx.background_executor().clone();
        let job = async move {
            let mut ear = Ear::open(&path).ok()?;
            while !ear.step(WORK).ok()? {
                timer.timer(rest).await;
            }
            let (song, meter) = ear.finish();
            Some(Analysis { song: song.map(Arc::new), measurement: Measurement::new(meter) })
        };
        self.line_by_line.hearing = Some((wanted, self.heard_lines(wanted, job, cx)));
    }

    fn heard_lines(&self, track: TrackId, job: impl Future<Output = Option<Analysis>> + Send + 'static, cx: &mut Context<Self>) -> Task<()> {
        // A file that makes a decoder panic is one that cannot be listened to.
        let job = cx.background_executor().spawn(AssertUnwindSafe(job).catch_unwind());
        cx.spawn(async move |this, cx| {
            let analysis = job.await.ok().flatten();
            let _ = this.update(cx, |this, cx| {
                let song = analysis.and_then(|result| {
                    if result.measurement.is_some() {
                        this.save_measurement(track, result.measurement);
                    }
                    result.song
                });
                let l = &mut this.line_by_line;
                l.remember(track, song, this.playing);
                // This is the task that ends here.
                if let Some((_, done)) = l.hearing.take_if(|(t, _)| *t == track) {
                    done.detach();
                }
                cx.notify();
            });
        })
    }

    // ---------------------------------------------------------------- painting

    /// What the window has to show, if that can be said yet.
    fn lines_wanted(&mut self, f: &Frame, scale: f32, tokens: &Tokens, track: TrackId) -> (Option<For>, Plan, Ground) {
        let cover = self.player.cover().filter(|key| !self.covers.is_missing(*key));
        let art = self.queue.art.clone().filter(|_| cover.is_some());
        let source = art.as_ref().map_or(0, |a| a.size(0).width.0);
        let l = &mut self.line_by_line;
        let (bare, spot) = match (cover, &art) {
            (Some(key), Some(art)) => match l.face {
                Some((k, s, face)) if (k, s) == (key, source) => face,
                _ => {
                    let s = art.size(0);
                    let (w, h) = (s.width.0.max(0) as usize, s.height.0.max(0) as usize);
                    let bytes = art.as_bytes(0).unwrap_or(&[]);
                    let pixel = |x: f32, y: f32| {
                        let i = ((y * h as f32) as usize * w + (x * w as f32) as usize) * 4;
                        bytes.get(i..i + 3).map_or([0; 3], |p| [p[2], p[1], p[0]])
                    };
                    let face = (bare(bytes, w, h), ground::spot(pixel));
                    l.face = Some((key, source, face));
                    face
                }
            },
            _ => (0.0, None),
        };
        let palette = self.room_album().and_then(|a| self.snap.albums[a as usize].palette.as_ref());
        let rgb = |c: Rgba| [c.r, c.g, c.b];
        let tinge = rgb(ground::even(palette, spot, tokens));
        let ground = if self.tinged() {
            Ground { color: tinge, tinge, paper: false }
        } else {
            Ground { color: rgb(tokens.surface_base), tinge, paper: !ground::dark(tokens) }
        };
        let foot = match self.bar_place(f) {
            _ if self.is_flat() => self.band_top(f),
            Some(bar) => bar.top,
            None => f.player_top - 10.0,
        };
        let plan = Plan::new(f.w, f.h, foot, scale, if ground.paper { 0.0 } else { bare });
        let heard = matches!(self.line_by_line.song(track), Some(Some(_)));
        // A cover that is on its way is waited for.
        let ready = cover.is_none() || art.is_some();
        (ready.then_some(For { track, cover, source, heard, plan, ground }), plan, ground)
    }

    /// Has the sheet painted that is wanted, once that has settled. Returns
    /// whether to look again in the next frame.
    fn paint_lines(&mut self, wanted: For, now: Instant, window: AnyWindowHandle, cx: &mut Context<Self>) -> bool {
        let resizing = self.resizing(now);
        let l = &mut self.line_by_line;
        if l.shown.as_ref().is_some_and(|s| s.made == wanted) {
            (l.painting, l.wanted, l.coming) = (None, None, None);
            return false;
        }
        if let Some((made, sheet)) = l.coming.take_if(|(made, _)| *made != wanted || l.turn.is_none())
            && made == wanted
        {
            self.show_sheet(made, sheet, now, window, cx);
            return true;
        }
        if l.coming.is_some() {
            return true;
        }
        // Another song, or more of this one: what is being painted would only be replaced.
        l.painting.take_if(|p| !p.made.same(&wanted));
        if l.painting.as_ref().is_some_and(|p| p.made == wanted) {
            return false;
        }
        let since = match &l.wanted {
            Some((k, since)) if *k == wanted => *since,
            _ => {
                l.wanted = Some((wanted.clone(), now));
                now
            }
        };
        if resizing || l.shown.is_some() && now.saturating_duration_since(since) < SETTLED {
            return !resizing;
        }
        let source = self.queue.art.clone().filter(|_| wanted.cover.is_some());
        let song = l.song(wanted.track).cloned().flatten();
        let tone = self.player.song().map_or([0x35, 0x43, 0x4B], |s| s.tone);
        let seconds = self.player.duration() as f32 / 1000.0;
        let (plan, ground) = (wanted.plan, wanted.ground);
        let off = Arc::new(Off::new(false));
        let stop = off.clone();
        let studio = l.studio.get_or_insert_with(Studio::new).clone();
        let work = move || {
            // Its outermost pixels are there twice, to be painted without a seam.
            let large = |image: &Arc<RenderImage>| image.size(0).width.0 > 8 && image.size(0).height.0 > 8;
            let cover = source.filter(large).and_then(|image| Cover::new(image, 1)).unwrap_or_else(|| blank(tone));
            let ruled = song.map_or_else(|| even(seconds, plan.most()), |s| s.ruled(plan.most()));
            paint(&cover, ruled, plan, ground, &stop)
        };
        let job = cx.background_executor().spawn(async move { studio.run(work) });
        let made = wanted.clone();
        let task = cx.spawn(async move |this, cx| {
            // One that could not be painted is not begun again in every frame: it stays
            // the one that is being painted, until another is wanted.
            let Some(sheet) = job.await.flatten() else { return };
            let _ = this.update(cx, |this, cx| {
                this.line_by_line.painting = None;
                this.show_sheet(made, sheet, Instant::now(), window, cx);
                cx.notify();
            });
        });
        self.line_by_line.painting = Some(Painting { made: wanted, off, _task: task });
        false
    }

    fn show_sheet(&mut self, made: For, sheet: Sheet, now: Instant, window: AnyWindowHandle, cx: &Context<Self>) {
        let still = self.still();
        let l = &mut self.line_by_line;
        let same = l.shown.as_ref().is_some_and(|s| s.made.same(&made));
        if l.turn.is_some() && !same && !still {
            // One after the other: half of a picture would never go away unseen.
            l.coming = Some((made, sheet));
            return;
        }
        // Allow for a complete first paint, e.g. with reduced motion.
        self.first_paints += (0..sheet.bed.frame_count()).map(|i| sheet.bed.as_bytes(i).unwrap().len()).sum::<usize>();
        let n = sheet.ruled.lines();
        let at = self.player.position(now).filter(|_| self.playing == Some(made.track));
        let here = sheet.ruled.line_at(at.unwrap_or(0) as f32 / 1000.0);
        let level = if self.sounding { 1.0 } else { LOW };
        let l = &mut self.line_by_line;
        let old = l.shown.take();
        // The same song goes on, on other lines. What its wave still had to go stays.
        match &old {
            Some(s) if s.made.track == made.track => {
                let more = n as f32 / s.sheet.ruled.lines() as f32;
                l.travel = Glide { off: l.travel.off * more, speed: l.travel.speed * more };
            }
            _ => l.travel = Glide::default(),
        }
        l.jumped = true;
        // Another sheet starts with what its way says.
        let (wave, warm) = l.travel.shares();
        (l.wave, l.warm) = (Share(wave), Share(warm));
        let mut new = Shown {
            sheet: Rc::new(sheet),
            lines: Lines::new(n, level),
            level,
            here,
            around: here + l.travel.off,
            drums: here,
            energy: 0.0,
            made,
        };
        if same || still {
            if let Some(old) = old {
                self.graveyard.extend(old.sheet.images());
                if same && old.lines.at.len() == n {
                    new = Shown { lines: old.lines, level: old.level, drums: old.drums, energy: old.energy, ..new };
                }
            }
        } else {
            let turn = Turn { from: here, gone: 0.0, rate: 1.0 };
            new.lines = Lines::new(n, 0.0);
            new.lines.go(level, |i| turn.begins(i as f32 + 0.5, n), RISE);
            l.turn = Some(turn);
            l.before = old;
            if let Some(s) = &mut l.before {
                // Each lies down as the new one comes over it.
                let ratio = n as f32 / s.lines.at.len() as f32;
                s.lines.go(0.0, |i| turn.begins((i as f32 + 0.5) * ratio, n) + 0.3 * FADE, LEAVE);
            }
        }
        l.shown = Some(new);
        if l.turn.is_some() && l.watch.is_none() {
            let watch = self.watch_turn(window, cx);
            self.line_by_line.watch = Some(watch);
        }
    }

    // ---------------------------------------------------------------- once a frame

    /// Brings the picture up to `now`. Returns whether it goes on moving without
    /// any music.
    fn move_lines(&mut self, track: TrackId, now: Instant) -> bool {
        let (still, sounding) = (self.still(), self.sounding);
        let place = self.player.position(now).map(|ms| ms as f32 / 1000.0);
        let l = &mut self.line_by_line;
        let passed = l.last.replace(now).map_or(0.0, |then| now.saturating_duration_since(then).as_secs_f32());
        // What begins to move after a rest begins with a short step.
        let dt = passed.min(if l.moving { 0.05 } else { 1.0 / 60.0 });
        l.dt = dt;
        let toward = |from: &mut f32, to: f32, rate: f32| {
            *from += (to - *from) * if still { 1.0 } else { 1.0 - (-rate * dt).exp() };
            if (*from - to).abs() < 0.004 {
                *from = to;
            }
            *from != to
        };
        let mut busy = false;

        if let Some(turn) = &mut l.turn {
            toward(&mut turn.rate, if l.coming.is_some() { HURRY } else { 1.0 }, 12.0);
            turn.gone += dt * turn.rate;
            if still || turn.gone >= SPREAD + FADE {
                l.turn = None;
                l.gone.extend(l.before.take().into_iter().flat_map(|s| s.sheet.images().collect::<Vec<_>>()));
            }
            busy = true;
        }
        self.graveyard.extend(l.gone.drain(..GIVEN.min(l.gone.len())));
        busy |= !l.gone.is_empty();

        let hand = l.hand();
        busy |= toward(&mut l.grasp, if hand.is_some() { 1.0 } else { 0.0 }, 12.0);
        let mut loud = 0.0;
        if let Some(s) = &mut l.shown {
            let ruled = &s.sheet.ruled;
            let own = s.made.track == track;
            let level = if own && sounding { 1.0 } else { LOW };
            if level != s.level {
                let (pace, pull) = if !own { (DOWN, LEAVE) } else if level > s.level { (UP, RISE) } else { (DOWN, SINK) };
                let from = s.around;
                s.lines.go(level, |i| (i as f32 + 0.5 - from).abs() * pace, pull);
                s.level = level;
            }
            let mut energy = 0.0;
            if let Some(t) = place.filter(|_| own) {
                let line = ruled.line_at(t);
                // With reduced motion it goes from line to line.
                let to = if still { line.floor() + 0.5 } else { line };
                let gone = if sounding { passed / ruled.pace() } else { 0.0 };
                let near = 0.35 + 0.2 * gone;
                let jumped = (to - s.here - gone).abs() > near;
                s.here = to;
                let at = hand.map_or(to, |(_, y)| under(&s.sheet.plan, y, ruled.lines()));
                if jumped && hand.is_none() || hand.is_some() != l.holding {
                    l.travel.off = s.around - at;
                    l.jumped = true;
                }
                l.holding = hand.is_some();
                if still {
                    l.travel = Glide::default();
                }
                busy |= l.travel.step(dt, if hand.is_some() { CATCH } else { TRAVEL }, 0.01);
                s.around = at + l.travel.off;
                let follows = (to - s.drums - gone).abs() <= near && hand.is_none();
                if follows || s.energy < 0.05 {
                    s.drums = to;
                }
                if follows && sounding && !still {
                    energy = 1.0;
                    // Ahead, as it takes that long to rise.
                    loud = ruled.hit(to + AHEAD / ruled.pace());
                }
            }
            // It breathes out after a pause, but a wave that is taken along has no drums.
            let rate = if energy > 0.0 { 11.0 } else if hand.is_some() || sounding { 18.0 } else { 5.0 };
            busy |= toward(&mut s.energy, energy, rate);
        }
        let (wave, warm) = l.travel.shares();
        busy |= toward(&mut l.wave.0, wave, GIVE);
        busy |= toward(&mut l.warm.0, warm, GIVE);
        l.loud = if still { loud } else { louder(l.loud, loud, dt) };
        // The first moment of a song is often silent, and no time for fewer frames.
        l.calm = if loud.max(l.loud) < 0.02 && l.turn.is_none() { l.calm + passed } else { 0.0 };
        if let Some(s) = &mut l.before {
            busy |= toward(&mut s.energy, 0.0, 9.0);
        }
        for s in l.shown.iter_mut().chain(&mut l.before) {
            if still { s.lines.arrive() } else { s.lines.step(dt) }
            busy |= s.lines.busy;
        }
        let looks = l.aim.is_some() && (hand.is_some() || l.slow_since.is_some_and(|t| now >= t + LINGER));
        busy |= toward(&mut l.lens, if looks && l.grip.is_none_or(|g| g.moved) { 1.0 } else { 0.0 }, 14.0);

        // A machine that cannot keep up gets fewer frames and no light on the ridges.
        if sounding && !still && passed < 0.7 {
            l.load.frame(passed, l.asked, l.loud > DIM);
        }
        busy
    }

    /// Puts the point of light where the music is, or the hand. Returns whether it is
    /// on its way there.
    fn move_mark(&mut self, track: TrackId, stance: Option<&(Vec<f32>, Beat)>, plan: &Plan) -> bool {
        let still = self.still();
        let l = &mut self.line_by_line;
        let own = l.shown.as_ref().filter(|s| s.made.track == track);
        let to = if own.is_some() { 1.0 } else { 0.0 };
        l.mark.seen += (to - l.mark.seen) * if still { 1.0 } else { 1.0 - (-9.0 * l.dt).exp() };
        if (l.mark.seen - to).abs() < 0.01 {
            l.mark.seen = to;
        }
        let busy = l.mark.seen != to;
        let (Some(s), Some((lines, beat))) = (own, stance) else { return busy };
        let hand = l.hand();
        let line = hand.map_or(s.here, |(x, y)| s.sheet.plan.line_at(x, y, lines.len()));
        let fit = fit(plan, &s.sheet);
        let at = crest(&s.sheet, lines, beat, fit, line);
        let bright = s.sheet.light_at(at.0 / fit.0, at.1 / fit.1);
        let m = &mut l.mark;
        m.bright += (bright - m.bright) * if still || m.seen < 0.12 { 1.0 } else { 1.0 - (-HALO * l.dt).exp() };
        let was = (m.at.0 + m.off.0.off, m.at.1 + m.off.1.off);
        if std::mem::take(&mut l.jumped) {
            (m.off.0.off, m.off.1.off) = (was.0 - at.0, was.1 - at.1);
        } else if hand.is_some() && line.floor() != m.line.floor() {
            // From line to line under the hand it goes without a step.
            m.off.1.off = was.1 - at.1;
        }
        if still || m.seen < 0.12 {
            m.off = Default::default();
        }
        (m.at, m.line) = (at, line);
        let rate = if hand.is_some() { CATCH } else { TRAVEL };
        let (a, b) = (m.off.0.step(l.dt, rate, 0.3), m.off.1.step(l.dt, rate, 0.3));
        // The hand is on the line, and the point as high over it as the music there.
        let over = hand.map_or(0.0, |(_, y)| (y - (m.at.1 + m.off.1.off) / plan.scale + LABEL.1 * plan.u - LABEL.0 * plan.u).max(0.0));
        let way = over - l.way;
        l.way += way * if still { 1.0 } else { 1.0 - (-14.0 * l.dt).exp() };
        busy || a || b || way.abs() > 0.5
    }

    /// Asks for the next frame, if there is anything to see in it.
    fn time_lines(&mut self, track: TrackId, busy: bool, now: Instant, window: &Window, cx: &mut Context<Self>) {
        let still = self.still();
        let l = &mut self.line_by_line;
        (l.timer, l.asked) = (None, None);
        let due = l.due.take();
        if !window.is_visible() {
            return;
        }
        let looks = l.aim.and(l.slow_since).map(|t| t + LINGER).filter(|t| l.lens == 0.0 && now < *t);
        let plays = l.shown.as_ref().filter(|s| s.made.track == track && self.sounding && l.hand().is_none());
        l.moving = busy || plays.is_some() && !still;
        if busy {
            window.request_animation_frame();
            l.due = Some(now);
            return;
        }
        let Some(s) = plays else {
            l.timer = looks.map(|t| wake_at(t, cx));
            return;
        };
        if still {
            // Only the place of the music changes, line by line.
            let next = s.sheet.ruled.edges.get(s.here as usize + 1);
            let left = next.zip(self.player.position(now)).map(|(next, at)| next - at as f32 / 1000.0);
            let next = left.map(|left| now + Duration::from_secs_f32(left.clamp(0.1, 60.0)));
            l.timer = next.into_iter().chain(looks).min().map(|t| wake_at(t, cx));
            return;
        }
        let wait = if l.load.slow { SLOW } else if l.calm > CALM { QUIET } else { PACE };
        l.asked = Some(wait);
        let tick = window.refresh_interval(cx).filter(|t| !t.is_zero()).unwrap_or(Duration::from_nanos(16_666_667));
        let due = LineByLine::next_due(due, now, LineByLine::ticks(wait, tick), tick);
        l.due = Some(due);
        if cfg!(target_os = "macos") {
            Self::await_lines(due, tick / 2, window, cx);
        } else {
            // Without a new picture Wayland has no clock that goes on by itself.
            l.timer = Some(wake_at(due, cx));
        }
    }

    /// Draws again at the refresh of the display that comes closest to `due`.
    fn await_lines(due: Instant, slack: Duration, window: &Window, cx: &mut Context<Self>) {
        let view = cx.weak_entity();
        window.on_next_frame(move |window, cx| {
            let _ = view.update(cx, |this, cx| {
                if this.line_by_line.due != Some(due) || !window.is_visible() {
                    return;
                }
                if Instant::now() + slack >= due { cx.notify() } else { Self::await_lines(due, slack, window, cx) }
            });
        });
    }

    // ---------------------------------------------------------------- the pointer

    /// The moment of the song at a point of the picture.
    fn moment_at(&self, x: f32, y: f32) -> Option<u64> {
        let s = self.line_by_line.shown.as_ref().filter(|s| Some(s.made.track) == self.playing)?;
        let ruled = &s.sheet.ruled;
        let line = s.sheet.plan.line_at(x, y, ruled.lines());
        let ms = (ruled.time_at(line) * 1000.0) as u64;
        Some(ms.min(self.player.duration()))
    }

    fn point_line(&mut self, at: Option<(f32, f32)>, now: Instant, cx: &mut Context<Self>) {
        let moment = at.and_then(|(x, y)| Some((x, y, self.moment_at(x, y)?)));
        let l = &mut self.line_by_line;
        let was = std::mem::replace(&mut l.aim, moment.map(|(x, y, _)| (x, y)));
        if was == l.aim {
            return;
        }
        if let Some((x, y, _)) = moment {
            let since = l.aimed.replace(now).map_or(1.0, |t| now.saturating_duration_since(t).as_secs_f32());
            let far = was.map_or(f32::INFINITY, |(a, b)| (x - a).hypot(y - b));
            if far > CROSSING * since.max(0.004) {
                l.slow_since = Some(now);
            }
            l.label = moment;
        }
        cx.notify();
    }

    fn press_line(&mut self, at: (f32, f32), now: Instant, active: bool, cx: &mut Context<Self>) {
        // A press that finds the controls still fading in was only to wake them.
        if !self.listening_interactive() || self.listening_awake(now) < 0.5 {
            return;
        }
        let Some(key) = self.player.key() else { return };
        self.hints.pointer_down();
        self.line_by_line.grip = Some(Grip { key, at, moved: false, active, window: self.last_size });
        cx.notify();
    }

    /// Whether `x`, `y` is no longer at the picture.
    fn off_lines(&self, x: f32, y: f32) -> bool {
        let end = self.line_by_line.shown.as_ref().map_or(self.last_size.1, |s| s.sheet.plan.zone.1);
        x < -OFF || y < -OFF || x > self.last_size.0 + OFF || y > end + OFF
    }

    /// Whether what the pointer holds is still there to be held.
    fn holds_line(&self, grip: &Grip) -> bool {
        self.player.key() == Some(grip.key) && self.listening_interactive() && self.last_size == grip.window
    }

    /// The pointer moved, wherever it is, while it is down.
    fn drag_line(&mut self, e: &MouseMoveEvent, now: Instant, cx: &mut Context<Self>) {
        let Some(grip) = &mut self.line_by_line.grip else { return };
        let (x, y) = (f32::from(e.position.x), f32::from(e.position.y));
        grip.moved |= (x - grip.at.0).hypot(y - grip.at.1) >= DRAG;
        let grip = *grip;
        if e.pressed_button != Some(MouseButton::Left) || !self.holds_line(&grip) || self.off_lines(x, y) {
            self.cancel_line_by_line(cx);
        } else if grip.moved {
            self.point_line(Some((x, y)), now, cx);
        }
    }

    fn drop_line(&mut self, e: &MouseUpEvent, now: Instant, cx: &mut Context<Self>) {
        let Some(grip) = self.line_by_line.grip else { return };
        let (x, y) = (f32::from(e.position.x), f32::from(e.position.y));
        let there = self.holds_line(&grip) && !self.off_lines(x, y);
        let to = self.moment_at(x, y);
        self.cancel_line_by_line(cx);
        if !there {
            return;
        }
        if !grip.moved && (x - grip.at.0).hypot(y - grip.at.1) < DRAG {
            self.transport(Transport::Toggle, cx);
        } else if let Some(ms) = to {
            self.remember_moment(now, cx);
            self.step_seek(|_, end| ms.min(end), cx);
        }
    }

    // ---------------------------------------------------------------- words

    /// The name of the song, as large as it fits.
    fn set_line_name(&mut self, plan: &Plan, window: &Window, now: Instant) -> Option<(Rc<Name>, Instant)> {
        let song = self.player.song()?;
        let named = Named {
            title: song.title.clone(),
            artist: song.artist.clone(),
            theme_rev: self.theme_rev,
            scale: plan.scale,
            size: (plan.w, plan.h),
        };
        if let Some((k, name, since)) = &self.line_by_line.name
            && *k == named
        {
            return Some((name.clone(), *since));
        }
        let slim = plan.w < 760.0;
        let room = if slim { plan.w - 2.0 * margin(plan) } else { plan.w * 0.46 }.max(1.0);
        let weight = self.theme.type_scale.set(slim).listening_song.weight;
        let look = |size: f32| {
            let size = (size * plan.u).round();
            Look {
                family: self.theme.fonts.display.clone().into(),
                weight: f32::from(weight),
                size,
                line: (size * 1.12).round(),
                tracking: NAME_TRACKING,
            }
        };
        let title: &str = &named.title;
        let fits = |text: &str, look: &Look| Some(full_line(text, look, window)).filter(|l| l.width() <= room);
        let sizes: [f32; 3] = if slim { [38.0, 31.0, 26.0] } else { [52.0, 42.0, 34.0] };
        let one = sizes.iter().find_map(|s| Some(vec![fits(title, &look(*s))?]));
        let two = || sizes[1..].iter().find_map(|s| two_lines(title, &look(*s), room, window));
        let lines = one.or_else(two).unwrap_or_else(|| vec![fit_line(title, &look(sizes[2]), room, window)]);
        let under = (if slim { 17.0 } else { 21.0 } * plan.u).round();
        let under = Look {
            family: self.theme.fonts.body.clone().into(),
            weight: 500.0,
            size: under,
            line: (under * 1.4).round(),
            tracking: BODY_TRACKING,
        };
        let name = Rc::new(Name { lines, artist: fit_line(&named.artist, &under, room, window) });
        self.line_by_line.name = Some((named, name.clone(), now));
        Some((name, now))
    }

    // ---------------------------------------------------------------- drawing

    pub(in crate::root) fn line_by_line_elements(
        &mut self,
        f: &Frame,
        scale: f32,
        tokens: &Tokens,
        now: Instant,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let (Some(track), true) = (self.playing, self.player.song().is_some()) else {
            self.clear_line_by_line();
            return Vec::new();
        };
        if self.line_by_line.grip.is_some_and(|g| !self.holds_line(&g) || g.active && !window.is_window_active()) {
            self.cancel_line_by_line(cx);
        }
        if !self.listening_interactive() {
            self.line_by_line.aim = None;
        }
        self.hear_lines(track, cx);
        let (wanted, plan, own) = self.lines_wanted(f, scale, tokens, track);
        let mut busy = self.move_lines(track, now);
        // Also while the cover of the next song is on its way.
        self.line_by_line.painting.take_if(|p| p.made.track != track);
        if let Some(wanted) = wanted {
            busy |= self.paint_lines(wanted, now, window.window_handle(), cx);
        }
        let asleep = 1.0 - self.listening_awake(now).clamp(0.0, 1.0);
        busy |= asleep > 0.0 && asleep < 1.0;

        let stance = self.line_by_line.stance();
        busy |= self.move_mark(track, stance.as_ref(), &plan);
        let ground = color(self.line_by_line.ground(own.color));
        let mut out = self.sheets(&plan, ground, stance.as_ref(), scale);
        // The point of light is never behind the time.
        out.extend(self.line_label(&plan, ground, window));
        out.extend(self.line_lights(&plan, stance, scale));
        if asleep > 0.0
            && let Some((name, since)) = self.set_line_name(&plan, window, now)
        {
            let shown = if self.still() { 1.0 } else { step(0.0, 0.5, now.saturating_duration_since(since).as_secs_f32()) };
            busy |= shown < 1.0;
            let inks = [hsla(tokens.text_primary), hsla(tokens.text_secondary)];
            out.push(name_element(&name, &plan, ground, inks, asleep * shown));
        }
        out.push(self.lines_surface(&plan, window, cx));
        self.time_lines(track, busy, now, window, cx);
        vec![div().id("line-by-line").absolute().size_full().overflow_hidden().children(out).into_any_element()]
    }

    /// The ground, the sheet and, while it comes, what it comes over.
    fn sheets(&self, plan: &Plan, ground: Hsla, stance: Option<&(Vec<f32>, Beat)>, scale: f32) -> Vec<AnyElement> {
        let l = &self.line_by_line;
        let mut out = vec![layer(move |window, b| window.paint_quad(fill(b, ground))).into_any_element()];

        // The cover is there from the first moment, before anybody has drawn it.
        if l.before.is_none() && (l.shown.is_none() || l.turn.is_some())
            && let Some(art) = self.queue.art.clone()
        {
            let (x, y, side) = plan.cover;
            let foot = plan.fade.0;
            out.push(
                layer(move |window, _| {
                    let at = Bounds { origin: point(px(x), px(y)), size: size(px(side), px(side)) };
                    let mask = Bounds { origin: point(px(0.0), px(0.0)), size: size(px(x + side), px(foot)) };
                    window.with_content_mask(Some(ContentMask { bounds: mask }), |window| {
                        paint_sprite(window, at, Corners::default(), &art);
                    });
                })
                .into_any_element(),
            );
        }
        if let Some(s) = &l.before {
            let fit = fit(plan, &s.sheet);
            let beat = Beat { here: s.drums, around: s.around, wave: 1.0, energy: s.energy, loud: l.loud, ..Beat::default() };
            out.push(bed(&s.sheet, 0.0, s.sheet.size.1 * fit.1, fit, scale).into_any_element());
            out.extend(stack(&s.sheet, &raise(&s.sheet, &s.lines.at, &beat, fit), scale));
        }
        let (Some(s), Some((lines, beat))) = (&l.shown, stance) else { return out };
        let sheet = &s.sheet;
        let fit = fit(plan, sheet);
        let tall = sheet.size.1 * fit.1;
        match l.turn {
            None => out.push(bed(sheet, 0.0, tall, fit, scale).into_any_element()),
            Some(turn) => out.extend(coming(sheet, &turn, fit).into_iter().map(|(from, to, much)| {
                div().absolute().size_full().opacity(much).child(bed(sheet, from, to, fit, scale)).into_any_element()
            })),
        }
        out.extend(stack(sheet, &raise(sheet, lines, beat, fit), scale));
        out
    }

    /// The light where the music is, with the line still warm behind it, and its echo
    /// under a pointer that looks for another place or holds one.
    fn line_lights(&self, plan: &Plan, stance: Option<(Vec<f32>, Beat)>, scale: f32) -> Option<AnyElement> {
        let l = &self.line_by_line;
        let (s, (lines, beat)) = (l.shown.as_ref()?, stance?);
        let (sheet, m, u) = (s.sheet.clone(), l.mark, plan.u);
        let fit = fit(plan, &sheet);
        let pace = sheet.ruled.pace();
        let along = m.line.fract();
        // Of a line, in place of seconds.
        let of = |(seconds, most): (f32, f32)| (seconds / pace).min(most);
        let (tail, ends) = (of(WARM), of(ENDS));
        // At the end of a line it goes, and comes with the next. Where nothing moves it stays.
        let ends = step(0.0, ends, along.min(1.0 - along)).max(1.0 - s.energy);
        let seen = m.seen * ends;
        let warm = s.energy * m.seen * l.warm.0;
        let lens = l.lens;
        let echo = l.label.filter(|_| l.lens > 0.0);
        let logical = move |(x, y): (f32, f32)| point(px(x / scale), px(y / scale));
        let lights = layer(move |window, _| {
            let span = sheet.plan.span.1;
            // Along one line, brighter or darker from one end to the other.
            let mut warm_line = |line: f32, (from, to): (f32, f32), light: (f32, f32), bright: f32| {
                let (a, b) = (from.clamp(0.0, 0.999), to.clamp(0.0, 0.999));
                let at = |x: f32| light.0 + (light.1 - light.0) * ((x - from) / (to - from));
                let count = ((b - a) * span / (3.0 * u)).ceil() as usize;
                if count > 0 && at(a).max(at(b)) > 0.01 {
                    let x = |i: usize| line.floor() + a + (b - a) * i as f32 / count as f32;
                    let points = (0..=count).map(|i| logical(crest(&sheet, &lines, &beat, fit, x(i))));
                    paint_light(window, &points.collect::<Vec<_>>(), (at(a), at(b)), u, bright);
                }
            };
            if warm > 0.01 {
                warm_line(m.line, (along - tail, along), (0.0, warm), m.bright);
            }
            if let Some((x, y, _)) = echo {
                let line = sheet.plan.line_at(x, y, lines.len());
                let (x, reach) = (line.fract(), (72.0 + 128.0 * beat.held) * u / span);
                let at = crest(&sheet, &lines, &beat, fit, line);
                let bright = sheet.light_at(at.0 / fit.0, at.1 / fit.1);
                warm_line(line, (x - reach, x), (0.0, 0.8 * lens), bright);
                warm_line(line, (x, x + reach), (0.8 * lens, 0.0), bright);
            }
            if seen > 0.01 {
                let at = logical((m.at.0 + m.off.0.off, m.at.1 + m.off.1.off));
                paint_mark(window, at, u, seen, m.bright);
            }
        });
        Some(lights.into_any_element())
    }

    /// When the line under the pointer is, over a place that is dark enough for it.
    fn line_label(&self, plan: &Plan, ground: Hsla, window: &Window) -> Option<AnyElement> {
        let l = &self.line_by_line;
        let (x, y, ms) = l.label.filter(|_| l.lens > 0.0)?;
        let u = plan.u;
        let size_ = (16.0 * u).clamp(14.0, 26.0).round();
        let look = Look {
            family: self.theme.fonts.body.clone().into(),
            weight: 600.0,
            size: size_,
            line: (size_ * 1.3).round(),
            tracking: 0.0,
        };
        let line = fit_figures(&clock(ms), &look, 200.0, window);
        let (w, h) = (line.width(), line.height());
        // Over the pointer, or under it where there is no room.
        let above = y - LABEL.0 * u - l.way;
        let middle = if above > 20.0 * u { above } else { y + 40.0 * u };
        let left = (x - w / 2.0).clamp(14.0 * u, (plan.w - w - 14.0 * u).max(14.0 * u));
        let ink = flat::ink(1.0);
        let label = layer_with_app(move |_, window, cx| {
            let at = Bounds { origin: point(px(left - 6.0 * u), px(middle - h * 0.3)), size: size(px(w + 12.0 * u), px(h * 0.6)) };
            let dark = shadow(ground.opacity(0.94), 0.0, 9.0 * u, 7.0 * u, false);
            window.paint_drop_shadows(at, Corners::all(px(h * 0.3)), &[dark]);
            line.paint(window.pixel_snap_point(point(px(left), px(middle - h / 2.0))), ink, window, cx);
        });
        Some(div().absolute().size_full().opacity(l.lens).child(label).into_any_element())
    }

    /// What the pointer meets: the picture down to its last line.
    fn lines_surface(&self, plan: &Plan, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let action = if self.sounding { "Pause" } else { "Play" };
        let label: SharedString = self.player.song().map_or_else(SharedString::default, |s| {
            format!("{action} {} — {} · {}", s.title, s.artist, s.album).into()
        });
        let active = window.is_window_active();
        let view = cx.entity();
        let anywhere = layer(move |window, _| {
            let moved = view.clone();
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture && moved.read(cx).holding_line_by_line() {
                    moved.update(cx, |this, cx| this.drag_line(e, Instant::now(), cx));
                }
            });
            let released = view.clone();
            window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture && e.button == MouseButton::Left && released.read(cx).holding_line_by_line() {
                    released.update(cx, |this, cx| this.drop_line(e, Instant::now(), cx));
                }
            });
        });
        let surface = div()
            .id("line-by-line-picture")
            .absolute()
            .left(px(0.0))
            .top(px(0.0))
            .w(px(plan.w))
            .h(px(plan.zone.1 + 10.0 * plan.u))
            .role(Role::Button)
            .accessibility_id("line-by-line-picture")
            .aria_label(label)
            .aria_description("Drag to another moment of the song. Escape cancels the drag. B goes back after a jump.")
            .child(anywhere);
        if !self.listening_interactive() {
            return surface.into_any_element();
        }
        surface
            .cursor(if self.line_by_line.grip.is_some() { CursorStyle::ClosedHand } else { CursorStyle::OpenHand })
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                if this.line_by_line.grip.is_none() && e.pressed_button.is_none() && this.listening_interactive() {
                    this.point_line(Some((e.position.x.into(), e.position.y.into())), Instant::now(), cx);
                }
            }))
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                if !over && this.line_by_line.grip.is_none() {
                    this.point_line(None, Instant::now(), cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    this.press_line((e.position.x.into(), e.position.y.into()), Instant::now(), active, cx);
                    window.prevent_default();
                }),
            )
            .on_click(cx.listener(|this, e: &ClickEvent, _, cx| {
                // One that a screen reader makes. The pointer's was seen to when it let go.
                if !matches!(e, ClickEvent::Mouse(_)) && this.listening_interactive() {
                    this.transport(Transport::Toggle, cx);
                }
            }))
            .into_any_element()
    }
}

/// Where the wave is when the pointer has it, without a step from line to line.
fn under(plan: &Plan, y: f32, lines: usize) -> f32 {
    ((y - plan.zone.0) / plan.pitch(lines) + 0.35).clamp(0.0, lines as f32)
}

/// How a sheet is stretched for a window that has another size than it was painted for.
fn fit(plan: &Plan, sheet: &Sheet) -> (f32, f32) {
    (plan.w * sheet.plan.scale / sheet.size.0, plan.h / sheet.plan.h)
}

/// The parts of a sheet that are there while it comes: from where to where, in device
/// pixels, and how much of each is seen.
fn coming(sheet: &Sheet, turn: &Turn, fit: (f32, f32)) -> Vec<(f32, f32, f32)> {
    let n = sheet.ruled.lines();
    let per = n.div_ceil(STEPS);
    let (plan, tall) = (&sheet.plan, sheet.size.1 * fit.1);
    let y = |line: usize| (plan.zone.0 + line as f32 * plan.pitch(n)) * plan.scale * fit.1;
    let mut out: Vec<(f32, f32, f32)> = Vec::new();
    for first in (0..n).step_by(per) {
        let last = (first + per).min(n);
        let much = turn.seen((first + last) as f32 / 2.0, n);
        let (from, to) = (if first == 0 { 0.0 } else { y(first) }, if last == n { tall } else { y(last) });
        match out.last_mut() {
            // What is all there is one piece.
            Some(part) if part.2 == much && part.1 == from => part.1 = to,
            _ if much > 0.0 => out.push((from, to, much)),
            _ => {}
        }
    }
    out
}

/// A stretch of a crest that is lit, from one light at its left end to another at its
/// right. It has a shade under it, which is all that is seen of it where it is as `bright`
/// as itself.
fn paint_light(window: &mut Window, along: &[Point<Pixels>], light: (f32, f32), u: f32, bright: f32) {
    let shade = 0.24 + 0.46 * step(0.4, 0.9, bright);
    for (wide, hue, much) in [(3.6 * u, BLACK, shade), (1.3 * u, LIGHT, 0.95)] {
        let mut path = PathBuilder::stroke(px(wide));
        path.move_to(along[0]);
        along[1..].iter().for_each(|p| path.line_to(*p));
        if let Ok(path) = path.build() {
            let end = |light: f32, at: f32| linear_color_stop(hue.opacity(much * light), at);
            window.paint_path(path, linear_gradient(90.0, end(light.0, 0.0), end(light.1, 1.0)));
        }
    }
}

/// The point where the music is: a light in the dark, and where it is `bright` a ring.
fn paint_mark(window: &mut Window, at: Point<Pixels>, u: f32, seen: f32, bright: f32) {
    let r = 3.0 * u;
    let core = Bounds::centered_at(at, size(px(2.0 * r), px(2.0 * r)));
    let bright = step(0.35, 0.7, bright);
    let halo = [
        shadow(LIGHT.opacity(0.55 * (1.0 - bright) * seen), 0.0, 9.0 * u, 3.0 * u, false),
        shadow(BLACK.opacity((0.62 + 0.3 * bright) * seen), 0.0, 2.4 * u, (1.2 + 1.4 * bright) * u, false),
    ];
    window.paint_drop_shadows(core, Corners::all(px(r)), &halo);
    window.paint_quad(dot(at, r, LIGHT.opacity(seen)));
}

fn dot(at: Point<Pixels>, r: f32, hue: Hsla) -> PaintQuad {
    fill(Bounds::centered_at(at, size(px(2.0 * r), px(2.0 * r))), hue).corner_radii(px(r))
}

const BLACK: Hsla = Hsla { h: 0.0, s: 0.0, l: 0.0, a: 1.0 };
/// The light of the music: white, and a little warm.
const LIGHT: Hsla = Hsla { h: 0.11, s: 1.0, l: 0.95, a: 1.0 };

/// `title` on two lines, if it fits there.
fn two_lines(title: &str, look: &Look, room: f32, window: &Window) -> Option<Vec<Line>> {
    // What is no title at all has thousands of breaks, and to try each takes its time.
    if full_line(title, look, window).width() > 2.2 * room {
        return None;
    }
    let fits = |text: &str| Some(full_line(text, look, window)).filter(|l| l.width() <= room);
    // The last break whose first half fits leaves the least for the second.
    let breaks: Vec<usize> = title.match_indices(' ').map(|(i, _)| i).collect();
    breaks.into_iter().rev().find_map(|i| Some(vec![fits(&title[..i])?, fits(&title[i + 1..])?]))
}

/// Between the name and the edge of the window.
fn margin(plan: &Plan) -> f32 {
    let base = if plan.w >= 760.0 { 32.0 } else if plan.w < 530.0 { 14.0 } else { 20.0 };
    base * plan.u
}

/// The name of the song where the playbar was, on a soft patch of the ground. The
/// cover around it ends in its own edge.
fn name_element(name: &Rc<Name>, plan: &Plan, ground: Hsla, inks: [Hsla; 2], shown: f32) -> AnyElement {
    let (name, u, left) = (name.clone(), plan.u, margin(plan));
    let gap = 2.0 * u;
    let tall = name.lines.iter().map(Line::height).sum::<f32>() + gap + name.artist.height();
    let wide = name.lines.iter().chain([&name.artist]).map(Line::width).fold(0.0, f32::max);
    let top = plan.h - if plan.w < 760.0 { 24.0 } else { 34.0 } * u - tall;
    let words = layer_with_app(move |_, window, cx| {
        let at = Bounds { origin: point(px(0.0), px(top)), size: size(px(left + wide), px(tall)) };
        window.paint_drop_shadows(at, Corners::default(), &[shadow(ground.opacity(0.92), 0.0, 16.0 * u, 12.0 * u, false)]);
        let mut y = top;
        for line in &name.lines {
            line.paint(window.pixel_snap_point(point(px(left), px(y))), inks[0], window, cx);
            y += line.height();
        }
        name.artist.paint(window.pixel_snap_point(point(px(left), px(y + gap))), inks[1], window, cx);
    });
    div().absolute().size_full().opacity(shown).child(words).into_any_element()
}

#[cfg(test)]
mod tests;
