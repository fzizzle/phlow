//! One Key. The soft shape in the header follows the current view. The solid one
//! in the player follows the hand. Only the paint moves, never the buttons.

use std::time::Instant;

use gpui::{
    AnyElement, Bounds, Context, FontWeight, Hsla, IntoElement, ParentElement, PathBuilder, Styled, Window, canvas, div, fill,
    linear_color_stop, linear_gradient, point, px, size,
};
use phlow_theme::Tokens;

use super::header_button::Header;
use super::{Experiment, PhlowRoot, RoomField, white};
use crate::flat;
use crate::glass::{RoomSample, SCRIM, hsla, words_shade};
use crate::header::{Control, HeaderLayout, Rect};
use crate::icons::paint_glyph;
use crate::layout::{DRAG_HEIGHT, Frame, SizeClass};
use crate::search::field_rect;

pub(super) const RADIUS: f32 = 16.0;
const VIEWS: [Control; 3] = [Control::Albums, Control::Artists, Control::Songs];

#[derive(Default)]
pub(super) struct OneKey {
    view: Slide,
    pub(super) transport: Slide,
    pub(super) crossing: Option<(Rect, super::player::Part)>,
    pub(super) pause: f32,
    pub(super) last_frame: Option<Instant>,
}

/// The leading edge leaves first. When interrupted, the next movement starts
/// from the visible shape, even if a pointer crosses several buttons in one go.
#[derive(Default)]
pub(super) struct Slide {
    from: Rect,
    pub(super) face: Rect,
    to: Rect,
    since: Option<Instant>,
}

impl Slide {
    pub(super) fn go(&mut self, to: Rect, now: Instant, still: bool) -> bool {
        if still || self.face.h == 0.0 || self.to.y != to.y || self.to.h != to.h {
            self.face = to;
            self.to = to;
            self.since = None;
            return false;
        }
        if self.to != to {
            self.from = self.face;
            self.to = to;
            self.since = Some(now);
        }
        let Some(since) = self.since else { return false };
        let t = (now.saturating_duration_since(since).as_secs_f32() / 0.275).min(1.0);
        if t >= 1.0 {
            self.face = to;
            self.since = None;
            return false;
        }
        let travel = to.x - self.from.x;
        let ease = |n: f32| 1.0 - (1.0 - t).powf(n);
        let x = self.from.x + travel * ease(3.4);
        let w = self.from.w + (to.w - self.from.w) * ease(3.4);
        let stretch = travel.abs().min(102.0) * (ease(4.5) - ease(2.8));
        self.face = Rect { x: if travel < 0.0 { x - stretch } else { x }, w: w + stretch, ..to };
        true
    }
}

pub(super) fn order(c: Control) -> isize {
    match c {
        Control::Back => 1,
        Control::Search => 2,
        Control::Albums => 3,
        Control::Artists => 4,
        Control::Songs => 5,
        Control::Keyboard => 6,
        Control::Settings => 7,
    }
}

/// Search grows from the left. Keep the existing field and results the same
/// width, even when they take the place of the three views.
pub(super) fn centred(f: &Frame, back: bool) -> HeaderLayout {
    let wide = f.class == SizeClass::Wide;
    let (inset, gap) = if wide { (18.0, 4.0) } else { (6.0, 0.0) };
    let side = if f.w >= 350.0 { 44.0 } else { 40.0 };
    let y = DRAG_HEIGHT.max(if wide { 13.0 } else { 8.0 });
    let button = |x, w| Rect { x, y, w, h: side };
    let search = button(inset + if back { side + gap } else { 0.0 }, if wide { 106.0 } else { side });
    let tools = button(f.w - inset - 2.0 * side - gap, 2.0 * side + gap);
    let room = f.w - 2.0 * (search.x + search.w).max(f.w - tools.x) - 8.0;
    let between = if f.w >= 720.0 { 8.0 } else { 0.0 };
    let w = ((room - 2.0 * between) / 3.0).floor().min(120.0);
    let w = if w >= 104.0 { w } else { w.clamp(side, 56.0) };
    let left = button((f.w - 3.0 * w) / 2.0 - between, 3.0 * w + 2.0 * between);
    let mut controls = Vec::with_capacity(7);
    if back {
        controls.push((Control::Back, button(inset, side)));
    }
    controls.push((Control::Search, search));
    for (i, c) in VIEWS.into_iter().enumerate() {
        controls.push((c, button(left.x + i as f32 * (w + between), w)));
    }
    controls.push((Control::Keyboard, button(tools.x, side)));
    controls.push((Control::Settings, button(tools.x + side + gap, side)));
    HeaderLayout { left, search, tools, controls }
}

pub(super) fn placed(at: Rect) -> gpui::Div {
    div().absolute().left(px(at.x)).top(px(at.y)).w(px(at.w)).h(px(at.h))
}

/// When the view is selected, fill only the record, the near person, or the
/// two note heads. The outlines and the neighbouring shapes stay put.
fn mark(c: Control, side: f32, ink: Hsla, selected: bool) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            paint_glyph(window, c.glyph(), b.origin, side, ink);
            if !selected {
                return;
            }
            let unit = |v| px(v * side / 24.0);
            let at = |x, y| point(b.left() + unit(x), b.top() + unit(y));
            let circle = |window: &mut Window, x: f32, y: f32, r: f32| {
                let bounds = Bounds { origin: at(x - r, y - r), size: size(unit(2.0 * r), unit(2.0 * r)) };
                window.paint_quad(fill(bounds, ink).corner_radii(unit(r)));
            };
            let mut path = PathBuilder::fill();
            match c {
                Control::Albums => {
                    let square = Bounds { origin: at(7.0, 4.0), size: size(unit(10.0), unit(16.0)) };
                    return window.paint_quad(fill(square, ink).corner_radii(unit(1.6)));
                }
                Control::Artists => {
                    circle(window, 9.0, 8.0, 3.6);
                    path.move_to(at(2.0, 19.0));
                    path.cubic_bezier_to(at(16.0, 19.0), at(2.0, 12.6), at(16.0, 12.6));
                    path.line_to(at(15.0, 20.0));
                    path.line_to(at(3.0, 20.0));
                }
                Control::Songs => {
                    circle(window, 8.0, 17.5, 2.6);
                    return circle(window, 16.4, 15.0, 2.6);
                }
                Control::Settings => return circle(window, 12.0, 12.0, 2.7),
                _ => return,
            }
            path.close();
            if let Ok(path) = path.build() {
                window.paint_path(path, ink);
            }
        },
    )
    .size(px(side))
    .flex_none()
}

impl PhlowRoot {
    pub(super) fn one_key(&self) -> bool {
        self.experiment(Experiment::Controls)
    }

    pub(super) fn controls_changed(&mut self) {
        self.keys = OneKey::default();
        for &c in Control::ALL {
            self.handle(super::Tip::Header(c)).tab_index(c.tab_index());
        }
    }

    /// Keep a little space around the active field and restore the whole row on close.
    pub(super) fn search_left(&self, f: &Frame, r: Rect) -> Rect {
        if self.one_key() {
            let (x, dy): (f32, f32) = match f.class {
                SizeClass::Wide => (18.0, 9.0),
                SizeClass::Compact => (6.0, 5.0),
            };
            let shift = dy.min((f.header_top() - DRAG_HEIGHT).max(0.0));
            Rect { x, y: r.y - shift, ..r }
        } else {
            r
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn centred_header(
        &mut self,
        f: &Frame,
        hl: &mut HeaderLayout,
        room: &RoomSample,
        held: &[RoomField],
        tokens: &Tokens,
        now: Instant,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Header {
        let mut out = Header::default();
        if self.listening() {
            return out;
        }
        let band = (hl.left.y / f.h, (hl.left.y + hl.left.h) / f.h);
        if !self.is_flat() {
            let shade = words_shade(&self.behind(room, held, band, tokens), band, tokens.text_secondary, 4.5);
            if shade > 0.0 {
                let ground = hsla(SCRIM).opacity(shade);
                let top = hl.left.y + hl.left.h;
                let fade = linear_gradient(180.0, linear_color_stop(ground, 0.0), linear_color_stop(ground.opacity(0.0), 1.0));
                out.faces.push(div().absolute().w_full().h(px(top)).bg(ground).into_any_element());
                out.faces.push(div().absolute().top(px(top)).w_full().h(px(24.0)).bg(fade).into_any_element());
            }
        }
        let grown = self.search.sample(now);
        let open = self.search_left(f, field_rect(f, true));
        let covers = |c| match c {
            Control::Search | Control::Back => true,
            Control::Albums | Control::Artists | Control::Songs => hl.left.x < open.x + open.w + 8.0,
            _ => false,
        };
        let chosen = hl.controls.iter().find(|(c, _)| VIEWS.contains(c) && self.pressed(*c));
        let mut views = Vec::new();
        if let Some((_, to)) = chosen {
            let still = self.still();
            if self.keys.view.go(*to, now, still) {
                window.request_animation_frame();
            }
            views.push(placed(self.keys.view.face).rounded(px(flat::corner(RADIUS))).bg(white(0.14)).into_any_element());
        }
        if self.searching() {
            hl.controls.retain(|(c, _)| !covers(*c));
        }
        for &(c, at) in &hl.controls {
            let button = self.header_button(c, at, flat::corner(RADIUS), tokens, now, window, cx);
            if VIEWS.contains(&c) {
                views.push(button);
            } else if !covers(c) || !self.search.grown(now) {
                out.faces.push(button);
            } else {
                out.faces.push(div().absolute().size_full().opacity(grown.group_opacity).child(button).into_any_element());
            }
        }
        if covers(Control::Albums) && self.search.grown(now) {
            if !self.searching() {
                out.faces.push(div().absolute().size_full().opacity(grown.group_opacity).children(views).into_any_element());
            }
        } else {
            out.faces.extend(views);
        }
        if self.search.grown(now) {
            hl.search = self.search_left(f, self.search.rect(f, now));
            let field = placed(hl.search).rounded(px(flat::corner(RADIUS))).bg(white(0.12 * grown.width_t));
            out.faces.push(field.into_any_element());
        }
        out
    }

    pub(super) fn key_label(&self, c: Control, at: Rect, hot: bool) -> AnyElement {
        let labelled = at.w >= 100.0;
        let ink = white(if hot || self.pressed(c) { 1.0 } else { 0.82 });
        let glyph = mark(c, if labelled { 20.0 } else { 22.0 }, ink, self.pressed(c));
        let mut content = div().flex().items_center().gap(px(8.0)).child(glyph);
        if labelled {
            content =
                content.font_weight(FontWeight(500.0)).text_size(px(15.0)).line_height(px(20.0)).text_color(ink).child(c.tip());
        }
        content.into_any_element()
    }
}
