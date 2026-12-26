//! `--pose fling` and `--pose scrub`: how evenly frames come while the stack is
//! flicked, and while the pointer sweeps the colour strip.
//!
//! From the first record, ten seconds of either go through the window as the
//! mouse's own events. Flicks go one way, so every cover is new. A sweep goes
//! to the other end and back. Then the numbers are printed and the pose counts
//! as ready.
//!
//! `--pose long-title` brings the record with the longest title to the front
//! and cues the song with the longest one. `first` and `last` are the ends of
//! the stack.
//!
//! The poses about the deck play a song of one record while another is in
//! front: `playing`, `paused` and `muted`; `seeking` and `volume` with the
//! pointer holding a rail; `error` with a file that is not there, `skipped`
//! with such a file before the song that plays, and `no-sound` for a run that
//! cannot reach a sound server. `fling-playing` is `fling` while a song plays.
//!
//! `--pose scene` measures a listening view, see `listening::scene::run`.
//!
//! The poses about a list, the queue and the listening view are in `poses`; a
//! list is flung like the stack. What typing into search takes is in `typing`.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, Context, InputEvent, IntoElement, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Styled, Window, canvas, point, px,
};

use phlow_audio::{AudioCmd, QueueItem};

use super::{PhlowRoot, listening};
use super::player::Transport;
use super::poses::{self, Over, OverPart, Sought, flick};
use crate::cost::{self, Cost};
use crate::header::Rect;
use crate::layout::Frame;
use crate::stack::{MotionStyle, drag_unit};
use crate::state::queue_for_album;

/// How long a run goes on, unless it is told.
const RUN: f32 = 10.0;
/// A run begins this long after the launch at the earliest, so that whoever
/// started it has time to put the window in its place.
const PLACED: Duration = Duration::from_secs(3);
/// Without a frame for so long the window was out of sight. It is counted anew
/// from there, and said.
const AWAY_MS: f32 = 500.0;
/// A frame is in step if it comes within this of the one before, and dropped if
/// it takes two refreshes.
const TOLERANCE: f32 = 0.5;
/// One flick: the pointer moves for `PUSH` of every `CYCLE` seconds.
const CYCLE: f32 = 0.5;
const PUSH: f32 = 0.12;
/// Records the pointer covers in one push: as fast as a flick may be.
const REACH: f32 = 2.2;
/// Seconds of a sweep from one end of the strip to the other.
const SWEEP: f32 = 2.5;
/// One refresh at 160 Hz. A frame is on time within one and a half.
const REFRESH_MS: f32 = 6.25;
/// App work, in milliseconds, from which a frame is listed on its own, and how
/// many are.
const LONG: f32 = 6.0;
const LISTED: usize = 12;
const LISTED_LATE: usize = 40;

/// What the deck does in a pose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Playback {
    Playing,
    Paused,
    /// Cued, without ever having played.
    Cued,
    Muted,
    Seeking,
    Volume,
    /// A file that is not there.
    Missing,
    /// Such a file came before the song that plays.
    Skipped,
    /// No sound server.
    Unheard,
    /// Plays from the start while something else is measured.
    Along,
}

/// The state of the deck that `pose` is about.
pub(super) fn playback(pose: &str) -> Option<Playback> {
    Some(match pose {
        "playing" => Playback::Playing,
        "paused" => Playback::Paused,
        "long-title" => Playback::Cued,
        "muted" => Playback::Muted,
        "seeking" => Playback::Seeking,
        "volume" => Playback::Volume,
        "error" => Playback::Missing,
        "skipped" => Playback::Skipped,
        "no-sound" => Playback::Unheard,
        "fling-playing" | listening::SCENE_POSE => Playback::Along,
        _ if matches!(poses::posed_search(pose), Some((_, Sought::Under))) => Playback::Along,
        _ => match poses::posed_over(pose) {
            Some((Over::Keys, part)) if part != OverPart::Queue => return None,
            Some((_, OverPart::Fling)) => Playback::Cued,
            Some((_, OverPart::Under)) => Playback::Along,
            Some(_) => Playback::Playing,
            None => return (poses::posed(pose)?.1 == poses::Part::Playing).then_some(Playback::Playing),
        },
    })
}

/// Entries in the queue of a pose about it, and of one that flings it.
const QUEUED: (usize, usize) = (60, 10_000);

/// How far a pose about the deck has come.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Stage {
    #[default]
    Waiting,
    Asked,
    Heard,
    There,
}

/// How far into its song a pose about the deck is, and where it holds a rail.
const POSED_AT: f64 = 0.37;
const HELD_AT: f32 = 0.62;

#[derive(Default)]
pub(super) enum Probe {
    #[default]
    Off,
    /// Waiting to settle on the first record.
    Armed,
    Running(Run),
    Done,
}

pub(super) struct Run {
    /// When it started, and since when it counts.
    began: Instant,
    counts: Instant,
    last: Instant,
    down: bool,
    /// Whether a list is flung back to its top.
    up: bool,
    /// Whether the covers are flung back to the first record.
    back: bool,
    /// Milliseconds between frames, and the app work in each.
    refresh: f32,
    intervals: Vec<f32>,
    work: Vec<Work>,
    working: Rc<RefCell<Work>>,
    /// How long the thread had run when the newest frame began.
    ran: Duration,
    /// Faces drawn, and those still waiting for their cover.
    faces: usize,
    blank: usize,
}

/// The app's share of one frame.
#[derive(Clone, Copy, Default)]
struct Work {
    /// Milliseconds on the clock, and on a processor. The rest is waiting.
    wall: f32,
    cpu: f32,
    spent: Cost,
    /// Bytes of the images that it painted for the first time.
    fresh: usize,
}

/// The time of day, for what another program did at its own.
pub(super) fn unix_ms() -> u128 {
    std::time::SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default().as_millis()
}

fn ms(t: Duration) -> f32 {
    t.as_secs_f32() * 1000.0
}

pub(super) fn summary(name: &str, mut ms: Vec<f32>) -> String {
    if ms.is_empty() {
        return format!("{name}: none");
    }
    ms.sort_by(f32::total_cmp);
    let at = |q: f32| ms[((ms.len() - 1) as f32 * q).round() as usize];
    format!("{name}: median {:.2} ms, p99 {:.2} ms, max {:.2} ms", at(0.5), at(0.99), at(1.0))
}

/// How evenly frames came, against the limit in `qa/README.md`.
#[derive(Debug, PartialEq)]
struct Pace {
    refresh: f32,
    in_step: f32,
    dropped: usize,
    share_dropped: f32,
}

fn pace(intervals: &[f32], refresh: f32) -> Pace {
    let share = |n: usize| 100.0 * n as f32 / intervals.len().max(1) as f32;
    let dropped = intervals.iter().filter(|ms| **ms > refresh * 2.0).count();
    let in_step = intervals.iter().filter(|ms| (**ms - refresh).abs() <= TOLERANCE).count();
    Pace { refresh, in_step: share(in_step), dropped, share_dropped: share(dropped) }
}

impl Pace {
    fn says(&self) -> String {
        let verdict = if self.in_step >= 99.0 && self.share_dropped < 0.5 { "PASS" } else { "FAIL" };
        let (from, to) = (self.refresh - TOLERANCE, self.refresh + TOLERANCE);
        let dropped_ms = self.refresh * 2.0;
        format!(
            "{verdict}: {:.2}% within {from} to {to} ms, {} over {dropped_ms} ms ({:.2}%)",
            self.in_step, self.dropped, self.share_dropped
        )
    }
}

impl PhlowRoot {
    /// For the poses about one record: whether it is in front. Brings it there
    /// if not.
    pub(super) fn pose_album(&mut self, now: Instant, window: &Window) -> bool {
        let order = self.browse.order(&self.snap);
        let length = |slot: &usize| order.album(*slot).map_or(0, |a| self.snap.albums[a as usize].title.chars().count());
        let slots = 0..order.len();
        let wanted = match self.pose.as_deref() {
            Some("long-title" | "hint-title") => slots.rev().max_by_key(length),
            Some("first") => slots.min(),
            Some("last") => slots.max(),
            _ => None,
        };
        let Some(slot) = wanted.filter(|slot| self.stack.nearest() != Some(*slot)) else { return true };
        self.stack.go_to(slot, MotionStyle::Off, now);
        window.request_animation_frame();
        false
    }

    /// For the poses about the deck: whether it shows what the pose is about.
    /// Takes the next step towards that if not.
    pub(super) fn stage_playback(&mut self, f: &Frame, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(playback) = self.pose.as_deref().and_then(playback) else { return true };
        let (key, fault) = (self.player.key(), self.player.fault().is_some());
        let held = match playback {
            Playback::Seeking => Some(self.deck_parts(f).seek),
            Playback::Volume => self.deck_parts(f).volume,
            _ => None,
        };
        match self.stage {
            // The window loses the keyboard once it is placed, and with it the pointer.
            Stage::There => match held.filter(|_| !self.player.held()) {
                Some(rail) => Self::hold_rail(rail, window, cx),
                None => return true,
            },
            Stage::Waiting => {
                if matches!(self.list_pose(), Some((poses::Posed::Songs, _))) {
                    if self.play_in_view(cx) {
                        (self.posed_key, self.stage) = (key, Stage::Asked);
                    }
                    window.request_animation_frame();
                    return false;
                }
                let Some((album, song)) = self.posed_song(playback) else { return true };
                let mut items = queue_for_album(&self.snap, album, &mut 0);
                let mut start = song;
                if playback == Playback::Missing {
                    items = vec![items.swap_remove(song)];
                    items[0].path = Path::new("/nowhere/song.mp3").into();
                    start = 0;
                } else if playback == Playback::Skipped {
                    start = song.saturating_sub(1);
                    items[start].path = Path::new("/nowhere/song.mp3").into();
                }
                match self.over_pose() {
                    Some((_, OverPart::End)) => items.truncate(song + 1),
                    Some((_, part)) => self.queue_more(&mut items, album, part == OverPart::Fling),
                    None if self.pose.as_deref() == Some(listening::SCENE_POSE) => {
                        (items, start) = (self.queue_in_turn(items, song, album), 0);
                    }
                    None => {}
                }
                self.browse.mark_explicit_playback();
                self.send_queue(AudioCmd::Replace { items, start, play: playback != Playback::Cued });
                self.posed_key = key;
                self.stage = Stage::Asked;
            }
            // The song that was cued at the start may still be there.
            Stage::Asked if key.is_none() || key == self.posed_key => {}
            Stage::Asked => match playback {
                Playback::Missing | Playback::Unheard if fault => self.stage = Stage::There,
                Playback::Missing | Playback::Unheard => {}
                Playback::Along if self.sounding => self.stage = Stage::There,
                _ if self.sounding || playback == Playback::Cued => {
                    let to = |_, end: u64| (end as f64 * POSED_AT) as u64;
                    self.step_seek(to, cx);
                    self.stage = Stage::Heard;
                }
                _ => {}
            },
            Stage::Heard if key.is_some_and(|key| self.player.seeking(key)) => {}
            Stage::Heard => {
                self.stage = Stage::There;
                match playback {
                    Playback::Paused => self.transport(Transport::Toggle, cx),
                    Playback::Muted => self.toggle_mute(cx),
                    _ => {}
                }
            }
        }
        window.request_animation_frame();
        false
    }

    /// The album and the song that a pose plays: one of a record with a cover
    /// that is not in front, long enough to stand still for a picture.
    fn posed_song(&self, playback: Playback) -> Option<(u32, usize)> {
        let order = self.browse.order(&self.snap);
        let albums = || (0..order.len()).filter_map(|slot| order.album(slot));
        let songs = |a: u32| self.snap.albums[a as usize].tracks.iter().map(|t| &self.snap.tracks[*t as usize]);
        if playback == Playback::Cued {
            let all = albums().flat_map(|a| songs(a).enumerate().map(move |(i, s)| (s.title.chars().count(), a, i)));
            return all.max_by_key(|(length, ..)| *length).map(|(_, a, i)| (a, i));
        }
        // A song between two others, so that all of the transport has a use.
        let front = self.browse.front(&self.snap);
        let long = |a: u32| songs(a).skip(1).position(|s| s.duration_ms > 60_000).map(|i| (a, i + 1));
        let others = || albums().filter(|a| Some(*a) != front);
        let covered = others().filter(|a| self.snap.albums[*a as usize].cover.is_some());
        let found = covered.filter_map(long).max_by_key(|(a, i)| self.snap.albums[*a as usize].tracks.len().min(i + 3));
        found.or_else(|| others().find_map(|a| songs(a).next().map(|_| (a, 0))))
    }

    /// Queues the albums after `album` too, around and around, until there are
    /// enough to look at, or to fling.
    fn queue_more(&self, items: &mut Vec<QueueItem>, album: u32, many: bool) {
        let enough = if many { QUEUED.1 } else { QUEUED.0 };
        let order = self.browse.order(&self.snap);
        let after = order.slot(album).map_or(0, |slot| slot + 1);
        let albums = (after..).map(|slot| order.album(slot % order.len().max(1)));
        // As many times around as it takes, as long as there are songs.
        for album in albums.take(enough).flatten() {
            if items.len() >= enough {
                break;
            }
            items.extend(queue_for_album(&self.snap, album, &mut 0));
        }
        items.truncate(enough);
    }

    /// `songs` of `album` from the one at `first` on, and the first song of another record between
    /// each two of them: every change brings another cover, and every other one a song with sound.
    fn queue_in_turn(&self, mut songs: Vec<QueueItem>, first: usize, album: u32) -> Vec<QueueItem> {
        let order = self.browse.order(&self.snap);
        let others = (0..order.len()).filter_map(|slot| order.album(slot)).filter(|other| *other != album);
        let others: Vec<_> = others.filter_map(|other| queue_for_album(&self.snap, other, &mut 0).into_iter().next()).collect();
        songs.rotate_left(first);
        if others.is_empty() {
            return songs;
        }
        let pairs = songs.into_iter().cycle().zip(others.into_iter().cycle());
        pairs.flat_map(|(song, other)| [song, other]).take(QUEUED.0).collect()
    }

    /// The pointer presses `rail` and goes along it, and stays there.
    fn hold_rail(rail: Rect, window: &mut Window, cx: &mut Context<Self>) {
        let y = px(rail.y + rail.h / 2.0);
        let (from, to) = (point(px(rail.x + rail.w * 0.4), y), point(px(rail.x + rail.w * HELD_AT), y));
        let (button, modifiers) = (MouseButton::Left, Modifiers::default());
        window.defer(cx, move |window, cx| {
            let down = MouseDownEvent { button, position: from, modifiers, click_count: 1, first_mouse: false };
            window.dispatch_event(down.to_platform_input(), cx);
            let along = MouseMoveEvent { position: to, pressed_button: Some(button), modifiers };
            window.dispatch_event(along.to_platform_input(), cx);
        });
    }

    /// Called by a frame that is otherwise ready for its picture. Returns
    /// whether the pose may be announced.
    pub(super) fn probe_ready(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.pose.as_deref() == Some(listening::SCENE_POSE) {
            return self.scene_run(window, cx);
        }
        let (over, sought) = (self.over_pose().map(|(_, part)| part), self.search_pose());
        if sought == Some(Sought::Typing) {
            return self.typing_ready(window, cx);
        }
        let list = over == Some(OverPart::Fling)
            || self.list_pose().is_some_and(|(_, part)| matches!(part, poses::Part::Fling | poses::Part::Scrub));
        let covers = over == Some(OverPart::Under)
            || sought == Some(Sought::Under)
            || matches!(self.pose.as_deref(), Some("fling" | "fling-playing" | "scrub"));
        if !list && !covers {
            return true;
        }
        let now = Instant::now();
        match self.probe {
            Probe::Off => {
                if list {
                    self.list_to_top();
                } else {
                    self.stack.go_to(0, MotionStyle::Off, now);
                }
                self.probe = Probe::Armed;
                window.request_animation_frame();
            }
            Probe::Armed if self.started.elapsed() < PLACED => window.request_animation_frame(),
            Probe::Armed => {
                println!("{}: flings from here", self.pose.as_deref().unwrap_or_default());
                cost::start();
                self.probe = Probe::Running(Run {
                    began: now,
                    counts: now,
                    last: now,
                    down: false,
                    up: false,
                    back: false,
                    refresh: window.refresh_interval(cx).map(ms).filter(|v| *v > 0.0).unwrap_or(REFRESH_MS),
                    intervals: Vec::with_capacity(2000),
                    work: Vec::with_capacity(2000),
                    working: Rc::default(),
                    ran: Duration::ZERO,
                    faces: 0,
                    blank: 0,
                });
                self.probe_next(window, cx);
                window.request_animation_frame();
            }
            Probe::Running(_) => {}
            Probe::Done => return true,
        }
        false
    }

    pub(super) fn probe_faces(&mut self, faces: usize, blank: usize) {
        if let Probe::Running(run) = &mut self.probe {
            run.faces += faces;
            run.blank += blank;
        }
    }

    /// Begins the app's share of a frame.
    pub(super) fn probe_begin(&mut self) {
        if let Probe::Running(run) = &mut self.probe {
            let _ = cost::take();
            run.ran = cost::thread_time();
        }
    }

    /// Ends the app's share of a frame that started at `since`: painted last.
    pub(super) fn probe_mark(&self, since: Instant) -> Option<AnyElement> {
        let Probe::Running(run) = &self.probe else { return None };
        let (working, ran, fresh) = (run.working.clone(), run.ran, self.covers.uploads());
        let done = move || {
            let cpu = ms(cost::thread_time().saturating_sub(ran));
            working.replace(Work { wall: ms(since.elapsed()), cpu, spent: cost::take(), fresh });
        };
        Some(canvas(|_, _, _| {}, move |_, _, _, _| done()).absolute().size_0().into_any_element())
    }

    /// Says when a theme that came while a pose runs was first seen, and when it
    /// had faded in. The times are of the frame after, so on the late side.
    pub(super) fn probe_theme(&mut self, now: Instant, window: &mut Window, cx: &mut Context<Self>) {
        let Some(begun) = self.recoloured else { return };
        let ended = !self.fade.active(now);
        if begun && !ended {
            return;
        }
        self.recoloured = (!ended).then_some(true);
        let what = if ended { "all there" } else { "first seen" };
        cx.on_next_frame(window, move |_, _, _| println!("theme: {what} at {}", unix_ms()));
    }

    /// For the poses of the listening view: how long after it opened each size
    /// of the large cover was on it.
    pub(super) fn probe_large(&mut self, now: Instant) {
        let showing = self.pose.is_some().then(|| self.player.cover()).flatten().filter(|_| self.listening());
        let Some(key) = showing else { return self.large = None };
        let side = self.queue.art.as_ref().map_or(0, |image| image.size(0).width.0);
        let (_, since, before) = self.large.filter(|(k, ..)| *k == key).unwrap_or((key, now, 0));
        if side != before {
            println!("listening: the large cover has {side} px, {:.0} ms after it was first wanted", ms(now - since));
        }
        self.large = Some((key, since, side));
    }

    fn probe_next(&self, window: &mut Window, cx: &mut Context<Self>) {
        cx.on_next_frame(window, move |this, window, cx| {
            // As large as it is now: it may be resized on the way.
            let size = window.viewport_size();
            let f = this.file_frame(this.frame_now(size.width.into(), size.height.into()));
            // Events go through the window, not from inside this view's update.
            let Some(events) = this.probe_frame(&f) else {
                // One more frame, to say that the pose is ready.
                cx.notify();
                return;
            };
            this.probe_next(window, cx);
            cx.notify();
            if matches!(this.over_pose(), Some((Over::Queue, _))) || this.search_pose().is_some() {
                // The sheet and search keep the pointer off the covers.
                events.iter().for_each(|e| this.pointer_on_covers(e, cx));
                return;
            }
            window.defer(cx, move |window, cx| {
                for e in events {
                    window.dispatch_event(e, cx);
                }
            });
        });
    }

    /// What the pointer does to the covers, whatever lies over them.
    fn pointer_on_covers(&mut self, e: &gpui::PlatformInput, cx: &mut Context<Self>) {
        use gpui::PlatformInput::{MouseDown, MouseMove, MouseUp};
        match e {
            MouseDown(e) => self.stack.press(e.position.x.into(), e.position.y.into(), Instant::now()),
            MouseMove(e) => self.rail_moved(e, cx),
            MouseUp(e) => self.rail_released(e, cx),
            _ => {}
        }
    }

    /// Notes one frame and returns the pointer events it brings.
    fn probe_frame(&mut self, f: &Frame) -> Option<Vec<gpui::PlatformInput>> {
        let (list, thumb) = (self.flung_list(f), self.scrubbed_list(f));
        let length = Duration::from_secs_f32(self._bench.as_ref().and_then(|b| b.seconds).unwrap_or(RUN));
        let (first, last) = (self.stack.target() == 0, self.stack.target() + 1 >= self.stack.len());
        let Probe::Running(run) = &mut self.probe else { return None };
        let now = Instant::now();
        let took = now.duration_since(run.last);
        if ms(took) > AWAY_MS {
            println!("out of sight for {:.0} ms, {:.1} s into the run: counted anew", ms(took), (run.last - run.began).as_secs_f32());
            run.intervals.clear();
            run.work.clear();
            (run.faces, run.blank, run.counts) = (0, 0, now);
        }
        run.intervals.push(ms(took));
        run.work.push(*run.working.borrow());
        run.last = now;
        let ran = now.duration_since(run.began);
        if let Some((list, top, end)) = list {
            let pushing = ran < length && ran.as_secs_f32() % CYCLE < PUSH;
            let lift = run.down && !pushing;
            if pushing && !run.down {
                // The list turns back at its ends.
                run.up = if run.up { !top } else { end };
            }
            run.down = pushing;
            if ran >= length && !lift {
                self.probe_report(f);
                return None;
            }
            return Some(if pushing || lift { vec![flick(list, run.up, took, lift)] } else { Vec::new() });
        }
        let along = 1.0 - ((ran.as_secs_f32() / SWEEP) % 2.0 - 1.0).abs();
        let (pushing, position) = if let Some(way) = thumb {
            (ran < length, point(px(way.x), px(way.y + along * way.h)))
        } else if self.pose.as_deref() == Some("scrub") {
            (ran < length, point(px((f.w - f.reading) / 2.0 + along * f.reading), px(f.index_top + 9.0)))
        } else {
            let t = ran.as_secs_f32() % CYCLE;
            let travel = (REACH * drag_unit(f.cover) as f32).min(f.w * 0.8);
            if !run.down {
                // The covers turn back at their ends.
                run.back = if run.back { !first } else { last };
            }
            let way = if run.back { -1.0 } else { 1.0 };
            let x = f.w / 2.0 + way * travel * (0.5 - t.min(PUSH) / PUSH);
            (t < PUSH && ran < length, point(px(x), px(f.art_top + f.cover / 2.0)))
        };
        let (button, modifiers) = (MouseButton::Left, Modifiers::default());
        let mut events = Vec::new();
        if pushing && !run.down {
            run.down = true;
            let down = MouseDownEvent { button, position, modifiers, click_count: 1, first_mouse: false };
            events.push(down.to_platform_input());
        } else if pushing {
            events.push(MouseMoveEvent { position, pressed_button: Some(button), modifiers }.to_platform_input());
        } else if run.down {
            run.down = false;
            events.push(MouseUpEvent { button, position, modifiers, click_count: 1 }.to_platform_input());
        }
        if ran >= length && events.is_empty() {
            self.probe_report(f);
            return None;
        }
        Some(events)
    }

    fn probe_report(&mut self, f: &Frame) {
        let Probe::Running(run) = std::mem::replace(&mut self.probe, Probe::Done) else { return };
        let pose = self.pose.as_deref().unwrap_or_default();
        // The first frames still belong to the rest before it.
        let intervals = run.intervals[1..].to_vec();
        let late = intervals.iter().filter(|ms| **ms > run.refresh * 1.5).count();
        let n = intervals.len().max(1);
        let seconds = run.counts.elapsed().as_secs_f32();
        let list = self.flung_list(f).is_some() || self.scrubbed_list(f).is_some();
        let at = if list { self.list_place() } else { format!("cover {}, to record {}", f.cover, self.stack.target()) };
        println!("{pose}: {}x{} logical, {n} frames in {seconds:.1} s, {at}", f.w, f.h);
        let pace = pace(&intervals, run.refresh);
        println!("{pose}: {}", summary("frame interval", intervals.clone()));
        println!("{pose}: {}", pace.says());
        println!("{pose}: {:.2}% within {:.2} ms ({late} late)", 100.0 * (n - late) as f32 / n as f32, run.refresh * 1.5);
        let work = &run.work[run.work.len().min(2)..];
        println!("{pose}: {}", summary("app work (render, layout, paint)", work.iter().map(|w| w.wall).collect()));
        println!("{pose}: {}", summary("of that on a processor", work.iter().map(|w| w.cpu).collect()));
        let long = || work.iter().enumerate().filter(|(_, w)| w.wall > LONG);
        // The first interval and the first two frames of work are left out above.
        let mut since = 0.0;
        let mut off = Vec::new();
        for (i, ms) in intervals.iter().enumerate() {
            since += ms;
            if *ms > run.refresh + TOLERANCE {
                off.push((i, since / 1000.0, *ms, run.work[i + 1]));
            }
        }
        for (i, at, ms, w) in off.iter().take(LISTED_LATE) {
            println!("{pose}:   interval {i}, at {at:.2} s: {ms:.2} ms, with {:.2} ms of app work, {:.2} on a processor", w.wall, w.cpu);
        }
        println!("{pose}: {} frames with more than {LONG} ms of app work", long().count());
        for (i, w) in long().take(LISTED) {
            let (Cost { text, images }, fresh) = (w.spent, w.fresh as f32 / 1048576.0);
            println!(
                "{pose}:   frame {i}: {:.2} ms, {:.2} on a processor; {:.2} in images, {fresh:.1} MiB of them new; {:.2} in text",
                w.wall, w.cpu, ms(images), ms(text)
            );
        }
        if list {
            return;
        }
        println!("{pose}: {} of {} faces drawn before their cover arrived", run.blank, run.faces);
        println!(
            "{pose}: {:.1} MiB of covers in memory, {:.1} MiB in the atlas",
            self.covers.cpu_bytes() as f32 / 1048576.0,
            self.covers.texture_bytes() as f32 / 1048576.0
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_good_average_does_not_hide_a_bad_tail() {
        for hz in [60.0, 120.0, 160.0] {
            let frame = 1000.0 / hz;
            assert!(pace(&[frame; 100], frame).says().starts_with("PASS"));
        }
        let mut ms = vec![6.25; 1600];
        assert!(pace(&ms, 6.25).says().starts_with("PASS"));
        ms[..17].fill(7.0);
        assert_eq!(pace(&ms, 6.25).dropped, 0);
        assert!(pace(&ms, 6.25).says().starts_with("FAIL"), "1.06% out of step");
        ms.fill(6.25);
        ms[..8].fill(12.6);
        assert!(pace(&ms, 6.25).says().starts_with("FAIL"), "half a percent dropped");
        ms[..8].fill(6.25);
        ms[85] = 12.6;
        assert_eq!(pace(&ms, 6.25).dropped, 1);
        assert!(pace(&ms, 6.25).says().starts_with("PASS"));
        assert!(pace(&[], 6.25).says().starts_with("FAIL"), "nothing measured");
    }
}
