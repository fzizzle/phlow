//! The header: its faces of glass, of which the one of search grows into the
//! field, and each control's icon, focus ring and input handling.

use std::time::Instant;

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, BorderStyle, Bounds, BoxShadow, Context, Hsla, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Pixels, Role, StatefulInteractiveElement, Styled, Toggled, Window, div, linear_color_stop,
    linear_gradient, px, quad,
};
use phlow_theme::{INK_PRESSED, Tokens};

use super::overlays::PanelSpot;
use super::{PhlowRoot, RoomField, Tip, hex, shadow, white};
use crate::flat;
use crate::glass::{
    GlassKind, HOVER_FILL, ICON_SIZE, PRESSED_FILL, Panel, RoomSample, field_scrim, glass_panel, header_scrim, hsla,
    icon_white, radius,
};
use crate::header::{Control, HeaderLayout, Rect};
use crate::icons::icon;
use crate::layout::Frame;
use crate::search::{field_parts, field_rect};

/// Ink of what is chosen, in flat.
pub(super) const CHOSEN: f32 = 0.16;
/// The line under the open view: its height, and how far it hangs under the button.
const UNDER: (f32, f32) = (3.0, 1.0);
/// Where the words of a view start and end.
const LABEL_INSET: f32 = 10.0;

/// The header's elements.
#[derive(Default)]
pub(super) struct Header {
    /// What the open search field lies over: it only fades.
    pub(super) covered: Vec<AnyElement>,
    pub(super) faces: Vec<AnyElement>,
}

/// The face of glass that `c` is on: the views, search, or the tools.
fn face_of(c: Control) -> usize {
    match c {
        Control::Back | Control::Albums | Control::Artists | Control::Songs => 0,
        Control::Search => 1,
        Control::Keyboard | Control::Settings => 2,
    }
}

/// The raised face of a pressed control: the draft's `box-shadow`, its blur radii
/// halved into sigmas.
pub(super) fn pressed_shadows() -> Vec<BoxShadow> {
    flat::lifted(vec![
        shadow(white(0x4D as f32 / 255.0), 1.0, 0.5, 0.0, true),
        shadow(white(0x12 as f32 / 255.0), -1.0, 0.5, 0.0, true),
        shadow(hex(0x040212, 0x26 as f32 / 255.0), 1.0, 2.0, 0.0, false),
    ])
}

/// Between a control and its ring, so that the ring shows on any colour.
fn separation() -> Hsla {
    flat::gap().unwrap_or(hex(0x060B12, 1.0))
}

/// The face of what is pressed, or chosen: raised in glass, and in flat only
/// darker or lighter by what the ink gives.
pub(super) fn chosen_face<T: Styled>(d: T) -> T {
    if flat::on() {
        return d.bg(white(CHOSEN));
    }
    let [top, foot] = [PRESSED_FILL.0, PRESSED_FILL.1].map(white);
    let face = linear_gradient(180.0, linear_color_stop(top, 0.0), linear_color_stop(foot, 1.0));
    d.bg(face).shadow(pressed_shadows())
}

/// The line under the view that is open, in flat.
fn under_line(from: f32, w: f32) -> gpui::Div {
    div().absolute().bottom(px(-UNDER.1)).left(px(from)).w(px(w)).h(px(UNDER.0)).bg(white(1.0))
}

/// The ring of a keyboard-focused control with corner radius `r`, as children
/// of its face: a 2 px dark separation, then the 2 px focus colour, both
/// outside the face. Drawn as borders, since GPUI paints outer shadows under a
/// translucent face.
pub(super) fn focus_rings(r: f32, ring: Hsla) -> [gpui::Div; 2] {
    rings_out_to(4.0, r, ring)
}

/// The same inside the face, for what has others right beside it.
pub(super) fn inner_rings(r: f32, ring: Hsla) -> [gpui::Div; 2] {
    rings_out_to(0.0, r, ring)
}

/// The ring with its outer edge `out` from the face.
fn rings_out_to(out: f32, r: f32, ring: Hsla) -> [gpui::Div; 2] {
    [(out - 2.0, separation()), (out, ring)].map(|(gap, color)| {
        div()
            .absolute()
            .left(px(-gap))
            .top(px(-gap))
            .right(px(-gap))
            .bottom(px(-gap))
            .rounded(px(flat::corner(r) + gap))
            .border_2()
            .border_color(color)
    })
}

/// [`inner_rings`] in what paints itself: the focus colour along the edge of `b`
/// with the separation in it, both as strong as `ring`.
pub(super) fn paint_inner_rings(window: &mut Window, b: Bounds<Pixels>, r: f32, ring: Hsla) {
    for (gap, color) in [(2.0, separation().opacity(ring.a)), (0.0, ring)] {
        let (at, r) = (b.inset(px(gap)), px((r - gap).max(0.0)));
        window.paint_quad(quad(at, r, gpui::transparent_black(), px(2.0), color, BorderStyle::Solid));
    }
}

impl PhlowRoot {
    /// The header as `hl` lays it out, which follows the search field: from it
    /// go the controls that are under the open field.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn header_elements(
        &mut self,
        f: &Frame,
        hl: &mut HeaderLayout,
        scale: f32,
        room: &RoomSample,
        held: &[RoomField],
        tokens: &Tokens,
        now: Instant,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Header {
        if self.one_key() {
            return self.centred_header(f, hl, room, held, tokens, now, window, cx);
        }
        let r = radius(&self.theme, GlassKind::Header, f.class);
        let labelled = self.header_labelled(f);
        let grown = self.search.sample(now);
        let (closed, open) = (field_rect(f, false), field_rect(f, true));
        // Kept while listening, so that the header is whole when it comes back,
        // and the field in its two sizes: it bakes nothing while it grows.
        let [left, small, large, tools] = [hl.left, closed, open, hl.tools]
            .map(|rect| self.overlay(&PanelSpot { kind: GlassKind::Header, rect, radius: r }, scale, now, cx));
        let mut out = Header::default();
        if self.listening() {
            return out;
        }
        hl.search = self.search.rect(f, now);
        if let Some((_, rect)) = hl.controls.iter_mut().find(|(c, _)| *c == Control::Search) {
            *rect = field_parts(f, hl.search).glyph;
        }
        let controls = hl.controls.clone();
        hl.controls.retain(|(c, _)| !self.covered_by_search(*c, f));

        let spots = [(hl.left, left), (hl.search, if grown.width_t > 0.0 { large } else { small }), (hl.tools, tools)];
        for (i, (rect, overlay)) in spots.into_iter().enumerate() {
            let under = i == 0 && self.compact(f);
            let shown = if under { grown.group_opacity } else { 1.0 };
            if shown <= 0.0 {
                continue;
            }
            let mine: Vec<(Control, Rect)> = controls.iter().filter(|(c, _)| face_of(*c) == i).copied().collect();
            let at_rest = |c: Control, r: Rect| if c == Control::Search { field_parts(f, closed).glyph } else { r };
            let buttons: Vec<(Rect, bool)> = mine.iter().map(|(c, r)| (at_rest(*c, *r), self.pressed(*c))).collect();
            let band = (rect.y / f.h.max(1.0), (rect.y + rect.h) / f.h.max(1.0));
            let behind = self.behind(room, held, band, tokens);
            let mut scrim = header_scrim(&self.theme, if i == 1 { closed } else { rect }, &buttons, &behind, band);
            if i == 1 && grown.width_t > 0.0 {
                scrim += (field_scrim(&self.theme, f, open, &behind, band) - scrim) * grown.width_t;
            }
            if i == 0 && labelled {
                // There are words on it, which need more than an icon.
                scrim = scrim.max(field_scrim(&self.theme, f, rect, &behind, band));
            }
            let mut face = vec![
                glass_panel(&Panel { kind: GlassKind::Header, radius: r, overlay, scrim }, room, &self.theme)
                    .id("header-glass")
                    .absolute()
                    .left(px(rect.x))
                    .top(px(rect.y))
                    .w(px(rect.w))
                    .h(px(rect.h))
                    .into_any_element(),
            ];
            let covered = mine.iter().all(|(c, _)| self.covered_by_search(*c, f));
            if i == 0 || !covered {
                let buttons = mine.iter().map(|(c, r)| (*c, *r));
                face.extend(buttons.map(|(c, rect)| self.header_button(c, rect, (r - 3.0).max(0.0), tokens, now, window, cx)));
            }
            if shown < 1.0 {
                face = vec![div().absolute().size_full().opacity(shown).children(face).into_any_element()];
            }
            if i == 0 && covered { &mut out.covered } else { &mut out.faces }.extend(face);
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn header_button(
        &self,
        c: Control,
        rect: Rect,
        button_r: f32,
        tokens: &Tokens,
        now: Instant,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tip = Tip::Header(c);
        let handle = self.header_stop(c, self.handle(tip));
        let pressed = self.pressed(c);
        let over = self.hovered == Some(tip);
        let focused = handle.is_focused(window) && self.by_keyboard(window);
        let ink = match c {
            Control::Search if !over => self.search.sign(now),
            _ => icon_white(true, pressed, over),
        };
        let mut b = div()
            .id(c.id())
            .absolute()
            .left(px(rect.x))
            .top(px(rect.y))
            .w(px(rect.w))
            .h(px(rect.h))
            .rounded(px(button_r))
            .flex()
            .items_center()
            .justify_center()
            .track_focus(&handle)
            .role(Role::Button)
            .accessibility_id(c.id())
            .aria_label(self.header_tip(c).unwrap_or_else(|| c.tip().into()))
            .aria_keyshortcuts(c.aria_keys())
            .on_hover(cx.listener(move |this, over: &bool, _, cx| this.hover_tip(tip, *over, cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.hints.pointer_down();
                    this.keep_keyboard(window, cx);
                }),
            )
            .map(|b| if self.one_key() {
                b.child(self.key_label(c, rect, over || focused))
            } else { match self.header_words(c, rect, ink, tokens) {
                Some(words) => b.child(words),
                None => b.child(icon(c.glyph(), ICON_SIZE, white(ink))),
            }});
        b = b.on_click(cx.listener(move |this, _, window, cx| this.activate(c, window, cx)));
        if self.one_key() {
            if pressed {
                b = b.aria_toggled(Toggled::True);
            }
            if c == Control::Settings && pressed
                || c == Control::Keyboard && (self.browse.help_open || self.help.board.is_open())
            {
                b = b.bg(white(0.14));
            }
            b = b.hover(|s| s.bg(white(0.075))).active(|s| s.bg(white(0.18)));
            if focused {
                b = b.children(focus_rings(button_r, hsla(tokens.focus_ring)));
            }
            return b.into_any_element();
        }
        if self.is_flat() {
            b = b.active(|s| s.bg(white(INK_PRESSED)));
        }
        if !pressed {
            b = b.hover(|s| s.bg(white(HOVER_FILL)));
        } else {
            b = b.aria_toggled(Toggled::True);
            b = if self.is_flat() {
                // One that says where one is has a line under it, as wide as what it says.
                let worded = self.header_labelled(&self.frame_now(self.last_size.0, self.last_size.1)) && face_of(c) == 0;
                let inset = if worded { LABEL_INSET } else { (rect.w - ICON_SIZE) / 2.0 };
                b.hover(|s| s.bg(white(HOVER_FILL))).child(under_line(inset, rect.w - 2.0 * inset))
            } else {
                // A pressed face keeps its gradient under the pointer.
                chosen_face(b)
            };
        }
        // The ring follows `:focus-visible`: keyboard focus only.
        if focused {
            b = b.children(focus_rings(button_r, hsla(tokens.focus_ring)));
        }
        b.into_any_element()
    }
}
