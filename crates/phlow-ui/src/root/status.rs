//! What stands in for music while there is none, and the toast.

use std::time::{Duration, Instant};

use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, Role, SharedString, Stateful,
    StatefulInteractiveElement, Styled, Task, div, prelude::FluentBuilder, px,
};
use phlow_audio::QueueKey;
use phlow_theme::Tokens;

use super::{Experiment, PhlowRoot, shadow, white};
use crate::flat::{self, apart, bubble};
use crate::glass::hsla;
use crate::header::Rect;
use crate::import::{ImportView, still_sweep, sweep};
use crate::layout::Frame;
use crate::songs::Sheet;
use crate::player::{fault_is_of_the_file, fault_words};

/// How long a toast stays.
const TOAST_FOR: Duration = Duration::from_secs(6);
/// Space between a toast and the index under it.
const TOAST_GAP: f32 = 8.0;
/// Height of a toast of one line, and what it takes from the end of the Songs
/// table, with the space between them.
const TOAST_HEIGHT: f32 = 34.0;
pub(super) const MESSAGE_ROOM: f32 = TOAST_HEIGHT + TOAST_GAP;
/// Space beside a toast in the header, and the widths it may have there.
const HEADER_GAP: f32 = 16.0;
const HEADER_WIDTHS: (f32, f32) = (280.0, 640.0);

/// What there is to say. Each message leaves by itself after a while.
#[derive(Default)]
pub(super) struct Toasts {
    words: Option<(SharedString, Task<()>)>,
    /// Songs that failed, in the order they did.
    skips: Vec<Skip>,
    skips_timer: Option<Task<()>>,
}

/// One occurrence of a song that could not be played.
pub(super) struct Skip {
    key: QueueKey,
    name: SharedString,
    /// The engine's words.
    message: String,
}

impl PhlowRoot {
    /// The import state, centred between the header and the deck: with no
    /// albums there is no cover.
    pub(super) fn status(&self, f: &Frame, tokens: &Tokens, now: Instant) -> Option<AnyElement> {
        if !self.snap.albums.is_empty() || self.experiment(Experiment::Import) || self.settings.open {
            return None;
        }
        let bar = |(x, w): (f32, f32)| -> Stateful<gpui::Div> {
            let width = (f.reading * 0.5).clamp(120.0, 320.0);
            div()
                .id("import-progress")
                .role(Role::ProgressIndicator)
                .relative()
                .w(px(width))
                .h(px(4.0))
                .rounded(px(2.0))
                .bg(hsla(tokens.playback_track))
                .child(
                    div()
                        .absolute()
                        .left(px(width * x))
                        .w(px(width * w))
                        .h_full()
                        .rounded(px(2.0))
                        .bg(hsla(tokens.playback_fill)),
                )
        };
        let content = match self.import.view() {
            ImportView::Waiting => return None,
            ImportView::Walking => {
                let part = if self.still() {
                    still_sweep()
                } else {
                    sweep(now.saturating_duration_since(self.started).as_secs_f32())
                };
                bar(part).aria_label("Looking for music").into_any_element()
            }
            ImportView::Reading { done, total } => bar((0.0, done as f32 / total as f32))
                .aria_label(SharedString::from(format!("Importing music, {done} of {total}")))
                .aria_numeric_value(done as f64)
                .aria_min_numeric_value(0.0)
                .aria_max_numeric_value(total as f64)
                .into_any_element(),
            ImportView::Failed(_) | ImportView::Offline(_) | ImportView::Empty => {
                let message = self.import.message(&self.roots)?;
                div()
                    .max_w(px(f.reading))
                    .px(px(24.0))
                    .text_center()
                    .text_size(px(16.0))
                    .line_height(px(22.0))
                    .text_color(hsla(tokens.text_secondary))
                    .child(message)
                    .into_any_element()
            }
        };
        let top = f.header_top() + f.header_button() + 6.0;
        Some(
            div()
                .absolute()
                .left(px(0.0))
                .top(px(top))
                .w(px(f.w))
                .h(px((f.player_top - top).max(0.0)))
                .flex()
                .items_center()
                .justify_center()
                .child(content)
                .into_any_element(),
        )
    }

    // ---------------------------------------------------------------- toast

    /// Says `message` for a while.
    pub(super) fn show_toast(&mut self, message: String, cx: &mut Context<Self>) {
        eprintln!("phlow: {message}");
        self.say(message, cx);
    }

    /// The same for what went as it should, which is no news for the log.
    pub(super) fn say(&mut self, message: String, cx: &mut Context<Self>) {
        // It takes the place of what is on show. The deck may still be speaking of a song.
        let in_deck = self.player.key();
        self.forget_skips(|key| Some(key) != in_deck);
        let timer = Self::after_toast(cx, |toasts| toasts.words = None);
        self.toasts.words = Some((message.into(), timer));
    }

    /// What was said is said in full elsewhere now.
    pub(super) fn hush(&mut self) {
        self.toasts.words = None;
    }

    fn after_toast(cx: &mut Context<Self>, over: impl FnOnce(&mut Toasts) + 'static) -> Task<()> {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TOAST_FOR).await;
            let _ = this.update(cx, |this, cx| {
                over(&mut this.toasts);
                cx.notify();
            });
        })
    }

    /// The occurrence `key` of a song failed. Nothing is said as long as the
    /// deck shows it: see [`Self::skips_shown`].
    pub(super) fn note_skip(&mut self, key: QueueKey, message: &str, cx: &mut Context<Self>) {
        // Without an output the song stays in the deck, which says so.
        if !fault_is_of_the_file(message) {
            return;
        }
        let skip = Skip { key, name: self.queued_name(key), message: message.to_owned() };
        self.toasts.skips.retain(|s| s.key != key);
        self.toasts.skips.push(skip);
        self.toasts.skips_timer = Some(Self::after_toast(cx, |toasts| toasts.skips.clear()));
    }

    /// The entries that failed, as far as something is to be said about them.
    pub(super) fn skipped(&self) -> impl Iterator<Item = QueueKey> {
        self.toasts.skips.iter().map(|s| s.key)
    }

    /// Nothing has to be said any more about the failures that `over` is true
    /// for. Returns whether there were any.
    pub(super) fn forget_skips(&mut self, over: impl Fn(QueueKey) -> bool) -> bool {
        let skips = &mut self.toasts.skips;
        let before = skips.len();
        skips.retain(|s| !over(s.key));
        let forgot = skips.len() != before;
        if skips.is_empty() {
            self.toasts.skips_timer = None;
        }
        forgot
    }

    /// The songs that failed and can be named. One is once the deck has gone on
    /// to another: until then the deck says it.
    fn skips_shown(&self) -> impl Iterator<Item = &Skip> {
        let shown = self.player.key();
        self.toasts.skips.iter().filter(move |s| Some(s.key) != shown)
    }

    /// What the toast says now: words that may be cut, their end that may not,
    /// and why.
    pub(super) fn toast_words(&self) -> Option<(SharedString, SharedString, Option<&'static str>)> {
        let mut skips = self.skips_shown().map(|s| (&s.name, fault_words(&s.message)));
        let Some((name, (words, word))) = skips.next() else {
            let (words, _) = self.toasts.words.as_ref()?;
            // It may be said in the middle of the window already.
            let said = self.snap.albums.is_empty() && self.import.view() == ImportView::Failed(words);
            return (!said).then(|| (words.clone(), SharedString::default(), None));
        };
        let (end, why) = match skips.count() {
            0 => ("”".into(), words),
            more => (format!("” and {more} more").into(), word),
        };
        Some((format!("Skipped “{name}").into(), end, Some(why)))
    }

    /// Whether there is anything for a toast to say while there is music.
    pub(super) fn has_toast(&self) -> bool {
        self.toasts.words.is_some() || self.skips_shown().next().is_some()
    }

    /// Between the two groups of the header, if a toast has room there and
    /// search does not grow over it.
    pub(super) fn toast_spot_in_header(&self, f: &Frame, now: Instant) -> Option<Rect> {
        let hl = self.header_plan(f, false);
        let edge = if self.one_key() { hl.tools.x } else { hl.search.x };
        let (from, to) = (hl.left.x + hl.left.w + HEADER_GAP, edge - HEADER_GAP);
        (!self.search.grown(now) && to - from >= HEADER_WIDTHS.0).then(|| {
            let w = (to - from).min(HEADER_WIDTHS.1);
            let y = hl.left.y + (hl.left.h - TOAST_HEIGHT) / 2.0;
            Rect { x: (from + to - w) / 2.0, y, w, h: TOAST_HEIGHT }
        })
    }

    /// Where a toast of one line goes while the table shows: never over a song.
    fn toast_spot_at_table(&self, f: &Frame, now: Instant) -> Option<Rect> {
        if !self.shows_table() {
            return None;
        }
        if let Some(spot) = self.toast_spot_in_header(f, now).filter(|_| !self.message_under_table()) {
            return Some(spot);
        }
        let (full, w) = (Sheet::new(f).panel, (f.player_w - 32.0).max(200.0));
        Some(Rect { x: (f.w - w) / 2.0, y: full.y + full.h - TOAST_HEIGHT, w, h: TOAST_HEIGHT })
    }

    /// Above the index, whose letters and strip stay free, as does the deck.
    pub(super) fn toast_element(&self, f: &Frame, tokens: &Tokens, now: Instant) -> Option<AnyElement> {
        let (what, end, why) = self.toast_words()?;
        let spot = self.toast_spot_at_table(f, now);
        let width = spot.map_or((f.player_w - 32.0).max(200.0), |r| r.w);
        let said = SharedString::from(why.map_or(what.to_string(), |why| format!("{what}{end}. {why}")));
        let (ground, ink) = bubble();
        let (ink, quiet) =
            if self.is_flat() { (ink, ink.opacity(0.8)) } else { (hsla(tokens.text_primary), hsla(tokens.text_secondary)) };
        // A long name gives way to how many there are and what is wrong.
        let what = div().min_w(px(0.0)).map(|d| if why.is_some() || spot.is_some() { d.truncate() } else { d }).child(what);
        let what = div().min_w(px(0.0)).flex().child(what).when(!end.is_empty(), |d| {
            d.child(div().flex_none().debug_selector(|| "toast-end".into()).child(end))
        });
        let why = why.map(|why| div().flex_none().text_color(quiet).child(why));
        Some(
            div()
                .absolute()
                .map(|d| match spot {
                    Some(r) => d.left(px(r.x)).top(px(r.y)),
                    None => d.left(px((f.w - width) / 2.0)).bottom(px(f.h - f.index_top + TOAST_GAP)),
                })
                .w(px(width))
                .flex()
                .justify_center()
                .child(
                    div()
                        .id("toast")
                        .debug_selector(|| "toast".into())
                        .role(Role::Alert)
                        .aria_label(said)
                        .max_w_full()
                        .flex()
                        .gap(px(8.0))
                        .px(px(12.0))
                        .py(px(8.0))
                        .rounded(px(if flat::on() { 3.0 } else { 8.0 }))
                        .bg(ground)
                        .shadow(apart(2.0, vec![shadow(white(0x1F as f32 / 255.0), 0.0, 0.0, 1.0, false)]))
                        .text_size(px(13.0))
                        .line_height(px(18.0))
                        .text_color(ink)
                        .child(what)
                        .children(why),
                )
                .into_any_element(),
        )
    }
}
