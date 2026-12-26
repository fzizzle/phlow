//! The listening view: the record that plays, large, with its song and album
//! under it, and the queue beside it or below. The covers wait where they were.

use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use gpui::{
    AnyElement, BorderStyle, Bounds, Context, Corners, Hsla, InteractiveElement, IntoElement, ParentElement,
    Pixels, RenderImage, Role, SharedString, StatefulInteractiveElement, Styled, Window, div, fill, linear_color_stop,
    linear_gradient, point, px, quad, size,
};
use phlow_theme::{TextStyle, Tokens};

use super::inlay::layer_with_app;
use super::stack::{paint_flat, paint_sprite};
use super::{PhlowRoot, RoomField, Tip, hex, shadow};
use crate::flat::{self, lifted, rim};
use crate::glass::{RoomSample, SCRIM, hsla, layer, queue_shade, words_shade};
use crate::header::Rect;
use crate::icons::Glyph;
use crate::layout::{Frame, SizeClass};
use crate::listening::{shade_rise, stage_layout, stage_shade};
use crate::text::{BODY_TRACKING, Line, Look, NAME_TRACKING, fit_line};

mod frames;
mod immersive;
mod line_by_line;
mod overtones;
mod scene;

pub(super) use immersive::Immersive;
pub(super) use line_by_line::LineByLine;
pub(super) use overtones::Overtones;
pub(super) use scene::{POSE as SCENE_POSE, SceneRun, SceneView};
#[cfg(test)]
pub(super) use scene::inside;

/// Corner radius of the large cover, in glass and in flat.
const COVER_RADIUS: (f32, f32) = (10.0, 2.0);
fn corner() -> f32 {
    if flat::on() { COVER_RADIUS.1 } else { COVER_RADIUS.0 }
}

/// The light edge of the cover.
const COVER_EDGE: f32 = 0x30 as f32 / 255.0;
/// Gradients that make up the soft side of the shade under the queue.
const RISE_STEPS: usize = 10;
/// The sign at the head of the queue stands this far in.
const SIGN_INSET: f32 = 10.0;

/// Everything that decides how the words are set.
#[derive(Clone, Debug, PartialEq)]
struct Key {
    song: SharedString,
    album: SharedString,
    theme_rev: u64,
    scale: f32,
    class: SizeClass,
    width: f32,
}

/// The song and its album, set for the width of the record's side.
#[derive(Default)]
pub(super) struct Words(Option<(Key, Rc<[Line; 2]>)>);

impl Words {
    /// Whether the song, and whether the album, ends in an ellipsis.
    pub(super) fn cut(&self) -> (bool, bool) {
        self.0.as_ref().map_or((false, false), |(_, lines)| (lines[0].cut, lines[1].cut))
    }
}

/// The large record.
struct Record {
    image: Option<Arc<RenderImage>>,
    tone: [u8; 3],
    /// No cover, ever.
    disc: bool,
    /// Its size against a cover of the stack.
    scale: f32,
}

impl Record {
    fn paint(&self, b: Bounds<Pixels>, window: &mut Window) {
        let corner = corner();
        let r = Corners::all(px(corner));
        // GPUI's shadow blur is the Gaussian's sigma: half of the CSS radius.
        window.paint_drop_shadows(
            b,
            r,
            &lifted(vec![
                shadow(hex(0x030509, 0x99 as f32 / 255.0), 30.0, 30.0, -16.0, false),
                shadow(hex(0x000000, 0x33 as f32 / 255.0), 4.0, 6.0, 0.0, false),
            ]),
        );
        match &self.image {
            Some(image) => paint_sprite(window, b, r, image),
            None => paint_flat(window, b, corner, self.scale, self.tone, self.disc.then_some([0xC6, 0xCF, 0xD1])),
        }
        let edge = quad(b, px(corner), gpui::transparent_black(), px(1.0), rim(COVER_EDGE), BorderStyle::Solid);
        window.paint_quad(edge);
    }
}

impl PhlowRoot {
    /// The song and the album of the listening view, cut to fit.
    fn stage_words(&mut self, f: &Frame, scale: f32, width: f32, window: &Window) -> Option<Rc<[Line; 2]>> {
        let (song, album) = self.player.song().map(|song| (song.title.clone(), song.album.clone()))?;
        let key = Key { song, album, theme_rev: self.theme_rev, scale, class: f.class, width };
        if let Some((k, lines)) = &self.words.0
            && *k == key
        {
            return Some(lines.clone());
        }
        let set = self.theme.type_scale.set(self.compact(f));
        let look = |family: &str, style: TextStyle, tracking| Look {
            family: SharedString::from(family.to_owned()),
            weight: style.weight as f32,
            size: style.size,
            line: style.line,
            tracking,
        };
        let song = look(&self.theme.fonts.display, set.listening_song, NAME_TRACKING);
        let album = look(&self.theme.fonts.body, set.listening_album, BODY_TRACKING);
        let lines = Rc::new([fit_line(&key.song, &song, width, window), fit_line(&key.album, &album, width, window)]);
        self.words.0 = Some((key, lines.clone()));
        Some(lines)
    }

    /// Where the hint of a cut name points.
    pub(super) fn stage_tip_rect(&self, tip: Tip, f: &Frame) -> Option<Rect> {
        let s = stage_layout(f, true);
        match tip {
            Tip::StageSong => Some(s.title),
            Tip::StageAlbum => Some(s.album),
            _ => None,
        }
    }

    /// The listening view for this frame, behind the deck.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn stage_elements(
        &mut self,
        f: &Frame,
        scale: f32,
        room: &RoomSample,
        held: &[RoomField],
        tokens: &Tokens,
        now: Instant,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        if !self.listening() {
            // A scene that was left goes over the library.
            return self.scene_elements(f, scale, tokens, now, window, cx);
        }
        if self.immersive() {
            return self.immersive_elements(f, scale, room, held, tokens, now, window, cx);
        }
        let s = stage_layout(f, true);
        let band = |r: Rect| (r.y / f.h.max(1.0), (r.y + r.h) / f.h.max(1.0));
        let fields = |r: Rect| self.behind(room, held, band(r), tokens);
        let words = words_shade(&fields(s.title), band(s.title), tokens.text_primary, 3.0)
            .max(words_shade(&fields(s.album), band(s.album), tokens.text_secondary, 4.5));
        // The page is as dark as it should be in flat.
        let shade = if self.is_flat() { 0.0 } else { queue_shade(tokens, &fields(s.lane), band(s.lane)) };
        let mut out = vec![self.stage_shades(f, scale, words, shade, tokens)];

        if let Some((tone, album)) = self.player.song().map(|song| (song.tone, song.album.clone())) {
            let cover = self.player.cover();
            let face = Record {
                image: self.queue.art.clone(),
                tone,
                disc: cover.is_none_or(|key| self.covers.is_missing(key)),
                scale: s.art.w / f.cover.max(1.0),
            };
            let dev = |v: f32| (v * scale).round() / scale;
            let side = dev(s.art.w);
            out.push(
                div()
                    .id("stage-record")
                    .absolute()
                    .left(px(dev(s.art.x)))
                    .top(px(dev(s.art.y)))
                    .size(px(side))
                    .role(Role::Image)
                    .aria_label(album)
                    .child(layer(move |window, b| face.paint(b, window)))
                    .into_any_element(),
            );
        }
        if let Some(lines) = self.stage_words(f, scale, s.title.w, window) {
            let inks = [hsla(tokens.text_primary), hsla(tokens.text_secondary)];
            for (i, (rect, ink)) in [s.title, s.album].into_iter().zip(inks).enumerate() {
                out.push(self.stage_line(i, rect, &lines[i], ink, cx));
            }
        }

        let middle = s.lane_header.y + s.lane_header.h / 2.0;
        out.push(self.sheet_sign(Glyph::Queue, s.lane_header.x + SIGN_INSET, middle, tokens));
        if let Some((speaker, rail)) = self.queue_volume(f) {
            out.extend(self.render_volume(speaker, Some(rail), scale, tokens, now, window, cx));
        }
        out.extend(self.queue_rows(f, scale, tokens, window, cx));
        out
    }

    /// The shade under the words, where the room is too light for them, and the
    /// darker room around the queue. Neither shows an edge.
    fn stage_shades(&self, f: &Frame, scale: f32, words: f32, queue: f32, tokens: &Tokens) -> AnyElement {
        let dev = move |v: f32| (v * scale).round() / scale;
        let on = move |r: Rect| Bounds {
            origin: point(px(dev(r.x)), px(dev(r.y))),
            size: size(px(dev(r.x + r.w) - dev(r.x)), px(dev(r.y + r.h) - dev(r.y))),
        };
        let (at, base) = (stage_shade(f), tokens.surface_base);
        let all = Rect { x: 0.0, y: 0.0, w: f.w, h: f.h };
        layer(move |window, _| {
            if words > 0.0 {
                window.paint_quad(fill(on(all), hsla(SCRIM.with_alpha(words))));
            }
            let alpha = |t: f32| hsla(base.with_alpha(queue * shade_rise(t)));
            let angle = if at.across { 90.0 } else { 180.0 };
            for step in 0..RISE_STEPS {
                // A gradient has two stops, so the curve is made of short ones.
                let (a, b) = (step as f32 / RISE_STEPS as f32, (step + 1) as f32 / RISE_STEPS as f32);
                let part = if at.across {
                    Rect { x: at.soft.x + at.soft.w * a, w: at.soft.w * (b - a), ..at.soft }
                } else {
                    Rect { y: at.soft.y + at.soft.h * a, h: at.soft.h * (b - a), ..at.soft }
                };
                let rise = linear_gradient(angle, linear_color_stop(alpha(a), 0.0), linear_color_stop(alpha(b), 1.0));
                window.paint_quad(fill(on(part), rise));
            }
            window.paint_quad(fill(on(at.full), hsla(base.with_alpha(queue))));
        })
        .into_any_element()
    }

    /// The song, or the album, in the middle of its line.
    fn stage_line(&self, i: usize, rect: Rect, line: &Line, ink: Hsla, cx: &mut Context<Self>) -> AnyElement {
        let (id, tip) = if i == 0 { ("stage-song", Tip::StageSong) } else { ("stage-album", Tip::StageAlbum) };
        let name = self.player.song().map(|song| if i == 0 { song.title.clone() } else { song.album.clone() });
        let line = line.clone();
        div()
            .id(id)
            .absolute()
            .left(px(rect.x))
            .top(px(rect.y))
            .w(px(rect.w))
            .h(px(rect.h))
            .role(Role::Label)
            .accessibility_id(id)
            .aria_label(name.unwrap_or_default())
            .on_hover(cx.listener(move |this, over: &bool, _, cx| this.hover_tip(tip, *over, cx)))
            .child(layer_with_app(move |b, window, cx| {
                let x = b.left() + (b.size.width - px(line.width())) / 2.0;
                let y = b.top() + (b.size.height - px(line.height())) / 2.0;
                let origin = window.pixel_snap_point(point(x, y));
                line.paint(origin, ink, window, cx);
            }))
            .into_any_element()
    }
}
