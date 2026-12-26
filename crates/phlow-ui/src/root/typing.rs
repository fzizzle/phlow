//! `--pose type-search`: how long it takes from a key in the search field until
//! what it finds is painted, and how many frames that is.
//!
//! The keys go through the window as the keyboard's own events: the first
//! letters of records from all over the library, about six a second, so that each
//! starts from a window at rest. Each record begins with an empty field, and its
//! first letter finds the most.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{AnyElement, Context, InputEvent, IntoElement, KeyDownEvent, Keystroke, Styled, Window, canvas};

use super::PhlowRoot;

/// Records whose titles are typed, and letters of each.
const TITLES: usize = 12;
const LETTERS: usize = 5;
/// Time between two keys. A little is added, another for each, so that they do
/// not all fall on the same place between two frames.
const PAUSE: Duration = Duration::from_millis(150);
const JITTER_US: u64 = 1_370;

/// One answer: milliseconds from the key to the end of the paint that shows it,
/// frames drawn until then, and milliseconds of app work in the last of them.
type Took = (f32, u32, f32);

#[derive(Default)]
pub(super) struct Typing {
    keys: VecDeque<Keystroke>,
    /// The key that waits for its answer, and the frames drawn since.
    typed: Option<(Instant, u32)>,
    took: Rc<RefCell<Vec<Took>>>,
    asked: usize,
    began: bool,
    done: bool,
}

impl PhlowRoot {
    /// Called by a frame that is otherwise ready for its picture. Returns
    /// whether every key has been answered.
    pub(super) fn typing_ready(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.typing.began {
            self.typing.began = true;
            let order = self.browse.order(&self.snap);
            let step = (order.len() / TITLES).max(1);
            for slot in (0..order.len()).step_by(step).take(TITLES) {
                let Some(album) = order.album(slot) else { continue };
                let title = self.snap.albums[album as usize].title.to_lowercase();
                let letters = title.chars().filter(|c| c.is_alphanumeric() || *c == ' ').take(LETTERS);
                self.typing.keys.extend(letters.map(|c| {
                    let key = if c == ' ' { "space".to_owned() } else { c.to_string() };
                    Keystroke { key, key_char: Some(c.to_string()), ..Default::default() }
                }));
                self.typing.keys.push_back(Keystroke { key: "escape".into(), ..Default::default() });
            }
            self.type_next(window, cx);
        }
        self.typing.done
    }

    fn type_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pause = PAUSE + Duration::from_micros(self.typing.keys.len() as u64 * JITTER_US % 9_000);
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(pause).await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(keystroke) = this.typing.keys.pop_front() else {
                    this.typing_report();
                    cx.notify();
                    return;
                };
                let empties = keystroke.key == "escape";
                if !empties {
                    this.typing.asked += 1;
                    this.typing.typed = Some((Instant::now(), 0));
                }
                let event = KeyDownEvent { keystroke, is_held: false, prefer_character_input: false };
                // Events go through the window, not from inside this view's update.
                window.defer(cx, move |window, cx| {
                    window.dispatch_event(event.to_platform_input(), cx);
                });
                if empties {
                    this.type_next(window, cx);
                }
            });
        })
        .detach();
    }

    /// Notes a frame that began at `since`, and painted last when the answer
    /// was on it.
    pub(super) fn typing_mark(&mut self, since: Instant, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (at, frames) = self.typing.typed.as_mut()?;
        *frames += 1;
        if !self.search.session.has_results() {
            return None;
        }
        let (at, frames, took) = (*at, *frames, self.typing.took.clone());
        self.typing.typed = None;
        self.type_next(window, cx);
        let ms = |t: Instant| t.elapsed().as_secs_f32() * 1000.0;
        Some(
            canvas(|_, _, _| {}, move |_, _, _, _| took.borrow_mut().push((ms(at), frames, ms(since))))
                .absolute()
                .size_0()
                .into_any_element(),
        )
    }

    fn typing_report(&mut self) {
        self.typing.done = true;
        let took = self.typing.took.take();
        let (w, h) = self.last_size;
        let n = self.snap.tracks.len();
        println!("type-search: {w}x{h} logical, {n} songs, {} of {} keys answered", took.len(), self.typing.asked);
        println!("type-search: {}", super::probe::summary("key to paint", took.iter().map(|t| t.0).collect()));
        println!("type-search: {}", super::probe::summary("app work of that frame", took.iter().map(|t| t.2).collect()));
        let most = took.iter().map(|t| t.1).max().unwrap_or(0);
        let count = |frames: u32| took.iter().filter(|t| t.1 == frames).count();
        let spread: Vec<String> = (1..=most).map(|n| format!("{n}: {}", count(n))).collect();
        println!("type-search: frames until the answer shows: {}", spread.join(", "));
    }
}
