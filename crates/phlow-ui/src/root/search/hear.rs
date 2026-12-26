//! Hearing a bit of a song that was found: twelve seconds from its middle, and
//! then what played before goes on where it was. It settles whether this is the
//! one without touching the queue, as an engine of its own plays it while the
//! player's is paused.

use std::time::{Duration, Instant};

use crossbeam_channel::Receiver;
use gpui::{
    AnyElement, Bounds, Context, CursorStyle, InteractiveElement, IntoElement, MouseButton, ParentElement, Role, SharedString,
    StatefulInteractiveElement, Styled, Task, Window, div, fill, point, px, size,
};
use phlow_audio::{AudioCmd, AudioEvent, AudioHandle, QueueKey};
use phlow_library::TrackId;
use phlow_theme::Tokens;

use crate::caption::sanitize_caption_line;
use crate::flat;
use crate::glass::{HOVER_FILL, SEARCH_SIGN, hsla};
use crate::header::Rect;
use crate::icons::{Glyph, icon};
use crate::root::inlay::layer_with_app;
use crate::root::{PhlowRoot, white};
use crate::text::{BODY_TRACKING, Line, Look, fit_line};

/// How much of a song is heard.
const BIT: Duration = Duration::from_secs(12);
/// How often it is looked at whether that is over, or something else plays. The
/// line at the foot goes on as often, by less than two pixels, so that a bit
/// does not have the whole window drawn at every refresh.
const LOOK: Duration = Duration::from_millis(33);
/// What a press beside search does to the player comes before it goes on.
const SOON: Duration = Duration::from_millis(350);
/// The button in a row: its side, its corners and its sign, and how far from
/// the end of the row it stands.
const BUTTON: (f32, f32, f32, f32) = (32.0, 8.0, 17.0, 6.0);
/// What it takes off the words of a row.
pub(super) const BUTTON_ROOM: f32 = BUTTON.0 + BUTTON.3 + 8.0;
pub(super) const NEXT_OFFSET: f32 = BUTTON.0 + 4.0;
/// Height of the line that fills while a bit is heard, and the space beside
/// the words under it.
const PROGRESS: f32 = 2.0;
const FOOT_PADDING: f32 = 16.0;

type Engine = (AudioHandle, Receiver<AudioEvent>);

/// What comes after the bit of a song.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::root) enum Then {
    /// What played before goes on.
    Return,
    /// The same, unless what was just pressed plays something.
    ReturnSoon,
    /// Something else plays, or nothing is to.
    Stay,
}

struct Bit {
    song: TrackId,
    title: SharedString,
    /// In the other engine.
    key: QueueKey,
    since: Instant,
    length: Duration,
}

pub(in crate::root) struct Aside {
    /// Where the other engine comes from.
    pub(in crate::root) make: fn() -> Option<Engine>,
    /// Whether there is any.
    pub(in crate::root) there: bool,
    engine: Option<Engine>,
    bit: Option<Bit>,
    /// Whether something was playing that is to go on, and when it does if
    /// that is soon.
    back: bool,
    due: Option<Instant>,
    /// The player has fallen silent since, so what sounds now is new.
    silent: bool,
    volume: Option<(f32, bool)>,
    look: Option<Task<()>>,
    /// The line at the foot, and what it was set for: words, width, theme, scale.
    foot: Option<((String, f32, u64, f32), Line)>,
}

impl Default for Aside {
    fn default() -> Self {
        Self {
            make: phlow_audio::spawn_aside,
            there: phlow_audio::has_aside(),
            engine: None,
            bit: None,
            back: false,
            due: None,
            silent: false,
            volume: None,
            look: None,
            foot: None,
        }
    }
}

impl Aside {
    pub(super) fn is_on(&self) -> bool {
        self.bit.is_some()
    }

    /// What is heard, for the tests.
    #[cfg(test)]
    pub(in crate::root) fn heard(&self) -> Option<TrackId> {
        self.bit.as_ref().map(|b| b.song)
    }

    fn tell(&self, cmd: AudioCmd) {
        if let Some((engine, _)) = &self.engine {
            engine.send(cmd);
        }
    }

    /// The bit is over: the other engine falls silent.
    fn hush(&mut self) -> bool {
        let was = self.bit.take().is_some();
        if was {
            self.tell(AudioCmd::Pause);
        }
        was
    }
}

impl Drop for Aside {
    fn drop(&mut self) {
        self.tell(AudioCmd::Shutdown);
    }
}

impl PhlowRoot {
    pub(super) fn can_hear(&self) -> bool {
        self.search.aside.there
    }

    /// Plays a bit of `song`, or ends that if it is what is heard.
    pub(super) fn hear_song(&mut self, song: TrackId, cx: &mut Context<Self>) {
        if self.search.aside.bit.as_ref().is_some_and(|b| b.song == song) {
            self.stop_hearing(Then::Return, cx);
            return;
        }
        let Some(track) = self.snap.track_by_id(song).map(|t| &self.snap.tracks[t as usize]) else { return };
        let (level, sounding) = ((self.player.volume.level(), self.player.volume.muted()), self.sounding);
        let aside = &mut self.search.aside;
        if aside.engine.is_none() {
            aside.engine = (aside.make)();
        }
        let Some((engine, _)) = &aside.engine else { return };
        let item = engine.keys().item(track.id, track.path.clone());
        let length = Duration::from_millis(track.duration_ms);
        // A short one from its start.
        let from = if length > 2 * BIT { (length - BIT) / 2 } else { Duration::ZERO };
        let bit = Bit {
            song,
            title: track.title.to_string().into(),
            key: item.key,
            since: Instant::now(),
            length: if length.is_zero() { BIT } else { BIT.min(length) },
        };
        engine.send(AudioCmd::SetVolume(level.0));
        engine.send(AudioCmd::SetMuted(level.1));
        engine.send(AudioCmd::Replace { items: vec![item], start: 0, play: false });
        engine.send(AudioCmd::SeekTo { key: bit.key, ms: from.as_millis() as u64, final_seek: true });
        let first = aside.bit.is_none() && aside.due.is_none();
        aside.volume = Some(level);
        aside.bit = Some(bit);
        aside.due = None;
        if first {
            (aside.back, aside.silent) = (sounding, !sounding);
        }
        // The player falls silent first. Its queue and its place stay, and this
        // is not what was asked to play.
        if first && sounding {
            self.tell_engine(AudioCmd::Pause);
        }
        self.search.aside.tell(AudioCmd::Play);
        self.search.aside.look = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(LOOK).await;
                if !this.update(cx, |this, cx| this.look_aside(Instant::now(), cx)).unwrap_or(false) {
                    break;
                }
            }
        }));
        cx.notify();
    }

    /// Ends the bit that is heard. Returns whether there was one.
    pub(in crate::root) fn stop_hearing(&mut self, then: Then, cx: &mut Context<Self>) -> bool {
        let aside = &mut self.search.aside;
        let was = aside.hush();
        if !was && aside.due.is_none() {
            return false;
        }
        match then {
            Then::Return => self.go_on(),
            Then::ReturnSoon if was => aside.due = Some(Instant::now() + SOON),
            Then::ReturnSoon => {}
            Then::Stay => (aside.back, aside.due) = (false, None),
        }
        cx.notify();
        was
    }

    /// What played before goes on, unless something plays already.
    fn go_on(&mut self) {
        let aside = &mut self.search.aside;
        aside.due = None;
        // If the player still has to fall silent it is told so already.
        if std::mem::take(&mut aside.back) && !(aside.silent && self.sounding) {
            self.tell_engine(AudioCmd::Play);
        }
    }

    /// Looks whether the bit is over. Returns whether to look again.
    pub(in crate::root) fn look_aside(&mut self, now: Instant, cx: &mut Context<Self>) -> bool {
        let level = (self.player.volume.level(), self.player.volume.muted());
        let aside = &mut self.search.aside;
        let mut fault = None;
        if let Some((engine, events)) = &aside.engine {
            for e in events.try_iter() {
                if let AudioEvent::Error { key, message } = e
                    && aside.bit.as_ref().is_some_and(|b| b.key == key)
                {
                    fault = Some(message);
                }
            }
            if aside.volume != Some(level) {
                aside.volume = Some(level);
                engine.send(AudioCmd::SetVolume(level.0));
                engine.send(AudioCmd::SetMuted(level.1));
            }
        }
        if !self.sounding {
            aside.silent = true;
        } else if aside.silent {
            // Somebody plays something, which counts more.
            self.stop_hearing(Then::Stay, cx);
            return false;
        }
        if let Some(message) = fault {
            self.stop_hearing(Then::Return, cx);
            self.show_toast(message, cx);
            return false;
        }
        if aside.due.is_some_and(|due| now >= due) {
            self.go_on();
            return false;
        }
        if aside.bit.as_ref().is_some_and(|b| now.saturating_duration_since(b.since) >= b.length) {
            self.stop_hearing(Then::Return, cx);
            return false;
        }
        let on = aside.bit.is_some();
        if on {
            // The line at the foot fills.
            cx.notify();
        }
        on || aside.due.is_some()
    }

    /// Keep the action on the result itself. Moving to a footer can cross
    /// another row and change which song is about to be queued.
    pub(super) fn next_found_button(
        &self, song: TrackId, name: &str, preview: bool, h: f32, cx: &mut Context<Self>,
    ) -> AnyElement {
        let (side, corners, sign, right) = BUTTON;
        div()
            .id("search-next")
            .debug_selector(|| "search-next".into())
            .absolute()
            .right(px(right + if preview { NEXT_OFFSET } else { 0.0 }))
            .top(px((h - side) / 2.0))
            .size(px(side))
            .rounded(px(flat::corner(corners)))
            .flex()
            .items_center()
            .justify_center()
            .role(Role::Button)
            .aria_label(format!("Play {name} next"))
            .aria_keyshortcuts("Shift+Enter")
            .cursor(CursorStyle::PointingHand)
            .hover(|s| s.bg(white(HOVER_FILL)))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                this.hints.pointer_down();
                window.prevent_default();
                cx.stop_propagation();
            }))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                if let Some(crate::search::Hit::Track(t)) = this.search.session.active_hit()
                    && this.snap.tracks[t as usize].id == song
                {
                    this.play_next(song, cx);
                }
            }))
            .child(icon(Glyph::PlayNext, sign, white(SEARCH_SIGN)))
            .into_any_element()
    }

    /// The button that lets a bit of `song` be heard, in the row that is chosen
    /// or heard.
    pub(super) fn hear_button(&self, song: TrackId, name: &str, chosen: bool, h: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let on = self.search.aside.bit.as_ref().is_some_and(|b| b.song == song);
        (chosen || on).then_some(())?;
        let (side, corners, sign, right) = BUTTON;
        Some(
            div()
                .id("hear")
                .absolute()
                .right(px(right))
                .top(px((h - side) / 2.0))
                .size(px(side))
                .rounded(px(flat::corner(corners)))
                .flex()
                .items_center()
                .justify_center()
                .role(Role::Button)
                .aria_label(if on { "Stop".into() } else { SharedString::from(format!("Hear a bit of {name}")) })
                .aria_keyshortcuts("Control+Enter")
                .cursor(CursorStyle::PointingHand)
                .hover(|s| s.bg(white(HOVER_FILL)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        // It is not the row that is pressed, and the text keeps
                        // the keyboard.
                        this.hints.pointer_down();
                        window.prevent_default();
                        cx.stop_propagation();
                    }),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.hear_song(song, cx);
                }))
                .child(icon(if on { Glyph::Pause } else { Glyph::Speaker }, sign, white(if on { 1.0 } else { SEARCH_SIGN })))
                .into_any_element(),
        )
    }

    /// What the foot says: what can be heard, or is, and what plays after it.
    pub(in crate::root) fn hear_words(&self) -> String {
        let aside = &self.search.aside;
        match &aside.bit {
            Some(b) => match self.player.song().filter(|_| aside.back) {
                Some(song) => format!("Preview “{}”  →  “{}”", b.title, song.title),
                None => format!("Preview “{}”", b.title),
            },
            None => match (self.can_hear(), self.queue_tools()) {
                (true, true) => "Ctrl+Enter Preview   ·   Shift+Enter Play next",
                (true, false) => "Ctrl+Enter Preview",
                _ => "Shift+Enter Play next",
            }.to_owned(),
        }
    }

    /// The line under the list.
    pub(super) fn hear_foot(&mut self, at: Rect, tokens: &Tokens, now: Instant, window: &Window) -> AnyElement {
        let words = sanitize_caption_line(&self.hear_words()).to_string();
        let (w, h) = self.last_size;
        let small = self.theme.type_scale.set(self.compact(&self.frame_now(w, h))).hit_album;
        let set = (words, at.w, self.theme_rev, window.scale_factor());
        if self.search.aside.foot.as_ref().is_none_or(|(was, _)| *was != set) {
            let look = Look {
                family: self.theme.fonts.body.clone().into(),
                weight: small.weight as f32,
                size: small.size,
                line: small.line,
                tracking: BODY_TRACKING,
            };
            let line = fit_line(&set.0, &look, (at.w - 2.0 * FOOT_PADDING).max(0.0), window);
            self.search.aside.foot = Some((set.clone(), line));
        }
        let line = self.search.aside.foot.as_ref().map(|(_, line)| line.clone());
        let on = self.search.aside.bit.as_ref();
        let done = on.map(|b| (now.saturating_duration_since(b.since).as_secs_f32() / b.length.as_secs_f32()).min(1.0));
        let color = hsla(if on.is_some() { tokens.text_primary } else { tokens.text_secondary });
        div()
            .id("hear-foot")
            .absolute()
            .left(px(at.x))
            .top(px(at.y))
            .w(px(at.w))
            .h(px(at.h))
            .role(Role::Status)
            .aria_label(SharedString::from(set.0))
            .child(layer_with_app(move |b, window, cx| {
                let bar = |w, h| Bounds { origin: point(b.left() + px(FOOT_PADDING), b.top()), size: size(w, px(h)) };
                let whole = b.size.width - px(2.0 * FOOT_PADDING);
                window.paint_quad(fill(bar(whole, 1.0), white(HOVER_FILL)));
                if let Some(done) = done {
                    window.paint_quad(fill(bar(whole * done, PROGRESS), white(0.8)));
                }
                if let Some(line) = line {
                    let y = b.center().y - px(line.height() / 2.0);
                    line.paint(window.pixel_snap_point(point(b.left() + px(FOOT_PADDING), y)), color, window, cx);
                }
            }))
            .into_any_element()
    }
}
