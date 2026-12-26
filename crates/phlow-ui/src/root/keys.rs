//! Keys that show where they work: every control holds up its own while Alt is
//! down, and one that was clicked shows it for a moment. Nothing here changes
//! what a key does, and all of it is part of the experiment `Help`.
//!
//! Where a control is comes from its hint, so a control that moves or goes takes
//! its key along.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, Context, DispatchPhase, FontWeight, IntoElement, KeyDownEvent, ModifiersChangedEvent, MouseButton,
    MouseDownEvent, MouseUpEvent, ParentElement, SharedString, Styled, Task, Window, canvas, div, point, px,
};

use super::player::Part;
use super::queue::shows;
use super::{Experiment, PhlowRoot, Tip, hex, shadow, wake_at};
use crate::flat::{self, apart, bubble};
use crate::header::{Control, HeaderLayout, Rect};
use crate::keyboard::{Side, TAG_HEIGHT, place_tags, way_to};
use crate::layout::Frame;
use crate::state::View;
use crate::text::{Look, full_line};

/// How long Alt is down before the keys show. Alt with another key, or to go to
/// another window, is over by then.
pub(super) const HOLD: Duration = Duration::from_millis(180);
/// How long the key of a control that was clicked shows, and how often at most.
pub(super) const LESSON: Duration = Duration::from_millis(1800);
const LESSONS: u8 = 3;
/// Height of the strip over the letters of the index.
const STRIP: f32 = 18.0;
/// A press that moved further than this was a drag.
const SLOP: f32 = 6.0;

/// A key that is to be pressed, or is down: its face and its letters. The same
/// everywhere, so that a pale key always means this.
const PALE: u32 = 0xF1F3F5;
const PALE_INK: u32 = 0x151A20;
const TAG_TEXT: (f32, f32) = (12.0, 650.0);
/// Beside the name of a key, and between two of them.
const TAG_SIDE: f32 = 6.0;
const TAG_NEXT: f32 = 3.0;

/// Keys beside what they are for. One entry of `caps` is pressed at once.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Tag {
    pub(super) caps: Vec<SharedString>,
    at: Rect,
    side: Side,
}

impl Tag {
    fn new(cap: &'static str, at: Rect, side: Side) -> Self {
        Self { caps: vec![cap.into()], at, side }
    }
}

/// What a click showed the key for.
#[derive(Clone, Debug, PartialEq)]
enum Lesson {
    /// The control with this key.
    Control(SharedString),
    /// The record that was clicked, and the keys that lead there.
    Way(Vec<SharedString>),
}

#[derive(Default)]
pub(super) struct Keys {
    /// Since when Alt is down, with nothing but Shift beside it.
    held: Option<Instant>,
    timer: Option<(Instant, Task<()>)>,
    /// Where the button went down, and the record and order the covers were at.
    pressed: Option<((f32, f32), usize, u64)>,
    /// The record and order before a click that may have led to another.
    left: Option<(usize, u64)>,
    lesson: Option<(Lesson, Instant)>,
    /// How often the key of each control was shown. One that was used is known.
    taught: HashMap<SharedString, u8>,
}

impl Keys {
    /// Whether the controls hold up their keys.
    pub(super) fn revealed(&self, now: Instant) -> bool {
        self.held.is_some_and(|at| now >= at + HOLD)
    }

    /// The keys that a click shows now.
    #[cfg(test)]
    pub(super) fn lesson_caps(&self) -> Vec<String> {
        match &self.lesson {
            Some((Lesson::Control(cap), _)) => vec![cap.to_string()],
            Some((Lesson::Way(caps), _)) => caps.iter().map(|c| c.to_string()).collect(),
            None => Vec::new(),
        }
    }

    pub(super) fn forget_lesson(&mut self) {
        self.lesson = None;
    }

    /// Counts a lesson. Returns whether there was one left.
    fn teach(&mut self, what: &SharedString) -> bool {
        let times = self.taught.entry(what.clone()).or_default();
        *times += 1;
        *times <= LESSONS
    }

    fn know(&mut self, what: impl Into<SharedString>) {
        self.taught.insert(what.into(), LESSONS);
    }
}

/// What the lessons call the keys of a way: they are learned together.
fn sort_of_way(way: &[SharedString]) -> &'static str {
    match way[0].as_ref() {
        "←" | "→" => "arrows",
        "PgUp" | "PgDn" => "pages",
        "Home" | "End" => "ends",
        _ => "letters",
    }
}

/// What a key is called on a control, and among the ways.
fn name_of(e: &KeyDownEvent) -> Option<&'static str> {
    let shift = e.keystroke.modifiers.shift;
    Some(match e.keystroke.key.as_str() {
        "left" if shift => "Shift ←",
        "right" if shift => "Shift →",
        "left" | "right" => "arrows",
        "pageup" | "pagedown" => "pages",
        "home" | "end" => "ends",
        "space" => "Space",
        "escape" => "Esc",
        "enter" => "Enter",
        "1" => "1",
        "2" => "2",
        "3" => "3",
        "/" => "/",
        "?" => "?",
        "m" if !shift => "M",
        "q" if !shift => "Q",
        "f" if !shift => "F",
        key if key.len() == 1 && key.as_bytes()[0].is_ascii_lowercase() => "letters",
        _ => return None,
    })
}

impl PhlowRoot {
    /// The new behaviour of the keys was turned on, or off. Off leaves nothing
    /// behind; what was open as a sheet stays open.
    pub(super) fn experiment_changed_help(&mut self, enabled: bool, _: &mut Window, cx: &mut Context<Self>) {
        if !enabled {
            self.help.keys = Keys::default();
            self.help.board.put_away();
        }
        cx.notify();
    }

    /// Alt or Shift went down or up.
    pub(super) fn on_modifiers(&mut self, e: &ModifiersChangedEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.experiment(Experiment::Help) {
            return;
        }
        let m = e.modifiers;
        let alt = m.alt && !m.control && !m.platform && !m.function;
        let keys = &mut self.help.keys;
        match (alt, keys.held) {
            (true, None) => {
                let now = Instant::now();
                keys.held = Some(now);
                keys.timer = Some((now + HOLD, wake_at(now + HOLD, cx)));
            }
            (false, Some(_)) => self.let_go_keys(cx),
            _ => {}
        }
        if self.help.board.is_open() {
            // Shift changes what is on them.
            cx.notify();
        }
    }

    /// Alt is up, or is another window's now, and so is every other key.
    pub(super) fn let_go_keys(&mut self, cx: &mut Context<Self>) {
        self.help.board.all_up();
        if self.help.keys.held.take().is_some() {
            self.help.keys.timer = None;
            cx.notify();
        }
    }

    /// While the keys show they work with Alt still down: the press without it.
    pub(super) fn without_alt(&mut self, e: &KeyDownEvent) -> Option<KeyDownEvent> {
        if !self.experiment(Experiment::Help) {
            return None;
        }
        let m = e.keystroke.modifiers;
        let plain = !m.control && !m.platform && !m.function;
        let shown = m.alt && plain && self.help.keys.revealed(Instant::now());
        if (shown || plain && !m.alt)
            && let Some(name) = name_of(e) {
            self.help.keys.know(name);
        }
        shown.then(|| {
            let mut e = e.clone();
            e.keystroke.modifiers.alt = false;
            e
        })
    }

    /// Follows Alt, the clicks and the keyboard, once a frame. Returns whether
    /// anything of it still moves.
    pub(super) fn advance_keys(&mut self, f: &Frame, now: Instant, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.experiment(Experiment::Help) {
            return false;
        }
        if self.help.keys.held.is_some() && !window.modifiers().alt {
            // It went up where nobody told us.
            self.let_go_keys(cx);
        }
        self.learn_way(now);
        if self.help.keys.lesson.as_ref().is_some_and(|(_, at)| now >= *at + LESSON) {
            self.help.keys.lesson = None;
        }
        let board = self.advance_board(f, now, window, cx);
        let keys = &self.help.keys;
        let due = keys.held.map(|at| at + HOLD).filter(|at| *at > now).or(keys.lesson.as_ref().map(|(_, at)| *at + LESSON));
        if due != keys.timer.as_ref().map(|(at, _)| *at) {
            self.help.keys.timer = due.map(|at| (at, wake_at(at, cx)));
        }
        board || self.keys_since(now).is_some_and(|at| self.tag_shows(at, now) < 1.0)
    }

    /// Since when the keys show that are to be seen now.
    fn keys_since(&self, now: Instant) -> Option<Instant> {
        let keys = &self.help.keys;
        let held = keys.held.filter(|_| keys.revealed(now)).map(|at| at + HOLD);
        held.or(keys.lesson.as_ref().map(|(_, at)| *at))
    }

    fn tag_shows(&self, since: Instant, now: Instant) -> f32 {
        shows(Some(since), self.motion_style(), now)
    }

    // ------------------------------------------------------------ what a click teaches

    /// The button went down on something, before it does anything there.
    fn key_pointer_down(&mut self, at: (f32, f32), hl: &HeaderLayout, window: &Window) {
        self.help.keys.lesson = None;
        self.help.keys.pressed = Some((at, self.browse.album_target as usize, self.browse.order_rev));
        if self.help.keys.revealed(Instant::now()) {
            return;
        }
        let f = self.file_frame(self.frame_now(self.last_size.0, self.last_size.1));
        let control = |t: &Tag| t.side != Side::Middle && t.at.contains(at.0, at.1);
        let Some(tag) = self.key_tags(&f, hl, window).into_iter().find(control) else { return };
        if self.help.keys.teach(&tag.caps[0]) {
            self.help.keys.lesson = Some((Lesson::Control(tag.caps[0].clone()), Instant::now()));
        }
    }

    /// The button came up. A click on a record sends the covers there after this.
    fn key_pointer_up(&mut self, at: (f32, f32), cx: &mut Context<Self>) {
        let Some((from, slot, rev)) = self.help.keys.pressed.take() else { return };
        let still = (at.0 - from.0).abs() <= SLOP && (at.1 - from.1).abs() <= SLOP;
        if still && !self.help.board.is_open() {
            self.help.keys.left = Some((slot, rev));
            cx.notify();
        }
    }

    /// A click led to another record: shows the shortest way there by keys.
    fn learn_way(&mut self, now: Instant) {
        let Some((from, rev)) = self.help.keys.left.take() else { return };
        let to = self.browse.album_target as usize;
        if rev != self.browse.order_rev || from == to || !matches!(self.browse.view(), View::Albums { .. }) {
            return;
        }
        let titles = self.folded_titles();
        let Some(way) = way_to(&titles, from, to) else { return };
        let way: Vec<SharedString> = way.into_iter().map(SharedString::from).collect();
        if self.help.keys.teach(&sort_of_way(&way).into()) {
            self.help.keys.lesson = Some((Lesson::Way(way), now));
        }
    }

    // ------------------------------------------------------------ which keys

    /// The keys that do something now, beside what they do it to. The first ones
    /// matter most when there is little room.
    pub(super) fn key_tags(&self, f: &Frame, hl: &HeaderLayout, window: &Window) -> Vec<Tag> {
        let rect = |tip| self.tip_rect(tip, f, hl);
        let one = |tip, cap, side| rect(tip).map(|at| Tag::new(cap, at, side));
        if self.browse.help_open {
            return one(Tip::CloseHelp, "Esc", Side::Below).into_iter().collect();
        }
        if self.searching() {
            // Every other key is a letter of what is looked for.
            return one(Tip::CloseSearch, "Esc", Side::Below).into_iter().collect();
        }
        let mut out = Vec::with_capacity(20);
        let queue = self.browse.queue_open;
        let on = self.controls.iter().find(|(_, h)| h.is_focused(window)).map(|(tip, _)| *tip);
        let rail = matches!(on, Some(Tip::Deck(part)) if part.is_rail());
        // Enter and Space are for the button that has the keyboard.
        let button = on.filter(|tip| !rail && *tip != Tip::Strip);
        if let Some(tip) = button {
            out.extend(one(tip, "Enter", Side::Below));
        }
        if queue {
            out.extend(one(Tip::CloseQueue, "Esc", Side::Below));
        }
        // The deck, and the volume at the head of the queue.
        let plays = self.player.key().is_some();
        for part in [Part::Play, Part::Previous, Part::Next, Part::Speaker, Part::Queue, Part::Expand, Part::Seek, Part::Volume] {
            let works = match part {
                Part::Play => plays && button.is_none(),
                Part::Previous | Part::Next => plays,
                Part::Queue => self.can_queue(),
                Part::Expand => self.can_listen() && !queue,
                Part::Seek | Part::Volume => on == Some(Tip::Deck(part)),
                _ => true,
            };
            if let Some((cap, _)) = part.key().filter(|_| works && button != Some(Tip::Deck(part))) {
                out.extend(one(Tip::Deck(part), cap, Side::Above));
            }
        }
        for &(c, at) in &hl.controls {
            // The queue takes the keys of the views. The sheet opens over it.
            let works = !queue || matches!(c, Control::Keyboard | Control::Settings);
            if works && button != Some(Tip::Header(c)) {
                out.push(Tag::new(c.key(), at, Side::Below));
            }
        }
        if queue || self.listening() {
            if self.queue.focus.is_focused(window)
                && let Some(key) = self.queue.on.key
            {
                out.extend(one(Tip::Unqueue(key), "Del", Side::Middle));
            }
            return out;
        }
        if self.settings.open {
            return out;
        }
        let row = |at: Rect| {
            let shown = at.y >= hl.left.y + hl.left.h && at.y + at.h <= f.player_top;
            shown.then(|| Tag::new("Enter", Rect { w: 72.0, ..at }, Side::Middle))
        };
        match self.browse.view() {
            View::Albums { .. } if !self.stack.is_empty() => self.album_tags(f, rail, button.is_some(), &mut out),
            View::Artists if button.is_none() && !self.snap.artists.is_empty() => {
                out.extend(rect(Tip::Name(self.browse.artist_focus as usize)).and_then(row));
            }
            View::Songs if button.is_none() => {
                out.extend(self.browse.songs.selected_row().and_then(|i| rect(Tip::Row(i))).and_then(row));
            }
            _ => {}
        }
        out
    }

    /// The keys of the covers, their songs and the index.
    fn album_tags(&self, f: &Frame, rail: bool, button: bool, out: &mut Vec<Tag>) {
        let front = front_cover(f);
        // Beside the middle of a cover, and over the words under it.
        let foot = Rect { y: front.y + front.h - TAG_HEIGHT - 12.0, h: TAG_HEIGHT, ..front };
        let covered = self.help.board.is_open();
        let in_list = |at: &Rect| !covered && at.y >= f.song_top && at.y + at.h <= f.index_top;
        if let Some(i) = self.browse.song_focus {
            // In the songs the arrows walk them, and Enter plays the one it is on.
            let at = self.song_rect(i, f).filter(in_list);
            out.extend(at.map(|at| Tag::new("Enter", Rect { w: 72.0, ..at }, Side::Middle)));
        } else if !rail {
            if !button {
                out.push(Tag::new("Enter", foot, Side::Middle));
            }
            for (step, cap) in [(-1, "←"), (1, "→")] {
                let near = self.stack.nearest().and_then(|n| n.checked_add_signed(step));
                let Some(s) = self.stack.pose.sleeves.iter().find(|s| Some(s.slot) == near) else { continue };
                // The part of it that the one in front leaves free.
                let (from, to) = if step < 0 { (s.x, front.x.min(s.x + s.size)) } else { (s.x.max(front.x + front.w), s.x + s.size) };
                let (from, to) = (from.max(0.0), to.min(f.w));
                if to - from >= TAG_HEIGHT {
                    out.push(Tag::new(cap, Rect { x: from, y: s.y, w: to - from, h: s.height }, Side::Middle));
                }
            }
            let first = self.song_rect(0, f).filter(in_list).filter(|_| !button);
            out.extend(first.map(|at| Tag::new("↓", Rect { w: 36.0, ..at }, Side::Middle)));
        }
        if self.shown_index() && !covered {
            // Over the letters, which stay free.
            let at = Rect { x: (f.w - f.reading) / 2.0, y: f.index_top, w: f.reading, h: STRIP };
            out.push(Tag::new("Shift A–Z", at, Side::Middle));
        }
    }

    // ------------------------------------------------------------ drawing

    /// The keys that show now, over everything. They take no press, and say
    /// nothing to a screen reader: the controls name their own keys.
    pub(super) fn keys_layer(&mut self, f: &Frame, hl: &HeaderLayout, now: Instant, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if !self.experiment(Experiment::Help) {
            return Vec::new();
        }
        let mut out = vec![self.key_ears(hl, cx)];
        let Some(since) = self.keys_since(now) else { return out };
        let tags = match &self.help.keys.lesson {
            _ if self.help.keys.revealed(now) => self.key_tags(f, hl, window),
            Some((Lesson::Control(cap), _)) => {
                let cap = cap.clone();
                self.key_tags(f, hl, window).into_iter().filter(|t| t.caps[0] == cap).take(1).collect()
            }
            Some((Lesson::Way(caps), _)) if matches!(self.browse.view(), View::Albums { .. }) => {
                let front = front_cover(f);
                let at = Rect { y: front.y + front.h - TAG_HEIGHT - 12.0, h: TAG_HEIGHT, ..front };
                vec![Tag { caps: caps.clone(), at, side: Side::Middle }]
            }
            _ => Vec::new(),
        };
        let family = SharedString::from(self.theme.fonts.body.clone());
        let look = Look { family: family.clone(), weight: TAG_TEXT.1, size: TAG_TEXT.0, line: TAG_HEIGHT, tracking: 0.0 };
        let wide = |cap: &SharedString| (full_line(cap, &look, window).width().ceil() + 2.0 * TAG_SIDE).max(TAG_HEIGHT);
        let widths: Vec<Vec<f32>> = tags.iter().map(|t| t.caps.iter().map(wide).collect()).collect();
        let spots: Vec<(Rect, Side, f32)> = tags
            .iter()
            .zip(&widths)
            .map(|(t, w)| (t.at, t.side, w.iter().sum::<f32>() + TAG_NEXT * (w.len() - 1) as f32))
            .collect();
        let mut placed = place_tags(&spots, (f.w, f.h));
        // A single shortcut can sit beside One Key, leaving the glyph clear.
        // With Alt held, each tag needs to stay attached to its own button.
        if !self.help.keys.revealed(now)
            && let [(at, Side::Above, w)] = spots.as_slice()
            && let Some(slot) = self.key_slot(f)
            && at.y == slot.y
        {
            if matches!(self.hints.visible(now), Some(Tip::Deck(_))) {
                self.help.keys.lesson = None;
                return out;
            }
            placed[0] = Some(Rect { x: slot.x, y: slot.y + (slot.h - TAG_HEIGHT) / 2.0, w: *w, h: TAG_HEIGHT });
        }
        let mut layer = div().absolute().left(px(0.0)).top(px(0.0)).size_full().opacity(self.tag_shows(since, now)).font_family(family);
        for ((tag, widths), at) in tags.iter().zip(&widths).zip(placed) {
            let Some(at) = at else { continue };
            let mut x = at.x.round();
            for (cap, w) in tag.caps.iter().zip(widths) {
                layer = layer.child(pale_key(cap.clone(), *w).absolute().left(px(x)).top(px(at.y.round())));
                x += w + TAG_NEXT;
            }
        }
        out.push(layer.into_any_element());
        out
    }

    /// Hears every press in the window before what is under it does, and leaves
    /// it to that.
    fn key_ears(&self, hl: &HeaderLayout, cx: &mut Context<Self>) -> AnyElement {
        let (view, hl) = (cx.entity(), hl.clone());
        let paint = move |_, _, window: &mut Window, _: &mut gpui::App| {
            let on = view.clone();
            window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture && e.button == MouseButton::Left {
                    let at = (e.position.x.into(), e.position.y.into());
                    on.update(cx, |this, _| this.key_pointer_down(at, &hl, window));
                }
            });
            window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture && e.button == MouseButton::Left {
                    let at = (e.position.x.into(), e.position.y.into());
                    view.update(cx, |this, cx| this.key_pointer_up(at, cx));
                }
            });
        };
        canvas(|_, _, _| {}, paint).absolute().size_0().into_any_element()
    }
}

/// Where the cover in front is.
fn front_cover(f: &Frame) -> Rect {
    Rect { x: (f.w - f.cover) / 2.0, y: f.art_top, w: f.cover, h: f.cover }
}

/// The face of a key to press, and what is on it.
pub(super) fn pale() -> (gpui::Hsla, gpui::Hsla) {
    if flat::on() { bubble() } else { (hex(PALE, 1.0), hex(PALE_INK, 1.0)) }
}

/// A key to press.
pub(super) fn pale_key(cap: SharedString, w: f32) -> gpui::Div {
    div()
        .w(px(w))
        .h(px(TAG_HEIGHT))
        .rounded(px(if flat::on() { 2.0 } else { 5.0 }))
        .bg(pale().0)
        .shadow(apart(2.0, vec![
            gpui::BoxShadow {
                color: hex(0x05080D, 0.55),
                offset: point(px(0.0), px(1.0)),
                blur_radius: px(0.5),
                spread_radius: px(0.0),
                inset: false,
            },
            shadow(hex(0x05080D, 0.4), 3.0, 5.0, 0.0, false),
        ]))
        .text_color(pale().1)
        .text_size(px(TAG_TEXT.0))
        .line_height(px(TAG_HEIGHT))
        .font_weight(FontWeight(TAG_TEXT.1))
        .flex()
        .flex_none()
        .justify_center()
        .whitespace_nowrap()
        .child(cap)
}
