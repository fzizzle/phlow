//! The sheet of shortcuts in the window: the same glass as the queue over the
//! deck, in the middle of everything. It keeps the keyboard while it is open,
//! which goes back to what had it.

use std::rc::Rc;
use std::time::Instant;

use gpui::{
    AnyElement, App, BorderStyle, Bounds, Context, Edges, FocusHandle, Hsla, InteractiveElement, IntoElement, KeyDownEvent,
    ParentElement, Pixels, Role, ScrollEvent, SharedString, StatefulInteractiveElement, Styled, Window, div, fill,
    point, px, quad, size,
};
use phlow_theme::Tokens;

use super::inlay::wheel;
use super::overlays::PanelSpot;
use super::queue::{Back, faded, shows};
use super::{Experiment, PhlowRoot, RoomField, Tip, board, hex, keys, white};
use crate::flat;
use crate::glass::{GlassKind, Panel, RoomSample, glass_panel, hsla, radius, sheet_scrim};
use crate::header::Rect;
use crate::help::{ARTWORK_SHORTCUTS, HelpLayout, KEYS_GAP, KEYS_WIDTH, ROW_HEIGHT, SHORTCUTS, Under, help_layout, keycaps, useful};
use crate::icons::Glyph;
use crate::inlay::{FADE, ListScroll, TOP_FADE};
use crate::layout::Frame;
use crate::listening::popover_middle;
use crate::stack::MotionStyle;
use crate::state::{Key, KeyPress, View};
use crate::text::{BODY_TRACKING, Line, Look, fit_line, full_line};

/// A key: its height, what it is wide at least, the space beside its name, its
/// corners, and how far the next one stands.
const CAP: (f32, f32, f32, f32, f32) = (26.0, 26.0, 7.0, 5.0, 5.0);
/// Size and weight of its name.
const CAP_TEXT: (f32, f32) = (13.0, 630.0);
/// White of its face and of its edge, and the dark it stands on.
const CAP_FACE: f32 = 0x1F as f32 / 255.0;
const CAP_EDGE: f32 = 0x38 as f32 / 255.0;
const CAP_FOOT: f32 = 0.45;
/// White of what a key does.
const WORDS: f32 = 0xD9 as f32 / 255.0;
/// Dark over what is behind the sheet.
const DIM: f32 = 0.4;
/// How strongly a row shows whose keys do nothing where the sheet is open.
const IDLE_ROW: f32 = 0.4;

/// Theme, scale, width and whether the artwork has the transport shortcuts.
type Set = (u64, f32, f32, bool);

/// A row as it is set: its keys, and what they do.
struct Row {
    caps: Vec<Line>,
    words: Line,
}

pub(super) struct Help {
    /// Focus of the button that closes the sheet.
    pub(super) focus: FocusHandle,
    pub(super) scroll: ListScroll,
    back: Option<Back>,
    /// When the sheet opened.
    opened: Option<Instant>,
    /// Its button is about to get the keyboard because the sheet opens. Nobody
    /// went to it, so it has no hint.
    arriving: bool,
    rows: Option<(Set, Rc<[Row]>)>,
    /// The keys on the controls, and the keyboard over the deck.
    pub(super) keys: keys::Keys,
    pub(super) board: board::Keyboard,
}

impl Help {
    pub(super) fn new(focus: FocusHandle) -> Self {
        Self {
            focus,
            scroll: ListScroll::default(),
            back: None,
            opened: None,
            arriving: false,
            rows: None,
            keys: keys::Keys::default(),
            board: board::Keyboard::default(),
        }
    }

    /// Where the keys of each row end.
    #[cfg(test)]
    pub(super) fn keys_end(&self, scale: f32) -> Vec<f32> {
        let rows = &self.rows.as_ref().expect("it was drawn").1;
        rows.iter().map(|row| row.keys(scale).last().map_or(0.0, |(x, w)| x + w)).collect()
    }

    /// Whether the button got the keyboard because the sheet opened.
    pub(super) fn arrived(&mut self) -> bool {
        std::mem::take(&mut self.arriving)
    }
}

impl PhlowRoot {
    /// The sheet was opened, or closed.
    pub(super) fn help_toggled(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hints.pointer_down();
        if self.browse.help_open && self.help.board.is_open() && self.toggle_board(window, cx) {
            return;
        }
        if self.browse.help_open {
            self.cancel_stack(cx);
            self.let_go_ruler(cx);
            self.let_go_songs(cx);
            self.let_go_deck(cx);
            self.help.back = self.keep_back(window, cx);
            self.help.opened = Some(Instant::now());
            self.help.scroll.reset();
            let close = self.help.focus.clone();
            self.help.arriving = !close.is_focused(window);
            window.focus(&close, cx);
        } else {
            self.help.opened = None;
            let back = self.help.back.take();
            self.give_back(back, window, cx);
        }
        cx.notify();
    }

    /// Closes the sheet from its button, or from outside.
    pub(super) fn close_help(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.browse.help_open || self.help.board.is_open() {
            self.go(KeyPress::new(Key::Question), window, cx);
        }
    }

    /// A key while the sheet is open: it scrolls, or closes it. Everything else
    /// waits. Enter and Space are for the button, which has the keyboard.
    pub(super) fn help_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let (w, h) = self.last_size;
        let view = self.help_place(&self.frame_now(w, h)).body.h;
        let (full, now) = (self.motion_style() == MotionStyle::Full, Instant::now());
        let scroll = &mut self.help.scroll;
        let moved = match e.keystroke.key.as_str() {
            "escape" if !e.is_held => return self.close_help(window, cx),
            "up" => scroll.by(-ROW_HEIGHT, full, now),
            "down" => scroll.by(ROW_HEIGHT, full, now),
            "pageup" => scroll.by(-(view - ROW_HEIGHT).max(ROW_HEIGHT), full, now),
            "pagedown" => scroll.by((view - ROW_HEIGHT).max(ROW_HEIGHT), full, now),
            "home" => scroll.go(0.0, full, now),
            "end" => scroll.go(f64::MAX, full, now),
            name => {
                if e.keystroke.key_char.as_deref().unwrap_or(name) == "?" && !e.is_held {
                    self.close_help(window, cx);
                } else if !e.is_held && self.leads_out(e) {
                    self.close_help(window, cx);
                    self.on_key(e, window, cx);
                }
                return;
            }
        };
        if moved {
            self.hints.pointer_down();
            cx.notify();
        }
    }

    /// Whether a key on the sheet can be tried right away: it does something
    /// here, and closes the sheet for that. The sheet never did this before the
    /// experiment.
    fn leads_out(&self, e: &KeyDownEvent) -> bool {
        let row = match (e.keystroke.key.as_str(), e.keystroke.modifiers.shift) {
            ("1" | "2" | "3", _) => "1 / 2 / 3",
            ("/", _) => "/",
            ("left" | "right", true) => "Shift ← →",
            ("m", false) => "M",
            ("q", false) => "Q",
            ("v", false) if self.immersive() && !self.browse.queue_open => "V",
            ("f", false) => "F",
            _ => return false,
        };
        self.experiment(Experiment::Help) && useful(row, self.under_help())
    }

    fn artwork_shortcuts(&self) -> bool {
        !self.browse.queue_open && (self.overtones_on() || self.line_by_line_on() || self.scene_on())
    }

    fn under_help(&self) -> Under {
        match self.browse.view() {
            _ if self.browse.queue_open => Under::Queue,
            // Neither has records to walk or letters to jump to.
            _ if self.settings.open => Under::Songs,
            View::Albums { .. } => Under::Albums,
            View::Artists => Under::Artists,
            View::Songs => Under::Songs,
            View::Listening { .. } => Under::Listening,
        }
    }

    /// Advances the sheet once a frame. Returns whether it needs another.
    pub(super) fn advance_help(&mut self, f: &Frame, now: Instant) -> bool {
        if !self.browse.help_open {
            return false;
        }
        let l = self.help_place(f);
        self.help.scroll.extent(l.content, l.body.h);
        self.help.scroll.step(now) || self.help_shows(now) < 1.0
    }

    /// How far the sheet has appeared.
    pub(super) fn help_shows(&self, now: Instant) -> f32 {
        shows(self.help.opened, self.motion_style(), now)
    }

    /// The sheet, over everything but the hints. A press beside it closes it.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn help_sheet(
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
        self.browse.help_open.then_some(())?;
        let l = self.help_place(f);
        let rect = l.panel;
        let r = radius(&self.theme, GlassKind::Sheet, f.class);
        let overlay = self.overlay(&PanelSpot { kind: GlassKind::Sheet, rect, radius: r }, scale, now, cx);
        let band = (rect.y / f.h.max(1.0), (rect.y + rect.h) / f.h.max(1.0));
        let scrim = sheet_scrim(&self.theme, &self.behind(room, held, band, tokens), band);
        let glass = glass_panel(&Panel { kind: GlassKind::Sheet, radius: r, overlay, scrim }, room, &self.theme)
            .id("help-glass")
            .absolute()
            .left(px(rect.x))
            .top(px(rect.y))
            .w(px(rect.w))
            .h(px(rect.h))
            .occlude();
        let sign = self.sheet_sign(Glyph::Keyboard, rect.x + 20.0, rect.y + popover_middle(), tokens);
        let close = self.close_button(Tip::CloseHelp, l.close, tokens, window, cx);
        let keyboard = self.board_available(cx).then(|| {
            div()
                .id("illustrated-keyboard")
                .absolute()
                .left(px(rect.x + 52.0))
                .top(px(rect.y + popover_middle() - 17.0))
                .h(px(34.0))
                .px(px(10.0))
                .flex()
                .items_center()
                .text_size(px(14.0))
                .text_color(hsla(tokens.text_primary))
                .rounded(px(flat::corner(7.0)))
                .bg(white(0.08))
                .hover(|s| s.bg(white(0.16)))
                .role(Role::Button)
                .aria_label("Illustrated keyboard")
                .aria_keyshortcuts("F1")
                .cursor(gpui::CursorStyle::PointingHand)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.toggle_board(window, cx);
                }))
                .child("Illustrated keyboard   F1")
        });
        let rows = self.help_rows(&l, scale, window);
        let outside = div().id("help-outside").absolute().size_full().occlude().bg(flat::veil(DIM));
        Some(
            div()
                .id("help-sheet")
                .absolute()
                .left(px(0.0))
                .top(px(0.0))
                .size_full()
                .role(Role::Dialog)
                .aria_label("Keyboard shortcuts")
                .opacity(self.help_shows(now))
                .child(outside.on_any_mouse_down(cx.listener(|this, _, window, cx| {
                    this.close_help(window, cx);
                    window.prevent_default();
                    cx.stop_propagation();
                })))
                .child(glass)
                .child(sign)
                .children(keyboard)
                .child(close)
                .child(
                    div()
                        .id("help")
                        .absolute()
                        .left(px(l.body.x))
                        .top(px(l.body.y))
                        .w(px(l.body.w))
                        .h(px(l.body.h))
                        .role(Role::List)
                        .overflow_hidden()
                        .on_scroll(cx.listener(|this, e: &ScrollEvent, _, cx| this.help_scroll(e, cx)))
                        .children(rows),
                )
                .into_any_element(),
        )
    }

    fn help_scroll(&mut self, e: &ScrollEvent, cx: &mut Context<Self>) {
        let full = self.motion_style() == MotionStyle::Full;
        if !e.modifiers.control && wheel(&mut self.help.scroll, e, ROW_HEIGHT / 2.0, full, Instant::now()) {
            cx.notify();
        }
    }

    /// The rows that show, each a thing of its own for who cannot see them.
    fn help_rows(&mut self, l: &HelpLayout, scale: f32, window: &Window) -> Vec<AnyElement> {
        let dev = |v: f32| (v * scale).round() / scale;
        let set = self.help_set(l, scale, window);
        let artwork = self.artwork_shortcuts();
        let under = self.experiment(Experiment::Help).then(|| self.under_help());
        let scroll = &self.help.scroll;
        let pos = dev(scroll.pos());
        let fades = (dev(scroll.pos().min(TOP_FADE)), dev(scroll.below().min(FADE)));
        let view = (l.body.y, l.body.y + l.body.h);
        let seen = l.rows.iter().enumerate().filter(|(_, r)| r.y + r.h > pos && r.y < pos + l.body.h);
        seen.map(|(i, r)| {
            let (keys, words) = if artwork { ARTWORK_SHORTCUTS[i] } else { SHORTCUTS[i] };
            let top = r.y - pos;
            let row = (view.0 + top, view.0 + top + r.h);
            let set = set.clone();
            let idle = match under {
                // Of the views that it is for, only Line by Line has a way back.
                _ if artwork => keys == "B" && !self.line_by_line_on(),
                under => under.is_some_and(|under| !useful(keys, under)),
            };
            div()
                .id(("help-row", i))
                .absolute()
                .left(px(r.x))
                .top(px(top))
                .w(px(r.w))
                .h(px(r.h))
                .role(Role::ListItem)
                .aria_label(SharedString::from(format!("{keys}: {words}")))
                .aria_position_in_set(i + 1)
                .aria_size_of_set(SHORTCUTS.len())
                .opacity(if idle { IDLE_ROW } else { 1.0 })
                .children(faded(move |b, window, cx| set[i].paint(b, window, cx), row, view, fades, scale))
                .into_any_element()
        })
        .collect()
    }

    /// The words of the rows, set once.
    fn help_set(&mut self, l: &HelpLayout, scale: f32, window: &Window) -> Rc<[Row]> {
        let width = l.rows.first().map_or(0.0, |r| r.w);
        let artwork = self.artwork_shortcuts();
        let set = (self.theme_rev, scale, width, artwork);
        if let Some((was, rows)) = &self.help.rows
            && *was == set
        {
            return rows.clone();
        }
        let family = SharedString::from(self.theme.fonts.body.clone());
        let hit = self.theme.type_scale.set(width < 400.0).hit;
        let cap = Look { family: family.clone(), weight: CAP_TEXT.1, size: CAP_TEXT.0, line: CAP.0, tracking: 0.0 };
        let word = Look { family, weight: hit.weight as f32, size: hit.size, line: hit.line, tracking: BODY_TRACKING };
        let room = (width - KEYS_WIDTH - KEYS_GAP).max(0.0);
        let shortcuts = if artwork { &ARTWORK_SHORTCUTS[..] } else { SHORTCUTS };
        let rows: Rc<[Row]> = shortcuts
            .iter()
            .copied()
            .map(|(keys, words)| Row {
                caps: keycaps(keys).iter().flatten().map(|name| full_line(name, &cap, window)).collect(),
                words: fit_line(words, &word, room, window),
            })
            .collect();
        self.help.rows = Some((set, rows.clone()));
        rows
    }

    /// Where the sheet is in this view.
    pub(super) fn help_place(&self, f: &Frame) -> HelpLayout {
        help_layout(f, matches!(self.browse.view(), View::Albums { .. }))
    }

    /// The button that closes the sheet of shortcuts.
    pub(super) fn close_help_rect(&self, f: &Frame) -> Option<Rect> {
        let sheet = self.browse.help_open.then(|| self.help_place(f).close);
        sheet.or_else(|| self.close_board_rect())
    }
}

/// Ink of a key in flat.
const FLAT_CAP: f32 = 0.16;

impl Row {
    /// Where its keys are from its left end on, and how wide. The last one ends
    /// where the gap to the words begins.
    fn keys(&self, scale: f32) -> Vec<(f32, f32)> {
        let dev = |v: f32| (v * scale).round() / scale;
        let wide: Vec<f32> = self.caps.iter().map(|name| dev(cap_width(name))).collect();
        let gap = dev(CAP.4);
        let all = wide.iter().sum::<f32>() + gap * wide.len().saturating_sub(1) as f32;
        let mut x = dev(KEYS_WIDTH) - all;
        let place = |w| {
            let at = (x, w);
            x += w + gap;
            at
        };
        wide.into_iter().map(place).collect()
    }

    fn paint(&self, b: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let scale = window.scale_factor();
        let dev = |v: f32| (v * scale).round() / scale;
        let (left, middle) = (f32::from(b.left()), f32::from(b.center().y));
        let (none, pixel) = (gpui::transparent_black(), px(1.0));
        let bar = |x: f32, y: f32, w: f32, h: f32| Bounds { origin: point(px(x), px(y)), size: size(px(w), px(h)) };
        let edge = |color: Hsla, at, widths| quad(at, px(CAP.3), none, widths, color, BorderStyle::Solid);
        let (top, h) = (dev(middle - CAP.0 / 2.0), dev(CAP.0));
        for (name, (x, w)) in self.caps.iter().zip(self.keys(scale)) {
            let x = dev(left) + x;
            let at = bar(x, top, w, h);
            // Its foot is under it: the lower rim of the same shape, one pixel down.
            let foot = Edges { bottom: px(2.0), ..Edges::all(px(0.0)) };
            if flat::on() {
                // A key is a shade of the sheet, without an edge or a foot.
                window.paint_quad(fill(at, white(FLAT_CAP)).corner_radii(px(2.0)));
                let origin = point(px(x + (w - name.width()) / 2.0), px(top));
                name.paint(window.pixel_snap_point(origin), white(1.0), window, cx);
                continue;
            }
            window.paint_quad(edge(hex(0x05080D, CAP_FOOT), bar(x, top + 1.0, w, h), foot));
            window.paint_quad(fill(at, white(CAP_FACE)).corner_radii(px(CAP.3)));
            window.paint_quad(edge(white(CAP_EDGE), at, Edges::all(pixel)));
            let origin = point(px(x + (w - name.width()) / 2.0), px(top));
            name.paint(window.pixel_snap_point(origin), white(1.0), window, cx);
        }
        let words = point(px(left + KEYS_WIDTH + KEYS_GAP), px(middle - self.words.height() / 2.0));
        self.words.paint(window.pixel_snap_point(words), white(WORDS), window, cx);
    }
}

/// Width of the key with this name on it.
fn cap_width(name: &Line) -> f32 {
    (name.width() + 2.0 * CAP.2).max(CAP.1)
}
