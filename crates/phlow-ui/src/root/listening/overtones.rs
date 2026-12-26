//! Overtones. The sleeve stands still. Eighty threads on either side carry
//! its ink out across the window, with the song travelling along them.
//! Only the artwork and its type belong to this view. The deck, keyboard,
//! queue and transition to rest are shared with the other Listening views.

mod ink;
mod trails;
mod typecase;

use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, Bounds, ClickEvent, Context, Corners, CursorStyle, DispatchPhase, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Role, SharedString, StatefulInteractiveElement, Styled, Task, Window, div,
    fill, point, px, size,
};
use phlow_audio::QueueKey;
use phlow_theme::{Rgba, Tokens, contrast};

use self::ink::Sleeve;
use self::trails::{Field, Threads, Touch, threads};
use self::typecase::{Setting, Words};
use super::frames::Frames;
use crate::glass::hsla;
use crate::ground::{self, Place};
use crate::header::Rect;
use crate::layout::Frame;
use crate::root::PhlowRoot;
use crate::root::inlay::layer_with_app;
use crate::root::player::Transport;
use crate::root::stack::{paint_flat, paint_sprite};
use crate::songs::format_duration;
use crate::stack::Sprite;

#[derive(Clone, Copy)]
struct Layout {
    width: f32,
    art: Rect,
    score: Rect,
    title_y: f32,
}

impl Layout {
    /// Set type and art once for the space above the player. When the deck
    /// leaves, move the whole composition as one, without changing its size.
    fn new(width: f32, room: f32, scale: f32, shift: f32, print: Option<f32>) -> Self {
        let snap = |v: f32| (v * scale).round() / scale;
        let short = room < 350.0;
        let y = room * if short { 0.39 } else { 0.41 };
        let height = match print {
            Some(ratio) => (room * 0.541).min(width * 0.728 / ratio.max(1.0)),
            None => (room * 0.50).min(width * 0.634),
        };
        let half = height * print.unwrap_or(1.0) * 0.5;
        let x = snap(width * 0.5 - half);
        let art = Rect { x, y: snap(y + shift - height * 0.5), w: width - 2.0 * x, h: snap(height) };
        let score = Rect { x: 0.0, y: y + shift - room * 0.313, w: width, h: room * 0.626 };
        let title_y = (room * if short { 0.69 } else { 0.714 }).min(y + height * 0.5 + 56.0);
        Self { width, art, score, title_y: snap(title_y + shift) }
    }
}

#[derive(Clone, Copy)]
struct Grip {
    key: QueueKey,
    x: f32,
    y: f32,
    start: u64,
    duration: u64,
    width: f32,
    moved: bool,
    active: bool,
}

impl Grip {
    /// Relative seeking. Crossing the threshold and coming back is still a
    /// drag, so it cannot turn into a play/pause click.
    fn preview(&mut self, x: f32) -> Option<u64> {
        let delta = x - self.x;
        self.moved |= delta.abs() >= 5.0;
        if !self.moved || self.duration == 0 {
            return None;
        }
        let to = self.start as f64 + self.duration as f64 * f64::from(delta / (0.79 * self.width.max(1.0)));
        Some(to.round().clamp(0.0, self.duration as f64) as u64)
    }
}

/// The seed of the sleeve, the colour behind it, and whether that is dark.
type Ground = (f32, Rgba, bool);

#[derive(Default)]
pub(in crate::root) struct Overtones {
    source: Option<(usize, bool)>,
    reading: Option<Task<()>>,
    sleeve: Option<Arc<Sleeve>>,
    words: Option<(Setting, Rc<Words>)>,
    /// The threads, for this sleeve, seed and ground, and whether that is dark.
    threads: Option<(Arc<Sleeve>, Ground, Rc<Threads>)>,
    grip: Option<Grip>,
    pointer: Option<(f32, f32)>,
    preview: Option<u64>,
    touch: Touch,
    last: Option<Instant>,
    frames: Frames,
    still: Option<(QueueKey, u64)>,
}

impl Overtones {
    fn let_go(&mut self) {
        self.grip = None;
        self.preview = None;
        self.pointer = None;
    }

    fn feel(&mut self, layout: Layout, now: Instant) -> bool {
        let dt = self.last.replace(now).map_or(0.016, |t| now.saturating_duration_since(t).as_secs_f32().min(0.05));
        let height = layout.art.h;
        let target = if let Some((x, y)) = self.pointer {
            let (lift, pressure) = if let Some(grip) = self.grip {
                (((y - grip.y) * 0.87 - height * 0.18).clamp(-height * 0.33, height * 0.33), 1.0)
            } else {
                (-height * 0.045, 0.55)
            };
            Touch { x, y: y - layout.art.y - height * 0.5, pressure, lift }
        } else {
            Touch { lift: 0.0, pressure: 0.0, ..self.touch }
        };
        self.touch.follow(target, dt)
    }

    /// Aim for 30 fps at an integral number of display refreshes. The display
    /// can change under a playing window, and ProMotion can run below its peak.
    fn interval(refresh: Option<Duration>) -> Duration {
        const TARGET: Duration = Duration::from_nanos(1_000_000_000 / 30);
        match refresh {
            Some(tick) if !tick.is_zero() && tick < TARGET => tick * TARGET.div_duration_f64(tick).round() as u32,
            _ => TARGET,
        }
    }
}

impl PhlowRoot {
    fn forget_print(&mut self) {
        self.overtones.threads = None;
        let sleeve = self.overtones.sleeve.take();
        if let Some(image) = sleeve.as_ref().and_then(|s| s.print.as_ref()) {
            self.graveyard.push(image.clone());
        }
    }

    pub(in crate::root) fn clear_overtones(&mut self) {
        self.forget_print();
        self.overtones = Overtones::default();
    }

    /// Where the record stands, for the light around it. That light stays when the
    /// deck leaves, so it is halfway between the two places that the record has.
    pub(in crate::root) fn record_place(&self, f: &Frame) -> Place {
        let room = self.bar_place(f).map_or(f.player_top, |p| p.top).max(1.0);
        let art = Layout::new(f.w, room, 1.0, (f.h - room) * 0.25, None).art;
        Place::new((art.y + art.h * 0.5) / f.h, (art.w * 0.5 / f.w, art.h * 0.5 / f.h))
    }

    pub(in crate::root) fn holding_overtones(&self) -> bool {
        self.overtones.grip.is_some()
    }

    /// The player can borrow this clock until a drag, pause or reduced-motion
    /// setting stops the threads. A settling touch alone is not a play clock.
    pub(in crate::root) fn overtones_animating(&self) -> bool {
        self.sounding && self.overtones.frames.asked() && !self.holding_overtones()
    }

    pub(in crate::root) fn cancel_overtones(&mut self, cx: &mut Context<Self>) -> bool {
        let held = self.holding_overtones();
        if held {
            self.overtones.let_go();
            cx.notify();
        }
        held
    }

    /// The small cover might arrive before the full one. Let a new sprite
    /// replace an old reading and disregard any outstanding work on that one.
    fn read_sleeve(&mut self, dark: bool, cx: &mut Context<Self>) {
        let source = self.queue.art.as_ref().map(|img| (img.id.0, dark));
        if source == self.overtones.source {
            return;
        }
        self.forget_print();
        self.overtones.reading = None;
        self.overtones.source = source;
        let Some(image) = self.queue.art.clone() else { return };
        let work = cx.background_executor().spawn(async move { Sleeve::read(&image, dark) });
        self.overtones.reading = Some(cx.spawn(async move |this, cx| {
            let read = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.overtones_on() && this.overtones.source == source {
                    this.first_paints += read.print.as_ref().map_or(0, Sprite::bytes);
                    this.overtones.sleeve = Some(Arc::new(read));
                    if let Some(done) = this.overtones.reading.take() {
                        done.detach();
                    }
                    cx.notify();
                }
            });
        }));
    }

    fn move_threads(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(grip) = self.overtones.grip.as_mut() else { return };
        if e.pressed_button != Some(MouseButton::Left) {
            self.cancel_overtones(cx);
            return;
        }
        let at = (e.position.x.into(), e.position.y.into());
        if self.overtones.pointer.replace(at) != Some(at) {
            self.overtones.preview = grip.preview(at.0);
            cx.notify();
        }
    }

    fn drop_threads(&mut self, e: &MouseUpEvent, score: Rect, cx: &mut Context<Self>) {
        let Some(mut grip) = self.overtones.grip else { return };
        self.cancel_overtones(cx);
        let (x, y) = (e.position.x.into(), e.position.y.into());
        if !self.overtones_on() || !self.listening_interactive() || self.player.key() != Some(grip.key) || !score.contains(x, y) {
            return;
        }
        if let Some(to) = grip.preview(x) {
            self.step_seek(|_, _| to, cx);
        } else if !grip.moved && (y - grip.y).abs() < 5.0 {
            self.transport(Transport::Toggle, cx);
        }
    }

    pub(in crate::root) fn overtones_elements(
        &mut self,
        f: &Frame,
        scale: f32,
        tokens: &Tokens,
        now: Instant,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(key) = self.player.key() else {
            self.clear_overtones();
            return Vec::new();
        };
        let interactive = self.listening_interactive();
        let still = self.still();
        let dark = ground::dark(tokens);
        self.read_sleeve(dark, cx);
        let Some(song) = self.player.song().cloned() else { return Vec::new() };
        let tone = song.tone;
        let sleeve = self.overtones.sleeve.clone().unwrap_or_else(|| Arc::new(Sleeve::plain(tone)));
        let ratio = sleeve.print.as_ref().map(|print| {
            let s = print.size(0);
            (s.width.0 - 2) as f32 / (s.height.0 - 2) as f32
        });
        let room = self.bar_place(f).map_or(f.player_top, |p| p.top).max(1.0);
        let shift = if still { 0.0 } else { (1.0 - self.listening_awake(now)) * (f.h - room) * 0.5 };
        let layout = Layout::new(f.w, room, scale, shift, ratio);
        let pole = if dark { Rgba::white(1.0) } else { Rgba::rgb8(0, 0, 0, 1.0) };
        // The room's low light is the ground, unless the ground is the theme's own.
        let solid = (!self.tinged()).then_some(tokens.surface_base);
        let paper = solid.unwrap_or_else(ground::brightest);
        let least = if solid.is_some() { 5.0 } else { 7.0 };
        let ink = if contrast(tokens.text_primary, paper) >= least { tokens.text_primary } else { pole };
        let quiet = ink.with_alpha(0.72);
        let inks = [hsla(ink), hsla(if contrast(quiet, paper) >= 4.5 { quiet } else { ink })];
        let image = self.queue.art.clone();
        let missing = song.cover.is_none_or(|cover| self.covers.is_missing(cover));
        let levels = self.listening_levels();
        let current = self.player.position(now).unwrap_or_default();
        let state = &mut self.overtones;
        if !interactive || state.grip.is_some_and(|g| g.key != key || g.active && !window.is_window_active() || g.width != f.w) {
            state.let_go();
        }
        let position = if still {
            state.touch = Touch::default();
            if state.still.is_none_or(|(k, _)| k != key) {
                state.still = Some((key, current));
            }
            state.still.map_or(current, |(_, ms)| ms)
        } else {
            state.still = None;
            state.preview.unwrap_or(current)
        };
        let responding = !still && state.feel(layout, now);
        let active = !still && (responding || self.sounding && state.grip.is_none());
        if active {
            let every = Overtones::interval(window.refresh_interval(cx));
            Frames::ask(self, |root| &mut root.overtones.frames, every, now, window, cx);
        } else {
            state.frames.stop();
        }
        let state = &mut self.overtones;
        let set = Setting {
            title: state.preview.map_or_else(|| song.title.clone(), |ms| format_duration(ms).into()),
            artist: song.artist.clone(),
            album: song.album.clone(),
            width: f.w,
            room,
            scale,
            theme_rev: self.theme_rev,
            readout: state.preview.is_some(),
        };
        let words = match &state.words {
            Some((old, words)) if *old == set => words.clone(),
            _ => {
                let words = Rc::new(set.shape(&self.theme.fonts.display, &self.theme.fonts.body, window));
                state.words = Some((set, words.clone()));
                words
            }
        };
        let art = layout.art;
        let score = layout.score;
        let field = Field {
            layout,
            time: position as f32 * 0.001,
            touch: state.touch,
            seed: if sleeve.print.is_some() { 0.0 } else { (self.playing.map_or(0, |id| id.0).rem_euclid(997) as f32) * 0.0063 },
            caption_width: words.width,
        };
        let made = (field.seed, paper, dark);
        let threads = match &state.threads {
            Some((of, old, threads)) if Arc::ptr_eq(of, &sleeve) && *old == made => threads.clone(),
            _ => {
                let new = Rc::new(threads(&sleeve, field.seed, paper, dark));
                state.threads = Some((sleeve.clone(), made, new.clone()));
                new
            }
        };
        let view = cx.entity();
        let picture = layer_with_app(move |b, window, cx| {
            if let Some(solid) = solid {
                window.paint_quad(fill(b, hsla(solid)));
            }
            field.paint(&threads, levels.as_deref().unwrap_or_default(), window);
            let area = Bounds { origin: point(px(art.x), px(art.y)), size: size(px(art.w), px(art.h)) };
            if let Some(sprite) = sleeve.print.as_ref().or(image.as_ref()) {
                paint_sprite(window, area, Corners::default(), sprite);
            } else {
                paint_flat(window, area, 0.0, art.h / 256.0, tone, missing.then_some([190, 197, 200]));
            }
            words.paint(layout.width * 0.5, layout.title_y, inks, window, cx);
            if !interactive {
                return;
            }
            let moved = view.clone();
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    moved.update(cx, |this, cx| this.move_threads(e, cx));
                }
            });
            window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture && e.button == MouseButton::Left {
                    view.update(cx, |this, cx| this.drop_threads(e, score, cx));
                }
            });
        })
        .into_any_element();
        if !interactive {
            return vec![picture];
        }
        let action = if self.sounding { "Pause" } else { "Play" };
        let label = SharedString::from(format!("{action} {} — {} · {}", song.title, song.artist, song.album));
        let hit = div()
            .id("overtones-art")
            .absolute()
            .left(px(0.0))
            .top(px(score.y))
            .w(px(score.w))
            .h(px(score.h))
            .accessibility_id("overtones-art")
            .aria_label(label);
        let hit = hit
            .role(Role::Button)
            .aria_description("Drag left or right to seek. Escape cancels the drag.")
            .cursor(if state.grip.is_some() { CursorStyle::ClosedHand } else { CursorStyle::OpenHand })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    if !this.overtones_on() || !this.listening_interactive() || this.player.key() != Some(key) {
                        return;
                    }
                    let x = e.position.x.into();
                    let y = e.position.y.into();
                    this.hints.pointer_down();
                    this.overtones.pointer = Some((x, y));
                    this.overtones.grip = Some(Grip {
                        x,
                        y,
                        key,
                        moved: false,
                        start: this.player.position(Instant::now()).unwrap_or_default(),
                        duration: this.player.duration(),
                        width: score.w,
                        active: window.is_window_active(),
                    });
                    window.prevent_default();
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
                if !still && e.pressed_button.is_none() && this.overtones.grip.is_none() && this.listening_interactive() {
                    let at = (e.position.x.into(), e.position.y.into());
                    if this.overtones.pointer.replace(at) != Some(at) {
                        cx.notify();
                    }
                }
            }))
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                if !over && this.overtones.grip.is_none() && this.overtones.pointer.take().is_some() {
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                if !matches!(e, ClickEvent::Mouse(_)) && this.listening_interactive() && this.player.key() == Some(key) {
                    this.transport(Transport::Toggle, cx);
                }
            }));
        vec![picture, hit.into_any_element()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn animation_uses_whole_refreshes_without_following_fast_displays_at_full_rate() {
        for (hz, ticks) in [(60, 2), (90, 3), (120, 4), (144, 5), (160, 5), (240, 8)] {
            let tick = Duration::from_secs_f64(1.0 / hz as f64);
            assert_eq!(Overtones::interval(Some(tick)), tick * ticks);
        }
        assert_eq!(Overtones::interval(None), Duration::from_nanos(33_333_333));
        assert_eq!(Overtones::interval(None), Overtones::interval(Some(Duration::ZERO)));
    }

    #[test]
    fn resting_moves_the_group_as_one_above_the_shared_player() {
        for (width, height) in
            [(320.0, 480.0), (390.0, 844.0), (660.0, 425.0), (1000.0, 607.0), (1440.0, 900.0), (3840.0, 2160.0)]
        {
            let room = height - 110.0;
            for print in [None, Some(0.75)] {
                let up = Layout::new(width, room, 1.0, 0.0, print);
                let down = Layout::new(width, room, 1.0, 55.0, print);
                assert!(up.art.x >= width * 0.12);
                assert!(up.art.y >= up.score.y && up.art.y + up.art.h <= up.score.y + up.score.h);
                assert!(up.art.y + up.art.h < up.title_y);
                assert!(up.title_y + room * 0.255 < room);
                assert_eq!(down.title_y - up.title_y, 55.0);
                assert_eq!(down.art.y - up.art.y, 55.0);
                assert_eq!(up.art.h, down.art.h);
            }
        }
    }

    #[test]
    fn drag_is_relative_to_the_initial_song_time_and_clamped() {
        let mut grip = Grip {
            key: QueueKey(1),
            x: 500.0,
            y: 120.0,
            start: 31000,
            duration: 100000,
            width: 1000.0,
            moved: false,
            active: true,
        };
        assert_eq!(grip.preview(504.0), None);
        assert_eq!(grip.preview(579.0), Some(41000));
        assert_eq!(grip.preview(4000.0), Some(100000));
        assert_eq!(grip.preview(0.0), Some(0));
        assert_eq!(grip.preview(500.0), Some(31000));
        assert!(grip.moved);
        grip.duration = 0;
        assert_eq!(grip.preview(201.0), None);
        assert!(grip.moved);
    }
}
