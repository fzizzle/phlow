//! How the queue is drawn: its rows, and the sheet of glass they are on over the
//! deck.

use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use gpui::{
    AnyElement, App, BorderStyle, Bounds, ClickEvent, ContentMask, Context, Corners, CursorStyle, Div, ElementId, Hsla,
    InteractiveElement, IntoElement, MouseButton, MouseDownEvent, ParentElement, Pixels, RenderImage, Role, ScrollEvent, SharedString,
    Stateful, StatefulInteractiveElement, Styled, Window, div, fill, point, prelude::FluentBuilder, px, quad, size,
};
use phlow_audio::{QueueItem, QueueKey};
use phlow_library::CoverKey;
use phlow_theme::Tokens;

use super::Place;
use crate::glass::{
    GlassKind, HOVER_FILL, Panel, QUEUE_CURRENT_FILL, QUEUE_HOVER_FILL, QUEUE_REST, RoomSample, glass_panel, hsla,
    paint_bitmap, radius, sheet_scrim,
};
use crate::flat::{self, rim};
use crate::header::Rect;
use crate::icons::{Glyph, icon};
use crate::inlay::{FADE, TOP_FADE, fade_bands};
use crate::layout::Frame;
use crate::listening::{
    QUEUE_ROW_HEIGHT, current, popover_close, popover_middle, remove_tooltip, upcoming, visible_upcoming_range,
};
use crate::root::header_button::{focus_rings, paint_inner_rings};
use crate::root::inlay::layer_with_app;
use crate::root::overlays::PanelSpot;
use crate::root::stack::paint_flat;
use crate::root::experiments::CLOSE_EXPERIMENTS;
use crate::root::hints::{CLOSE_HELP, CLOSE_QUEUE};
use crate::root::{PhlowRoot, RoomField, Tip, white};
use crate::text::{BODY_TRACKING, Line, Look, fit_figures, fit_line};

/// The cover in a row: how far in it stands, its side and its corners.
const THUMB: (f32, f32, f32) = (18.0, 36.0, 4.0);
/// Space left of a title, and right of it: in the row of the playing song, and
/// in one with a button at its end.
const TITLE_INSET: f32 = 66.0;
const TITLE_END: (f32, f32) = (12.0, 54.0);
/// The mark of the playing song: its left edge, width and height.
const MARK: (f32, f32, f32) = (6.0, 2.0, 18.0);
/// The button at the end of a row: its side, the space after it, its icon.
pub(super) const REMOVE: (f32, f32, f32) = (44.0, 4.0, 16.0);
/// The light edge of a cover, and the line under the playing song.
const COVER_EDGE: f32 = 0x21 as f32 / 255.0;
const SEPARATOR: f32 = 0x1A as f32 / 255.0;
/// Weight of the playing song's title.
const PLAYING_WEIGHT: f32 = 600.0;
/// The time under a title: its weight, size and line.
const CLOCK: (f32, f32, f32) = (450.0, 12.0, 16.0);
/// The signs at the head of the queue and at its end.
pub(super) const HEAD_ICON: f32 = 20.0;
/// Corner radius of the buttons on the sheet and in a row.
const BUTTON_RADIUS: f32 = 9.0;
/// White fill of a button while it is pressed.
const PRESSED: f32 = 0.14;
/// Rows kept set beyond those on screen.
const KEPT: usize = 200;

/// What a row says, set for the room it has.
pub(super) struct Entry {
    title: SharedString,
    pub(super) line: Line,
    cover: Option<CoverKey>,
    /// Stands in for the cover while it loads.
    tone: [u8; 3],
}

/// What the rows of one frame have in common.
#[derive(Clone, Copy)]
struct Rows<'a> {
    /// Where they stand in the window. They are drawn from its top.
    list: Rect,
    /// Top and bottom of what shows of them, and how far each end fades.
    view: (f32, f32),
    fades: (f32, f32),
    /// The one over the others, with the song that plays.
    playing: bool,
    /// The entries that the keyboard and the pointer are on.
    walked: Option<QueueKey>,
    pointed: Option<QueueKey>,
    /// With the tools: the one that was selected, however it was.
    chosen: Option<QueueKey>,
    /// How many there are, the playing one with them.
    count: usize,
    scale: f32,
    tokens: &'a Tokens,
}

/// One row as it is painted.
struct Face {
    entry: Rc<Entry>,
    thumb: Option<Arc<RenderImage>>,
    /// No cover, ever.
    disc: bool,
    /// When it starts, under its title, and in what colour.
    clock: Option<(Line, Hsla)>,
    color: Hsla,
    fill: f32,
    current: bool,
    ring: Option<Hsla>,
    radius: f32,
}

impl Face {
    fn paint(&self, b: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let scale = window.scale_factor();
        // Everything on whole device pixels, so that all rows are alike.
        let dev = |v: f32| (v * scale).round() / scale;
        let (left, middle) = (f32::from(b.left()), f32::from(b.center().y));
        let bar = |x: f32, w: f32, h: f32| {
            let h = dev(h);
            Bounds { origin: point(px(dev(left + x)), px(dev(middle - h / 2.0))), size: size(px(dev(w)), px(h)) }
        };
        if self.fill > 0.0 {
            window.paint_quad(fill(b, white(self.fill)).corner_radii(px(self.radius)));
        }
        if self.current {
            window.paint_quad(fill(bar(MARK.0, MARK.1, MARK.2), white(1.0)).corner_radii(px(1.0)));
        }
        let none = gpui::transparent_black();
        if let Some(ring) = self.ring {
            paint_inner_rings(window, b, self.radius, ring);
        }
        let at = bar(THUMB.0, THUMB.1, THUMB.1);
        match &self.thumb {
            // Made for exactly these pixels.
            Some(image) => paint_bitmap(window, at, at, Corners::all(px(flat::corner(THUMB.2))), image),
            None => paint_flat(window, at, THUMB.2, 0.5, self.entry.tone, self.disc.then_some([0xC6, 0xCF, 0xD1])),
        }
        window.paint_quad(quad(at, px(THUMB.2), none, px(1.0), rim(COVER_EDGE), BorderStyle::Solid));
        let line = &self.entry.line;
        let clock = self.clock.as_ref().map_or(0.0, |(line, _)| line.height());
        let top = middle - (line.height() + clock) / 2.0;
        let origin = window.pixel_snap_point(point(px(left + TITLE_INSET), px(top)));
        line.paint(origin, self.color, window, cx);
        if let Some((clock, color)) = &self.clock {
            let under = window.pixel_snap_point(point(px(left + TITLE_INSET), px(top + line.height())));
            clock.paint(under, *color, window, cx);
        }
    }
}

/// The face of a row that `paint` paints, in the parts that the fades at the
/// ends of `view` leave of it, as elements: a cover cannot be painted at an
/// alpha of its own.
pub(in crate::root) fn faded(
    paint: impl Fn(Bounds<Pixels>, &mut Window, &mut App) + 'static,
    row: (f32, f32),
    view: (f32, f32),
    fades: (f32, f32),
    scale: f32,
) -> Vec<AnyElement> {
    let paint = Rc::new(paint);
    let part = |band: crate::inlay::Band| {
        let paint = paint.clone();
        let (top, bottom) = band.mask(scale);
        div().absolute().size_full().opacity(band.alpha).child(layer_with_app(move |b, window, cx| {
            let bounds = Bounds { origin: point(b.left(), px(top)), size: size(b.size.width, px(bottom - top)) };
            window.with_content_mask(Some(ContentMask { bounds }), |window| paint(b, window, cx));
        }))
    };
    fade_bands(row, view, fades, scale).into_iter().map(|band| part(band).into_any_element()).collect()
}

impl PhlowRoot {
    /// The rows of the queue: the playing song, and what comes after it.
    pub(in crate::root) fn queue_rows(
        &mut self,
        f: &Frame,
        scale: f32,
        tokens: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let q = self.queue_body(f)?;
        let (items, cursor) = self.player.queue();
        let future = upcoming(&items, cursor);
        let n = future.len();
        // Whole device pixels, so every row keeps its place against the others.
        let dev = |v: f32| (v * scale).round() / scale;
        let body = Rect { x: dev(q.body.x), y: dev(q.body.y), w: dev(q.body.w), h: dev(q.body.h) };
        let list = Rect { x: body.x, y: dev(q.list.y), w: body.w, h: dev(q.list.h) };
        let set = Some((self.snap.generation, self.theme_rev, scale, body.w, self.queue_tools()));
        if self.queue.set != set {
            self.queue.set = set;
            self.queue.rows.clear();
            self.queue.clocks.clear();
        }

        let scroll = &self.queue.scroll;
        let pos = (scroll.exact() * f64::from(scale)).round() / f64::from(scale);
        let fades = (dev(scroll.pos().min(TOP_FADE)), dev(scroll.below().min(FADE)));
        let seen = visible_upcoming_range(n, pos as f32, list.h, 1);
        if self.queue.rows.len() > KEPT + seen.len() {
            let keys: Vec<QueueKey> = future[seen.clone()].iter().map(|i| i.key).collect();
            self.queue.rows.retain(|(key, _), _| keys.contains(key));
            self.queue.clocks.retain(|key, _| keys.contains(key));
        }

        let keyboard = self.queue.focus.is_focused(window) && (self.by_keyboard(window) || self.queue.called);
        let walked = self.queue.on.key.filter(|_| keyboard);
        // The keys are another way to point: with them no second row lights up.
        let dragged = self.queue.tools.dragged();
        let reached = !self.browse.help_open && !self.player.held() && dragged.is_none();
        let pointing = reached && window.is_window_hovered() && !window.last_input_was_keyboard();
        let pointed = self.queued_at_pointer(window).filter(|_| pointing);
        let chosen = self.queue.on.key.filter(|_| self.queue_tools() && self.queue.focus.is_focused(window));
        let above = usize::from(current(&items, cursor).is_some());
        let view = (list.y, list.y + list.h);
        let common = Rows { list, view, fades, playing: false, walked, pointed, chosen, count: n + above, scale, tokens };

        let playing = current(&items, cursor).map(|item| {
            let y = dev(q.current_row.map_or(body.y, |r| r.y));
            let (list, view) = (Rect { y, ..list }, (y, y + QUEUE_ROW_HEIGHT));
            self.queue_row(item, 0, 0.0, &Rows { list, view, fades: (0.0, 0.0), playing: true, ..common }, window, cx)
        });
        let mut rows: Vec<AnyElement> = Vec::with_capacity(seen.len());
        for i in seen {
            let top = (i as f64 * f64::from(QUEUE_ROW_HEIGHT) - pos) as f32;
            rows.push(self.queue_row(&future[i], i + above, top, &common, window, cx));
        }
        let mark = self.drop_mark(f, list, tokens, cx);
        let head = if self.queue_tools() { self.queue_head(f, tokens, window, cx) } else { Vec::new() };
        let line = q.separator.map(|r| {
            let (x, y) = (dev(r.x) - body.x, dev(r.y) - body.y);
            div().absolute().left(px(x)).top(px(y)).w(px(dev(r.w))).h(px(1.0)).bg(white(SEPARATOR))
        });
        let end = self.queue_end_rect(f).filter(|_| n == 0).map(|r| {
            div()
                .id("queue-end")
                .absolute()
                .left(px(dev(r.x) - list.x))
                .top(px(dev(r.y) - list.y))
                .role(Role::Label)
                .aria_label("End of queue")
                .on_hover(cx.listener(|this, over: &bool, _, cx| this.hover_tip(Tip::QueueEnd, *over, cx)))
                .child(icon(Glyph::End, r.w, hsla(tokens.text_secondary)))
        });

        let shortcuts = if self.queue_tools() {
            "ArrowUp ArrowDown PageUp PageDown Home End Enter Delete N Shift+ArrowUp Shift+ArrowDown Control+Z"
        } else {
            "ArrowUp ArrowDown PageUp PageDown Home End Enter Delete"
        };
        let list = div()
                .id("queue")
                .absolute()
                .left(px(body.x))
                .top(px(body.y))
                .w(px(body.w))
                .h(px(body.h))
                .track_focus(&self.queue.focus)
                .role(Role::ListBox)
                .accessibility_id("queue")
                .aria_label("Queue")
                .aria_keyshortcuts(shortcuts)
                .on_scroll(cx.listener(|this, e: &ScrollEvent, _, cx| this.queue_scroll(e, cx)))
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.queue_pressed(window, cx)))
                .children(playing)
                .children(line)
                .child(
                    div()
                        .absolute()
                        .left(px(0.0))
                        .top(px(list.y - body.y))
                        .w(px(list.w))
                        .h(px(list.h))
                        .overflow_hidden()
                        .children(rows)
                        .children(end)
                        .children(mark),
                )
                .into_any_element();
        if head.is_empty() {
            return Some(list);
        }
        // These are at the head of the queue, over its rows.
        Some(div().absolute().left(px(0.0)).top(px(0.0)).size_full().children(head).child(list).into_any_element())
    }

    /// The row of `item`, the `i`th of them all, `top` under the top of its list.
    fn queue_row(
        &mut self,
        item: &QueueItem,
        i: usize,
        top: f32,
        rows: &Rows,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Rows { list, view, fades, playing, walked, pointed, chosen, count, scale, tokens } = *rows;
        let (key, h) = (item.key, QUEUE_ROW_HEIGHT);
        let entry = self.queue_entry(item, playing, list.w, window);
        let cover = entry.cover.filter(|key| !self.covers.is_missing(*key));
        let thumb = cover.and_then(|key| self.thumb(key, (THUMB.1 * scale).round() as u32, cx));
        let tools = self.queue_tools();
        let lit = [walked, pointed, chosen].contains(&Some(key));
        // The playing one is the first of them all.
        let clock = (tools && !playing).then(|| (self.queue_clock(key, self.starts(i.saturating_sub(self.playing_rows())), window), hsla(tokens.text_secondary)));
        let dragged = self.queue.tools.dragged() == Some(key);
        let row_radius = self.theme.radii.row;
        let face = Face {
            entry: entry.clone(),
            thumb,
            disc: cover.is_none(),
            clock,
            // On what is heard already, what plays is the ink itself.
            color: match () {
                _ if playing && self.is_flat() => hsla(tokens.surface_base),
                _ => white(if playing || lit { 1.0 } else { QUEUE_REST }),
            },
            fill: if playing && self.is_flat() {
                1.0
            } else if playing {
                QUEUE_CURRENT_FILL
            } else if lit {
                QUEUE_HOVER_FILL
            } else {
                0.0
            },
            current: playing && !self.is_flat(),
            ring: (walked == Some(key)).then(|| hsla(tokens.focus_ring)),
            radius: row_radius,
        };
        let row = (list.y + top, list.y + top + h);
        // By its occurrence, and by whether it plays: a press that began when it
        // did not is not one to pause it.
        let id = ElementId::NamedInteger(if playing { "queued-now" } else { "queued" }.into(), key.0);
        let mut d = div()
            .id(id)
            .absolute()
            .left(px(0.0))
            .top(px(top))
            .w(px(list.w))
            .h(px(h))
            .role(Role::ListBoxOption)
            .aria_label(entry.title.clone())
            .aria_selected(playing)
            .aria_position_in_set(i + 1)
            .aria_size_of_set(count)
            .cursor(CursorStyle::PointingHand)
            .on_hover(cx.listener(move |this, over: &bool, _, cx| this.hover_tip(Tip::Queued(key), *over, cx)))
            .when(tools && !playing, |d| {
                d.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, e: &MouseDownEvent, window, _| {
                        // A finger scrolls the list.
                        if !window.last_input_was_touch() {
                            this.grab_queued(key, e.position.y.into());
                        }
                    }),
                )
            })
            .when(dragged, |d| d.opacity(0.35))
            .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| this.press_queued(key, e, window, cx)))
            .children(faded(move |b, window, cx| face.paint(b, window, cx), row, view, fades, scale));
        if self.queue.on.key == Some(key) {
            d = d.aria_active_descendant();
        }
        if !playing {
            d = d.child(self.remove_button(key, &entry.title, row, lit, rows, cx));
            if tools && lit && i > self.playing_rows() {
                d = d.child(self.queue_next_button(key, (list.w - REMOVE.1 - 1.5 * REMOVE.0, h / 2.0), REMOVE.0, cx));
            }
        }
        d.into_any_element()
    }

    /// The button at the end of the row of `key`, which is `row` in the window
    /// and shows the button while it is `lit`.
    fn remove_button(
        &self,
        key: QueueKey,
        title: &str,
        row: (f32, f32),
        lit: bool,
        rows: &Rows,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Rows { list, view, fades, scale, tokens, .. } = *rows;
        let (side, after, sign) = REMOVE;
        let middle = ((row.0 + row.1) / 2.0 * scale).round() as i32;
        let bands = fade_bands(row, view, fades, scale);
        let alpha = bands.iter().find(|b| (b.top..b.bottom).contains(&middle)).map_or(0.0, |b| b.alpha);
        let over = self.hovered == Some(Tip::Unqueue(key));
        div()
            .id(ElementId::NamedInteger("unqueue".into(), key.0))
            .absolute()
            .left(px(list.w - after - side))
            .top(px((QUEUE_ROW_HEIGHT - side) / 2.0))
            .size(px(side))
            .rounded(px(flat::corner(BUTTON_RADIUS)))
            .flex()
            .items_center()
            .justify_center()
            .role(Role::Button)
            .aria_label(SharedString::from(remove_tooltip(title)))
            .on_hover(cx.listener(move |this, over: &bool, window, cx| {
                this.hover_tip(Tip::Unqueue(key), *over, cx);
                if !over && this.queued_at_pointer(window) == Some(key) {
                    // Off the button, and still on its row.
                    this.hover_tip(Tip::Queued(key), true, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    // The row under it would take the press for its own,
                    // also one that is let go beside the button.
                    this.queue_pressed(window, cx);
                    cx.stop_propagation();
                }),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                // A finger does not see the button first. GPUI sends its tap as a
                // press and a release of the mouse.
                let unseen = window.last_input_was_touch() && !(this.queue_tools() && this.queue.on.key == Some(key));
                if unseen && this.queue_tools() {
                    this.select_queued(key, cx)
                } else if unseen { this.pick_queued(key, cx) } else { this.remove_queued(key, cx) }
            }))
            .active(|s| s.bg(white(PRESSED)))
            .when(lit, |b| {
                let color = if over { white(1.0) } else { hsla(tokens.text_secondary) };
                b.hover(|s| s.bg(white(HOVER_FILL))).child(div().opacity(alpha).child(icon(Glyph::Close, sign, color)))
            })
    }

    /// The words of a row `width` wide, set once.
    fn queue_entry(&mut self, item: &QueueItem, playing: bool, width: f32, window: &Window) -> Rc<Entry> {
        if let Some(entry) = self.queue.rows.get(&(item.key, playing)) {
            return entry.clone();
        }
        let song = self.queued_song(item);
        let (w, h) = self.last_size;
        let style = self.theme.type_scale.set(self.compact(&self.frame_now(w, h))).row;
        let look = Look {
            family: SharedString::from(self.theme.fonts.body.clone()),
            weight: if playing { PLAYING_WEIGHT } else { style.weight as f32 },
            size: style.size,
            line: style.line,
            tracking: BODY_TRACKING,
        };
        let end = match (playing, self.queue_tools()) {
            (true, _) => TITLE_END.0,
            (_, false) => TITLE_END.1,
            // Two buttons.
            (_, true) => TITLE_END.1 + REMOVE.0,
        };
        let line = fit_line(&song.title, &look, (width - TITLE_INSET - end).max(0.0), window);
        let entry = Rc::new(Entry { title: song.title, line, cover: song.cover, tone: song.tone });
        self.queue.rows.insert((item.key, playing), entry.clone());
        entry
    }

    /// How many rows are over the first to come.
    fn playing_rows(&self) -> usize {
        let (items, cursor) = self.player.queue();
        usize::from(current(&items, cursor).is_some())
    }

    /// The time `says` in the row of `key`, set anew only when it is another.
    fn queue_clock(&mut self, key: QueueKey, says: String, window: &Window) -> Line {
        if let Some((_, line)) = self.queue.clocks.get(&key).filter(|(said, _)| *said == says) {
            return line.clone();
        }
        let look = Look {
            family: SharedString::from(self.theme.fonts.body.clone()),
            weight: CLOCK.0,
            size: CLOCK.1,
            line: CLOCK.2,
            tracking: 0.0,
        };
        let line = fit_figures(&says, &look, f32::MAX, window);
        self.queue.clocks.insert(key, (says, line.clone()));
        line
    }

    /// A press on a row. With the tools it selects, and the second of two quick
    /// ones plays; a finger plays what it has selected before.
    fn press_queued(&mut self, key: QueueKey, e: &ClickEvent, window: &Window, cx: &mut Context<Self>) {
        if !self.queue_tools() {
            return self.pick_queued(key, cx);
        }
        if !self.queue.tools.is_click() {
            return;
        }
        let again = e.click_count() == 2 || window.last_input_was_touch();
        if again && self.queue.on.key == Some(key) { self.pick_queued(key, cx) } else { self.select_queued(key, cx) }
    }

    fn select_queued(&mut self, key: QueueKey, cx: &mut Context<Self>) {
        let (items, cursor) = self.player.queue();
        self.queue.on.set(key, &items, cursor);
        cx.notify();
    }

    /// The sign at the head of a sheet, `x` from the left with its middle at `y`.
    pub(in crate::root) fn sheet_sign(&self, sign: Glyph, x: f32, y: f32, tokens: &Tokens) -> AnyElement {
        div()
            .absolute()
            .left(px(x))
            .top(px(y - HEAD_ICON / 2.0))
            .child(icon(sign, HEAD_ICON, hsla(tokens.text_secondary)))
            .into_any_element()
    }

    /// What goes over the window under the open queue. In flat the sheet belongs to the playbar,
    /// which stays as bright. A listening scene shows its whole cover in full light, and the glass
    /// of the sheet lets nothing of it through.
    pub(in crate::root) fn queue_veil(&self) -> Option<Hsla> {
        (!self.is_flat() && !self.scene_on()).then(|| flat::veil(0.2))
    }

    /// The sheet of glass with the queue, over everything but the hints. A press
    /// beside it closes it.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::root) fn queue_sheet(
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
        (self.queue_place() == Some(Place::Sheet)).then_some(())?;
        let rect = self.sheet_rect(f);
        let r = radius(&self.theme, GlassKind::Sheet, f.class);
        let overlay = self.overlay(&PanelSpot { kind: GlassKind::Sheet, rect, radius: r }, scale, now, cx);
        let band = (rect.y / f.h.max(1.0), (rect.y + rect.h) / f.h.max(1.0));
        let scrim = sheet_scrim(&self.theme, &self.behind(room, held, band, tokens), band);
        let glass = glass_panel(&Panel { kind: GlassKind::Sheet, radius: r, overlay, scrim }, room, &self.theme)
            .id("queue-glass")
            .absolute()
            .left(px(rect.x))
            .top(px(rect.y))
            .w(px(rect.w))
            .h(px(rect.h))
            .occlude();
        let volume = self.queue_volume(f).map(|(speaker, rail)| {
            self.render_volume(speaker, Some(rail), scale, tokens, now, window, cx)
        });
        // When the music ends stands there instead.
        let sign = (!self.queue_tools()).then(|| self.sheet_sign(Glyph::Queue, rect.x + 20.0, rect.y + popover_middle(), tokens));
        let close = self.close_button(Tip::CloseQueue, popover_close(rect), tokens, window, cx);
        let rows = self.queue_rows(f, scale, tokens, window, cx);
        Some(
            div()
                .id("queue-sheet")
                .absolute()
                .left(px(0.0))
                .top(px(0.0))
                .size_full()
                .role(Role::Dialog)
                .aria_label("Queue")
                .opacity(self.sheet_shows(now))
                .child(
                    div().id("queue-outside").absolute().size_full().occlude().children(self.queue_veil().map(|veil| div().absolute().size_full().bg(veil))).on_any_mouse_down(
                        cx.listener(|this, _, window, cx| {
                            this.close_queue(window, cx);
                            window.prevent_default();
                            cx.stop_propagation();
                        }),
                    ),
                )
                .child(glass)
                .children(sign)
                .children(volume.into_iter().flatten())
                .child(close)
                .children(rows)
                .into_any_element(),
        )
    }

    /// The button that closes a sheet: `tip` says which.
    pub(in crate::root) fn close_button(
        &self,
        tip: Tip,
        rect: Rect,
        tokens: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let handle = self.handle(tip);
        let (id, name) = match tip {
            Tip::CloseHelp => ("help-close", CLOSE_HELP),
            Tip::Trial(_) => ("experiments-close", CLOSE_EXPERIMENTS),
            _ => ("queue-close", CLOSE_QUEUE),
        };
        let mut b = div()
            .id(id)
            .absolute()
            .left(px(rect.x))
            .top(px(rect.y))
            .size(px(rect.w))
            .rounded(px(flat::corner(BUTTON_RADIUS)))
            .flex()
            .items_center()
            .justify_center()
            .track_focus(&handle)
            .role(Role::Button)
            .accessibility_id(id)
            .aria_label(name)
            .aria_keyshortcuts("Escape")
            .hover(|s| s.bg(white(HOVER_FILL)))
            .active(|s| s.bg(white(PRESSED)))
            .on_hover(cx.listener(move |this, over: &bool, _, cx| this.hover_tip(tip, *over, cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.hints.pointer_down();
                    this.keep_keyboard(window, cx);
                }),
            )
            .on_click(cx.listener(move |this, _, window, cx| match tip {
                Tip::CloseHelp => this.close_help(window, cx),
                Tip::Trial(_) => this.close_experiments(window, cx),
                _ => this.close_queue(window, cx),
            }))
            .child(icon(Glyph::Close, HEAD_ICON, hsla(tokens.text_primary)));
        if handle.is_focused(window) && self.by_keyboard(window) {
            b = b.children(focus_rings(BUTTON_RADIUS, hsla(tokens.focus_ring)));
        }
        b.into_any_element()
    }
}
