//! The experiments in the window: what every feature asks whether it is on, and
//! the panel where they are chosen and compared.
//!
//! A feature asks [`PhlowRoot::experiment`] wherever it behaves differently, and
//! has a method `experiment_changed_<name>` beside its own code, which is called
//! once whenever that answer changes: by a click, by the switch, and once after
//! the window has opened for each that is on already. Going back has to leave
//! what plays, the queue and the place in the library as they are.
//!
//! The panel hangs under the header and keeps nothing from working: what it
//! changes is seen, heard and used while it is open. F10 opens it, and F9 goes
//! back and forth from anywhere. So does F8 between the two finishes, which the
//! panel has as well: that choice is apart from all of these.

use std::time::{Duration, Instant};

use crossbeam_channel::Sender;
use gpui::{
    AnyElement, Context, CursorStyle, FontWeight, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    ParentElement, Role, ScrollHandle, SharedString, Stateful, StatefulInteractiveElement, Styled, Task, Toggled, Window,
    div, prelude::FluentBuilder, px,
};
use phlow_theme::Tokens;

use super::header_button::{chosen_face, inner_rings};
use super::overlays::PanelSpot;
use super::queue::{Back, shows};
use super::{PhlowRoot, RoomField, Tip, wake_at, white};
use crate::experiments::{Experiment, Experiments, ListeningStyle, PanelLayout, panel_layout};
use crate::flat::{self, Finish};
use crate::glass::{GlassKind, HOVER_FILL, Panel, RoomSample, glass_panel, hsla, radius, sheet_scrim};
use crate::header::Rect;
use crate::icons::Glyph;
use crate::layout::Frame;
use crate::listening::{popover_close, popover_middle};
use crate::style_picture::{picture, tiles, tiles_height};

/// What the button that closes the panel says.
pub(super) const CLOSE_EXPERIMENTS: &str = "Close experiments";
/// How long the switch shows by itself after F9.
const PEEK: Duration = Duration::from_millis(1600);
/// Corners of the switch, of its sides and of the rows.
const CORNERS: (f32, f32, f32) = (10.0, 8.0, 8.0);
const FLAT_CORNERS: (f32, f32, f32) = (3.0, 2.0, 2.0);
/// The width of the key beside the switch, with the space before it.
const KEY: f32 = 44.0;
/// A row's own switch: its width, its height, and its knob.
const TOGGLE: (f32, f32, f32) = (36.0, 20.0, 16.0);
/// What is chosen while the player is as it is.
const WAITING: f32 = 0.5;

/// What takes the keyboard in the panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Trial {
    Close,
    /// What the window is made of.
    Finish(Finish),
    /// A side of the switch: with the experiments, or as it is.
    Side(bool),
    Feature(Experiment),
    Style(ListeningStyle),
    All,
    Recommended,
    Reset,
}

impl Trial {
    /// From the top of the panel.
    pub(super) fn all() -> impl Iterator<Item = Self> {
        [Self::Close]
            .into_iter()
            .chain(Finish::ALL.map(Self::Finish))
            .chain([Self::Side(false), Self::Side(true)])
            .chain(Experiment::ALL.into_iter().flat_map(|e| {
                let choices = ListeningStyle::ALL.into_iter().filter(move |_| e == Experiment::Listening);
                std::iter::once(Self::Feature(e)).chain(choices.map(Self::Style))
            }))
            .chain([Self::All, Self::Recommended, Self::Reset])
    }

    /// The line of the panel that it stands in. Both sides of a switch are one.
    fn line(self) -> usize {
        match self {
            Self::Close | Self::Finish(_) => 0,
            Self::Side(_) => 1,
            Self::Feature(e) => 2 + e as usize + usize::from(e as usize > Experiment::Listening as usize),
            Self::Style(_) => 3 + Experiment::Listening as usize,
            Self::All => 3 + Experiment::ALL.len(),
            Self::Recommended => 4 + Experiment::ALL.len(),
            Self::Reset => 5 + Experiment::ALL.len(),
        }
    }
}

/// A switch with a key of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Switch {
    Finish,
    Experiments,
}

/// The experiments of this run.
pub(super) struct Trials {
    now: Experiments,
    saver: Sender<Experiments>,
    open: bool,
    /// When the panel, or the switch by itself, appeared.
    appeared: Option<Instant>,
    /// Until when which switch shows by itself, and what ends that.
    peek: Option<(Instant, Switch, Task<()>)>,
    /// What had the keyboard before the panel took it.
    back: Option<Back>,
    scroll: ScrollHandle,
    /// The row that the keyboard was on in the last frame.
    walked: Option<Trial>,
}

impl Trials {
    pub(super) fn new(now: Experiments, saver: Sender<Experiments>) -> Self {
        Self { now, saver, open: false, appeared: None, peek: None, back: None, scroll: ScrollHandle::new(), walked: None }
    }

    /// Whether the panel is open, and what is on.
    #[cfg(test)]
    pub(super) fn state(&self) -> (bool, Experiments) {
        (self.open, self.now)
    }

    pub(super) fn peeks(&self, now: Instant) -> bool {
        self.peek_of(now).is_some()
    }

    fn peek_of(&self, now: Instant) -> Option<Switch> {
        self.peek.as_ref().filter(|(until, ..)| !self.open && now < *until).map(|(_, switch, _)| *switch)
    }
}

impl PhlowRoot {
    /// Whether the player behaves in the new way in this respect. This is the
    /// only question a feature needs to ask.
    pub(crate) fn experiment(&self, feature: Experiment) -> bool {
        self.experiments.now.active(feature)
    }

    pub(super) fn listening_style(&self) -> ListeningStyle {
        self.experiments.now.listening_style
    }

    pub(super) fn choose_listening_style(&mut self, style: ListeningStyle, window: &mut Window, cx: &mut Context<Self>) {
        self.press_trial(Trial::Style(style), window, cx);
    }

    /// Tells a feature that it was turned on, or off.
    fn experiment_changed(&mut self, feature: Experiment, enabled: bool, window: &mut Window, cx: &mut Context<Self>) {
        match feature {
            Experiment::Playbar => self.experiment_changed_playbar(enabled, window, cx),
            Experiment::Controls => self.controls_changed(),
            Experiment::Pulse => self.player.reset_pulse(),
            Experiment::Albums => self.experiment_changed_albums(enabled, window, cx),
            Experiment::Navigation => self.experiment_changed_navigation(enabled, window, cx),
            Experiment::Search => self.experiment_changed_search(enabled, window, cx),
            Experiment::Queue => self.experiment_changed_queue(enabled, window, cx),
            Experiment::Listening => self.experiment_changed_listening(enabled, window, cx),
            Experiment::Artists => self.experiment_changed_artists(enabled, window, cx),
            Experiment::Songs => self.experiment_changed_songs(enabled, window, cx),
            Experiment::Help => self.experiment_changed_help(enabled, window, cx),
            Experiment::Import => self.experiment_changed_import(enabled, window, cx),
        }
    }

    /// Once the window is there, the features hear which of them are on.
    pub(super) fn start_experiments(&self, window: &mut Window, cx: &mut Context<Self>) {
        cx.defer_in(window, |this, window, cx| {
            this.tell_experiments(Experiments::default(), window, cx);
            if this.pose.as_deref() == Some("experiments") {
                this.toggle_experiments_panel(window, cx);
            }
        });
    }

    fn tell_experiments(&mut self, before: Experiments, window: &mut Window, cx: &mut Context<Self>) {
        for (feature, enabled) in self.experiments.now.changed(before) {
            self.experiment_changed(feature, enabled, window, cx);
        }
    }

    /// The one way that anything about the experiments changes.
    pub(super) fn set_experiments(&mut self, next: Experiments, window: &mut Window, cx: &mut Context<Self>) {
        let before = std::mem::replace(&mut self.experiments.now, next);
        if before == next {
            return;
        }
        let _ = self.experiments.saver.send(next);
        self.tell_experiments(before, window, cx);
        if before.listening_style != next.listening_style && before.active(Experiment::Listening) && next.active(Experiment::Listening) {
            self.experiment_changed_listening(true, window, cx);
        }
        cx.notify();
    }

    /// Goes to the other side, and says which that is. With nothing to compare it
    /// opens the panel instead.
    fn switch_experiments(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut next = self.experiments.now;
        if !next.switch(!next.on) {
            if !self.experiments.open {
                self.toggle_experiments_panel(window, cx);
            }
            return;
        }
        self.set_experiments(next, window, cx);
        self.peek_at(Switch::Experiments, cx);
    }

    /// The other finish, and a word of which that is.
    fn switch_finish(&mut self, cx: &mut Context<Self>) {
        self.set_finish(self.finish_now().other(), cx);
        if self.settings.open {
            // The page has a row for it.
            return self.show_finish(cx);
        }
        self.peek_at(Switch::Finish, cx);
    }

    /// Takes the switch of the finish away, where something else says which it is.
    pub(super) fn hush_finish(&mut self) {
        self.experiments.peek.take_if(|(_, switch, _)| *switch == Switch::Finish);
    }

    /// Shows `switch` for a moment, unless the panel does.
    fn peek_at(&mut self, switch: Switch, cx: &mut Context<Self>) {
        if self.experiments.open {
            return;
        }
        let now = Instant::now();
        if !self.experiments.peeks(now) {
            self.experiments.appeared = Some(now);
        }
        self.experiments.peek = Some((now + PEEK, switch, wake_at(now + PEEK, cx)));
    }

    pub(super) fn toggle_experiments_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.experiments.open {
            return self.close_experiments(window, cx);
        }
        self.hints.pointer_down();
        self.experiments.open = true;
        self.experiments.peek = None;
        self.experiments.appeared = Some(Instant::now());
        // Whoever points at it goes on with the keys of the player.
        if self.by_keyboard(window) {
            self.experiments.back = self.keep_back(window, cx);
            let first = self.handle(Tip::Trial(Trial::Side(self.experiments.now.on)));
            window.focus(&first, cx);
        }
        cx.notify();
    }

    pub(super) fn close_experiments(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hints.pointer_down();
        let had = self.trial_focused(window).is_some();
        self.experiments.open = false;
        let back = self.experiments.back.take();
        if had {
            self.give_back(back, window, cx);
        }
        cx.notify();
    }

    /// Whether `trial` is there to take the keyboard.
    pub(super) fn shows_trial(&self, _: Trial) -> bool {
        self.experiments.open
    }

    fn trial_focused(&self, window: &Window) -> Option<Trial> {
        let on = |tip: &Tip| if let Tip::Trial(t) = tip { Some(*t) } else { None };
        self.controls.iter().filter(|(_, h)| h.is_focused(window)).find_map(|(tip, _)| on(tip))
    }

    /// Whether the panel is at this place of the window.
    pub(super) fn on_experiments(&self, x: f32, y: f32) -> bool {
        let (w, h) = self.last_size;
        let shows = self.experiments.open || self.experiments.peeks(Instant::now());
        shows && panel_layout(&self.frame_now(w, h), self.experiments.open).panel.contains(x, y)
    }

    // ------------------------------------------------------------ keys

    /// F8, F9 and F10, which work everywhere, and the keys of the panel while it has
    /// the keyboard. Returns whether that is all there is to the key.
    pub(super) fn experiments_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let m = e.keystroke.modifiers;
        if m.control || m.alt || m.platform || m.shift {
            return false;
        }
        let key = e.keystroke.key.as_str();
        match key {
            "f8" | "f9" | "f10" => {
                match key {
                    _ if e.is_held => {}
                    "f8" => self.switch_finish(cx),
                    "f9" => self.switch_experiments(window, cx),
                    _ => self.toggle_experiments_panel(window, cx),
                }
                return true;
            }
            _ => {}
        }
        let Some(on) = self.trial_focused(window).filter(|_| self.experiments.open) else { return false };
        // Close stands beside the first line, and a switch is entered where it is set.
        let last = Trial::Reset.line();
        let to = match key {
            "escape" => {
                if !e.is_held {
                    self.close_experiments(window, cx);
                }
                return true;
            }
            // The button takes these itself.
            "enter" | "space" => return true,
            "left" | "right" if matches!(on, Trial::Style(_)) => {
                self.choose_listening_style(self.listening_style().beside(key == "right"), window, cx);
                on.line()
            }
            "left" | "right" if matches!(on, Trial::Side(_) | Trial::Finish(_)) => {
                let to = if on.line() == 0 {
                    Trial::Finish(Finish::ALL[usize::from(key == "right")])
                } else {
                    Trial::Side(key == "right")
                };
                self.press_trial(to, window, cx);
                on.line()
            }
            "up" => on.line().saturating_sub(1),
            "down" => (on.line() + 1).min(last),
            "home" => 0,
            "end" => last,
            _ => return false,
        };
        let style = self.style_stop();
        let set = |t: &Trial| match *t {
            Trial::Close => false,
            Trial::Style(v) => v == style,
            t => self.is_set(t) != Some(false),
        };
        let to = Trial::all().find(|t| t.line() == to && set(t)).expect("every line has a stop");
        let to = self.handle(Tip::Trial(to));
        window.focus(&to, cx);
        cx.notify();
        true
    }

    /// Esc closes the panel also while the player has the keyboard, once nothing
    /// is over that which it closes first.
    pub(super) fn escape_experiments(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let closes = e.keystroke.key == "escape" && !e.is_held && self.experiments.open && !self.browse.queue_open;
        if closes {
            self.close_experiments(window, cx);
        }
        closes
    }

    /// The view that Tab and the arrows come to: the chosen one.
    pub(super) fn style_stop(&self) -> ListeningStyle {
        self.listening_style()
    }

    /// Whether a side of a switch is the one that it is on.
    fn is_set(&self, trial: Trial) -> Option<bool> {
        match trial {
            Trial::Finish(finish) => Some(finish == self.finish_now()),
            Trial::Side(on) => Some(on == self.experiments.now.on),
            Trial::Style(style) => Some(style == self.listening_style()),
            _ => None,
        }
    }

    fn press_trial(&mut self, trial: Trial, window: &mut Window, cx: &mut Context<Self>) {
        let mut next = self.experiments.now;
        match trial {
            Trial::Close => return self.close_experiments(window, cx),
            Trial::Finish(finish) => return self.set_finish(finish, cx),
            Trial::Side(on) => _ = next.switch(on),
            Trial::Style(style) => next.select_listening(style),
            Trial::Feature(e) => next.toggle(e),
            Trial::All => next = Experiments::with(Experiment::ALL),
            Trial::Recommended => next = Experiments::recommended(),
            Trial::Reset => next = Experiments::none(),
        }
        if !matches!(trial, Trial::Style(_)) {
            next.listening_style = self.listening_style();
        }
        self.set_experiments(next, window, cx);
    }

    // ------------------------------------------------------------ drawing

    /// Whether it is still appearing.
    pub(super) fn experiments_appear(&self, now: Instant) -> bool {
        (self.experiments.open || self.experiments.peeks(now)) && shows(self.experiments.appeared, self.motion_style(), now) < 1.0
    }

    /// Where `trial` is, in window coordinates.
    pub(super) fn trial_rect(&self, trial: Trial, f: &Frame) -> Option<Rect> {
        self.experiments.open.then_some(())?;
        let l = panel_layout(f, true);
        Some(match trial {
            Trial::Close => popover_close(l.panel),
            Trial::Finish(finish) => side_rect(l.finish, finish == Finish::Flat),
            Trial::Side(on) => side_rect(l.switch, on),
            Trial::Feature(_) | Trial::Style(_) => {
                let at = row_rect(trial, l.rows.w, l.row)?;
                Rect { x: l.rows.x + at.x, y: l.rows.y + at.y + f32::from(self.experiments.scroll.offset().y), ..at }
            }
            Trial::All | Trial::Recommended | Trial::Reset => foot_rect(&l, trial),
        })
    }

    /// The panel, or the switch by itself, over everything but the hints.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn experiments_panel(
        &mut self,
        f: &Frame,
        scale: f32,
        room: &RoomSample,
        held: &[RoomField],
        tokens: &Tokens,
        now: Instant,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let open = self.experiments.open;
        (open || self.experiments.peeks(now)).then_some(())?;
        let l = panel_layout(f, open);
        let rect = l.panel;
        let r = radius(&self.theme, GlassKind::Sheet, f.class);
        let overlay = self.overlay(&PanelSpot { kind: GlassKind::Sheet, rect, radius: r }, scale, now, cx);
        let band = (rect.y / f.h.max(1.0), (rect.y + rect.h) / f.h.max(1.0));
        let scrim = sheet_scrim(&self.theme, &self.behind(room, held, band, tokens), band);
        let glass = placed(glass_panel(&Panel { kind: GlassKind::Sheet, radius: r, overlay, scrim }, room, &self.theme), rect)
            .id("experiments-glass")
            .occlude();
        let mut parts = vec![glass.into_any_element()];
        let peek = self.experiments.peek_of(now);
        if peek != Some(Switch::Experiments) {
            parts.extend(self.trial_switch(Switch::Finish, l.finish, tokens, window, cx));
        }
        if peek != Some(Switch::Finish) {
            parts.extend(self.trial_switch(Switch::Experiments, l.switch, tokens, window, cx));
        }
        if open {
            let middle = rect.y + popover_middle();
            parts.push(self.sheet_sign(Glyph::Flask, rect.x + 16.0, middle, tokens));
            let title = Rect { x: rect.x + 46.0, y: middle - 11.0, w: rect.w - 100.0, h: 22.0 };
            parts.push(placed(div(), title).child(words("Experiments", 15.0, 600.0)).into_any_element());
            parts.push(self.close_button(Tip::Trial(Trial::Close), popover_close(rect), tokens, window, cx));
            parts.push(self.trial_rows(&l, tokens, window, cx));
            for (trial, name, mut preset) in [
                (Trial::All, "All on", Experiments::with(Experiment::ALL)),
                (Trial::Recommended, "Recommended", Experiments::recommended()),
                (Trial::Reset, "All off", Experiments::none()),
            ] {
                let at = foot_rect(&l, trial);
                preset.listening_style = self.listening_style();
                let idle = self.experiments.now == preset;
                let button = self.trial(trial, at, self.corners().2, tokens, window, cx);
                let button = button.role(Role::Button).aria_label(name).flex().items_center().justify_center();
                let ink = hsla(if idle { tokens.text_secondary } else { tokens.text_primary });
                parts.push(button.text_color(ink).child(words(name, 13.0, 500.0)).into_any_element());
            }
        }
        Some(
            div()
                .id("experiments")
                .absolute()
                .left(px(0.0))
                .top(px(0.0))
                .size_full()
                .role(Role::Group)
                .aria_label("Experiments")
                .opacity(shows(self.experiments.appeared, self.motion_style(), now))
                .children(parts)
                .into_any_element(),
        )
    }

    /// Something in the panel that is pressed, without what is in it.
    fn trial(
        &self,
        trial: Trial,
        at: Rect,
        corner: f32,
        tokens: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<gpui::Div> {
        let id: SharedString = match trial {
            Trial::Close => "experiments-close".into(),
            Trial::Finish(finish) => format!("finish-{}", finish.key()).into(),
            Trial::Side(on) => if on { "experiments-on" } else { "experiments-off" }.into(),
            Trial::Feature(e) => format!("experiment-{}", e.key()).into(),
            Trial::Style(style) => format!("listening-{}", style.key()).into(),
            Trial::All => "experiments-all".into(),
            Trial::Recommended => "experiments-recommended".into(),
            Trial::Reset => "experiments-reset".into(),
        };
        let selector = id.to_string();
        let tip = Tip::Trial(trial);
        placed(div(), at)
            .id(id.clone())
            .debug_selector(move || selector)
            .accessibility_id(id)
            .rounded(px(corner))
            .cursor(CursorStyle::PointingHand)
            // The raised side of the switch keeps its face under the pointer.
            .when(self.is_set(trial) != Some(true), |d| d.hover(|s| s.bg(white(HOVER_FILL))))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.hints.pointer_down();
                    this.keep_keyboard(window, cx);
                }),
            )
            .on_click(cx.listener(move |this, _, window, cx| this.press_trial(trial, window, cx)))
            .when(self.experiments.open, |d| {
                let handle = self.handle(tip);
                let ringed = handle.is_focused(window) && self.by_keyboard(window);
                d.track_focus(&handle).when(ringed, |d| d.children(inner_rings(corner, hsla(tokens.focus_ring))))
            })
    }

    /// A switch at `line`, with the key that does the same.
    fn trial_switch(&self, switch: Switch, line: Rect, tokens: &Tokens, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let way = Rect { w: line.w - KEY, ..line };
        let corners = self.corners();
        let mut out = vec![placed(div(), way).rounded(px(corners.0)).bg(white(0.07)).into_any_element()];
        let (key, sides) = match switch {
            Switch::Finish => ("F8", Finish::ALL.map(|f| (Trial::Finish(f), f.name()))),
            Switch::Experiments => ("F9", [(Trial::Side(false), "Current"), (Trial::Side(true), "With experiments")]),
        };
        for (i, (trial, name)) in sides.into_iter().enumerate() {
            let at = side_rect(line, i == 1);
            // Shorter where the window is narrow. It is still called the same.
            let shown = if at.w < 124.0 && trial == Trial::Side(true) { "Experiments" } else { name };
            let here = self.is_set(trial) == Some(true);
            let ink = match here {
                true if self.is_flat() => tokens.surface_base,
                true => tokens.text_primary,
                false => tokens.text_secondary,
            };
            let mut side = self
                .trial(trial, at, corners.1, tokens, window, cx)
                .role(Role::RadioButton)
                .aria_label(name)
                .aria_keyshortcuts(key)
                .aria_toggled(if here { Toggled::True } else { Toggled::False })
                .flex()
                .items_center()
                .justify_center()
                .text_color(hsla(ink))
                .child(words(shown, 13.0, if here { 600.0 } else { 500.0 }));
            if here {
                // In flat what is chosen is the ink, and its name is cut out of it.
                side = if self.is_flat() { side.bg(white(1.0)) } else { chosen_face(side) };
            } else if switch == Switch::Experiments && self.experiments.now.count() == 0 {
                side = side.opacity(WAITING).cursor(CursorStyle::Arrow);
            }
            out.push(side.into_any_element());
        }
        let at = Rect { x: line.x + line.w - KEY + 12.0, y: line.y + 6.0, w: KEY - 12.0, h: line.h - 12.0 };
        let cap = placed(div(), at).rounded(px(if self.is_flat() { 2.0 } else { 6.0 })).bg(white(0.12)).flex().items_center().justify_center();
        out.push(cap.text_color(hsla(tokens.text_secondary)).child(words(key, 12.0, 600.0)).into_any_element());
        out
    }

    fn corners(&self) -> (f32, f32, f32) {
        if self.is_flat() { FLAT_CORNERS } else { CORNERS }
    }

    fn trial_rows(&mut self, l: &PanelLayout, tokens: &Tokens, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let on = self.trial_focused(window);
        if on != self.experiments.walked {
            self.experiments.walked = on;
            if let Some(at) = on.and_then(|t| row_rect(t, l.rows.w, l.row)) {
                let mut to = self.experiments.scroll.offset();
                let (first, last) = (l.rows.h - at.y - at.h, -at.y);
                to.y = to.y.max(px(first)).min(px(last));
                self.experiments.scroll.set_offset(to);
            }
        }
        let now = self.experiments.now;
        let mut rows = Vec::with_capacity(Experiment::ALL.len() + 1);
        for e in Experiment::ALL {
            let (name, about) = e.words();
            let chosen = now.chosen(e);
            let at = Rect { x: 0.0, y: 0.0, w: l.rows.w, h: l.row };
            let row = self.trial(Trial::Feature(e), at, self.corners().2, tokens, window, cx)
                .relative()
                .flex_none()
                .role(Role::Switch)
                .aria_label(format!("{name}. {about}"))
                .aria_toggled(if chosen { Toggled::True } else { Toggled::False })
                .px(px(8.0))
                .flex()
                .items_center()
                .gap(px(12.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .child(words(name, 14.0, 600.0).truncate())
                        .child(words(about, 12.0, 400.0).truncate().text_color(hsla(tokens.text_secondary))),
                )
                .child(toggle(chosen, tokens).opacity(if chosen && !now.on { WAITING } else { 1.0 }));
            rows.push(row.into_any_element());
            if e == Experiment::Listening {
                rows.push(self.style_choices(at.w, tokens, window, cx));
            }
        }
        placed(div(), l.rows)
            .id("experiments-rows")
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .track_scroll(&self.experiments.scroll)
            .children(rows)
            .into_any_element()
    }

    fn style_choices(&self, width: f32, tokens: &Tokens, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let all = ListeningStyle::ALL;
        let mut group = div().id("listening-artwork").relative().flex_none().w(px(width)).h(px(tiles_height(width, all.len())))
            .role(Role::Group).aria_label("Listening artwork");
        for (style, at) in all.into_iter().zip(tiles(width, all.len())) {
            let selected = self.experiment(Experiment::Listening) && self.listening_style() == style;
            let ink = hsla(if selected && self.is_flat() { tokens.surface_base } else { tokens.text_primary });
            let mut face = self.trial(Trial::Style(style), at, self.corners().1, tokens, window, cx)
                .role(Role::RadioButton)
                .aria_label(style.name())
                .aria_toggled(if selected { Toggled::True } else { Toggled::False })
                .flex().flex_col().items_center().justify_center().gap(px(3.0))
                .text_color(ink)
                .child(picture(style, ink))
                .child(words(style.name(), 12.0, if selected { 600.0 } else { 500.0 }));
            if selected {
                face = if self.is_flat() { face.bg(white(1.0)) } else { chosen_face(face) };
            }
            group = group.child(face);
        }
        group.into_any_element()
    }
}

/// Where a row of the panel is in what scrolls, or the picture of a view.
fn row_rect(trial: Trial, width: f32, row: f32) -> Option<Rect> {
    let all = ListeningStyle::ALL;
    let views = (Experiment::Listening as usize + 1) as f32 * row;
    match trial {
        Trial::Feature(e) => {
            let under = if e as usize > Experiment::Listening as usize { tiles_height(width, all.len()) } else { 0.0 };
            Some(Rect { x: 0.0, y: e as usize as f32 * row + under, w: width, h: row })
        }
        Trial::Style(style) => {
            let at = tiles(width, all.len())[all.iter().position(|v| *v == style)?];
            Some(Rect { y: views + at.y, ..at })
        }
        _ => None,
    }
}

/// Where a side of the switch at `line` is.
fn side_rect(line: Rect, second: bool) -> Rect {
    const RIM: f32 = 3.0;
    let half = (line.w - KEY - 2.0 * RIM) / 2.0;
    let x = line.x + RIM + if second { half } else { 0.0 };
    Rect { x, y: line.y + RIM, w: half, h: line.h - 2.0 * RIM }
}

/// Leave the longer middle label more room at narrow widths.
fn foot_rect(l: &PanelLayout, trial: Trial) -> Rect {
    let edge = (l.foot.w * 0.26).min(84.0);
    let (x, w) = match trial {
        Trial::All => (l.foot.x, edge),
        Trial::Recommended => (l.foot.x + edge, l.foot.w - 2.0 * edge),
        _ => (l.foot.x + l.foot.w - edge, edge),
    };
    Rect { x, y: l.foot.y + (l.foot.h - 32.0) / 2.0, w, h: 32.0 }
}

fn placed(d: gpui::Div, r: Rect) -> gpui::Div {
    d.absolute().left(px(r.x)).top(px(r.y)).w(px(r.w)).h(px(r.h))
}

fn words(text: &'static str, size: f32, weight: f32) -> gpui::Div {
    div().text_size(px(size)).line_height(px((size * 1.4).round())).font_weight(FontWeight(weight)).child(text)
}

/// The switch at the end of a row.
pub(super) fn toggle(on: bool, tokens: &Tokens) -> gpui::Div {
    let (w, h, knob) = TOGGLE;
    let rim = (h - knob) / 2.0;
    // Without a round one in flat.
    let round = if flat::on() { 2.0 } else { h / 2.0 };
    div()
        .relative()
        .flex_none()
        .w(px(w))
        .h(px(h))
        .rounded(px(round + if flat::on() { 1.0 } else { 0.0 }))
        .bg(if on { hsla(tokens.playback_fill) } else { white(0.16) })
        .child(
            div()
                .absolute()
                .top(px(rim))
                .left(px(if on { w - knob - rim } else { rim }))
                .size(px(knob))
                .rounded(px(round.min(knob / 2.0)))
                .bg(if on { hsla(tokens.surface_base) } else { white(0.82) }),
        )
}
