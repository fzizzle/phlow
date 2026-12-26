//! The deck at the bottom: where its parts go, what time it is, and what a held
//! rail asks the engine for. Nothing here paints; see `root/player.rs`.

use std::time::{Duration, Instant};

use phlow_audio::{PREVIEW_CLEAR_MS, PlaybackStatus, QueueKey};

use crate::header::Rect;
use crate::layout::{Frame, SizeClass};

/// Size of a button's target, and height of a rail's.
pub const HIT: f32 = 44.0;
pub const RAIL: f32 = 24.0;
/// Sizes of the transport's icons: Play, then Previous and Next.
pub const PLAY_ICON: f32 = 28.0;
pub const SKIP_ICON: f32 = 23.0;
/// Width of the volume rail in the deck.
pub const VOLUME_WIDTH: f32 = 96.0;

/// Below this window width the deck has no Previous and no artist line.
const NARROW: f32 = 380.0;
/// From this window width on the deck has room for the volume rail.
const VOLUME_FROM: f32 = 980.0;
/// Shortest time between two frames that only move the progress bar.
const SHORTEST: Duration = Duration::from_micros(6250);

// -------------------------------------------------------------------- geometry

/// The deck's panel and what it has room for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Deck {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
    pub thumb: f32,
    pub radius: f32,
    pub previous: bool,
    pub speaker: bool,
    pub volume: bool,
    pub seek_width: f32,
    pub labels_width: f32,
}

/// Padding at the sides, between columns, between the record and its labels,
/// and left free after the labels.
struct Gaps {
    side: f32,
    column: f32,
    record: f32,
    reserve: f32,
}

fn gaps(class: SizeClass) -> Gaps {
    match class {
        SizeClass::Compact => Gaps { side: 12.0, column: 8.0, record: 8.0, reserve: 4.0 },
        SizeClass::Wide => Gaps { side: 16.0, column: 16.0, record: 12.0, reserve: 4.0 },
    }
}

pub fn deck(f: &Frame) -> Deck {
    let g = gaps(f.class);
    let inner = (f.player_w - 2.0 * g.side).max(0.0);
    let wide = f.class == SizeClass::Wide;
    let previous = wide || f.w >= NARROW;
    let (thumb, radius, seek_width, record) = if wide {
        let centre = (0.34 * f.w).min(420.0);
        (52.0, 18.0, centre, (inner - centre - 2.0 * g.column) / 2.0)
    } else {
        let transport = if previous { 3.0 } else { 2.0 } * HIT;
        (40.0, 16.0, inner, inner - transport - 2.0 * HIT - 3.0 * g.column)
    };
    Deck {
        left: (f.w - f.player_w) / 2.0,
        top: f.player_top,
        width: f.player_w,
        height: f.player_h,
        thumb,
        radius,
        previous,
        speaker: wide,
        volume: wide && f.w >= VOLUME_FROM,
        seek_width,
        labels_width: (record - thumb - g.record - g.reserve).max(0.0),
    }
}

/// Where every part of the deck goes, in window coordinates. Buttons are their
/// 44 px targets, rails their 24 px ones, labels the room they have.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Parts {
    pub thumb: Rect,
    pub title: Rect,
    pub subtitle: Option<Rect>,
    pub previous: Option<Rect>,
    pub play: Rect,
    pub next: Rect,
    pub seek: Rect,
    pub speaker: Option<Rect>,
    pub volume: Option<Rect>,
    pub queue: Rect,
    pub expand: Rect,
}

pub fn parts(f: &Frame) -> Parts {
    let (d, g) = (deck(f), gaps(f.class));
    let (left, right) = (d.left + g.side, d.left + d.width - g.side);
    // Centres of the first row, of the rail, of the record and of the utilities.
    let (row, rail, record, tools, title_h, artist_h, between) = match f.class {
        SizeClass::Compact => (d.top + 34.0, d.top + 72.0, d.top + 34.0, d.top + 34.0, 20.0, 18.0, 0.0),
        SizeClass::Wide => (d.top + 28.0, d.top + 62.0, d.top + 40.0, d.top + 40.0, 22.0, 20.0, 8.0),
    };
    let hit = |x: f32, middle: f32| Rect { x, y: middle - HIT / 2.0, w: HIT, h: HIT };
    let bar = |x: f32, middle: f32, w: f32| Rect { x, y: middle - RAIL / 2.0, w, h: RAIL };

    let expand = hit(right - HIT, tools);
    let queue = hit(expand.x - if d.speaker { 4.0 } else { g.column } - HIT, tools);
    let volume = d.volume.then(|| bar(queue.x - 12.0 - VOLUME_WIDTH, tools, VOLUME_WIDTH));
    let speaker = d.speaker.then(|| hit(volume.map_or(queue.x, |v| v.x) - 4.0 - HIT, tools));

    let step = HIT + between;
    let previous_x = match f.class {
        SizeClass::Compact => queue.x - g.column - 3.0 * HIT,
        SizeClass::Wide => d.left + d.width / 2.0 - HIT / 2.0 - step,
    };
    let seek_x = if d.speaker { d.left + (d.width - d.seek_width) / 2.0 } else { left };

    let subtitle = d.previous;
    let labels_x = left + d.thumb + g.record;
    let labels_h = title_h + if subtitle { artist_h } else { 0.0 };
    let label = |y: f32, h: f32| Rect { x: labels_x, y: record - labels_h / 2.0 + y, w: d.labels_width, h };
    Parts {
        thumb: Rect { x: left, y: record - d.thumb / 2.0, w: d.thumb, h: d.thumb },
        title: label(0.0, title_h),
        subtitle: subtitle.then(|| label(title_h, artist_h)),
        previous: d.previous.then(|| hit(previous_x, row)),
        play: hit(previous_x + step, row),
        next: hit(previous_x + 2.0 * step, row),
        seek: bar(seek_x, rail, d.seek_width),
        speaker,
        volume,
        queue,
        expand,
    }
}

/// How thick the edge of the band is, which is the song from end to end.
pub const EDGE: f32 = 6.0;
/// Play on the band: its width and height, in a wide window and a compact one.
const BLOCK: [(f32, f32); 2] = [(64.0, 56.0), (56.0, 40.0)];

/// The deck in flat: a band across the window down to its bottom, whose upper
/// edge is the song. It takes no more height than the deck of glass, so nothing
/// else moves.
pub fn band(f: &Frame) -> Rect {
    let top = deck(f).top;
    Rect { x: 0.0, y: top, w: f.w, h: f.h - top }
}

/// Where every part goes on the [`band`]. The cover fills it from top to bottom
/// at the left edge of the window. The controls stand in the order of [`parts`].
pub fn band_parts(f: &Frame) -> Parts {
    let (d, b) = (deck(f), band(f));
    let side = b.h - EDGE;
    let thumb = Rect { x: 0.0, y: b.y + EDGE, w: side, h: side };
    let seek = Rect { x: 0.0, y: b.y - RAIL / 2.0, w: f.w, h: RAIL };
    let hit = |x: f32, middle: f32| Rect { x, y: middle - HIT / 2.0, w: HIT, h: HIT };
    let wide = f.class == SizeClass::Wide;
    let (block, middle) = if wide { (BLOCK[0], thumb.y + side / 2.0) } else { (BLOCK[1], b.y + b.h - 8.0 - HIT / 2.0) };
    // The signs of the outer buttons are in line with the words, not their targets.
    let sign = |icon: f32| (HIT - icon) / 2.0;
    let left = side + if wide { 20.0 } else { 12.0 };
    let gap = if wide { 8.0 } else { 0.0 };

    let first = if wide { f.w / 2.0 - block.0 / 2.0 - gap - HIT } else { left - sign(SKIP_ICON) };
    let previous = d.previous.then(|| hit(first, middle));
    let play = Rect {
        x: if d.previous { first + HIT + gap } else { left },
        y: middle - block.1 / 2.0,
        w: block.0,
        h: block.1,
    };
    let next = hit(play.x + play.w + gap, middle);

    let expand = hit(f.w - if wide { f.header_inset() - 11.0 } else { 4.0 } - HIT, middle);
    let queue = hit(expand.x - if wide { 4.0 } else { 0.0 } - HIT, middle);
    let volume = d.volume.then(|| Rect { x: queue.x - 12.0 - VOLUME_WIDTH, y: middle - RAIL / 2.0, w: VOLUME_WIDTH, h: RAIL });
    let speaker = d.speaker.then(|| hit(volume.map_or(queue.x, |v| v.x) - 4.0 - HIT, middle));

    // In a compact window the words have a line of their own over the controls.
    let (title_h, artist_h) = if wide { (22.0, 20.0) } else { (20.0, 18.0) };
    let (top, end) =
        if wide { (middle - (title_h + artist_h) / 2.0, first - 24.0) } else { (thumb.y + 8.0, f.w - 16.0) };
    let label = |y: f32, h: f32| Rect { x: left, y: top + y, w: (end - left).clamp(0.0, 560.0), h };
    Parts {
        thumb,
        title: label(0.0, title_h),
        subtitle: Some(label(title_h, artist_h)),
        previous,
        play,
        next,
        seek,
        speaker,
        volume,
        queue,
        expand,
    }
}

/// Widths of the artist and the album under the song.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Links {
    pub artist: f32,
    pub album: Option<f32>,
}

/// The largest part of the line a long artist takes from a long album.
const ARTIST_SHARE: f32 = 0.62;
/// Less of the album than this many ems says nothing.
const ALBUM_LEAST: f32 = 1.6;

/// Shares `width` between an artist, a `dash` and an album that would like to
/// be as wide as given. `em` is the size of their letters.
pub fn links(class: SizeClass, width: f32, artist: f32, dash: f32, album: f32, em: f32) -> Links {
    let width = width.max(0.0);
    let alone = Links { artist: artist.min(width), album: None };
    if class == SizeClass::Compact {
        return alone;
    }
    let artist = artist.min((ARTIST_SHARE * width).max(width - dash - album));
    let room = width - artist - dash;
    if room < album.min(ALBUM_LEAST * em) {
        return alone;
    }
    Links { artist, album: Some(album.min(room)) }
}

// -------------------------------------------------------------------- the clock

/// Where the song is at `at`, from the last status. Never past its end.
pub fn extrapolate(s: &PlaybackStatus, at: Instant) -> u64 {
    let since = if s.playing { at.saturating_duration_since(s.at).as_millis() as u64 } else { 0 };
    let now = s.position_ms.saturating_add(since);
    if s.duration_ms > 0 { now.min(s.duration_ms) } else { now }
}

/// Seconds into the song as heard at `at`, for pictures that go with the sound. `sent` is where
/// a seek is still going, in ms. What was heard last stays while paused.
pub fn heard(s: &PlaybackStatus, sent: Option<u64>, at: Instant) -> f64 {
    let passed = if s.playing { at.saturating_duration_since(s.at) } else { Duration::ZERO };
    let now = match sent {
        Some(ms) => ms as f64 / 1000.0,
        None => s.position_ms as f64 / 1000.0 + passed.as_secs_f64(),
    };
    let now = if s.duration_ms > 0 { now.min(s.duration_ms as f64 / 1000.0) } else { now };
    (now - s.delay.as_secs_f64()).max(0.0)
}

/// How long the progress bar takes for one device pixel, or `None` when it
/// stands still.
pub fn next_redraw(duration_ms: u64, bar_device_px: f32) -> Option<Duration> {
    if duration_ms == 0 || !bar_device_px.is_finite() || bar_device_px <= 0.0 {
        return None;
    }
    Some(Duration::from_secs_f64(duration_ms as f64 / 1000.0 / bar_device_px as f64).max(SHORTEST))
}

/// Device pixels of a bar `rail` long that are filled at `ms`.
pub fn filled(ms: u64, duration_ms: u64, rail: u32) -> u64 {
    if duration_ms == 0 {
        return 0;
    }
    (ms.min(duration_ms) as u128 * rail as u128 / duration_ms as u128) as u64
}

/// The pixel the bar is on at `now`, and when the next one starts. `None` when
/// none will: paused, at the end, or of unknown length. The moment follows from
/// the status alone, not from when it is asked for.
pub fn next_pixel(s: &PlaybackStatus, rail: u32, now: Instant) -> Option<(u64, Instant)> {
    let interval = next_redraw(s.duration_ms, rail as f32)?;
    let at = extrapolate(s, now);
    if !s.playing || at >= s.duration_ms {
        return None;
    }
    let pixel = filled(at, s.duration_ms, rail);
    let starts = ((pixel as u128 + 1) * s.duration_ms as u128).div_ceil(rail as u128) as u64;
    let starts = moment(s, starts);
    // A short song passes several pixels in a frame.
    Some((pixel, if interval > SHORTEST { starts } else { starts.max(now + SHORTEST) }))
}

/// When a playing song gets to `ms`.
fn moment(s: &PlaybackStatus, ms: u64) -> Instant {
    s.at + Duration::from_millis(ms.saturating_sub(s.position_ms))
}

/// The next whole second of a playing song: where it is now, and when it starts.
/// The seconds of a song of unknown length go on.
pub fn next_second(s: &PlaybackStatus, now: Instant) -> Option<(u64, Instant)> {
    next_beat(s, 1000, now)
}

/// The same for the beats of a playing song, each `beat` milliseconds long.
pub fn next_beat(s: &PlaybackStatus, beat: u64, now: Instant) -> Option<(u64, Instant)> {
    let at = extrapolate(s, now);
    if !s.playing || (s.duration_ms > 0 && at >= s.duration_ms) {
        return None;
    }
    let count = at / beat;
    Some((count, moment(s, (count + 1) * beat)))
}

/// Beats that a bar as wide as the window goes on by, in milliseconds. Each is a
/// whole part of a second, so its figures change with one of them.
const BEATS: [u64; 7] = [1000, 500, 250, 200, 125, 100, 50];
/// The furthest such a bar goes at once, in logical pixels.
const STRIDE: f64 = 2.5;

/// The beat of a bar `rail` logical pixels long. The whole window is drawn again
/// each time it goes on. Use the longest whole fraction of a second
/// within the existing travel limit. Short tracks still use individual pixels.
pub fn beat(duration_ms: u64, rail: u32) -> Option<u64> {
    if rail == 0 {
        return None;
    }
    let pixel = duration_ms as f64 / f64::from(rail);
    BEATS.into_iter().find(|beat| *beat as f64 <= STRIDE * pixel)
}

/// What the last frame showed of the time: its song, the bar's length and
/// filled pixels, and the second if one is written out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pixel {
    pub key: QueueKey,
    pub rail: u32,
    pub pixel: u64,
    pub second: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tick {
    /// The timer that runs is the right one, or nothing has changed.
    Keep,
    /// Replace the timer by one for this moment.
    Arm(Instant),
    /// Nothing will move.
    Stop,
}

/// Decides when the one progress timer is started. A frame that shows the same
/// pixel as the last leaves it alone, so however many come it is neither put
/// off nor doubled.
#[derive(Debug, Default)]
pub struct Ticker {
    armed: Option<(Pixel, Instant)>,
}

impl Ticker {
    /// `wanted` is what this frame shows and when that ends.
    pub fn next(&mut self, wanted: Option<(Pixel, Instant)>, now: Instant) -> Tick {
        let Some((pixel, ends)) = wanted else {
            self.armed = None;
            return Tick::Stop;
        };
        if self.armed.is_some_and(|(p, at)| p == pixel && now < at) {
            return Tick::Keep;
        }
        self.armed = Some((pixel, ends));
        Tick::Arm(ends)
    }
}

// -------------------------------------------------------------------- rails

/// The part of a rail left of `x`, from 0 to 1.
pub fn rail_level(x: f32, left: f32, width: f32) -> Option<f32> {
    let level = (x - left) / width;
    (width > 0.0 && level.is_finite()).then(|| level.clamp(0.0, 1.0))
}

/// The place in the song under `x`.
pub fn seek_ms(x: f32, left: f32, width: f32, duration_ms: u64) -> Option<u64> {
    if duration_ms == 0 {
        return None;
    }
    let level = rail_level(x, left, width)?;
    Some((level as f64 * duration_ms as f64).round() as u64)
}

/// Shortest time between two coarse seeks of a drag, and between the steps of a
/// held key.
pub const COARSE_EVERY: Duration = Duration::from_millis(80);
/// A coarse seek goes no closer to the song's end than this, and the engine sees to
/// the same where the song ends before its file says, and tells where that is. At the
/// end itself it would go on to the next song while the rail is still held.
const CLEAR_MS: u64 = PREVIEW_CLEAR_MS;
/// A rail held for so long that the song has only this left is sent back.
const SPARE_MS: u64 = 400;
/// How long the bar stays where it was let go without an answer from the engine.
const PATIENCE: Duration = Duration::from_millis(1500);
/// A seek lands on a whole packet, this close to where it was sent.
const NEAR_MS: u64 = 1000;

/// One seek for the engine. The last of a gesture is precise and gets confirmed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SeekTo {
    pub key: QueueKey,
    pub ms: u64,
    pub last: bool,
}

/// The pointer on the rail.
#[derive(Clone, Copy, Debug)]
struct Held {
    key: QueueKey,
    ms: u64,
    /// Where the song was when the rail was pressed.
    origin: u64,
    /// Where the song ends: as its file says, until the engine knows better.
    end: u64,
    /// What the engine was last sent to, and when.
    sent: Option<(u64, Instant)>,
    /// When it may be sent somewhere again.
    due: Instant,
    /// Whether the song plays, and when, playing on from there, it is nearly over.
    playing: bool,
    over: Instant,
}

impl Held {
    /// Where a coarse seek goes for the place that is shown.
    fn goal(&self) -> u64 {
        self.ms.min(self.end.saturating_sub(CLEAR_MS))
    }

    /// When the next one goes out. A song that stands still stays where it was sent.
    fn wake(&self) -> Option<Instant> {
        match self.sent {
            Some((ms, _)) if ms == self.goal() => self.playing.then_some(self.over),
            _ => Some(self.due),
        }
    }

    /// The song was at `at` by `then`. It is not sent back before another seek may go out,
    /// which counts from the last one: a status is no reason to put it off.
    fn runs_from(&mut self, at: u64, then: Instant) {
        let left = Duration::from_millis(self.end.saturating_sub(at).saturating_sub(SPARE_MS));
        self.over = (then + left).max(self.due);
    }

    /// The song ends at `end`. If the engine was sent past the last place before that, it
    /// went there.
    fn ends(&mut self, end: u64) {
        self.end = end;
        let last = end.saturating_sub(CLEAR_MS);
        self.sent = self.sent.map(|(ms, then)| (ms.min(last), then));
    }
}

/// A precise seek on its way.
#[derive(Clone, Copy, Debug)]
struct Awaited {
    key: QueueKey,
    ms: u64,
    /// When it goes out, if a key was too quick for the one before.
    due: Option<Instant>,
    sent: Instant,
}

/// A change of place in one occurrence of a song, from the press to the
/// engine's answer. It never reaches another occurrence: [`Self::current`] drops
/// it as soon as one is playing.
#[derive(Debug, Default)]
pub struct Seek {
    held: Option<Held>,
    awaited: Option<Awaited>,
    /// Where the engine found that a song really ends. That does not change.
    ends: Option<(QueueKey, u64)>,
}

impl Seek {
    pub fn held(&self) -> bool {
        self.held.is_some()
    }

    /// The place to show for `key` instead of where the song is.
    pub fn shown(&self, key: QueueKey) -> Option<u64> {
        let held = self.held.filter(|h| h.key == key).map(|h| h.ms);
        held.or_else(|| self.awaited.filter(|a| a.key == key).map(|a| a.ms))
    }

    /// The rail was pressed at `ms` while the song was at `origin`, of `end` by its file.
    pub fn press(&mut self, key: QueueKey, ms: u64, origin: u64, end: u64, playing: bool, now: Instant) {
        self.awaited = None;
        let end = self.ends.filter(|(of, _)| *of == key).map_or(end, |(_, end)| end);
        let due = now + COARSE_EVERY;
        self.held = Some(Held { key, ms, origin, end, sent: None, due, playing, over: due });
    }

    /// The pointer went to `ms`.
    pub fn drag(&mut self, ms: u64, now: Instant) -> Option<SeekTo> {
        self.held.as_mut()?.ms = ms;
        self.tick(now)
    }

    /// The button came up at `ms`.
    pub fn release(&mut self, ms: u64, now: Instant) -> Option<SeekTo> {
        let held = self.held.take()?;
        Some(self.send(held.key, ms, now))
    }

    /// The gesture is off: the song goes back to where it was, if the engine
    /// had followed.
    pub fn cancel(&mut self, now: Instant) -> Option<SeekTo> {
        let held = self.held.take()?;
        held.sent.map(|_| self.send(held.key, held.origin, now))
    }

    /// A key asks for `ms`. The first press goes out at once, a held key no
    /// more often than a drag.
    pub fn step(&mut self, key: QueueKey, ms: u64, now: Instant) -> Option<SeekTo> {
        self.held = None;
        if let Some(a) = self.awaited.as_mut().filter(|a| a.key == key && now < a.sent + COARSE_EVERY) {
            a.ms = ms;
            a.due = Some(a.sent + COARSE_EVERY);
            return None;
        }
        Some(self.send(key, ms, now))
    }

    fn send(&mut self, key: QueueKey, ms: u64, now: Instant) -> SeekTo {
        self.awaited = Some(Awaited { key, ms, due: None, sent: now });
        SeekTo { key, ms, last: true }
    }

    /// What is due by now.
    pub fn tick(&mut self, now: Instant) -> Option<SeekTo> {
        if let Some(h) = &mut self.held
            && h.wake().is_some_and(|at| now >= at)
        {
            let goal = h.goal();
            (h.sent, h.due) = (Some((goal, now)), now + COARSE_EVERY);
            h.runs_from(goal, now);
            return Some(SeekTo { key: h.key, ms: goal, last: false });
        }
        match self.awaited {
            Some(Awaited { key, ms, due: Some(due), .. }) if now >= due => Some(self.send(key, ms, now)),
            Some(Awaited { due: None, sent, .. }) if now >= sent + PATIENCE => {
                self.awaited = None;
                None
            }
            _ => None,
        }
    }

    /// When [`Self::tick`] has something to do.
    pub fn next_wake(&self) -> Option<Instant> {
        match &self.held {
            Some(h) => h.wake(),
            None => self.awaited.map(|a| a.due.unwrap_or(a.sent + PATIENCE)),
        }
    }

    /// The engine finished a precise seek. Only the one waited for counts.
    pub fn confirmed(&mut self, key: QueueKey, ms: u64) {
        self.awaited = self.awaited.filter(|a| a.key != key || a.due.is_some() || a.ms.abs_diff(ms) > NEAR_MS);
    }

    /// The engine's word on what plays and where it is.
    pub fn heard(&mut self, s: &PlaybackStatus) {
        self.current(s.key);
        self.ends = s.key.zip(s.end_ms).or(self.ends);
        if let Some(h) = &mut self.held {
            h.playing = s.playing;
            if let Some(end) = s.end_ms {
                h.ends(end);
            }
            // What it said before it was sent there is about another place.
            if h.sent.is_some_and(|(_, then)| s.at >= then) {
                h.runs_from(s.position_ms, s.at);
            }
        }
    }

    /// `key` is playing now: nothing from another occurrence counts any more.
    pub fn current(&mut self, key: Option<QueueKey>) {
        self.held = self.held.filter(|h| Some(h.key) == key);
        self.awaited = self.awaited.filter(|a| Some(a.key) == key);
    }

    /// `key` failed, or was sent elsewhere by other means.
    pub fn drop_key(&mut self, key: QueueKey) {
        self.held = self.held.filter(|h| h.key != key);
        self.awaited = self.awaited.filter(|a| a.key != key);
    }
}

// -------------------------------------------------------------------- volume

/// The level a fresh start plays at.
const FIRST_LEVEL: f32 = 0.68;
/// The least that the speaker button brings back. The engine cubes the level, so
/// this is 49 dB below the loudest; a level of .05 would be 78 dB below it, which
/// nobody hears.
const LEAST_LEVEL: f32 = 0.15;

/// The volume to start with, and the one to remember for the next start. It is
/// what the user chose: a run silenced with `--mute` is not muted here.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SavedVolume {
    /// From 0 to 1.
    pub level: f32,
    pub muted: bool,
}

impl Default for SavedVolume {
    fn default() -> Self {
        Self { level: FIRST_LEVEL, muted: false }
    }
}

/// The app's own volume, as the slider shows it. The engine curves it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Volume {
    level: f32,
    /// The last level above zero it was left at.
    last: f32,
    muted: bool,
}

impl Default for Volume {
    fn default() -> Self {
        Self { level: FIRST_LEVEL, last: FIRST_LEVEL, muted: false }
    }
}

impl Volume {
    /// As it was left. From nothing, the speaker brings back the first level.
    pub fn restored(saved: SavedVolume) -> Self {
        let mut v = Self::default();
        v.set(saved.level);
        v.settle();
        v.mute(saved.muted);
        v
    }

    /// What to remember of it.
    pub fn to_save(&self) -> SavedVolume {
        SavedVolume { level: self.level, muted: self.muted }
    }

    pub fn level(&self) -> f32 {
        self.level
    }

    /// Whether the user muted it. The app may be silenced from outside as well.
    pub fn muted(&self) -> bool {
        self.muted
    }

    /// Whether it makes no sound: muted, or turned to zero.
    pub fn silent(&self) -> bool {
        self.muted || self.level == 0.0
    }

    pub fn percent(&self) -> u32 {
        (self.level * 100.0).round() as u32
    }

    /// The slider is at `level`. Moving it is meant to be heard.
    pub fn set(&mut self, level: f32) {
        if level.is_finite() {
            self.level = level.clamp(0.0, 1.0);
            self.muted = false;
        }
    }

    /// The level is where the user wants it, and what the speaker brings back once
    /// it is turned to nothing: the slider was let go, or is about to be moved.
    pub fn settle(&mut self) {
        if self.level > 0.0 {
            self.last = self.level;
        }
    }

    /// `by` whole percents more. A run of these counts as one change, so whoever
    /// starts one settles the level first.
    pub fn step(&mut self, by: i32) {
        self.set((self.percent() as i32 + by).clamp(0, 100) as f32 / 100.0);
    }

    pub fn mute(&mut self, muted: bool) {
        self.muted = muted;
    }

    /// The speaker button: silence, or the sound there was before it.
    pub fn toggle(&mut self) {
        if self.silent() {
            self.muted = false;
            if self.level == 0.0 {
                self.level = self.last.max(LEAST_LEVEL);
            }
        } else {
            self.muted = true;
        }
    }
}

// -------------------------------------------------------------------- failures

/// Whether an engine error is about the song's file, and not about the output.
pub fn fault_is_of_the_file(message: &str) -> bool {
    ["i/o error", "unsupported", "decode error"].iter().any(|kind| message.starts_with(kind))
}

/// An engine error in a few words, to stand in place of the artist, and in as
/// few as there are.
pub fn fault_words(message: &str) -> (&'static str, &'static str) {
    if !fault_is_of_the_file(message) {
        ("No sound output.", "No sound")
    } else if message.contains("os error 2)") {
        ("This file is missing.", "Missing")
    } else {
        ("Cannot play this song.", "Cannot play")
    }
}
