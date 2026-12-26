//! The search field in a real (test) window. The test text system sets every
//! letter 10 px wide at [`SIZE`] and emoji 20 px, and the test platform has a
//! clipboard of its own.

use std::ops::Range;
use std::time::Duration;

use gpui::{
    AppContext, Bounds, ClipboardItem, Context, Entity, EntityInputHandler, Focusable, InteractiveElement, IntoElement, KeyBinding,
    KeyDownEvent, Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement, Pixels, PlatformInputHandler, Point,
    Render, Styled, TestAppContext, VisualTestContext, Window, div, point, px, size, white,
};
use phlow_theme::builtin_glass;
use phlow_ui::root::{FocusNext, FocusPrev};
use phlow_ui::text::Look;
use phlow_ui::text_input::{ActiveOption, BLINK, TextInput, TextInputEvent, TextInputStyle};
use unicode_segmentation::UnicodeSegmentation;

const SIZE: f32 = 50.0 / 3.0;
/// Where the field stands in the window.
const FIELD: (f32, f32, f32, f32) = (100.0, 50.0, 200.0, 40.0);
const FAMILY: &str = "👨\u{200d}👩\u{200d}👧";

struct Host {
    field: Entity<TextInput>,
    /// Whether the field is in the window at all.
    mounted: bool,
    events: Vec<TextInputEvent>,
    /// Keys that got past the field.
    keys: Vec<String>,
    /// Focus moves the window's own Tab binding asked for.
    moves: usize,
    /// How often the field asked to be drawn.
    draws: usize,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (x, y, w, h) = FIELD;
        div()
            .size_full()
            .on_action(cx.listener(|this, _: &FocusNext, _, _| this.moves += 1))
            .on_action(cx.listener(|this, _: &FocusPrev, _, _| this.moves += 1))
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, _| this.keys.push(e.keystroke.key.clone())))
            .child(div().absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h)).children(self.mounted.then(|| self.field.clone())))
    }
}

struct App<'a> {
    host: Entity<Host>,
    field: Entity<TextInput>,
    cx: &'a mut VisualTestContext,
}

fn style() -> TextInputStyle {
    TextInputStyle {
        look: Look { family: "Inter".into(), weight: 500.0, size: SIZE, line: 22.0, tracking: 0.0 },
        text: white(),
        placeholder: white(),
        selection: white(),
        caret: white(),
        caret_width: 2.0,
    }
}

/// A focused field holding `text`, with the caret at its end.
fn open<'a>(cx: &'a mut TestAppContext, text: &str) -> App<'a> {
    let (host, cx) = cx.add_window_view(|window, cx| {
        let field = cx.new(|cx| TextInput::new("Search albums, artists and songs", style(), window, cx));
        cx.subscribe(&field, |this: &mut Host, _, e: &TextInputEvent, _| this.events.push(e.clone())).detach();
        cx.observe(&field, |this, _, _| this.draws += 1).detach();
        Host { field, mounted: true, events: vec![], keys: vec![], moves: 0, draws: 0 }
    });
    let field = host.read_with(cx, |h, _| h.field.clone());
    let mut app = App { host, field, cx };
    // A test window opens without the keyboard.
    app.cx.update(|window, _| window.activate_window());
    app.field(|f, window, cx| {
        f.set_text(text, window, cx);
        window.focus(&f.focus_handle(cx), cx);
    });
    app
}

impl App<'_> {
    fn field<R>(&mut self, f: impl FnOnce(&mut TextInput, &mut Window, &mut Context<TextInput>) -> R) -> R {
        let field = self.field.clone();
        let out = self.cx.update(|window, cx| field.update(cx, |field, cx| f(field, window, cx)));
        self.cx.run_until_parked();
        out
    }

    fn keys(&mut self, keys: &str) -> &mut Self {
        self.cx.simulate_keystrokes(keys);
        self
    }

    /// Everything in the field, with what is being composed.
    fn shown(&mut self) -> String {
        self.field(|f, window, cx| f.text_for_range(0..usize::MAX, &mut None, window, cx)).unwrap()
    }

    /// The selection in UTF-16 units, and whether the caret is at its start.
    fn selected(&mut self) -> (Range<usize>, bool) {
        let s = self.field(|f, window, cx| f.selected_text_range(false, window, cx)).unwrap();
        (s.range, s.reversed)
    }

    fn marked(&mut self) -> Option<Range<usize>> {
        self.field(|f, window, cx| f.marked_text_range(window, cx))
    }

    fn compose(&mut self, text: &str, caret: Option<Range<usize>>) {
        self.field(|f, window, cx| f.replace_and_mark_text_in_range(None, text, caret, window, cx));
    }

    fn commit(&mut self, text: &str) {
        self.field(|f, window, cx| f.replace_text_in_range(None, text, window, cx));
    }

    /// What the Wayland client does when the input method withdraws its text.
    fn withdraw(&mut self) {
        self.field(|f, window, cx| {
            if let Some(marked) = f.marked_text_range(window, cx) {
                f.replace_text_in_range(Some(marked), "", window, cx);
            }
        });
    }

    fn events(&mut self) -> Vec<TextInputEvent> {
        self.host.update(self.cx, |h, _| std::mem::take(&mut h.events))
    }

    fn past(&mut self) -> Vec<String> {
        self.host.update(self.cx, |h, _| std::mem::take(&mut h.keys))
    }

    fn mount(&mut self, mounted: bool) {
        self.host.update(self.cx, |h, cx| {
            h.mounted = mounted;
            cx.notify();
        });
        self.cx.run_until_parked();
    }

    /// The platform's next frame.
    fn frame(&mut self) {
        self.cx.update(|window, cx| window.simulate_next_frame(cx));
        self.cx.run_until_parked();
    }

    /// What the Wayland client asks after each frame. A no turns the input
    /// method off, which makes it forget what it was composing.
    fn takes_text(&mut self) -> bool {
        self.field(|f, window, cx| f.accepts_text_input(window, cx))
    }

    /// How often the field asked to be drawn while `time` passed.
    fn draws_in(&mut self, time: Duration) -> usize {
        self.cx.run_until_parked();
        self.host.update(self.cx, |h, _| h.draws = 0);
        let step = Duration::from_millis(10);
        for _ in 0..time.as_millis() / step.as_millis() {
            self.cx.executor().advance_clock(step);
            self.cx.run_until_parked();
        }
        self.host.read_with(self.cx, |h, _| h.draws)
    }

    fn bounds(&mut self, range: Range<usize>) -> Bounds<Pixels> {
        self.field(|f, window, cx| f.bounds_for_range(range, element(), window, cx)).unwrap()
    }

    fn caret_x(&mut self) -> f32 {
        let (range, reversed) = self.selected();
        let at = if reversed { range.start } else { range.end };
        self.bounds(at..at).left().into()
    }

    /// Presses the mouse `x` px into the field.
    fn press(&mut self, x: f32, clicks: usize, modifiers: Modifiers) {
        self.cx.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            position: at(x),
            modifiers,
            click_count: clicks,
            first_mouse: false,
        });
    }

    fn drag(&mut self, x: f32) {
        self.cx.simulate_event(MouseMoveEvent { position: at(x), pressed_button: Some(MouseButton::Left), modifiers: Modifiers::none() });
    }

    fn release(&mut self, x: f32) {
        self.cx.simulate_mouse_up(at(x), MouseButton::Left, Modifiers::none());
    }
}

fn at(x: f32) -> Point<Pixels> {
    point(px(FIELD.0 + x), px(FIELD.1 + 20.0))
}

fn element() -> Bounds<Pixels> {
    Bounds { origin: point(px(FIELD.0), px(FIELD.1)), size: size(px(FIELD.2), px(FIELD.3)) }
}

fn changed(text: &str) -> TextInputEvent {
    TextInputEvent::Changed(text.to_owned())
}

fn near(a: f32, b: f32) {
    assert!((a - b).abs() < 0.1, "{a} is not {b}");
}

// ------------------------------------------------------------------ typing

#[gpui::test]
fn each_key_changes_the_text_once(cx: &mut TestAppContext) {
    let mut app = open(cx, "");
    app.keys("a shift-b space");
    assert_eq!(app.events(), [changed("a"), changed("aB"), changed("aB ")]);
    assert_eq!(app.field.read_with(app.cx, |f, _| f.text().to_owned()), "aB ");
    assert!(app.past().is_empty(), "a letter typed here is nobody's shortcut");
    app.keys("ctrl-f f5 pageup");
    assert_eq!(app.past(), ["f", "f5", "pageup"], "the rest is the window's");
    assert!(app.events().is_empty());
}

/// The keys of a Compose sequence arrive without the text they would type.
#[gpui::test]
fn a_compose_sequence_is_nobodys_shortcut(cx: &mut TestAppContext) {
    let mut app = open(cx, "");
    for (key, modifiers) in [("'", Modifiers::none()), ("space", Modifiers::none()), ("a", Modifiers::shift()), ("f", Modifiers::control())] {
        app.cx.simulate_event(KeyDownEvent {
            keystroke: Keystroke { modifiers, key: key.into(), key_char: None },
            is_held: false,
            prefer_character_input: false,
        });
    }
    assert_eq!(app.past(), ["f"], "only a real shortcut goes on");
    assert_eq!((app.shown().as_str(), app.events()), ("", vec![]));
}

/// GPUI hands what the keys above do not cover to the platform's input handler.
#[gpui::test]
fn the_field_is_the_windows_input_handler(cx: &mut TestAppContext) {
    let mut app = open(cx, "");
    app.keys("alt-x->ß");
    assert_eq!(app.events(), [changed("ß")]);
}

#[gpui::test]
fn text_that_stays_the_same_is_no_change(cx: &mut TestAppContext) {
    let mut app = open(cx, "ab");
    app.keys("delete ctrl-delete home backspace ctrl-backspace left");
    app.cx.write_to_clipboard(ClipboardItem::new_string("ab".into()));
    app.keys("ctrl-a ctrl-v");
    assert_eq!(app.shown(), "ab");
    assert!(app.events().is_empty());
    app.keys("ctrl-a x");
    assert_eq!(app.events(), [changed("x")], "replacing a selection is one change");
}

#[gpui::test]
fn text_set_by_the_parent_is_not_reported_back(cx: &mut TestAppContext) {
    let mut app = open(cx, "abc");
    app.compose("한", None);
    app.field(|f, window, cx| f.set_text("new\nquery", window, cx));
    assert_eq!((app.shown().as_str(), app.marked()), ("new query", None));
    assert_eq!(app.selected(), (9..9, false));
    assert!(app.events().is_empty());
}

#[gpui::test]
fn the_text_stops_at_a_thousand_graphemes(cx: &mut TestAppContext) {
    let mut app = open(cx, &"a".repeat(998));
    app.cx.write_to_clipboard(ClipboardItem::new_string(FAMILY.repeat(5)));
    app.keys("ctrl-v");
    let full = "a".repeat(998) + &FAMILY.repeat(2);
    assert_eq!(app.events(), [changed(&full)], "a paste is cut between graphemes");
    app.keys("x ctrl-v");
    app.compose("한", None);
    app.commit("한글");
    assert_eq!((app.shown(), app.marked(), app.events()), (full, None, vec![]));
    // What is replaced makes room.
    app.keys("backspace");
    app.compose("한", None);
    app.commit("한글");
    assert_eq!(app.shown(), "a".repeat(998) + FAMILY + "한");
    app.field(|f, window, cx| f.set_text(&"é".repeat(1200), window, cx));
    assert_eq!(app.shown(), "é".repeat(1000));
    app.keys("ctrl-a ctrl-v");
    assert_eq!(app.shown(), FAMILY.repeat(5));
}

// ------------------------------------------------------------------ editing

#[gpui::test]
fn backspace_and_delete_take_whole_graphemes(cx: &mut TestAppContext) {
    let text = format!("a{FAMILY}e\u{301}한🇰🇷");
    let mut app = open(cx, &text);
    let mut left: Vec<&str> = text.graphemes(true).collect();
    while !left.is_empty() {
        left.pop();
        app.keys("backspace");
        assert_eq!(app.events(), [changed(&left.concat())]);
    }
    app.field(|f, window, cx| f.set_text(&text, window, cx));
    app.keys("home");
    let mut left: Vec<&str> = text.graphemes(true).collect();
    while !left.is_empty() {
        left.remove(0);
        app.keys("delete");
        assert_eq!(app.events(), [changed(&left.concat())]);
    }
}

#[gpui::test]
fn control_takes_whole_words(cx: &mut TestAppContext) {
    let mut app = open(cx, "don't stop, me  now");
    app.keys("ctrl-backspace");
    assert_eq!(app.shown(), "don't stop, me  ");
    app.keys("ctrl-backspace");
    assert_eq!(app.shown(), "don't stop, ");
    app.keys("ctrl-backspace");
    assert_eq!(app.shown(), "don't ");
    app.field(|f, window, cx| f.set_text("don't stop, me", window, cx));
    app.keys("home ctrl-delete");
    assert_eq!(app.shown(), " stop, me");
    app.keys("ctrl-delete");
    assert_eq!(app.shown(), ", me");
    // A selection goes as it is.
    app.keys("ctrl-a ctrl-backspace");
    assert_eq!(app.shown(), "");
}

#[gpui::test]
fn the_caret_moves_by_grapheme_and_word(cx: &mut TestAppContext) {
    let mut app = open(cx, &format!("one {FAMILY} two"));
    let end = 8 + 1 + 3 + 4; // the family is eight UTF-16 units
    assert_eq!(app.selected(), (end..end, false));
    for (keys, want) in [
        ("left", end - 1),
        ("ctrl-left", 13),
        ("left", 12),
        ("left", 4),
        ("right", 12),
        ("home", 0),
        ("left", 0),
        ("ctrl-right", 3),
        ("ctrl-right", end),
        ("right", end),
        ("ctrl-left ctrl-left", 0),
        ("end", end),
    ] {
        app.keys(keys);
        assert_eq!(app.selected(), (want..want, false), "after {keys}");
    }
    assert!(app.events().is_empty());
}

#[gpui::test]
fn shift_extends_the_selection(cx: &mut TestAppContext) {
    let mut app = open(cx, "one two");
    app.keys("shift-left shift-left");
    assert_eq!(app.selected(), (5..7, true));
    app.keys("shift-right");
    assert_eq!(app.selected(), (6..7, true));
    app.keys("ctrl-shift-left");
    assert_eq!(app.selected(), (4..7, true));
    app.keys("shift-home");
    assert_eq!(app.selected(), (0..7, true));
    app.keys("right");
    assert_eq!(app.selected(), (7..7, false), "an arrow drops the selection at its own end");
    app.keys("ctrl-shift-left left");
    assert_eq!(app.selected(), (4..4, false));
    app.keys("shift-end");
    assert_eq!(app.selected(), (4..7, false));
    app.keys("ctrl-shift-right home ctrl-shift-right");
    assert_eq!(app.selected(), (0..3, false));
    app.keys("ctrl-a");
    assert_eq!(app.selected(), (0..7, false));
}

/// In a line that runs from the right, Left leads on through the text.
#[gpui::test]
fn arrows_follow_the_writing(cx: &mut TestAppContext) {
    let mut app = open(cx, "שלום עולם");
    app.keys("home left");
    assert_eq!(app.selected(), (1..1, false));
    app.keys("ctrl-left");
    assert_eq!(app.selected(), (4..4, false));
    app.keys("shift-right");
    assert_eq!(app.selected(), (3..4, true));
}

// ------------------------------------------------------------------ input methods

#[gpui::test]
fn composing_is_silent_until_it_is_committed(cx: &mut TestAppContext) {
    let mut app = open(cx, "a b");
    app.keys("left");
    for step in ["ㅎ", "하", "한"] {
        app.compose(step, None);
        assert_eq!(app.shown(), format!("a {step}b"));
        assert_eq!((app.marked(), app.selected()), (Some(2..3), (3..3, false)));
    }
    assert!(app.field.read_with(app.cx, |f, _| f.composing()));
    assert_eq!(app.field.read_with(app.cx, |f, _| f.text().to_owned()), "a b", "not typed yet");
    assert!(app.events().is_empty());
    app.commit("한");
    assert_eq!(app.events(), [changed("a 한b")]);
    assert_eq!((app.marked(), app.selected()), (None, (3..3, false)));
}

#[gpui::test]
fn an_unmarked_composition_stays(cx: &mut TestAppContext) {
    let mut app = open(cx, "");
    app.compose("にほん", Some(1..2));
    assert_eq!(app.selected(), (1..2, false));
    app.field(|f, window, cx| f.unmark_text(window, cx));
    assert_eq!((app.marked(), app.events()), (None, vec![changed("にほん")]));
    app.field(|f, window, cx| f.unmark_text(window, cx));
    assert!(app.events().is_empty());
}

#[gpui::test]
fn a_cancelled_composition_leaves_no_trace(cx: &mut TestAppContext) {
    let mut app = open(cx, "ab");
    app.keys("left");
    app.compose("한", None);
    app.withdraw();
    assert_eq!((app.shown().as_str(), app.marked(), app.selected()), ("ab", None, (1..1, false)));
    app.compose("한", None);
    app.compose("", None);
    assert_eq!((app.shown().as_str(), app.marked(), app.selected()), ("ab", None, (1..1, false)));
    assert!(app.events().is_empty());
    // What was selected went when the composition took its place.
    app.keys("ctrl-a");
    app.compose("한", None);
    assert!(app.events().is_empty());
    app.withdraw();
    assert_eq!(app.events(), [changed("")]);
}

/// Input methods send empty text when they start and when a compose key is
/// first pressed.
#[gpui::test]
fn empty_text_from_an_input_method_deletes_nothing(cx: &mut TestAppContext) {
    let mut app = open(cx, "abc");
    app.keys("ctrl-a");
    app.compose("", None);
    app.commit("");
    assert_eq!((app.shown().as_str(), app.selected()), ("abc", (0..3, false)));
    assert!(app.events().is_empty());
}

#[gpui::test]
fn a_mark_composed_after_a_letter_joins_it(cx: &mut TestAppContext) {
    let mut app = open(cx, "xe");
    app.compose("\u{301}", None);
    assert_eq!(app.marked(), Some(2..3));
    app.compose("\u{300}", None);
    assert_eq!(app.shown(), "xe\u{300}", "the letter is not part of the composition");
    app.commit("\u{300}");
    app.keys("backspace");
    assert_eq!(app.shown(), "x");
}

#[gpui::test]
fn keys_belong_to_the_input_method_while_composing(cx: &mut TestAppContext) {
    let mut app = open(cx, "ab");
    app.cx.update(|_, cx| cx.bind_keys([KeyBinding::new("tab", FocusNext, None)]));
    app.compose("に", None);
    app.keys("escape enter up down tab left backspace ctrl-a ctrl-f home");
    assert_eq!((app.shown().as_str(), app.marked()), ("abに", Some(2..3)));
    assert!(app.events().is_empty() && app.past().is_empty());
    assert_eq!(app.host.read_with(app.cx, |h, _| h.moves), 0);
    // The Wayland client reports a committed ASCII letter as a key.
    app.keys("n");
    assert_eq!((app.events(), app.marked()), (vec![changed("abn")], None));
}

#[gpui::test]
fn leaving_the_field_keeps_what_was_composed(cx: &mut TestAppContext) {
    let mut app = open(cx, "a");
    app.compose("한", None);
    app.cx.update(|window, cx| window.blur(cx));
    app.cx.run_until_parked();
    assert_eq!((app.events(), app.marked()), (vec![changed("a한")], None));
}

/// The input method does not know that its text is gone, and would put it back.
#[gpui::test]
fn the_input_method_forgets_what_the_parent_replaced(cx: &mut TestAppContext) {
    let mut app = open(cx, "");
    app.compose("한", None);
    assert!(app.takes_text());
    app.field(|f, window, cx| f.set_text("", window, cx));
    app.compose("한그", None);
    app.commit("한글");
    assert_eq!((app.shown().as_str(), app.marked(), app.events()), ("", None, vec![]));
    assert!(!app.takes_text());
    app.frame();
    assert!(!app.takes_text(), "asked after a frame, it says no");
    app.frame();
    assert!(app.takes_text());
    app.compose("に", None);
    app.commit("に");
    assert_eq!(app.events(), [changed("に")]);
    // Text set at any other time leaves the input method alone.
    app.field(|f, window, cx| f.set_text("", window, cx));
    assert!(app.takes_text());
}

/// A press keeps the composed text, which must not come a second time.
#[gpui::test]
fn the_input_method_forgets_what_a_press_ended(cx: &mut TestAppContext) {
    let mut app = open(cx, "a");
    app.compose("한", None);
    app.press(1.0, 1, Modifiers::none());
    app.release(1.0);
    app.compose("한그", None);
    assert_eq!((app.shown().as_str(), app.marked(), app.takes_text()), ("a한", None, false));
}

/// The platform asks for the place right after the text, before any frame.
#[gpui::test]
fn the_candidate_window_stands_under_the_composition(cx: &mut TestAppContext) {
    let mut app = open(cx, "abcd");
    let field = app.field.clone();
    let spot = app.cx.update(|window, cx| {
        field.update(cx, |f, cx| {
            f.replace_and_mark_text_in_range(None, "にほ", None, window, cx);
            let (marked, selected) = (f.marked_text_range(window, cx), f.selected_text_range(true, window, cx).unwrap());
            PlatformInputHandler::compute_ime_candidate_bounds(marked, &selected, |r| f.bounds_for_range(r, element(), window, cx))
        })
    });
    let spot = spot.unwrap();
    near(spot.left().into(), FIELD.0 + 40.0);
    near(spot.top().into(), FIELD.1 + 9.0);
    near(spot.size.height.into(), 22.0);
    let word = app.bounds(1..3);
    near(word.left().into(), FIELD.0 + 10.0);
    near(word.size.width.into(), 20.0);
}

/// Every offset the platform could ask for, inside surrogates and past the end.
#[gpui::test]
fn no_utf16_range_splits_a_grapheme(cx: &mut TestAppContext) {
    let family = format!("x{FAMILY}y");
    let mut app = open(cx, "");
    for text in [family.as_str(), "한글ㅎ", "日本語", "e\u{301}\u{323}a", "🇰🇷🇯🇵", "שָׁלוֹם abc سلام 12", "\u{301}", ""] {
        let units = text.encode_utf16().count() + 2;
        for start in 0..units {
            for end in 0..units {
                app.field(|f, window, cx| {
                    f.set_text(text, window, cx);
                    f.set_selected_text_range(start..end, window, cx);
                    let s = f.selected_text_range(false, window, cx).unwrap().range;
                    let edges: Vec<usize> = text
                        .grapheme_indices(true)
                        .map(|(i, _)| i)
                        .chain([text.len()])
                        .map(|i| text[..i].encode_utf16().count())
                        .collect();
                    assert!(edges.contains(&s.start) && edges.contains(&s.end), "{text:?} {start}..{end} gave {s:?}");
                    let mut real = None;
                    let part = f.text_for_range(start..end, &mut real, window, cx).unwrap();
                    assert!(text.contains(&part) && real.unwrap().len() == part.encode_utf16().count());
                    f.bounds_for_range(start..end, element(), window, cx).unwrap();
                    f.selection_bounds_for_range(start..end, element(), window, cx);
                    f.replace_and_mark_text_in_range(Some(start..end), "ㅎ👍", Some(end..start), window, cx);
                    f.replace_text_in_range(None, "한", window, cx);
                    let s = f.selected_text_range(false, window, cx).unwrap().range;
                    let all = f.text_for_range(0..usize::MAX, &mut None, window, cx).unwrap();
                    let before = String::from_utf16(&all.encode_utf16().take(s.end).collect::<Vec<_>>()).unwrap();
                    assert!(before.contains('한'), "{text:?} {start}..{end}");
                });
            }
        }
    }
}

// ------------------------------------------------------------------ clipboard

#[gpui::test]
fn the_clipboard_takes_and_gives_the_selection(cx: &mut TestAppContext) {
    let mut app = open(cx, "one two");
    app.keys("ctrl-c ctrl-x");
    assert!(app.cx.read_from_clipboard().is_none(), "nothing is selected");
    app.keys("ctrl-shift-left ctrl-c");
    assert_eq!(app.cx.read_from_clipboard().and_then(|i| i.text()).as_deref(), Some("two"));
    assert!(app.events().is_empty());
    app.keys("home ctrl-shift-right ctrl-x");
    assert_eq!(app.cx.read_from_clipboard().and_then(|i| i.text()).as_deref(), Some("one"));
    assert_eq!(app.events(), [changed(" two")]);
    app.cx.write_to_clipboard(ClipboardItem::new_string("a\r\nb\nc\u{2028}d\0".into()));
    app.keys("ctrl-v");
    assert_eq!(app.events(), [changed("a b c d two")]);
    assert!(app.past().is_empty());
}

// ------------------------------------------------------------------ the parent's keys

#[gpui::test]
fn the_parent_hears_of_the_keys_it_acts_on(cx: &mut TestAppContext) {
    let mut app = open(cx, "ab");
    app.keys("up down enter escape tab shift-tab");
    let all = [
        TextInputEvent::Up,
        TextInputEvent::Down,
        TextInputEvent::Enter,
        TextInputEvent::Escape,
        TextInputEvent::Tab { back: false },
        TextInputEvent::Tab { back: true },
    ];
    assert_eq!(app.events(), all);
    assert!(app.past().is_empty(), "and hears of them once");
    assert_eq!((app.shown().as_str(), app.selected()), ("ab", (2..2, false)));
    // The app binds Tab to an action, which comes before any key.
    app.cx.update(|_, cx| cx.bind_keys([KeyBinding::new("tab", FocusNext, None), KeyBinding::new("shift-tab", FocusPrev, None)]));
    app.keys("tab shift-tab");
    assert_eq!(app.events(), all[4..]);
    assert_eq!(app.host.read_with(app.cx, |h, _| h.moves), 0);
}

/// Escape first clears the search and then closes it: holding it is one press.
#[gpui::test]
fn held_keys_repeat_only_where_that_helps(cx: &mut TestAppContext) {
    let mut app = open(cx, "ab");
    for key in ["escape", "enter", "down", "backspace"] {
        app.cx.simulate_event(KeyDownEvent {
            keystroke: Keystroke::parse(key).unwrap(),
            is_held: true,
            prefer_character_input: false,
        });
    }
    assert_eq!(app.events(), [TextInputEvent::Down, changed("a")]);
    assert!(app.past().is_empty());
}

// ------------------------------------------------------------------ pointer

#[gpui::test]
fn a_press_places_the_caret_and_a_drag_selects(cx: &mut TestAppContext) {
    let mut app = open(cx, "one two");
    app.cx.update(|window, cx| window.blur(cx));
    app.press(14.0, 1, Modifiers::none());
    assert_eq!(app.selected(), (1..1, false));
    assert!(app.field(|f, window, cx| f.focus_handle(cx).is_focused(window)));
    app.drag(36.0);
    assert_eq!(app.selected(), (1..4, false));
    app.drag(-500.0);
    assert_eq!(app.selected(), (0..1, true), "also outside the field");
    app.release(-500.0);
    app.drag(50.0);
    assert_eq!(app.selected(), (0..1, true), "not after the release");
    app.press(500.0 - 310.0, 1, Modifiers::none());
    assert_eq!(app.selected(), (7..7, false));
    app.release(190.0);
    app.press(21.0, 1, Modifiers::shift());
    assert_eq!(app.selected(), (2..7, true));
}

#[gpui::test]
fn a_double_click_takes_the_word_under_it(cx: &mut TestAppContext) {
    let mut app = open(cx, "one two six");
    for (x, want) in [(58.0, 4..7), (69.0, 4..7), (41.0, 4..7), (32.0, 3..4), (190.0, 8..11)] {
        app.press(x, 2, Modifiers::none());
        assert_eq!(app.selected().0, want, "at {x}");
        app.release(x);
    }
    app.press(50.0, 2, Modifiers::none());
    app.drag(85.0);
    assert_eq!(app.selected(), (4..7, false), "a drag leaves the word as it is");
}

/// Text that goes while the button is down takes the drag with it.
#[gpui::test]
fn an_edit_ends_a_drag(cx: &mut TestAppContext) {
    let mut app = open(cx, "hello");
    app.press(60.0, 1, Modifiers::none());
    app.keys("backspace");
    app.drag(55.0);
    assert_eq!(app.selected(), (4..4, false));
    app.keys("x");
    assert_eq!(app.shown(), "hellx");
    app.release(55.0);

    app.press(60.0, 1, Modifiers::none());
    app.keys("escape");
    app.field(|f, window, cx| f.set_text("", window, cx));
    app.drag(10.0);
    assert_eq!(app.selected(), (0..0, false));
    app.keys("y");
    assert_eq!(app.shown(), "y");
}

// ------------------------------------------------------------------ scrolling

#[gpui::test]
fn the_caret_stays_in_sight(cx: &mut TestAppContext) {
    let mut app = open(cx, &"abcdefghij".repeat(5));
    let (left, right) = (FIELD.0, FIELD.0 + FIELD.2);
    let end = app.caret_x();
    near(end, right - 2.0); // the caret is 2 px wide
    for _ in 0..50 {
        app.keys("left");
        let x = app.caret_x();
        assert!(x >= left - 0.1 && x <= right - 1.9, "{x}");
    }
    near(app.caret_x(), left);
    app.keys("end");
    // A click lands where the scrolled text is.
    app.press(198.0 - 30.0, 1, Modifiers::none());
    assert_eq!(app.selected(), (47..47, false));
    app.release(0.0);
    // No gap is left at the end when text goes.
    app.keys("end ctrl-shift-left");
    app.field(|f, window, cx| f.set_selected_text_range(21..50, window, cx));
    app.keys("backspace");
    near(app.caret_x(), right - 2.0);
    app.keys("ctrl-a backspace");
    near(app.caret_x(), left);
}

// ------------------------------------------------------------------ the caret's timer

#[gpui::test]
fn one_timer_blinks_the_caret(cx: &mut TestAppContext) {
    let mut app = open(cx, "abc");
    assert_eq!(app.draws_in(BLINK * 10 + BLINK / 2), 10);
    // Typing holds it, and leaves one timer however many keys there were.
    for _ in 0..20 {
        app.keys("x");
        assert_eq!(app.draws_in(BLINK / 2), 0);
    }
    assert_eq!(app.draws_in(BLINK * 10), 10);
}

#[gpui::test]
fn nothing_blinks_out_of_focus(cx: &mut TestAppContext) {
    let mut app = open(cx, "abc");
    app.cx.update(|window, cx| window.blur(cx));
    assert_eq!(app.draws_in(BLINK * 10), 0);
    app.field(|f, window, cx| window.focus(&f.focus_handle(cx), cx));
    assert_eq!(app.draws_in(BLINK * 4 + BLINK / 2), 4);
    app.cx.deactivate_window();
    assert_eq!(app.draws_in(BLINK * 10), 0);
    app.field(|f, window, cx| f.set_text("d", window, cx));
    assert_eq!(app.draws_in(BLINK * 10), 0, "not even for text set meanwhile");
    app.cx.update(|window, _| window.activate_window());
    assert_eq!(app.draws_in(BLINK * 4 + BLINK / 2), 4);
    // A selection has no caret to blink.
    app.keys("ctrl-a");
    assert_eq!(app.draws_in(BLINK * 10), 0);
}

/// Taken out of the window, the field still has the focus.
#[gpui::test]
fn nothing_blinks_out_of_the_window(cx: &mut TestAppContext) {
    let mut app = open(cx, "abc");
    app.mount(false);
    assert!(app.field(|f, window, cx| f.focus_handle(cx).is_focused(window)));
    assert_eq!(app.draws_in(BLINK * 10), 0);
    app.field(|f, window, cx| f.set_text("d", window, cx));
    assert_eq!(app.draws_in(BLINK * 10), 0);
    app.mount(true);
    assert_eq!(app.draws_in(BLINK * 4 + BLINK / 2), 4);
}

#[gpui::test]
fn nothing_blinks_with_reduced_motion(cx: &mut TestAppContext) {
    let mut app = open(cx, "abc");
    app.field(|f, _, cx| f.set_reduced_motion(true, cx));
    app.keys("x");
    assert_eq!(app.draws_in(BLINK * 10), 0);
    app.field(|f, _, cx| f.set_reduced_motion(false, cx));
    assert_eq!(app.draws_in(BLINK * 4 + BLINK / 2), 4);
}

/// GPUI's Wayland client sleeps for 16.7 ms after a frame that was asked for
/// and then drew nothing, and what a key finds would wait that long.
#[gpui::test]
fn the_frame_that_moves_the_candidate_window_is_drawn(cx: &mut TestAppContext) {
    let mut app = open(cx, "");
    let frame = |app: &mut App<'_>| {
        app.host.update(app.cx, |h, _| h.draws = 0);
        let asked = app.cx.update(|window, cx| window.simulate_next_frame(cx)) > 0;
        app.cx.run_until_parked();
        (asked, app.host.read_with(app.cx, |h, _| h.draws))
    };
    frame(&mut app);
    assert_eq!(frame(&mut app), (false, 0));
    app.keys("x");
    assert_eq!(frame(&mut app), (true, 1));
    assert_eq!(frame(&mut app), (false, 0), "the caret stands still");
}

// ------------------------------------------------------------------ for screen readers and from the theme

#[gpui::test]
fn a_screen_reader_is_told_role_name_and_value(cx: &mut TestAppContext) {
    let mut app = open(cx, "kind of");
    app.field(|f, _, cx| f.set_placeholder("Search", cx));
    app.cx.simulate_accessibility_activation();
    app.keys("x");
    app.cx.update(|window, cx| window.simulate_next_frame(cx));
    app.cx.run_until_parked();
    let tree = app.cx.update(|window, _| window.debug_a11y_tree_json()).expect("a tree");
    for part in ["SearchInput", "Search albums, artists and songs", "kind ofx", "\"Search\""] {
        assert!(tree.contains(part), "no {part} in {tree}");
    }
}

/// The list of what was found stands elsewhere in the window, and the field keeps
/// the keyboard: so it says itself what Enter would take.
#[gpui::test]
fn a_screen_reader_is_told_the_option_that_enter_takes(cx: &mut TestAppContext) {
    let mut app = open(cx, "blue");
    app.cx.simulate_accessibility_activation();
    let mut tree = |option: Option<ActiveOption>| -> String {
        app.field(|f, _, cx| f.set_active_option(option, cx));
        app.cx.update(|window, cx| window.simulate_next_frame(cx));
        app.cx.run_until_parked();
        app.cx.update(|window, _| window.debug_a11y_tree_json()).expect("a tree")
    };
    let told = tree(Some(ActiveOption { label: "Blue, Artist A".into(), index: 1, count: 5 }));
    assert!(told.contains("Blue, Artist A") && told.contains("ListBoxOption"), "{told}");
    let active = |tree: &str| tree.split("\"active_descendant_focus\":").nth(1).is_some_and(|t| !t.trim_start().starts_with("null"));
    assert!(active(&told), "{told}");
    let none = tree(None);
    assert!(!none.contains("Blue, Artist A") && !active(&none), "{none}");
}

#[test]
fn the_theme_sets_the_search_field() {
    let theme = builtin_glass();
    let (wide, compact) = (TextInputStyle::search(&theme, false), TextInputStyle::search(&theme, true));
    assert_eq!((wide.look.size, wide.look.line, wide.look.weight), (16.0, 22.0, 500.0));
    assert_eq!((compact.look.size, compact.look.weight), (15.0, 500.0));
    assert_eq!(wide.look.family, theme.fonts.body);
    assert_eq!(wide.caret, phlow_ui::glass::hsla(theme.tokens.focus_ring));
    assert_eq!(wide.text, phlow_ui::glass::hsla(theme.tokens.text_primary));
}
