//! Draw the transport key under the existing buttons, then reverse only the
//! part of each glyph actually covered by the key. Its path can cross a button
//! without changing the location, label or enabled state of the button.

use std::time::Instant;

use gpui::{
    AnyElement, Bounds, ContentMask, Context, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement, PathBuilder, Pixels, Point, SharedString,
    StatefulInteractiveElement, Styled, Window, canvas, div, point, px, size,
};
use phlow_theme::Tokens;

use super::{DISABLED, Part};
use crate::flat;
use crate::glass::hsla;
use crate::header::Rect;
use crate::icons::{Glyph, paint_glyph};
use crate::layout::{Frame, SizeClass};
use crate::player::Parts;
use crate::root::controls::{RADIUS, placed};
use crate::root::{PhlowRoot, Tip, hex, shadow, white};

/// The middle control is deliberately a little wider. Give the flanking
/// buttons the same room as before and keep the song's whole length.
pub(in crate::root) fn fit(f: &Frame, p: &mut Parts) {
    if f.w >= 360.0 {
        p.play.x -= 10.0;
        p.play.w += 20.0;
        let gap = if f.w >= 390.0 { 4.0 } else { 0.0 };
        if let Some(previous) = &mut p.previous {
            previous.x = p.play.x - gap - previous.w;
            if f.class == SizeClass::Wide {
                p.title.w = previous.x - 24.0 - p.title.x;
                if let Some(under) = &mut p.subtitle {
                    under.w = p.title.w;
                }
            } else if let Some(volume) = &mut p.volume {
                volume.w = volume.w.min(previous.x - volume.x - 10.0);
            }
        }
        p.next.x = p.play.x + p.play.w + gap;
    }
    if let Some(volume) = &mut p.volume {
        volume.h = p.play.h;
        volume.y = p.play.y;
    }
}

/// What lies under the three buttons of the transport.
pub(in crate::root) fn rest(p: &Parts) -> Rect {
    let first = p.previous.unwrap_or(p.play);
    let edge = if p.play.w > 44.0 { 4.0 } else { 1.0 };
    Rect { x: first.x - edge, y: first.y - edge, w: p.next.x + p.next.w - first.x + 2.0 * edge, h: first.h + 2.0 * edge }
}

fn on_key() -> Hsla {
    flat::playing().unwrap_or_else(|| hex(0x12141a, 1.0))
}

impl PhlowRoot {
    /// Where a wide player can say what a button will do, in the same row.
    pub(in crate::root) fn key_slot(&self, f: &Frame) -> Option<Rect> {
        if !self.one_key() || f.class != SizeClass::Wide {
            return None;
        }
        let p = self.bar_place(f)?.parts;
        let x = p.next.x + p.next.w + 24.0;
        let w = p.speaker?.x - x - 16.0;
        (w >= 220.0).then_some(Rect { x, w, ..p.play })
    }

    /// Hold the hint still while the pointer moves. Use the actual queued song
    /// when a skip has a destination. The existing timer and shortcuts remain.
    pub(in crate::root) fn key_hint(&self, part: Part, mut text: SharedString, slot: Rect) -> AnyElement {
        let mut line = placed(slot).flex().gap(px(9.0)).items_center().text_size(px(14.0)).line_height(px(20.0));
        if let Some(i) = self.player.cursor {
            let neighbour = match part {
                // Mirror Queue::previous. Once three seconds have played the
                // same button takes the song back to its start.
                Part::Previous if self.player.position(Instant::now()).is_some_and(|ms| ms <= 3_000) => i.checked_sub(1),
                Part::Next => i.checked_add(1),
                _ => None,
            };
            if let Some(song) = neighbour.and_then(|i| self.player.items.get(i)) {
                let word = if part == Part::Previous { "Previous" } else { "Next" };
                line = line.child(div().flex_none().text_color(white(0.65)).child(word));
                text = self.queued_song(song).title;
            } else if part == Part::Previous {
                text = "Restart song".into();
            } else if part == Part::Next {
                text = "Last song".into();
            }
        }
        let words = div().min_w(px(0.0)).truncate().text_color(white(0.93)).font_weight(FontWeight(500.0)).child(text);
        line = line.child(words);
        if let Some((cap, _)) = part.key() {
            line = line.child(div().flex_none().text_size(px(12.0)).text_color(white(0.68)).child(cap));
        }
        let key = self.keys.transport.face;
        if key.x < slot.x + slot.w && key.x + key.w > slot.x {
            line = line.opacity(0.0);
        }
        line.into_any_element()
    }

    fn pointed_key(&self, p: &Parts, window: &Window) -> Part {
        let playable = self.player.key().is_some();
        let valid = |part| match part {
            Part::Previous => p.previous.is_some() && playable,
            Part::Play => playable,
            Part::Next => playable && self.player.has_next(),
            Part::Volume => p.volume.is_some() && self.experiment(super::Experiment::Playbar),
            Part::Speaker => p.speaker.is_some(),
            Part::Queue => self.can_queue(),
            Part::Expand => self.can_listen(),
            _ => false,
        };
        if self.holds(Part::Volume) && valid(Part::Volume) {
            return Part::Volume;
        }
        if self.by_keyboard(window)
            && let Some(part) = Part::ALL.into_iter().find(|&part| valid(part) && self.handle(Tip::Deck(part)).is_focused(window))
        {
            return part;
        }
        if let Some(Tip::Deck(part)) = self.hovered
            && valid(part)
            && !self.player.held()
        {
            return part;
        }
        if self.hovered.is_none()
            && let Some((gap, part)) = self.keys.crossing
            && gap.contains(window.mouse_position().x.into(), window.mouse_position().y.into())
            && valid(part)
            && !self.player.held()
        {
            return part;
        }
        Part::Play
    }

    pub(super) fn key_elements(
        &mut self, p: &Parts, now: Instant, window: &Window, cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let still = self.still();
        let playable = self.player.key().is_some();
        let part = self.pointed_key(p, window);
        let mut to = self.player.rect(part).unwrap_or(p.play);
        let drawn = self.experiment(super::Experiment::Playbar);
        if part == Part::Volume {
            let at = to.x + to.w * self.player.volume.level();
            to = Rect { x: at - 3.5, y: p.play.y, w: 7.0, h: p.play.h };
        }
        let last = self.keys.last_frame.replace(now);
        let interval = last.map_or(0.0, |t| now.saturating_duration_since(t).as_secs_f32());
        let target = if self.sounding { 1.0 } else { 0.0 };
        let pause = &mut self.keys.pause;
        if still || last.is_none() {
            *pause = target;
        } else {
            *pause = target + (*pause - target) * (-23.0 * interval.min(0.032)).exp();
            if (*pause - target).abs() < 0.005 {
                *pause = target;
            }
        }
        let direct = still || part == Part::Volume && (self.player.held() || self.keys.transport.face.w == 7.0);
        if self.keys.transport.go(to, now, direct) || self.keys.pause != target {
            window.request_animation_frame();
        }
        let mut out = vec![];
        // The gaps are visual spacers only. Retain the adjacent highlight
        // while crossing one, without extending clicks, focus or tooltips.
        let (before, left) = p.volume.filter(|v| v.x < p.queue.x && v.x > p.next.x)
            .map_or((Part::Next, p.next), |v| (Part::Volume, v));
        for (id, a, b, from, to) in [
            ("before-queue", before, Part::Queue, left, p.queue),
            ("after-queue", Part::Queue, Part::Expand, p.queue, p.expand),
        ] {
            let x = from.x + from.w;
            if !drawn || to.x <= x || from.y != to.y || from.h != to.h {
                continue;
            }
            let gap = Rect { x, w: to.x - x, ..from };
            let spacer = placed(gap).id(id).on_hover(cx.listener(move |this, over: &bool, _, cx| {
                if *over && (part == a || part == b) {
                    this.keys.crossing = Some((gap, part));
                } else if this.keys.crossing.is_some_and(|(active, _)| active == gap) {
                    this.keys.crossing = None;
                }
                cx.notify();
            }));
            out.push(spacer.into_any_element());
        }
        if drawn {
            let rest = rest(p);
            out.push(placed(rest).rounded(px(flat::corner(RADIUS + p.play.y - rest.y))).bg(white(0.095)).into_any_element());
        }
        for (on, rect) in [(self.browse.queue_open, p.queue), (self.listening(), p.expand)] {
            if on {
                out.push(placed(rect).rounded(px(flat::corner(RADIUS))).bg(white(0.12)).into_any_element());
            }
        }
        if playable || part != Part::Play {
            let at = self.keys.transport.face;
            let surface = if flat::on() { white(1.0) } else { hex(0xf1f0eb, 1.0) };
            let key = placed(at)
                .rounded(px(flat::corner(RADIUS.min(at.w / 2.0))))
                .bg(surface)
                .shadow(flat::lifted(vec![shadow(hex(0x030610, 0.33), 3.0, 4.0, -1.0, false)]));
            out.push(key.into_any_element());
        }
        out
    }

    pub(super) fn key_glyph(&self, part: Part, glyph: Glyph, enabled: bool, tokens: &Tokens) -> AnyElement {
        let key = self.keys.transport.face;
        let t = self.keys.pause;
        let side = match part {
            Part::Play => 26.0,
            Part::Previous | Part::Next => 22.0,
            _ => 21.0,
        };
        let ink = hsla(tokens.text_primary);
        let over = on_key();
        let down = self.hovered == Some(Tip::Deck(part));
        let ink = if !enabled {
            ink.opacity(DISABLED)
        } else if down {
            ink
        } else {
            ink.opacity(0.9)
        };
        let show_key = self.player.key().is_some() || !matches!(part, Part::Play | Part::Previous | Part::Next);
        let canvas = canvas(
            |_, _, _| {},
            move |b, _, window, _| {
                let paint = |window: &mut Window, color| {
                    if part == Part::Play {
                        play(window, b.origin, side, t, color);
                    } else {
                        paint_glyph(window, glyph, b.origin, side, color);
                    }
                };
                if !show_key || key.x >= f32::from(b.right()) || key.x + key.w <= f32::from(b.left()) {
                    return paint(window, ink);
                }
                let over = if enabled { over } else { over.opacity(DISABLED) };
                if key.x <= f32::from(b.left()) && key.x + key.w >= f32::from(b.right()) {
                    return paint(window, over);
                }
                paint(window, ink);
                let bounds = Bounds { origin: point(px(key.x), px(key.y)), size: size(px(key.w), px(key.h)) };
                window.with_content_mask(Some(ContentMask { bounds }), |window| paint(window, over));
            },
        );
        canvas.size(px(side)).flex_none().into_any_element()
    }
}

/// A rounded triangle split into two halves. Its seam opens into pause; both
/// shapes have the same optical centre and the same weight at their tips.
fn play(window: &mut Window, origin: Point<Pixels>, side: f32, t: f32, color: Hsla) {
    let v = |a: f32, b: f32| a + (b - a) * t;
    let p = |x, y| point(origin.x + px(x * side / 24.0), origin.y + px(y * side / 24.0));
    let mut path = PathBuilder::fill();
    let mut bar = |x1: f32, x2: f32, y1: f32, y2: f32| {
        let r = 1.9;
        let rise = (y2 - y1) / (x2 - x1);
        let near = y1 + rise * r;
        let far = y2 - rise * r;
        path.move_to(p(x1, y1 + r));
        path.curve_to(p(x1 + r, near), p(x1, y1));
        path.line_to(p(x2 - r, far));
        if y2 > 12.0 - r {
            path.curve_to(p(x2 - r, 24.0 - far), p(x2 + 0.3, 12.0));
        } else {
            path.curve_to(p(x2, y2 + r), p(x2, y2));
            path.line_to(p(x2, 24.0 - y2 - r));
            path.curve_to(p(x2 - r, 24.0 - far), p(x2, 24.0 - y2));
        }
        path.line_to(p(x1 + r, 24.0 - near));
        path.curve_to(p(x1, 24.0 - y1 - r), p(x1, 24.0 - y1));
        path.close();
    };
    if t == 0.0 {
        bar(5.5, 22.0, 2.9, 12.0);
    } else {
        bar(v(5.5, 5.0), v(12.8, 10.0), v(2.9, 4.0), v(7.0, 4.0));
        bar(v(12.8, 14.0), v(22.0, 19.0), v(7.0, 4.0), v(12.0, 4.0));
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}
