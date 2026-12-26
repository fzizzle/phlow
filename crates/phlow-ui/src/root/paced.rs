//! What the window is made of. A picture of a listening scene reads its own clock, so for a new
//! one the window only has to be drawn again: what the app painted last is replayed, and only
//! `Tick` is rendered. Anything else that changes tells the app as before.

use gpui::{AppContext, Context, Empty, Entity, IntoElement, ParentElement, Render, StyleRefinement, Styled, Window, div};

use crate::root::PhlowRoot;

/// Told of a new picture in place of the app.
pub(in crate::root) struct Tick;

impl Render for Tick {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

pub(crate) struct Paced {
    pub(in crate::root) root: Entity<PhlowRoot>,
    tick: Entity<Tick>,
}

impl Paced {
    pub(crate) fn new(root: Entity<PhlowRoot>, cx: &mut Context<Self>) -> Self {
        let tick = cx.new(|_| Tick);
        root.update(cx, |root, _| root.tick = Some(tick.downgrade()));
        Self { root, tick }
    }
}

impl Render for Paced {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let app = self.root.clone().cached(StyleRefinement::default().size_full());
        div().size_full().child(app).child(self.tick.clone())
    }
}
