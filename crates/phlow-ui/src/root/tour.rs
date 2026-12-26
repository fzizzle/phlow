//! `--pose tour:POSE`: shows POSE, and then goes with Tab through everything
//! that has the keyboard there, one stop after the other. It says of each what
//! it is and where, so that `qa/shoot.sh` takes its picture: each has to show
//! that it has the keyboard, and to come in its order.

use std::io::Write;
use std::time::{Duration, Instant};

use gpui::{Context, FocusHandle, Window};

use super::{PhlowRoot, Tip};
use crate::header::Rect;
use crate::layout::Frame;
use crate::search::field_rect;

/// How long a stop has to show itself, and then stands for its picture.
const DRAWN: Duration = Duration::from_millis(140);
const HELD: Duration = Duration::from_millis(340);
/// More stops than any view has.
const MOST: usize = 60;

/// The pose that a tour starts from.
pub(super) fn posed(pose: &str) -> Option<&str> {
    pose.strip_prefix("tour:")
}

impl PhlowRoot {
    pub(super) fn start_tour(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.touring = true;
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let mut first: Option<FocusHandle> = None;
            for n in 1..MOST {
                let Ok(on) = this.update_in(cx, |this, window, cx| {
                    this.tab(false, window, cx);
                    this.tell_of_focus(window);
                    cx.notify();
                    window.focused(cx)
                }) else {
                    return;
                };
                if n > 1 && on == first {
                    break;
                }
                first = first.or(on);
                cx.background_executor().timer(DRAWN).await;
                let said = this.update_in(cx, |this, window, _| {
                    let (w, h) = this.last_size;
                    let (name, r) = this.stop(&this.file_frame(this.frame_now(w, h)), window);
                    say(&format!("stop {n} {name} {:.1} {:.1} {:.1} {:.1}", r.x, r.y, r.w, r.h));
                });
                if said.is_err() {
                    return;
                }
                cx.background_executor().timer(HELD).await;
            }
            say("tour-done");
        })
        .detach();
    }

    /// The window is inactive, and so GPUI says nothing of what gets the keyboard
    /// in it: what its listeners would do.
    fn tell_of_focus(&mut self, window: &Window) {
        if let Some((tip, _)) = self.controls.iter().find(|(_, h)| h.is_focused(window)) {
            self.hints.focus(*tip, true, Instant::now());
            return;
        }
        self.hints.pointer_down();
        if self.inlay.focus.is_focused(window) {
            self.enter_inlay();
        } else if self.ruler.focus.is_focused(window) {
            self.enter_letters();
        } else if self.queue.focus.is_focused(window) {
            self.enter_queue();
        }
    }

    /// What has the keyboard, and where it is in the window.
    pub(super) fn stop(&self, f: &Frame, window: &Window) -> (String, Rect) {
        let name = |what: String| what.replace(' ', "");
        if let Some((tip, _)) = self.controls.iter().find(|(_, h)| h.is_focused(window)) {
            let hl = self.header_plan(f, self.shows_back());
            let at = self.tip_rect(*tip, f, &hl);
            return (name(format!("{tip:?}")), at.unwrap_or(Rect { x: 0.0, y: 0.0, w: 0.0, h: 0.0 }));
        }
        if let Some((what, at)) = self.settings.stop(window) {
            return (name(what), at);
        }
        let queued = self.queue.on.key.filter(|_| self.queue.focus.is_focused(window));
        let (what, at) = if self.rail_focus.is_focused(window) {
            let front = Rect { x: (f.w - f.cover) / 2.0, y: f.art_top, w: f.cover, h: f.cover };
            ("Covers", Some(front))
        } else if self.names.focus.is_focused(window) {
            ("Names", Some(self.name_rect(self.browse.artist_focus as usize, f)))
        } else if self.songs.focus.is_focused(window) {
            let row = self.browse.songs.table().and_then(|_| self.browse.songs.selected_row());
            ("Songs", row.map(|row| self.row_rect(row, f)))
        } else if self.inlay.focus.is_focused(window) {
            ("AlbumSongs", self.browse.song_focus.and_then(|i| self.song_rect(i, f)))
        } else if self.ruler.focus.is_focused(window) {
            ("Letters", self.ruler.walked.and_then(|b| self.tip_rect(Tip::Letter(b), f, &self.header_plan(f, false))))
        } else if let Some(key) = queued {
            ("Queue", self.queued_rect(key, f))
        } else if self.search.focus.is_focused(window) {
            ("SearchField", Some(self.search_left(f, field_rect(f, true))))
        } else {
            ("Nothing", None)
        };
        (what.into(), at.unwrap_or(Rect { x: 0.0, y: 0.0, w: 0.0, h: 0.0 }))
    }
}

fn say(what: &str) {
    println!("phlow: {what}");
    let _ = std::io::stdout().flush();
}
