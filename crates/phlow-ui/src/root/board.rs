//! The illustrated keyboard, which takes the place of the songs and the index
//! while the records stay in sight. Every key wears what it leads to: a letter
//! the cover of its record, a command its icon. It is no sheet over the player:
//! all keys go on working, and that is how they are learned. Whatever leads
//! somewhere else puts it away.

use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, Bounds, Context, Corners, FontWeight, Hsla, InteractiveElement, IntoElement, KeyDownEvent, KeyUpEvent,
    Keystroke, Modifiers, MouseButton, ParentElement, Pixels, Role, SharedString, StatefulInteractiveElement, Styled, Task,
    Window, canvas, div, fill, linear_color_stop, linear_gradient, point, px, size,
};
use phlow_library::{CoverKey, fold};
use phlow_theme::Tokens;

use super::keys::{pale, pale_key};
use super::overlays::PanelSpot;
use super::queue::shows;
use super::{Experiment, MISSING_ART, PhlowRoot, RoomField, Tip, hex, wake_at, white};
use crate::caption::sanitize_caption_line;
use crate::flat;
use crate::glass::{GlassKind, Panel, RoomSample, glass_panel, hsla, paint_bitmap, radius, sheet_scrim};
use crate::header::Rect;
use crate::icons::{Glyph, icon};
use crate::keyboard::{Board, Cap, Shape, board, letter_target, letters};
use crate::layout::Frame;
use crate::stack::MotionStyle;
use crate::state::{Focus, View};

/// How long a key that was tapped still looks pressed.
const TAP: Duration = Duration::from_millis(130);
/// How long letters go on spelling one title.
const SPELLING: Duration = Duration::from_millis(1010);
/// What the words of the keyboard say while nothing is asked.
const IDLE: &str = "Try any key. Keep typing to spell more of a title. Hold Alt any time to see the keys on the controls.";

/// Alpha of the face of a key: at rest, with nothing on it, and a blank one.
const FACE: (f32, f32, f32) = (0.13, 0.055, 0.03);
/// White of what a key that leads nowhere says.
const FAINT: f32 = 0.36;
/// The corners of a key, and of the picture on it.
const RADIUS: (f32, f32) = (6.0, 4.0);
/// Between the edge of a key and its picture.
const FRAME: f32 = 3.0;

/// The titles of the order that shows, folded, and which order that is.
type Titles = ((u64, u64), Rc<[String]>);
/// Where each letter leads, in which order, and after which others.
type Leads = ((u64, u64), Option<String>, Rc<[Option<usize>]>);

/// A key that is down, or was a moment ago.
struct Lit {
    key: &'static str,
    up: Option<Instant>,
}

#[derive(Default)]
pub(super) struct Keyboard {
    opened: Option<Instant>,
    /// `?` opened it and is held so long that it repeats: only for a look.
    peek: bool,
    lit: Vec<Lit>,
    /// The key under the pointer.
    over: Option<&'static str>,
    /// Shift was clicked, for the next key.
    latched: bool,
    /// Shift counts as down in this frame.
    shift: bool,
    typed_at: Option<Instant>,
    place: Option<Rc<Board>>,
    means: Rc<[Means]>,
    titles: Option<Titles>,
    leads: Option<Leads>,
    timer: Option<(Instant, Task<()>)>,
}

impl Keyboard {
    pub(super) fn is_open(&self) -> bool {
        self.opened.is_some()
    }

    /// Everything but the titles goes.
    pub(super) fn put_away(&mut self) {
        *self = Self { titles: self.titles.take(), ..Self::default() };
    }

    pub(super) fn all_up(&mut self) {
        self.lit.clear();
        self.peek = false;
        self.latched = false;
    }

    /// The covers on its keys.
    pub(super) fn covers(&self) -> impl Iterator<Item = CoverKey> + '_ {
        self.means.iter().filter_map(|m| if let Face::Record { cover, .. } = &m.face { *cover } else { None })
    }

    /// Where a key is.
    #[cfg(test)]
    pub(super) fn rect_of(&self, key: &str) -> Option<Rect> {
        self.place.as_ref()?.caps.iter().find(|c| c.key == key).map(|c| c.rect)
    }

    #[cfg(test)]
    pub(super) fn panel(&self) -> Option<Rect> {
        self.place.as_ref().map(|b| b.panel)
    }

    fn down(&mut self, key: &'static str, up: Option<Instant>) {
        self.lit.retain(|l| l.key != key);
        self.lit.push(Lit { key, up });
    }
}

/// What is on a key.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Face {
    Nothing,
    Icon(Glyph),
    /// The record it goes to.
    Record { cover: Option<CoverKey>, tone: [u8; 3] },
}

/// What a key does now.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Means {
    pub(super) face: Face,
    /// Beside the icon, on a key that has room for it.
    word: SharedString,
    /// In a sentence.
    pub(super) says: SharedString,
    /// Whether it does anything.
    pub(super) works: bool,
}

impl Means {
    fn nothing(says: impl Into<SharedString>) -> Self {
        Self { face: Face::Nothing, word: SharedString::default(), says: says.into(), works: false }
    }

    fn does(glyph: Glyph, word: impl Into<SharedString>, says: impl Into<SharedString>) -> Self {
        Self { face: Face::Icon(glyph), word: word.into(), says: says.into(), works: true }
    }

    fn if_so(self, works: bool) -> Self {
        Self { works, ..self }
    }
}

/// What stands on a key.
fn legend(key: &str) -> SharedString {
    match key {
        "escape" => "Esc".into(),
        "enter" => "Enter".into(),
        "space" => "Space".into(),
        "shift" => "Shift".into(),
        "left" => "←".into(),
        "right" => "→".into(),
        "up" => "↑".into(),
        "down" => "↓".into(),
        "home" => "Home".into(),
        "end" => "End".into(),
        "pageup" => "PgUp".into(),
        "pagedown" => "PgDn".into(),
        key => key.to_uppercase().into(),
    }
}

impl PhlowRoot {
    /// The titles in the order that shows, as the letters look for them.
    pub(super) fn folded_titles(&mut self) -> Rc<[String]> {
        let which = (self.snap.generation, self.browse.order_rev);
        if let Some((was, titles)) = &self.help.board.titles
            && *was == which
        {
            return titles.clone();
        }
        let order = self.browse.order(&self.snap);
        let titles: Rc<[String]> = order.rows().iter().map(|&a| fold(&self.snap.albums[a as usize].title)).collect();
        self.help.board.titles = Some((which, titles.clone()));
        titles
    }

    pub(super) fn board_available(&self, cx: &Context<Self>) -> bool {
        let f = self.file_frame(self.frame_now(self.last_size.0, self.last_size.1));
        self.experiment(Experiment::Help)
            && matches!(self.browse.view(), View::Albums { .. })
            && !self.browse.queue_open
            && !self.settings.open
            && !self.searching()
            && !self.stack.is_empty()
            && board(&f, letters(cx.keyboard_layout().name())).is_some()
    }

    pub(super) fn toggle_board(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let open = self.help.board.is_open();
        if !open && !self.board_available(cx) {
            return false;
        }
        if !open && self.browse.help_open {
            self.close_help(window, cx);
        }
        self.browse.help_open = false;
        self.browse.focus = Focus::Surface;
        if open {
            self.help.board.put_away();
        } else {
            self.let_go_ruler(cx);
            self.leave_inlay();
            self.help.keys.forget_lesson();
            self.help.board.opened = Some(Instant::now());
            window.focus(&self.rail_focus, cx);
        }
        cx.notify();
        true
    }

    /// Where the button that closes the keyboard is.
    pub(super) fn close_board_rect(&self) -> Option<Rect> {
        self.help.board.place.as_ref().filter(|_| self.help.board.is_open()).map(|b| b.close)
    }

    // ------------------------------------------------------------ keys

    /// A key goes down while the keyboard shows. Returns whether that was all:
    /// everything but Esc goes on to do what it does.
    pub(super) fn board_key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let board = &mut self.help.board;
        if !board.is_open() {
            return false;
        }
        let name = e.keystroke.key.as_str();
        // For who holds the key that opened it, it goes when that comes up.
        board.peek = e.is_held && name == "f1";
        if name == "escape" {
            if !e.is_held {
                board.put_away();
                cx.notify();
            }
            return true;
        }
        if name == "down" {
            // Into the songs, which are under it.
            board.put_away();
            cx.notify();
            return false;
        }
        if name.chars().count() == 1 && name.chars().all(char::is_alphabetic) {
            board.typed_at = Some(Instant::now());
        }
        let cap = board.place.as_ref().and_then(|b| b.caps.iter().find(|c| c.key == name)).map(|c| c.key);
        if let Some(key) = cap.filter(|_| !e.is_held) {
            board.down(key, None);
        }
        cx.notify();
        false
    }

    pub(super) fn on_key_up(&mut self, e: &KeyUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        let (board, now) = (&mut self.help.board, Instant::now());
        if !board.is_open() {
            return;
        }
        let name = e.keystroke.key.as_str();
        // Shift may be up before it.
        if name == "f1" && std::mem::take(&mut board.peek) {
            board.put_away();
        }
        for lit in board.lit.iter_mut().filter(|l| l.key == name) {
            lit.up = Some(now);
        }
        cx.notify();
    }

    /// A key of the picture was pressed: the same as the real one.
    fn press_cap(&mut self, key: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        self.hints.pointer_down();
        self.keep_keyboard(window, cx);
        if key == "shift" {
            self.help.board.latched = !self.help.board.latched;
            return cx.notify();
        }
        let shift = std::mem::take(&mut self.help.board.latched) || window.modifiers().shift;
        // What the keyboard says for this pair is a sign of its own.
        let (name, shift) = if key == "/" && shift { ("?", false) } else { (key, shift) };
        let keystroke = Keystroke {
            key: name.into(),
            key_char: (name.len() == 1).then(|| name.into()),
            modifiers: Modifiers { shift, ..Modifiers::default() },
        };
        self.on_key(&KeyDownEvent { keystroke, is_held: false, prefer_character_input: false }, window, cx);
        if self.help.board.is_open() {
            self.help.board.down(key, Some(Instant::now()));
        }
    }

    // ------------------------------------------------------------ what they do

    /// Follows the player for a frame. Returns whether it still appears.
    pub(super) fn advance_board(&mut self, f: &Frame, now: Instant, window: &Window, cx: &mut Context<Self>) -> bool {
        let Some(opened) = self.help.board.opened else { return false };
        let place = board(f, letters(cx.keyboard_layout().name()));
        let here = matches!(self.browse.view(), View::Albums { .. })
            && !self.browse.queue_open
            && !self.browse.help_open
            && !self.searching()
            && !self.stack.is_empty()
            && self.rail_focus.is_focused(window);
        let Some(place) = place.filter(|_| here) else {
            self.help.board.put_away();
            return false;
        };
        self.help.board.lit.retain(|l| l.up.is_none_or(|at| now < at + TAP));
        let shift = window.modifiers().shift || self.help.board.latched;
        let means = place.caps.iter().map(|cap| self.means(cap.key, shift, now)).collect();
        let board = &mut self.help.board;
        board.place = Some(Rc::new(place));
        board.means = means;
        board.shift = shift;
        let spelled = board.typed_at.map(|at| at + SPELLING).filter(|at| *at > now);
        let due = board.lit.iter().filter_map(|l| Some(l.up? + TAP)).chain(spelled).min();
        if due != board.timer.as_ref().map(|(at, _)| *at) {
            board.timer = due.map(|at| (at, wake_at(at, cx)));
        }
        shows(Some(opened), self.motion_style(), now) < 1.0
    }

    /// The letters that spell a title so far.
    fn spelled(&self, now: Instant) -> Option<String> {
        let typed = self.browse.type_prefix();
        (self.browse.type_jump_active(now) && !typed.is_empty()).then(|| typed.to_owned())
    }

    /// Where each letter leads now, from A on.
    fn leads(&mut self, now: Instant) -> Rc<[Option<usize>]> {
        let which = (self.snap.generation, self.browse.order_rev);
        let typed = self.spelled(now);
        if let Some((was, after, leads)) = &self.help.board.leads
            && *was == which
            && *after == typed
        {
            return leads.clone();
        }
        let titles = self.folded_titles();
        let so_far = typed.as_deref().unwrap_or_default();
        let leads: Rc<[Option<usize>]> = ('a'..='z').map(|c| letter_target(&titles, so_far, c)).collect();
        self.help.board.leads = Some((which, typed, leads.clone()));
        leads
    }

    /// What `key` does now, with Shift or without.
    pub(super) fn means(&mut self, key: &'static str, shift: bool, now: Instant) -> Means {
        let typed = self.spelled(now);
        let letter = Some(key.as_bytes()[0]).filter(|b| key.len() == 1 && b.is_ascii_lowercase());
        if let Some(b) = letter {
            // These three are commands, unless they go on a title or have Shift.
            match key {
                _ if shift || typed.is_some() => {}
                "m" if self.player.volume.silent() => return Means::does(Glyph::Muted, "Unmute", "M turns the sound on"),
                "m" => return Means::does(Glyph::Speaker, "Mute", "M turns the sound off"),
                "q" => return Means::does(Glyph::Queue, "Queue", "Q shows what plays next").if_so(self.can_queue()),
                "f" => return Means::does(Glyph::Expand, "Listen", "F fills the window with what is playing").if_so(self.can_listen()),
                _ => {}
            }
            let spelled = typed.unwrap_or_default().to_uppercase() + &key.to_uppercase();
            return match self.leads(now)[usize::from(b - b'a')] {
                Some(slot) => self.leads_to(slot, &spelled),
                None => Means::nothing(format!("No title begins with {spelled}")),
            };
        }
        let last = self.browse.order(&self.snap).len().saturating_sub(1);
        let at = (self.browse.album_target as usize).min(last);
        let to = |slot: usize, name: &str| if slot == at { Means::nothing("Nothing further this way") } else { self.leads_to(slot, name) };
        match key {
            "escape" => Means { works: true, ..Means::nothing("Esc puts this keyboard away") },
            "1" => Means::does(Glyph::Albums, "", "1 shows all albums"),
            "2" => Means::does(Glyph::Artists, "", "2 shows the artists"),
            "3" => Means::does(Glyph::Songs, "", "3 shows all songs"),
            "." if self.experiment(Experiment::Navigation) && self.player.key().is_some() => {
                Means::does(Glyph::Playing, "", "The period goes to the record that plays, and back again")
            }
            "." => Means::nothing("The period does nothing here"),
            "/" if shift => Means::does(Glyph::Keyboard, "", "? puts this keyboard away"),
            "/" => Means::does(Glyph::Search, "", "/ opens search. Then type what you look for"),
            "shift" => Means { works: true, ..Means::nothing("With Shift, M, Q and F find records too, and ← and → skip songs") },
            "enter" => {
                let title = self.title_at(at);
                Means::does(Glyph::Play, "Play", format!("Enter plays {title}"))
            }
            "space" => match self.player.song().map(|s| s.title.clone()) {
                Some(song) if self.sounding => Means::does(Glyph::Pause, song.clone(), format!("Space pauses {song}")),
                Some(song) => Means::does(Glyph::Play, song.clone(), format!("Space plays {song}")),
                None => Means::nothing("Space plays or pauses, once there is a song"),
            },
            "left" if shift => Means::does(Glyph::Previous, "", "Shift ← goes to the previous song").if_so(self.player.key().is_some()),
            "right" if shift => Means::does(Glyph::Next, "", "Shift → goes to the next song").if_so(self.player.key().is_some()),
            "left" => to(at.saturating_sub(1), "←"),
            "right" => to((at + 1).min(last), "→"),
            "pageup" => to(at.saturating_sub(10), "PgUp"),
            "pagedown" => to((at + 10).min(last), "PgDn"),
            "home" => to(0, "Home"),
            "end" => to(last, "End"),
            "down" => Means::does(Glyph::Songs, "", "↓ goes into the songs of this record"),
            _ => Means::nothing("↑ comes back out of the songs"),
        }
    }

    fn title_at(&self, slot: usize) -> String {
        let album = self.browse.order(&self.snap).album(slot).map(|a| &self.snap.albums[a as usize]);
        album.map(|a| sanitize_caption_line(&a.title).into_owned()).unwrap_or_default()
    }

    fn leads_to(&self, slot: usize, keys: &str) -> Means {
        let Some(album) = self.browse.order(&self.snap).album(slot).map(|a| &self.snap.albums[a as usize]) else {
            return Means::nothing("");
        };
        let tone = album.palette.as_ref().map_or(MISSING_ART, |p| p.background);
        let cover = album.cover.filter(|key| !self.covers.is_missing(*key));
        let says = format!("{keys} goes to {}", self.title_at(slot));
        Means { face: Face::Record { cover, tone }, word: SharedString::default(), says: says.into(), works: true }
    }

    // ------------------------------------------------------------ drawing

    #[allow(clippy::too_many_arguments)]
    pub(super) fn board_element(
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
        let opened = self.help.board.opened?;
        let place = self.help.board.place.clone()?;
        let rect = place.panel;
        let r = radius(&self.theme, GlassKind::Sheet, f.class);
        let overlay = self.overlay(&PanelSpot { kind: GlassKind::Sheet, rect, radius: r }, scale, now, cx);
        let band = (rect.y / f.h.max(1.0), (rect.y + rect.h) / f.h.max(1.0));
        let scrim = sheet_scrim(&self.theme, &self.behind(room, held, band, tokens), band);
        let glass = glass_panel(&Panel { kind: GlassKind::Sheet, radius: r, overlay, scrim }, room, &self.theme)
            .id("keyboard-glass")
            .absolute()
            .left(px(rect.x))
            .top(px(rect.y))
            .w(px(rect.w))
            .h(px(rect.h))
            .occlude()
            // Beside its keys a press is for nothing, and takes the keyboard from nobody.
            .on_any_mouse_down(|_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            });
        let blanks = place.blanks.iter().map(|b| {
            div().absolute().left(px(b.x)).top(px(b.y)).w(px(b.w)).h(px(b.h)).rounded(px(if flat::on() { RADIUS.1 } else { RADIUS.0 })).bg(white(FACE.2)).into_any_element()
        });
        let blanks: Vec<AnyElement> = blanks.collect();
        let means = self.help.board.means.clone();
        let caps: Vec<AnyElement> =
            place.caps.iter().zip(means.iter()).map(|(cap, means)| self.cap_element(cap, means, scale, tokens, cx)).collect();
        let words = self.board_words(&place, tokens, now);
        let close = self.close_button(Tip::CloseHelp, place.close, tokens, window, cx);
        // It comes up a little, where things move.
        let shown = shows(Some(opened), self.motion_style(), now);
        Some(
            div()
                .id("keyboard")
                .absolute()
                .left(px(0.0))
                .top(px(((1.0 - shown) * 10.0 * scale).round() / scale))
                .size_full()
                .role(Role::Group)
                .aria_label("Keyboard shortcuts")
                .opacity(shown)
                .child(glass)
                .children(blanks)
                .children(caps)
                .child(words)
                .child(close)
                .into_any_element(),
        )
    }

    /// What was typed and where it led, or what the key under the pointer does.
    fn board_words(&self, place: &Board, tokens: &Tokens, now: Instant) -> AnyElement {
        let board = &self.help.board;
        let typed = self.spelled(now);
        let over = board.over.and_then(|key| place.caps.iter().position(|c| c.key == key)).and_then(|i| board.means.get(i));
        let (caps, says, strong) = match (typed, over) {
            (Some(typed), _) => {
                let caps = typed.to_uppercase().chars().map(|c| pale_key(c.to_string().into(), 22.0)).collect();
                let found = self.browse.order(&self.snap).album(self.browse.album_target as usize).is_some_and(|a| {
                    fold(&self.snap.albums[a as usize].title).starts_with(&fold(&typed))
                });
                let to = self.title_at(self.browse.album_target as usize);
                (caps, if found { to.into() } else { "No title begins like that".into() }, true)
            }
            (None, Some(means)) => (Vec::new(), means.says.clone(), true),
            _ => (Vec::new(), IDLE.into(), false),
        };
        // Two short lines fit beside the first keys.
        div()
            .absolute()
            .left(px(place.words.x))
            .top(px(place.words.y))
            .w(px(place.words.w))
            .h(px(place.words.h))
            .flex()
            .items_center()
            .gap(px(4.0))
            .overflow_hidden()
            .text_size(px(13.0))
            .line_height(px(17.0))
            .font_weight(FontWeight(500.0))
            .text_color(hsla(if strong { tokens.text_primary } else { tokens.text_secondary }))
            .children(caps)
            .child(div().min_w(px(0.0)).flex_1().pl(px(4.0)).line_clamp(2).child(says))
            .into_any_element()
    }

    fn cap_element(&mut self, cap: &Cap, means: &Means, scale: f32, tokens: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let Cap { key, shape, rect } = *cap;
        let board = &self.help.board;
        let lit = board.lit.iter().any(|l| l.key == key) || key == "shift" && board.shift;
        let over = board.over == Some(key) && means.works;
        let ink: Hsla = match (lit, means.works) {
            (true, _) => pale().1,
            (_, true) => hsla(tokens.text_primary),
            _ => white(FAINT),
        };
        let bg = if lit { pale().0 } else { white(if !means.works { FACE.1 } else if over { FACE.0 + 0.08 } else { FACE.0 }) };
        // A key goes down where things move.
        let sinks = lit && self.motion_style() == MotionStyle::Full;
        let name = div().text_size(px(if rect.h < 34.0 { 11.0 } else { 12.5 })).font_weight(FontWeight(620.0)).whitespace_nowrap();
        let name = name.child(legend(key));
        let mut b = div()
            .id(SharedString::from(format!("key-{key}")))
            .absolute()
            .left(px(rect.x))
            .top(px(rect.y + if sinks { 2.0 } else { 0.0 }))
            .w(px(rect.w))
            .h(px(rect.h))
            .rounded(px(if flat::on() { RADIUS.1 } else { RADIUS.0 }))
            .bg(bg)
            .text_color(ink)
            .overflow_hidden()
            .role(Role::Button)
            .aria_label(means.says.clone())
            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                let board = &mut this.help.board;
                if *over {
                    board.over = Some(key);
                } else if board.over == Some(key) {
                    board.over = None;
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    this.press_cap(key, window, cx);
                    cx.stop_propagation();
                }),
            );
        b = match shape {
            Shape::Flat => {
                let glyph = if let Face::Icon(g) = means.face { Some(icon(g, 16.0, ink)) } else { None };
                let word = Some(means.word.clone()).filter(|w| !w.is_empty() && rect.w > 90.0);
                let word = word.map(|w| div().min_w(px(0.0)).truncate().text_size(px(12.5)).child(w));
                b.flex().items_center().justify_center().gap(px(7.0)).px(px(8.0)).child(name).children(glyph).children(word)
            }
            Shape::Tall => {
                // The letter is on the front edge, so that nothing lies over a cover.
                let lip = (rect.h * 0.34).clamp(13.0, 18.0);
                let picture = Rect { x: FRAME, y: FRAME, w: rect.w - 2.0 * FRAME, h: rect.h - FRAME - lip };
                let picture = self.picture(&means.face, picture, scale, ink, cx);
                let foot = div().absolute().left(px(0.0)).right(px(0.0)).bottom(px(0.0)).h(px(lip)).line_height(px(lip));
                b.children(picture).child(foot.flex().justify_center().child(name))
            }
        };
        b.into_any_element()
    }

    fn picture(&mut self, face: &Face, at: Rect, scale: f32, ink: Hsla, cx: &mut Context<Self>) -> Option<AnyElement> {
        let spot = div().absolute().left(px(at.x)).top(px(at.y)).w(px(at.w)).h(px(at.h));
        match face {
            Face::Nothing => None,
            Face::Icon(g) => {
                let side = (at.h * 0.62).clamp(12.0, 20.0);
                Some(spot.flex().items_center().justify_center().child(icon(*g, side, ink)).into_any_element())
            }
            Face::Record { cover, tone } => {
                // A square that fills the key, cut above and below.
                let side = at.w.max(at.h);
                let thumb = cover.and_then(|key| self.thumb(key, (side * scale).round().max(1.0) as u32, cx));
                let tone = hex(u32::from(tone[0]) << 16 | u32::from(tone[1]) << 8 | u32::from(tone[2]), 1.0);
                let paint = move |b: Bounds<Pixels>, _: (), window: &mut Window, _: &mut App| {
                    let corners = Corners::all(px(RADIUS.1));
                    match &thumb {
                        Some(image) => {
                            let square = size(px(side), px(side));
                            let from = b.center() - point(px(side / 2.0), px(side / 2.0));
                            paint_bitmap(window, b, Bounds { origin: from, size: square }, corners, image);
                        }
                        None => window.paint_quad(fill(b, tone).corner_radii(corners)),
                    }
                    if flat::on() {
                        return;
                    }
                    // The light from above that the covers have in the stack.
                    let light = linear_gradient(180.0, linear_color_stop(white(0.10), 0.0), linear_color_stop(white(0.0), 0.5));
                    window.paint_quad(fill(b, light).corner_radii(corners));
                };
                Some(spot.child(canvas(|_, _, _| {}, paint).size_full()).into_any_element())
            }
        }
    }
}
