//! The place in the library that the next run opens at. It is handed over once
//! it has stood for a moment, and when the app closes: a session that ends with
//! the desktop never gets that far.

use std::time::Duration;

use crossbeam_channel::Sender;
use gpui::{Context, Task};

use super::PhlowRoot;
use crate::state::SavedBrowse;

const SAVE_AFTER: Duration = Duration::from_secs(1);

pub(super) struct Place {
    /// What the next run would find.
    saved: Option<SavedBrowse>,
    saver: Sender<SavedBrowse>,
    /// Where browsing was in the last frame.
    seen: Option<SavedBrowse>,
    timer: Option<Task<()>>,
}

impl Place {
    pub(super) fn new(saved: Option<SavedBrowse>, saver: Sender<SavedBrowse>) -> Self {
        Self { saved, saver, seen: saved, timer: None }
    }
}

impl PhlowRoot {
    /// Where browsing is, or was before the search that is open. A library
    /// without any music says nothing: the drive may be out.
    fn place(&self) -> Option<SavedBrowse> {
        if self.snap.albums.is_empty() {
            return None;
        }
        Some(self.search.session.origin().map_or_else(|| self.browse.to_save(), |place| place.to_save()))
    }

    /// Looks once a frame whether browsing is somewhere else.
    pub(super) fn watch_place(&mut self, cx: &mut Context<Self>) {
        let Some(now) = self.place().filter(|p| self.place.seen != Some(*p)) else { return };
        self.place.seen = Some(now);
        self.place.timer = (self.place.saved != Some(now)).then(|| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SAVE_AFTER).await;
                let _ = this.update(cx, |this, _| this.save_place());
            })
        });
    }

    /// Hands the place over to be remembered, unless it already is.
    pub(super) fn save_place(&mut self) {
        self.place.timer = None;
        let Some(now) = self.place().filter(|p| self.place.saved != Some(*p)) else { return };
        self.place.saved = Some(now);
        let _ = self.place.saver.send(now);
    }
}
