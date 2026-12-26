//! Hint timing (the draft's `#hint`): a hint appears after 360 ms of hover, or at once
//! when a control takes keyboard focus. Pointer presses hide it.
//!
//! [`HintClock`] is pure; the shell arms one cancellable timer at
//! [`HintClock::next_wake`] and paints [`hint`] for whatever is visible.

use std::time::{Duration, Instant};

use gpui::{
    AnyElement, BoxShadow, FontFeatures, FontWeight, IntoElement, ParentElement, SharedString, Styled, div, hsla,
    point, px,
};

use crate::flat::{self, apart, bubble};

/// Hover delay before a hint appears.
pub const HOVER_DELAY: Duration = Duration::from_millis(360);

/// Widest line of a hint; longer text wraps.
pub const MAX_TEXT: f32 = 320.0;

#[derive(Clone, Copy, Debug)]
struct Target<Id> {
    id: Id,
    since: Instant,
    keyboard: bool,
}

/// Which control's hint is showing.
#[derive(Clone, Debug)]
pub struct HintClock<Id: Copy + Eq> {
    target: Option<Target<Id>>,
}

impl<Id: Copy + Eq> Default for HintClock<Id> {
    fn default() -> Self {
        Self { target: None }
    }
}

impl<Id: Copy + Eq> HintClock<Id> {
    pub fn new() -> Self {
        Self::default()
    }

    /// The pointer entered `id`.
    pub fn hover(&mut self, id: Id, now: Instant) {
        if self.target.is_some_and(|t| t.id == id) {
            return;
        }
        self.target = Some(Target { id, since: now, keyboard: false });
    }

    /// The pointer left `id`. A keyboard hint stays until focus moves.
    pub fn leave(&mut self, id: Id) {
        if self.target.is_some_and(|t| t.id == id && !t.keyboard) {
            self.target = None;
        }
    }

    /// `id` took focus. Keyboard focus shows its hint at once; pointer focus
    /// shows nothing by itself.
    pub fn focus(&mut self, id: Id, keyboard: bool, now: Instant) {
        self.target = keyboard.then_some(Target { id, since: now, keyboard: true });
    }

    /// `id` lost focus.
    pub fn blur(&mut self, id: Id) {
        if self.target.is_some_and(|t| t.id == id && t.keyboard) {
            self.target = None;
        }
    }

    /// What `gone` picks is no longer there: its hint goes, or never comes.
    pub fn forget(&mut self, gone: impl Fn(Id) -> bool) {
        self.target = self.target.filter(|t| !gone(t.id));
    }

    /// A pointer press anywhere hides the hint.
    pub fn pointer_down(&mut self) {
        self.target = None;
    }

    /// The control whose hint shows at `now`.
    pub fn visible(&self, now: Instant) -> Option<Id> {
        let t = self.target?;
        (t.keyboard || now >= t.since + HOVER_DELAY).then_some(t.id)
    }

    /// Whether the hint is there for the keyboard, or for a hand that holds its control.
    pub fn by_keyboard(&self) -> bool {
        self.target.is_some_and(|t| t.keyboard)
    }

    /// When a pending hover hint becomes visible.
    pub fn next_wake(&self) -> Option<Instant> {
        let t = self.target?;
        (!t.keyboard).then_some(t.since + HOVER_DELAY)
    }
}

/// A hint's 1 px light rim and its `0 4px 12px` shadow. GPUI's `blur_radius` is
/// the Gaussian's sigma, which is half of a CSS blur radius.
pub(crate) fn shadows() -> Vec<BoxShadow> {
    vec![
        BoxShadow {
            color: hsla(0.0, 0.0, 1.0, 0x1F as f32 / 255.0),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(0.0),
            spread_radius: px(1.0),
            inset: false,
        },
        BoxShadow {
            color: gpui::Rgba { r: 0.008, g: 0.02, b: 0.031, a: 0x66 as f32 / 255.0 }.into(),
            offset: point(px(0.0), px(4.0)),
            blur_radius: px(6.0),
            spread_radius: px(0.0),
            inset: false,
        },
    ]
}

/// Digits of one width, so that a time that runs does not shake its bubble.
pub fn even_digits() -> FontFeatures {
    FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)]))
}

/// The hint bubble: `#182128`, radius 7, 13/18 weight 500, with a key chip.
/// `x`, `y` place its top-left corner in window coordinates; `wrap` is the width
/// of text that takes more than one line.
pub fn hint(
    text: SharedString,
    key: Option<SharedString>,
    x: f32,
    y: f32,
    font: SharedString,
    wrap: Option<f32>,
) -> AnyElement {
    let (bg, ink) = bubble();
    let corner = if flat::on() { 3.0 } else { 7.0 };
    let mut row = div()
        .absolute()
        .left(px(x))
        .top(px(y))
        .px(px(10.0))
        .py(px(8.0))
        .rounded(px(corner))
        .bg(bg)
        .shadow(apart(2.0, shadows()))
        .font_family(font)
        .font_features(even_digits())
        .text_size(px(13.0))
        .line_height(px(18.0))
        .font_weight(FontWeight(500.0))
        .text_color(ink.opacity(0.95))
        .flex()
        .items_center()
        .child(match wrap {
            Some(w) => div().w(px(w)).child(text),
            None => div().whitespace_nowrap().child(text),
        });
    if let Some(key) = key {
        row = row.child(
            div()
                .ml(px(8.0))
                .h(px(20.0))
                .min_w(px(20.0))
                .px(px(5.0))
                .rounded(px(corner - 2.0))
                .bg(ink.opacity(0x1F as f32 / 255.0))
                .border_1()
                .border_color(ink.opacity(0x38 as f32 / 255.0))
                .text_size(px(12.0))
                .line_height(px(20.0))
                .font_weight(FontWeight(630.0))
                .flex()
                .justify_center()
                .child(key),
        );
    }
    row.into_any_element()
}

/// Hint placement for a control at `(x, y, w, h)`: below it in the top half of
/// the window, above it in the bottom half, centred and kept 12 px inside.
pub fn place(control: (f32, f32, f32, f32), bubble: (f32, f32), window: (f32, f32)) -> (f32, f32) {
    let (cx, cy, cw, ch) = control;
    let (bw, bh) = bubble;
    let y = if cy > window.1 / 2.0 { cy - bh - 8.0 } else { cy + ch + 8.0 };
    let x = cx + cw / 2.0 - bw / 2.0;
    (x.clamp(12.0, (window.0 - bw - 12.0).max(12.0)), y.clamp(12.0, (window.1 - bh - 12.0).max(12.0)))
}
