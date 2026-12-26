//! The single-line text field that search uses.
//!
//! [`TextInput`] holds the text, edits it by grapheme and word, takes part in
//! input-method composition and paints itself. It knows nothing of searching:
//! the parent hears [`TextInputEvent`]s. Offsets are UTF-8 bytes in here and
//! UTF-16 units wherever GPUI asks.

use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

mod buffer;
mod geometry;

use gpui::{
    Bounds, ClipboardItem, ContentMask, Context, CursorStyle, DecorationRun, DispatchPhase, ElementInputHandler, EntityInputHandler,
    EventEmitter, FocusHandle, Focusable, Hsla, InteractiveElement, IntoElement, KeyDownEvent, Keystroke, LineLayout, Modifiers, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point, Render, Role, SharedString, StatefulInteractiveElement, Styled,
    Subscription, Task, TextAlign, UTF16Selection, Window, canvas, div, fill, point, px, size,
};
use phlow_theme::Theme;

use buffer::{Buffer, Step, to_utf16, word_at};
use geometry::{Cell, caret_x, cell_at, cells, index_at, runs_from_the_right, stretches};

use crate::glass::hsla;
use crate::root::{FocusNext, FocusPrev};
use crate::text::{Line, Look, fit_line, shape};

/// How long the caret stays lit, and then dark.
pub const BLINK: Duration = Duration::from_millis(530);

/// What the parent hears from the field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextInputEvent {
    /// The committed text is now this. Never sent while composing, for text
    /// that stays the same, or for [`TextInput::set_text`].
    Changed(String),
    Escape,
    Enter,
    Up,
    Down,
    /// Tab, or Shift+Tab for `back`. The field does not move the focus itself.
    Tab { back: bool },
}

/// The row of a list elsewhere that Enter would take.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActiveOption {
    pub label: SharedString,
    /// From 0, of `count`.
    pub index: usize,
    pub count: usize,
}

/// How the field looks.
#[derive(Clone, Debug, PartialEq)]
pub struct TextInputStyle {
    pub look: Look,
    pub text: Hsla,
    pub placeholder: Hsla,
    /// Behind selected text.
    pub selection: Hsla,
    pub caret: Hsla,
    /// In logical pixels.
    pub caret_width: f32,
}

impl TextInputStyle {
    /// The search field in the header.
    pub fn search(theme: &Theme, compact: bool) -> Self {
        let (style, tokens) = (theme.type_scale.set(compact).search, &theme.tokens);
        Self {
            look: Look {
                family: theme.fonts.body.clone().into(),
                weight: style.weight as f32,
                size: style.size,
                line: style.line,
                tracking: -0.01,
            },
            text: hsla(tokens.text_primary),
            placeholder: hsla(tokens.text_faint),
            selection: hsla(tokens.focus_ring.with_alpha(0.32)),
            caret: hsla(tokens.focus_ring),
            caret_width: 2.0,
        }
    }
}

// ------------------------------------------------------------------ the field

/// The text as it was last shaped.
struct Shaped {
    text: String,
    scale: f32,
    line: Arc<LineLayout>,
    cells: Vec<Cell>,
}

/// The placeholder as it was last shaped, and for what.
struct Hint {
    text: SharedString,
    width: f32,
    scale: f32,
    line: Line,
}

/// Everything one frame paints.
struct Picture {
    line: Option<Arc<LineLayout>>,
    placeholder: Option<Line>,
    /// Left edge of the text and top of its line box.
    origin: Point<Pixels>,
    selection: Vec<Bounds<Pixels>>,
    underline: Vec<Bounds<Pixels>>,
    caret: Option<Bounds<Pixels>>,
}

/// A single-line text field. It fills its parent and centres its line in it.
pub struct TextInput {
    focus: FocusHandle,
    label: SharedString,
    placeholder: SharedString,
    option: Option<ActiveOption>,
    style: TextInputStyle,
    reduced_motion: bool,
    buffer: Buffer,
    /// The text without anything still being composed.
    committed: String,
    shaped: Option<Shaped>,
    hint: Option<Hint>,
    /// How far the text is moved to the left, in logical pixels.
    scroll: f32,
    /// Where the field was last painted.
    bounds: Option<Bounds<Pixels>>,
    /// Where the platform last heard the caret is.
    reported: Option<Point<Pixels>>,
    /// Where a selection being drawn out with the mouse began. No edit leaves it
    /// standing, as its place is one in the old text.
    drag: Option<usize>,
    /// The input method is to forget its composition, which ended in here.
    resetting: bool,
    /// Whether a blinking caret shows just now.
    lit: bool,
    /// Runs only while the caret blinks. A frame starts it.
    blink: Option<Task<()>>,
    /// Whether a frame has shown the field since the caret last turned.
    drawn: bool,
    _blur: Subscription,
}

impl EventEmitter<TextInputEvent> for TextInput {}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TextInput {
    /// An empty field that screen readers call `label`.
    pub fn new(label: impl Into<SharedString>, style: TextInputStyle, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle().tab_stop(true);
        // Also when the window loses the keyboard.
        let blur = cx.on_blur(&focus, window, |this, _, cx| {
            this.drag = None;
            this.reported = None;
            this.end_composition(cx);
            this.wake(cx);
        });
        Self {
            focus,
            label: label.into(),
            placeholder: SharedString::default(),
            option: None,
            style,
            reduced_motion: false,
            buffer: Buffer::default(),
            committed: String::new(),
            shaped: None,
            hint: None,
            scroll: 0.0,
            bounds: None,
            reported: None,
            drag: None,
            resetting: false,
            lit: true,
            blink: None,
            drawn: false,
            _blur: blur,
        }
    }

    /// The committed text: what the last [`TextInputEvent::Changed`] or
    /// [`Self::set_text`] said.
    pub fn text(&self) -> &str {
        &self.committed
    }

    /// Whether an input method is composing text.
    pub fn composing(&self) -> bool {
        self.buffer.marked.is_some()
    }

    /// Replaces the text, with the caret at its end. The parent knows of this
    /// change, so no event says so.
    pub fn set_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let buffer = Buffer::new(text);
        if buffer.text == self.buffer.text && !self.composing() {
            return;
        }
        if self.composing() {
            self.reset_input_method(window, cx);
        }
        self.drag = None;
        self.committed.clone_from(&buffer.text);
        self.buffer = buffer;
        self.wake(cx);
    }

    pub fn set_style(&mut self, style: TextInputStyle, cx: &mut Context<Self>) {
        if self.style != style {
            self.style = style;
            self.shaped = None;
            self.hint = None;
            cx.notify();
        }
    }

    /// The text shown while the field is empty.
    pub fn set_placeholder(&mut self, placeholder: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.placeholder = placeholder.into();
        cx.notify();
    }

    /// Tells screen readers, which are in the field, what Enter would take.
    pub fn set_active_option(&mut self, option: Option<ActiveOption>, cx: &mut Context<Self>) {
        if self.option != option {
            self.option = option;
            cx.notify();
        }
    }

    /// What it last told them.
    pub fn active_option(&self) -> Option<&ActiveOption> {
        self.option.as_ref()
    }

    /// With reduced motion the caret does not blink.
    pub fn set_reduced_motion(&mut self, reduced: bool, cx: &mut Context<Self>) {
        if self.reduced_motion != reduced {
            self.reduced_motion = reduced;
            self.wake(cx);
        }
    }

    /// Lights the caret and draws the field, which lets it blink from then on.
    fn wake(&mut self, cx: &mut Context<Self>) {
        self.lit = true;
        self.blink = None;
        cx.notify();
    }

    /// Lets the caret blink if it should and does not yet. Only a frame asks for
    /// this, so a field that nothing shows has no timer.
    fn start_blink(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.drawn = true;
        if self.blink.is_some() || self.reduced_motion || !self.has_caret(window) {
            return;
        }
        self.blink = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(BLINK).await;
                if !this.update_in(cx, Self::turn).unwrap_or(false) {
                    break;
                }
            }
        }));
    }

    /// Turns the caret on or off, and says whether to go on. The timer ends
    /// itself when the field has no caret or no frame followed the last turn:
    /// GPUI tells of a blur only with a frame, and of a field taken out of the
    /// window not at all.
    fn turn(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.drawn || !self.has_caret(window) {
            self.lit = true;
            self.blink = None;
            return false;
        }
        self.drawn = false;
        self.lit = !self.lit;
        cx.notify();
        true
    }

    fn has_caret(&self, window: &Window) -> bool {
        self.focus.is_focused(window) && window.is_window_active() && self.buffer.selection.is_empty()
    }

    fn select(&mut self, anchor: usize, caret: usize, cx: &mut Context<Self>) {
        self.buffer.select(anchor, caret);
        self.wake(cx);
    }

    /// After every edit. Says so once the text is committed and differs.
    fn edited(&mut self, cx: &mut Context<Self>) {
        self.drag = None;
        self.wake(cx);
        if !self.composing() && self.committed != self.buffer.text {
            self.committed.clone_from(&self.buffer.text);
            cx.emit(TextInputEvent::Changed(self.committed.clone()));
        }
    }

    fn end_composition(&mut self, cx: &mut Context<Self>) {
        if self.composing() {
            self.buffer.unmark();
            self.edited(cx);
        }
    }

    /// Has the input method forget a composition that did not end by its own
    /// doing, or it would send it all again. After each frame GPUI's Wayland
    /// client asks whether the field takes text, and a no turns the input
    /// method off: so the field says no for one frame. What still comes until
    /// then belongs to the old composition.
    fn reset_input_method(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.resetting = true;
        cx.on_next_frame(window, |_, window, cx| cx.on_next_frame(window, |this, _, _| this.resetting = false));
    }

    // -------------------------------------------------------------- keys

    /// Keys that mean something here stop here, so that typing a letter never
    /// sets off a shortcut of the window. The rest goes on to the parent.
    fn on_key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let key = &e.keystroke;
        if self.composing() {
            // The input method has these. Text ends the composition: a single
            // ASCII letter it commits arrives as a key.
            if let Some(text) = typed(key) {
                self.buffer.commit(None, text);
                self.edited(cx);
            }
            return cx.stop_propagation();
        }
        let Modifiers { control, shift, alt, platform, function } = key.modifiers;
        let free = !alt && !platform && !function;
        let used = match key.key.as_str() {
            "escape" | "enter" | "up" | "down" | "tab" if free && !control => {
                let event = match key.key.as_str() {
                    // Held, these two are still one press.
                    "escape" => (!e.is_held).then_some(TextInputEvent::Escape),
                    "enter" => (!e.is_held).then_some(TextInputEvent::Enter),
                    "up" => Some(TextInputEvent::Up),
                    "down" => Some(TextInputEvent::Down),
                    _ => Some(TextInputEvent::Tab { back: shift }),
                };
                event.into_iter().for_each(|event| cx.emit(event));
                true
            }
            name @ ("left" | "right" | "home" | "end") if free => {
                // Where the line runs from the right, left is onwards.
                let on = (name == "right") != runs_from_the_right(&self.buffer.text);
                let step = match (name, on, control) {
                    ("home", ..) => Step::Start,
                    ("end", ..) => Step::End,
                    (_, false, false) => Step::Back,
                    (_, false, true) => Step::WordBack,
                    (_, true, false) => Step::On,
                    (_, true, true) => Step::WordOn,
                };
                self.buffer.go(step, shift);
                self.wake(cx);
                true
            }
            name @ ("backspace" | "delete") if free => {
                self.buffer.delete(match (name, control) {
                    ("backspace", false) => Step::Back,
                    ("backspace", true) => Step::WordBack,
                    (_, false) => Step::On,
                    (_, true) => Step::WordOn,
                });
                self.edited(cx);
                true
            }
            "a" if free && control && !shift => {
                self.select(0, self.buffer.text.len(), cx);
                true
            }
            name @ ("c" | "x") if free && control && !shift => {
                if !self.buffer.selection.is_empty() {
                    let text = self.buffer.text[self.buffer.selection.clone()].to_owned();
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    if name == "x" {
                        self.buffer.delete(Step::Back);
                        self.edited(cx);
                    }
                }
                true
            }
            "v" if free && control && !shift => {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.buffer.commit(None, &text);
                    self.edited(cx);
                }
                true
            }
            _ => match typed(key) {
                Some(text) => {
                    self.buffer.commit(None, text);
                    self.edited(cx);
                    true
                }
                // A key of a Compose sequence, which types nothing by itself.
                None => key.modifiers.is_subset_of(&Modifiers::shift()) && (key.key == "space" || key.key.chars().count() == 1),
            },
        };
        if used {
            cx.stop_propagation();
        }
    }

    /// Tab as the window binds it, which comes before any key.
    fn on_tab(&mut self, back: bool, cx: &mut Context<Self>) {
        if !self.composing() {
            cx.emit(TextInputEvent::Tab { back });
        }
    }

    // -------------------------------------------------------------- pointer

    /// `x` of the window as a place along the text.
    fn along(&self, x: Pixels) -> f32 {
        f32::from(x - self.bounds.map_or(px(0.0), |b| b.left())) + self.scroll
    }

    fn on_press(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.composing() {
            self.end_composition(cx);
            self.reset_input_method(window, cx);
        }
        self.lay_out(self.width(), window);
        let (x, cells) = (self.along(e.position.x), self.cells());
        if e.click_count > 1 {
            let at = cell_at(cells, x).map_or(usize::MAX, |c| c.range.start);
            let word = word_at(&self.buffer.text, at);
            return self.select(word.start, word.end, cx);
        }
        let index = index_at(cells, x);
        let from = if e.modifiers.shift { self.buffer.anchor() } else { index };
        self.select(from, index, cx);
        self.drag = Some(from);
    }

    fn on_drag(&mut self, e: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        // The button may have been let go where nobody heard of it.
        if e.pressed_button != Some(MouseButton::Left) {
            self.drag = None;
        }
        let Some(from) = self.drag else { return };
        // The text may have changed since it was last painted.
        self.lay_out(self.width(), window);
        let caret = index_at(self.cells(), self.along(e.position.x));
        if caret != self.buffer.caret() {
            self.select(from, caret, cx);
        }
    }

    /// Of the field when it was last painted.
    fn width(&self) -> f32 {
        self.bounds.map_or(0.0, |b| b.size.width.into())
    }

    fn cells(&self) -> &[Cell] {
        self.shaped.as_ref().map_or(&[], |s| &s.cells)
    }

    // -------------------------------------------------------------- layout and paint

    /// Shapes the text if it changed, and scrolls a field `width` wide so that
    /// the caret shows and no room is wasted.
    fn lay_out(&mut self, width: f32, window: &Window) {
        let (text, scale) = (&self.buffer.text, window.scale_factor());
        if self.shaped.as_ref().is_none_or(|s| s.text != *text || s.scale != scale) {
            let line = shape(text, &self.style.look, window);
            self.shaped = Some(Shaped { text: text.clone(), scale, cells: cells(&line, text), line: Arc::new(line) });
        }
        let Some(shaped) = &self.shaped else { return };
        let room = (width - self.style.caret_width).max(0.0);
        let caret = caret_x(&shaped.cells, self.buffer.caret());
        let most = (f32::from(shaped.line.width) - room).max(0.0);
        self.scroll = self.scroll.clamp((caret - room).max(0.0), caret.max(0.0)).min(most);
    }

    /// Left edge of the text and top of its line box in `bounds`.
    fn origin(&self, bounds: Bounds<Pixels>) -> Point<Pixels> {
        point(bounds.left() - px(self.scroll), bounds.top() + (bounds.size.height - px(self.style.look.line)) / 2.0)
    }

    /// Where `range` shows in `bounds`, as one box per stretch.
    fn boxes(&self, range: &Range<usize>, bounds: Bounds<Pixels>) -> Vec<Bounds<Pixels>> {
        let origin = self.origin(bounds);
        let (from, to) = (self.scroll, self.scroll + f32::from(bounds.size.width));
        stretches(self.cells(), range)
            .into_iter()
            .map(|(left, right)| (left.clamp(from, to), right.clamp(from, to)))
            .filter(|(left, right)| right > left)
            .map(|(left, right)| Bounds {
                origin: origin + point(px(left), px(0.0)),
                size: size(px(right - left), px(self.style.look.line)),
            })
            .collect()
    }

    fn caret_box(&self, at: usize, bounds: Bounds<Pixels>) -> Bounds<Pixels> {
        let x = caret_x(self.cells(), at);
        let x = x.clamp(self.scroll, self.scroll + f32::from(bounds.size.width));
        Bounds { origin: self.origin(bounds) + point(px(x), px(0.0)), size: size(px(0.0), px(self.style.look.line)) }
    }

    /// The placeholder cut to `width`, shaped only when something about it changed.
    fn hint(&mut self, width: f32, window: &Window) -> Line {
        let scale = window.scale_factor();
        if let Some(hint) = self.hint.as_ref().filter(|h| h.text == self.placeholder && h.width == width && h.scale == scale) {
            return hint.line.clone();
        }
        let line = fit_line(&self.placeholder, &self.style.look, width, window);
        self.hint = Some(Hint { text: self.placeholder.clone(), width, scale, line: line.clone() });
        line
    }

    fn prepare(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> Picture {
        self.bounds = Some(bounds);
        self.start_blink(window, cx);
        self.lay_out(bounds.size.width.into(), window);
        let empty = self.buffer.text.is_empty() && !self.placeholder.is_empty();
        let placeholder = empty.then(|| self.hint(bounds.size.width.into(), window));
        let focused = self.focus.is_focused(window);
        let caret = self.caret_box(self.buffer.caret(), bounds);
        if focused && self.reported != Some(caret.origin) {
            // Candidate windows follow the caret, also when it moves by itself.
            self.reported = Some(caret.origin);
            window.invalidate_character_coordinates();
            // That asks for a frame and changes nothing in it. GPUI's Wayland
            // client sleeps for 16.7 ms after such a frame, whatever comes
            // meanwhile, so it is drawn.
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        }
        let look = &self.style.look;
        let line = self.shaped.as_ref().filter(|s| !s.text.is_empty()).map(|s| s.line.clone());
        let underline = match (&self.buffer.marked, &line) {
            (Some(marked), Some(line)) => {
                let (rise, fall) = (f32::from(line.ascent), f32::from(line.descent));
                let y = ((look.line + rise - fall) / 2.0 + 2.0).min(look.line - 1.0);
                let under = |b: Bounds<Pixels>| Bounds { origin: b.origin + point(px(0.0), px(y)), size: size(b.size.width, px(1.0)) };
                self.boxes(marked, bounds).into_iter().map(under).collect()
            }
            _ => vec![],
        };
        Picture {
            line,
            placeholder,
            origin: self.origin(bounds),
            selection: if focused { self.boxes(&self.buffer.selection, bounds) } else { vec![] },
            underline,
            caret: (self.lit && self.has_caret(window))
                .then(|| Bounds { size: size(px(self.style.caret_width), caret.size.height), ..caret }),
        }
    }
}

/// The text a key types, if it types any.
fn typed(key: &Keystroke) -> Option<&str> {
    let text = key.key_char.as_deref().filter(|t| t.chars().any(|c| !c.is_control()))?;
    key.modifiers.is_subset_of(&Modifiers::shift()).then_some(text)
}

impl Render for TextInput {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (field, paints) = (cx.entity(), cx.entity());
        div()
            .id("text-input")
            .size_full()
            .track_focus(&self.focus)
            .role(Role::SearchInput)
            .aria_label(self.label.clone())
            .aria_value(self.buffer.text.clone())
            .aria_placeholder(self.placeholder.clone())
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(|this, _: &FocusNext, _, cx| this.on_tab(false, cx)))
            .on_action(cx.listener(|this, _: &FocusPrev, _, cx| this.on_tab(true, cx)))
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_press))
            .children(self.option.as_ref().map(|option| {
                div()
                    .id("text-input-option")
                    .absolute()
                    .size_0()
                    .role(Role::ListBoxOption)
                    .aria_label(option.label.clone())
                    .aria_selected(true)
                    .aria_position_in_set(option.index + 1)
                    .aria_size_of_set(option.count)
                    .aria_active_descendant()
            }))
            .child(
                canvas(
                    move |bounds, window, cx| field.update(cx, |this, cx| this.prepare(bounds, window, cx)),
                    move |bounds, picture, window, cx| {
                        let this = paints.read(cx);
                        let (focus, style) = (this.focus.clone(), this.style.clone());
                        window.handle_input(&focus, ElementInputHandler::new(bounds, paints.clone()), cx);
                        window.with_content_mask(Some(ContentMask { bounds }), |window| {
                            for b in picture.selection {
                                window.paint_quad(fill(b, style.selection));
                            }
                            if let Some(line) = &picture.line {
                                let run = DecorationRun {
                                    len: line.len as u32,
                                    color: style.text,
                                    background_color: None,
                                    underline: None,
                                    strikethrough: None,
                                };
                                let _ = line.paint(picture.origin, px(style.look.line), TextAlign::Left, None, &[run], window, cx);
                            } else if let Some(line) = &picture.placeholder {
                                line.paint(picture.origin, style.placeholder, window, cx);
                            }
                            for b in picture.underline {
                                window.paint_quad(fill(b, style.text));
                            }
                            if let Some(b) = picture.caret {
                                window.paint_quad(fill(b, style.caret));
                            }
                        });
                        // A drag goes on wherever the pointer is.
                        let moves = paints.clone();
                        window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                            if phase == DispatchPhase::Capture && moves.read(cx).drag.is_some() {
                                moves.update(cx, |this, cx| this.on_drag(e, window, cx));
                            }
                        });
                        window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                            if phase == DispatchPhase::Capture && e.button == MouseButton::Left && paints.read(cx).drag.is_some() {
                                paints.update(cx, |this, _| this.drag = None);
                            }
                        });
                    },
                )
                .size_full(),
            )
    }
}

impl EntityInputHandler for TextInput {
    fn accepts_text_input(&self, _: &mut Window, _: &mut Context<Self>) -> bool {
        !self.resetting
    }

    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let (text, range) = (&self.buffer.text, self.buffer.range(range));
        *adjusted = Some(to_utf16(text, range.start)..to_utf16(text, range.end));
        Some(text[range].to_owned())
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        let Buffer { text, selection, reversed, .. } = &self.buffer;
        Some(UTF16Selection { range: to_utf16(text, selection.start)..to_utf16(text, selection.end), reversed: *reversed })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        let text = &self.buffer.text;
        self.buffer.marked.as_ref().map(|m| to_utf16(text, m.start)..to_utf16(text, m.end))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.end_composition(cx);
    }

    fn replace_text_in_range(&mut self, range: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        if !self.resetting {
            self.buffer.commit(range, text);
            self.edited(cx);
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.resetting {
            self.buffer.compose(range, text, selected);
            self.edited(cx);
        }
    }

    /// The platform asks for this right after changing the text, before the
    /// next frame, so the text is laid out here if need be.
    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        self.lay_out(bounds.size.width.into(), window);
        let range = self.buffer.range(range);
        let boxes = self.boxes(&range, bounds).into_iter();
        Some(boxes.reduce(|a, b| a.union(&b)).unwrap_or_else(|| self.caret_box(range.start, bounds)))
    }

    fn selection_bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        _: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        self.lay_out(bounds.size.width.into(), window);
        self.boxes(&self.buffer.range(range), bounds)
    }

    fn character_index_for_point(&mut self, at: Point<Pixels>, window: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        let bounds = self.bounds.filter(|b| b.contains(&at))?;
        self.lay_out(bounds.size.width.into(), window);
        let index = index_at(&self.shaped.as_ref()?.cells, self.along(at.x));
        Some(to_utf16(&self.buffer.text, index))
    }

    fn set_selected_text_range(&mut self, range: Range<usize>, _: &mut Window, cx: &mut Context<Self>) {
        let range = self.buffer.whole(self.buffer.range(range));
        self.select(range.start, range.end, cx);
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(to_utf16(&self.buffer.text, self.buffer.text.len()))
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Entity, TestAppContext, VisualTestContext};

    use super::*;

    /// A focused field with `text` in an active window.
    fn open<'a>(cx: &'a mut TestAppContext, text: &str) -> (Entity<TextInput>, &'a mut VisualTestContext) {
        let style = TextInputStyle::search(&phlow_theme::builtin_glass(), false);
        let (field, cx) = cx.add_window_view(|window, cx| TextInput::new("Search", style, window, cx));
        cx.update(|window, cx| {
            window.activate_window();
            field.update(cx, |f, cx| {
                f.set_text(text, window, cx);
                window.focus(&f.focus, cx);
            });
        });
        cx.run_until_parked();
        (field, cx)
    }

    fn picture(field: &Entity<TextInput>, cx: &mut VisualTestContext) -> Picture {
        let bounds = Bounds { origin: point(px(0.0), px(0.0)), size: size(px(200.0), px(42.0)) };
        cx.update(|window, cx| field.update(cx, |f, cx| f.prepare(bounds, window, cx)))
    }

    #[gpui::test]
    fn the_caret_shows_only_where_typing_goes(cx: &mut TestAppContext) {
        let (field, cx) = open(cx, "abc");
        let shows = |cx: &mut VisualTestContext| picture(&field, cx).caret.is_some();
        assert!(shows(cx));
        cx.executor().advance_clock(BLINK);
        cx.run_until_parked();
        assert!(!shows(cx), "dark for a while");
        cx.simulate_keystrokes("x");
        assert!(shows(cx), "and lit at once by a key");
        cx.simulate_keystrokes("ctrl-a");
        assert!(!shows(cx), "a selection stands for it");
        cx.simulate_keystrokes("right");
        cx.deactivate_window();
        assert!(!shows(cx), "another window has the keyboard");
        cx.update(|window, _| window.activate_window());
        cx.run_until_parked();
        assert!(shows(cx));
        cx.update(|window, cx| window.blur(cx));
        cx.run_until_parked();
        assert!(!shows(cx));
    }

    #[gpui::test]
    fn a_composition_is_underlined(cx: &mut TestAppContext) {
        let (field, cx) = open(cx, "");
        field.update(cx, |f, cx| f.set_placeholder("Search", cx));
        let empty = picture(&field, cx);
        assert!(empty.placeholder.is_some() && empty.line.is_none() && empty.underline.is_empty());
        cx.update(|window, cx| field.update(cx, |f, cx| f.replace_and_mark_text_in_range(None, "かな", Some(1..2), window, cx)));
        let composing = picture(&field, cx);
        assert!(composing.placeholder.is_none() && composing.line.is_some());
        assert_eq!((composing.underline.len(), composing.selection.len()), (1, 1));
        assert!(composing.underline[0].size.width > composing.selection[0].size.width);
    }

    #[gpui::test]
    fn the_placeholder_is_shaped_once(cx: &mut TestAppContext) {
        let (field, cx) = open(cx, "");
        field.update(cx, |f, cx| f.set_placeholder("Search", cx));
        let width = |cx: &mut VisualTestContext| picture(&field, cx).placeholder.unwrap().width();
        let real = width(cx);
        // Another line in its place shows whether the kept one is used.
        let mark = |cx: &mut VisualTestContext| {
            cx.update(|window, cx| {
                field.update(cx, |f, _| f.hint.as_mut().unwrap().line = fit_line("x", &f.style.look, 200.0, window));
            });
        };
        mark(cx);
        assert_ne!(width(cx), real);
        field.update(cx, |f, cx| f.set_placeholder("Search Phlow", cx));
        assert!(width(cx) > real);
        mark(cx);
        let mut style = field.read_with(cx, |f, _| f.style.clone());
        style.look.size *= 2.0;
        field.update(cx, |f, cx| f.set_style(style, cx));
        assert!(width(cx) > real * 2.0);
    }

    /// Within one update no frame is drawn, as in a window that is hidden.
    #[gpui::test]
    fn the_timer_ends_without_a_frame(cx: &mut TestAppContext) {
        let (field, cx) = open(cx, "abc");
        cx.update(|window, cx| {
            window.blur(cx);
            field.update(cx, |f, cx| assert!(f.blink.is_some() && !f.turn(window, cx) && f.blink.is_none()));
            window.focus(&field.focus_handle(cx), cx);
        });
        cx.run_until_parked();
        cx.update(|window, cx| {
            field.update(cx, |f, cx| {
                assert!(f.blink.is_some() && f.turn(window, cx));
                assert!(!f.turn(window, cx) && f.blink.is_none(), "nothing was drawn since");
            });
        });
    }
}
