//! The upright cover stack: spotlight, sleeves and the dissolve at the window
//! edges, and the pointer, wheel and keys that move it.

use std::sync::Arc;
use std::time::Instant;

use gpui::{
    AnyElement, BorderStyle, Bounds, Context, Corners, CursorStyle, InteractiveElement, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Orientation,
    ParentElement, Pixels, RenderImage, Role, ScrollDelta, ScrollEvent, ScrollSource, SharedString,
    StatefulInteractiveElement, Styled, TouchPhase, Window, canvas, div, fill, linear_color_stop,
    linear_gradient, point, px, quad, size,
};
use phlow_audio::AudioCmd;
use phlow_library::Order;
use phlow_theme::Tokens;

use super::header_button::focus_rings;
use super::{MISSING_ART, PhlowRoot, RoomField, Tip, hex, shadow};
use crate::art::{dim_tone, light_disc, to_render};
use crate::flat::{self, apart, rim};
use crate::glass::{hsla, layer, pad_edges, paint_bitmap};
use crate::header::Rect;
use crate::layout::{Frame, SizeClass};
use crate::stack::{
    Backdrop, EdgeBand, Ground, MotionStyle, Painted, ScrollPhase, Sleeve, StackPose, edge_bands, edge_ramp,
    omega_from_stiffness, spot_rects,
};
use crate::state::{Action, Focus, Key, KeyPress, View, queue_for_album};

// GPUI 0.3 forwards the finger phase but labels both direct and inertial
// wheel events as Pointer. Read the other phase during AppKit dispatch.
#[cfg(target_os = "macos")]
fn mac_scroll_phase() -> Option<(ScrollPhase, bool)> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSEventPhase, NSEventType};

    let event = NSApplication::sharedApplication(MainThreadMarker::new()?).currentEvent()?;
    if event.r#type() != NSEventType::ScrollWheel {
        return None;
    }
    if !event.momentumPhase().is_empty() {
        return Some((ScrollPhase::Moved, true));
    }
    if event.phase() == NSEventPhase::Cancelled {
        return Some((ScrollPhase::Cancelled, false));
    }
    None
}

/// Outline colour of the disc on records without art.
const MISSING_DISC: [u8; 3] = [0xC6, 0xCF, 0xD1];
/// The reflection bake's own strength; a theme's value scales it.
const BAKED_REFLECTION: f32 = 0.26;

/// The room fields behind the stack and how far the second has faded in over
/// the first; `None` is the bare substrate.
pub(super) type Grounds<'a> = (Option<&'a RoomField>, Option<&'a RoomField>, f32);

/// What drawing the stack needs to know about this frame.
pub(super) struct Scene<'a> {
    pub(super) f: &'a Frame,
    pub(super) scale: f32,
    pub(super) tokens: &'a Tokens,
    pub(super) room: Grounds<'a>,
    /// How strongly the fields show over the substrate.
    pub(super) strength: f32,
    pub(super) now: Instant,
}

/// The two lights of the spotlight: the beam and the pool.
pub(super) type Spot = (Arc<RenderImage>, Arc<RenderImage>);

pub(super) fn bake_spot() -> Spot {
    let bake = |size, stops: &[(f32, u8)]| to_render(pad_edges(&light_disc(size, stops)));
    (bake(256, &[(0.0, 0x17), (0.55, 0x08), (0.78, 0x00)]), bake(128, &[(0.0, 0x14), (0.80, 0x00)]))
}

/// What one sleeve shows: its sprites, over the flat colour that stands in for
/// any that are missing.
pub(super) struct Face {
    art: Painted<Arc<RenderImage>>,
    flat: [u8; 3],
    /// No art, ever: the flat face carries the outlined disc.
    disc: bool,
    /// The same record in ink, and how much of it still covers the colour.
    ink: Option<(Painted<Arc<RenderImage>>, f32)>,
}

impl Face {
    /// Shows the record in ink: `alpha` of it over its colour, or nothing else.
    pub(super) fn set_ink(&mut self, ink: Painted<Arc<RenderImage>>, flat: [u8; 3], alpha: f32) {
        if alpha < 1.0 {
            self.ink = Some((ink, alpha));
        } else if self.disc {
            self.flat = flat;
        } else {
            (self.art, self.flat) = (ink, flat);
        }
    }
}

fn rgb(c: [u8; 3], a: f32) -> gpui::Hsla {
    hex((c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32, a)
}

/// Paints all but the outermost texels of `image` over `bounds`. GPUI samples
/// up to the tile's edge, where the atlas neighbours bleed in; side sprites are
/// padded for this and a cover loses 1/512 of its width.
pub(super) fn paint_sprite(window: &mut Window, bounds: Bounds<Pixels>, corners: Corners<Pixels>, image: &Arc<RenderImage>) {
    let s = image.size(0);
    let texel = |len: Pixels, n: i32| len / (n - 2).max(1) as f32;
    let (tx, ty) = (texel(bounds.size.width, s.width.0), texel(bounds.size.height, s.height.0));
    let image_bounds = Bounds {
        origin: point(bounds.origin.x - tx, bounds.origin.y - ty),
        size: size(bounds.size.width + tx * 2.0, bounds.size.height + ty * 2.0),
    };
    paint_bitmap(window, bounds, image_bounds, corners, image);
}

fn ring(window: &mut Window, bounds: Bounds<Pixels>, r: f32, width: f32, color: gpui::Hsla) {
    if color.a == 0.0 {
        return;
    }
    // GPUI already clips a transparent quad to the four border strips.
    window.paint_quad(quad(bounds, px(r), gpui::transparent_black(), px(width), color, BorderStyle::Solid));
}

/// A flat face, with the missing-art disc when there is no art at all.
pub(super) fn paint_flat(window: &mut Window, bounds: Bounds<Pixels>, r: f32, scale: f32, colour: [u8; 3], disc: Option<[u8; 3]>) {
    window.paint_quad(fill(bounds, rgb(colour, 1.0)).corner_radii(px(r)));
    if let Some(line) = disc {
        let d = px(32.0 * scale);
        let at = Bounds { origin: bounds.center() - point(d / 2.0, d / 2.0), size: size(d, d) };
        ring(window, at, 16.0 * scale, 2.0 * scale, rgb(line, 1.0));
    }
}

/// Between two sleeves in flat, where glass has a shadow.
const GAP: f32 = 3.0;

/// How much of a light page lies over a record at the side.
const PAPER_VEIL: f32 = 0.6;

/// One sleeve: shadows, colour face, side face at the veil, reflection.
fn sleeve(s: &Sleeve, face: Face, origin: (f32, f32), reflection: f32, solid: bool, away: bool, cached: Option<Arc<RenderImage>>) -> gpui::Div {
    let Face { art: Painted { face, dim, mirror }, flat, disc, ink } = face;
    let (r, scale) = (s.radius, s.scale);
    let side = || div().absolute().left(px(0.0)).w(px(s.size));
    let mut out = side().left(px(s.x - origin.0)).top(px(s.y - origin.1)).h(px(s.height)).child(layer(move |w, b| {
        if let Some(image) = cached {
            use super::sleeve_shadow::{DROP, MARGIN};
            let area = b.dilate(px(MARGIN * scale)) + point(px(0.0), px(DROP * scale));
            paint_sprite(w, area, Corners::default(), &image);
        } else {
            // GPUI's shadow blur is the Gaussian's sigma: half of the CSS radius.
            w.paint_drop_shadows(
                b,
                Corners::all(px(r)),
                &apart(GAP * scale, vec![
                    shadow(hex(0x060418, 0x60 as f32 / 255.0), 18.0 * scale, 17.0 * scale, -9.0 * scale, false),
                    shadow(hex(0x000000, 0x22 as f32 / 255.0), 3.0 * scale, 4.0 * scale, 0.0, false),
                ]),
            );
        }
        // The cover is on its way to a listening view or back: its shadow waits for it.
        if away {
            return;
        }
        match &face {
            Some(image) => {
                // Metal tests opaque rectangles before shading sprites and shadows.
                // The inset stays inside the opaque JPEG, clear of rounded corners.
                // Small RGBA thumbnails and crossfades can show through.
                if solid && image.size(0).width.0 >= 256 {
                    let inside = b.dilate(-px(r.ceil() + 1.0));
                    if !inside.is_empty() {
                        w.paint_quad(fill(inside, rgb(flat, 1.0)));
                    }
                }
                paint_sprite(w, b, Corners::all(px(r)), image);
            }
            None => paint_flat(w, b, r, scale, flat, disc.then_some(MISSING_DISC)),
        }
        ring(w, b, r, scale, rim(0x22 as f32 / 255.0));
    }));
    if s.veil > 0.0 {
        out = out.child(side().top(px(0.0)).h(px(s.height)).opacity(s.veil).child(layer(move |w, b| {
            if let Some(page) = flat::paper() {
                w.paint_quad(fill(b, page.opacity(PAPER_VEIL)).corner_radii(px(r)));
                return;
            }
            match &dim {
                Some(image) => paint_sprite(w, b, Corners::all(px(r)), image),
                None => paint_flat(w, b, r, scale, dim_tone(flat), disc.then_some(dim_tone(MISSING_DISC))),
            }
            ring(w, b, r, scale, rim(0x14 as f32 / 255.0));
        })));
    }
    if let Some((ink, alpha)) = ink.filter(|_| !away) {
        for (image, alpha) in [(ink.face, alpha * (1.0 - s.veil)), (ink.dim, alpha * s.veil)] {
            let Some(image) = image.filter(|_| alpha > 0.0) else { continue };
            out = out.child(side().top(px(0.0)).h(px(s.height)).opacity(alpha).child(layer(move |w, b| {
                paint_sprite(w, b, Corners::all(px(r)), &image);
            })));
        }
    }
    let shine = (s.reflection_opacity * reflection).clamp(0.0, 1.0);
    if flat::on() {
        return out;
    }
    out.child(side().top(px(s.reflection_top - s.y)).h(px(s.reflection_h)).opacity(shine).child(layer(move |w, b| {
        let corners = Corners { top_left: px(r), top_right: px(r), ..Corners::default() };
        match &mirror {
            Some(image) => paint_sprite(w, b, corners, image),
            None => {
                let fade = linear_gradient(
                    180.0,
                    linear_color_stop(rgb(flat, 0.22), 0.0),
                    linear_color_stop(rgb(flat, 0.0), 0.7),
                );
                w.paint_quad(fill(b, fade).corner_radii(corners));
            }
        }
    })))
}

#[derive(PartialEq)]
enum FieldKey {
    Solid(phlow_theme::Rgba),
    Image(usize),
}

#[derive(PartialEq)]
struct EdgeKey {
    fields: [FieldKey; 2],
    substrate: phlow_theme::Rgba,
    shade: Option<usize>,
    mix: f32,
    strength: f32,
    reach: (f32, f32),
    window: (f32, f32),
    ramp: f32,
    scale: f32,
}

pub(super) struct EdgeCache {
    key: EdgeKey,
    rows: Arc<[EdgeBand]>,
}

fn paint_edges(window: &mut Window, bands: &[EdgeBand], w: f32, ramp: f32) {
    let colour = |c: [f32; 3], a: f32| gpui::Rgba { r: c[0], g: c[1], b: c[2], a };
    let fade = px(w * ramp);
    for band in bands {
        let row = |x: Pixels| Bounds { origin: point(x, px(band.y)), size: size(fade, px(band.h)) };
        let stops = |from: [f32; 3], a: f32, to: [f32; 3], b: f32| {
            linear_gradient(90.0, linear_color_stop(colour(from, a), 0.0), linear_color_stop(colour(to, b), 1.0))
        };
        window.paint_quad(fill(row(px(0.0)), stops(band.left.0, 1.0, band.left.1, 0.0)));
        window.paint_quad(fill(row(px(w) - fade), stops(band.right.1, 0.0, band.right.0, 1.0)));
    }
}

impl PhlowRoot {
    pub(super) fn compact(&self, f: &Frame) -> bool {
        f.class == SizeClass::Compact
    }

    pub(super) fn motion_style(&self) -> MotionStyle {
        if !self.theme.motion.enabled {
            MotionStyle::Off
        } else if self.still() {
            MotionStyle::Reduced
        } else {
            MotionStyle::Full
        }
    }

    fn pose_at(&self, f: &Frame, pos: f64, scale: f32) -> StackPose {
        self.pose_of(f, self.stack.len(), pos, scale)
    }

    /// The same over `n` records.
    fn pose_of(&self, f: &Frame, n: usize, pos: f64, scale: f32) -> StackPose {
        let flow = self.theme.flow(self.compact(f));
        StackPose::at_scale(f, n, pos, flow, scale, self.theme.radii.cover)
    }

    /// Hands the stack the order the browse state shows. Every change of the
    /// library does this at once: until then the stack's slots are old ones.
    pub(super) fn sync_stack(&mut self, now: Instant) {
        let order = self.browse.order(&self.snap);
        let front = self.browse.front(&self.snap).and_then(|a| order.slot(a)).unwrap_or(0);
        self.note_order(&order, front, now);
        self.stack.sync(self.browse.order_rev, order.len(), front, self.browse.album_target as usize, now);
    }

    /// Lets the browse state follow the stack to the record in front and its
    /// destination. Returns whether another record is in front now.
    pub(super) fn follow_stack(&mut self) -> bool {
        let Some(near) = self.stack.front().filter(|_| self.stack.rev() == self.browse.order_rev) else {
            return false;
        };
        self.browse.album_target = self.stack.target() as u32;
        let front = self.browse.front(&self.snap).and_then(|a| self.browse.order(&self.snap).slot(a));
        let moved = front != Some(near);
        if moved {
            self.browse.set_front(near, &self.snap);
        }
        moved
    }

    /// Advances the stack once, before anything reads its pose, and lets the
    /// browse state follow the nearest record. Returns whether it is moving.
    pub(super) fn advance_stack(&mut self, f: &Frame, scale: f32, now: Instant, cx: &mut Context<Self>) -> bool {
        self.sync_stack(now);
        let omega = omega_from_stiffness(self.theme.motion.cover_flow.stiffness);
        let moving = self.stack.step(self.motion_style(), omega, now);
        if self.follow_stack() {
            self.update_room(now, cx);
        }
        self.stack.pose = self.pose_at(f, self.stack.pos(), scale);
        self.stack_timer = self.stack.next_wake().map(|at| super::wake_at(at, cx));
        self.advance_shelf(now) || moving
    }

    // ------------------------------------------------------------ drawing

    /// The sprites and stand-ins of a pose's sleeves, in paint order. Nearest
    /// covers get the frame's uploads first.
    fn faces(&mut self, pose: &StackPose) -> Vec<Face> {
        self.faces_in(pose, &self.browse.order(&self.snap))
    }

    /// The same for a pose over the records of `order`.
    fn faces_in(&mut self, pose: &StackPose, order: &Order) -> Vec<Face> {
        let mut faces: Vec<Face> = Vec::with_capacity(pose.sleeves.len());
        for s in pose.sleeves.iter().rev() {
            let album = order.album(s.slot).map(|a| &self.snap.albums[a as usize]);
            let key = album.and_then(|a| a.cover).filter(|k| !self.covers.is_missing(*k));
            faces.push(match key {
                Some(key) => Face {
                    art: self.covers.paint(key, s.veil > 0.0),
                    flat: album.and_then(|a| a.palette.as_ref()).map_or(MISSING_ART, |p| p.background),
                    disc: false,
                    ink: None,
                },
                None => Face { art: Painted { face: None, dim: None, mirror: None }, flat: MISSING_ART, disc: true, ink: None },
            });
        }
        faces.reverse();
        self.ink_faces(pose, order, &mut faces);
        let blank = faces.iter().filter(|f| f.art.face.is_none() && !f.disc).count();
        self.probe_faces(faces.len(), blank);
        faces
    }

    /// The whole stack for this frame, behind the caption and the header.
    pub(super) fn stack_elements(&mut self, scene: &Scene<'_>, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        self.covers.begin_frame();
        self.covers.reserve(std::mem::take(&mut self.first_paints));
        let shown = matches!(self.browse.view(), View::Albums { .. }) && !self.stack.is_empty() && !self.settings.open;
        let mut out = Vec::new();
        if shown {
            // Flat has no light, and its covers go on to the edge of the window.
            out.extend(self.spotlight(scene.f).filter(|_| !self.is_flat()));
            out.push(self.rail(scene, window, cx));
            if !self.is_flat() {
                out.push(self.edges(scene));
            }
        }
        // The large record of the listening view stands over its shade.
        let playing = self.player.cover().filter(|_| self.listening());
        self.queue.art = playing.and_then(|key| self.covers.paint(key, false).face);
        self.paint_sleeves();
        self.paint_records();
        let gone = self.covers.end_frame();
        self.graveyard.extend(gone);
        out
    }

    fn spotlight(&self, f: &Frame) -> Option<AnyElement> {
        let (beam, pool) = self.spot.clone()?;
        let (beam_at, pool_at) = spot_rects(f);
        let light = |r: Rect, image: Arc<RenderImage>| {
            div().absolute().left(px(r.x)).top(px(r.y)).w(px(r.w)).h(px(r.h)).child(layer(move |w, b| {
                paint_sprite(w, b, Corners::default(), &image);
            }))
        };
        Some(div().absolute().size_full().child(light(pool_at, pool)).child(light(beam_at, beam)).into_any_element())
    }

    fn rail(&mut self, scene: &Scene<'_>, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let &Scene { f, scale, tokens, now, .. } = scene;
        let at = Rect { x: 0.0, y: f.art_top - 24.0, w: f.w, h: f.cover + 48.0 };
        let reflection = self.theme.flow(self.compact(f)).reflection / BAKED_REFLECTION;
        let origin = (at.x, at.y);
        // Reduced motion: the old pose stands still while the new one fades in.
        let ghost = self.stack.ghost(now);
        let away = self.front_away();
        let pose = std::mem::take(&mut self.stack.pose);
        let faces = self.faces(&pose);
        // Filed by another fact: the neighbours go, and others come.
        let turning = self.album_facts.turning().cloned();
        let mut old: Vec<AnyElement> = match ghost {
            Some((pos, _)) => {
                let pose = self.pose_at(f, pos, scale);
                let faces = self.faces(&pose);
                pose.sleeves.iter().zip(faces).map(|(s, a)| sleeve(s, a, origin, reflection, false, false, None).into_any_element()).collect()
            }
            None => Vec::new(),
        };
        if let Some(turning) = &turning {
            let pose = self.pose_of(f, turning.order.len(), turning.front as f64, scale);
            let faces = self.faces_in(&pose, &turning.order);
            old.extend(pose.sleeves.iter().zip(faces).filter_map(|(s, face)| {
                let (s, left) = turning.going(s, f.cover, now)?;
                Some(sleeve(&s, face, origin, reflection, false, false, None).opacity(left).into_any_element())
            }));
        }

        // Keep individual shadow opacity during transitions between stacks.
        let solid = ghost.is_none() && turning.is_none();
        let cached = if solid { self.sleeve_shadow(f.cover, now, cx) } else { None };
        let order = self.browse.order(&self.snap);
        let dragging = self.stack.dragging();
        let ringed = self.rail_focus.is_focused(window) && self.by_keyboard(window);
        let records: Vec<AnyElement> = pose
            .sleeves
            .iter()
            .zip(faces)
            .map(|(s, face)| {
                let front = pose.nearest == Some(s.slot);
                let name: SharedString = order
                    .album(s.slot)
                    .map(|a| &self.snap.albums[a as usize])
                    .map_or_else(SharedString::default, |a| format!("{}, {}", a.title, a.artist).into());
                let (at, there) = turning.as_ref().map_or((*s, 1.0), |t| t.coming(s, pose.nearest, f.cover, now));
                let mut d = sleeve(&at, face, origin, reflection, solid, away == Some(s.slot), cached.clone())
                    .opacity(there)
                    .id(("record", s.slot))
                    .role(Role::ListBoxOption)
                    .aria_label(name)
                    .aria_selected(front)
                    .aria_position_in_set(s.slot + 1)
                    .aria_size_of_set(pose.count);
                if front {
                    d = d.aria_active_descendant();
                }
                if !dragging {
                    d = d.cursor(CursorStyle::PointingHand);
                }
                if front && ringed {
                    // Around the cover, not its reflection.
                    let cover = div().absolute().left(px(0.0)).top(px(0.0)).w(px(s.size)).h(px(s.height));
                    d = d.child(cover.children(focus_rings(s.radius, hsla(tokens.focus_ring))));
                }
                d.into_any_element()
            })
            .collect();
        self.stack.pose = pose;

        let view = cx.entity();
        div()
            .id("stack")
            .absolute()
            .left(px(at.x))
            .top(px(at.y))
            .w(px(at.w))
            .h(px(at.h))
            .track_focus(&self.rail_focus)
            .role(Role::ListBox)
            .accessibility_id("stack")
            .aria_label("Albums")
            .aria_orientation(Orientation::Horizontal)
            .aria_keyshortcuts("ArrowLeft ArrowRight PageUp PageDown Home End Enter")
            .cursor(if dragging { CursorStyle::ClosedHand } else { CursorStyle::OpenHand })
            .on_scroll(cx.listener(|this, e: &ScrollEvent, _, cx| this.rail_scroll(e, cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _, cx| {
                    this.stack.press(e.position.x.into(), e.position.y.into(), Instant::now());
                    cx.notify();
                }),
            )
            .children(old)
            .child(
                div()
                    .absolute()
                    .size_full()
                    .opacity(ghost.map_or(1.0, |(_, alpha)| alpha))
                    .children(records),
            )
            .child(
                // Moves and releases count wherever the pointer is, from the
                // frame that paints this on. Registered always and gated by the
                // press, so one that falls between two frames is not lost.
                canvas(
                    |_, _, _| {},
                    move |_, _, window, _| {
                        let moved = view.clone();
                        window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                            if phase == gpui::DispatchPhase::Capture {
                                moved.update(cx, |this, cx| this.rail_moved(e, cx));
                            }
                        });
                        let released = view.clone();
                        window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                            if phase == gpui::DispatchPhase::Capture && e.button == MouseButton::Left {
                                released.update(cx, |this, cx| this.rail_released(e, cx));
                            }
                        });
                    },
                )
                .absolute()
                .size_0(),
            )
            .into_any_element()
    }

    /// The stack's ends sink into the room behind it.
    fn edges(&mut self, scene: &Scene<'_>) -> AnyElement {
        let &Scene { f, scale, tokens, room: (from, to, mix), strength, .. } = scene;
        fn ground<'a>(field: Option<&'a RoomField>, tokens: &Tokens) -> Ground<'a> {
            let flat = |c: phlow_theme::Rgba| Ground::Flat([c.r, c.g, c.b]);
            match field {
                None => flat(tokens.room_substrate),
                Some(RoomField::Flat) => flat(tokens.surface_base),
                Some(RoomField::Baked { pixels, .. }) => Ground::Pixels(pixels),
            }
        }
        let shade = self.shade_pixels.as_deref();
        let bare = tokens.room_substrate;
        let under = [bare.r, bare.g, bare.b];
        let room = Backdrop { from: ground(from, tokens), to: ground(to, tokens), mix, shade, strength, under };
        let (w, ramp) = (f.w, edge_ramp(f.class));
        let reach = (f.art_top - 24.0, f.art_top + f.cover + 48.0);
        // The cover positions do not affect the room light. Refresh the
        // sampled rows during a fade and reuse them between light changes.
        let key = EdgeKey {
            fields: [from, to].map(|field| match field {
                None => FieldKey::Solid(bare),
                Some(RoomField::Flat) => FieldKey::Solid(tokens.surface_base),
                Some(RoomField::Baked { image, .. }) => FieldKey::Image(image.id.0),
            }),
            substrate: bare,
            shade: self.shade.as_ref().map(|image| image.id.0),
            mix, strength, reach, window: (f.w, f.h), ramp, scale,
        };
        let bands = match &self.edge_cache {
            Some(cache) if cache.key == key => cache.rows.clone(),
            _ => {
                let rows: Arc<[EdgeBand]> = edge_bands(&room, reach, key.window, ramp, scale).into();
                self.edge_cache = Some(EdgeCache { key, rows: rows.clone() });
                rows
            }
        };
        layer(move |window, _| paint_edges(window, &bands, w, ramp)).into_any_element()
    }

    // ------------------------------------------------------------ input

    fn rail_scroll(&mut self, e: &ScrollEvent, cx: &mut Context<Self>) {
        if e.modifiers.control {
            return;
        }
        let (style, now) = (self.motion_style(), Instant::now());
        match e.delta {
            ScrollDelta::Lines(d) => {
                self.stack.lines(d.x as f64, d.y as f64, style, now);
            }
            ScrollDelta::Pixels(d) => {
                let phase = match e.touch_phase {
                    TouchPhase::Started => ScrollPhase::Started,
                    TouchPhase::Moved => ScrollPhase::Moved,
                    TouchPhase::Ended => ScrollPhase::Ended,
                    TouchPhase::Cancelled => ScrollPhase::Cancelled,
                };
                let (dx, dy): (f32, f32) = (d.x.into(), d.y.into());
                // GPUI adds momentum to touchscreen pans itself.
                let momentum = e.source == ScrollSource::Touch;
                #[cfg(target_os = "macos")]
                let (phase, momentum) = if e.source == ScrollSource::Pointer {
                    mac_scroll_phase().unwrap_or((phase, momentum))
                } else {
                    (phase, momentum)
                };
                let changed = self.stack.pixels(dx as f64, dy as f64, phase, momentum, style, now);
                if momentum && !changed && self.stack.next_wake().is_none() {
                    return;
                }
            }
        }
        cx.notify();
    }

    pub(super) fn rail_moved(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        if !self.stack.pressed() {
            return;
        }
        let now = Instant::now();
        if e.pressed_button != Some(MouseButton::Left) {
            // The release went somewhere else.
            self.stack.cancel(self.motion_style(), now);
            cx.notify();
        } else if self.stack.drag_to(e.position.x.into(), now) {
            cx.notify();
        }
    }

    pub(super) fn rail_released(&mut self, e: &MouseUpEvent, cx: &mut Context<Self>) {
        if !self.stack.pressed() {
            return;
        }
        let (x, y) = (e.position.x.into(), e.position.y.into());
        if let Some(slot) = self.stack.release(x, y, self.motion_style(), Instant::now())
            && let Some(album) = self.browse.order(&self.snap).album(slot)
        {
            self.play_album(album, 0);
        }
        cx.notify();
    }

    /// Ends a gesture that can no longer finish.
    pub(super) fn cancel_stack(&mut self, cx: &mut Context<Self>) {
        if self.stack.pressed() {
            self.stack.cancel(self.motion_style(), Instant::now());
            cx.notify();
        }
    }

    /// Every key that no control took for itself: those that browse the covers,
    /// their songs or the names, play, seek, walk the queue, open search and lead
    /// to another view. The others come with what they open.
    pub(super) fn on_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.stir(cx);
        let bare = self.without_alt(e);
        let e = bare.as_ref().unwrap_or(e);
        if self.experiments_key(e, window, cx) {
            return;
        }
        let modifiers = e.keystroke.modifiers;
        if self.opens_settings(e) {
            if !e.is_held {
                self.toggle_settings(window, cx);
            }
            return;
        }
        if e.keystroke.key == "f1" && !(modifiers.shift || modifiers.control || modifiers.alt || modifiers.platform) {
            if e.is_held {
                self.board_key(e, cx);
            } else {
                self.toggle_board(window, cx);
            }
            return;
        }
        if self.queue_key(e, window, cx) {
            return;
        }
        let m = e.keystroke.modifiers;
        if m.control || m.alt || m.platform || m.function {
            return;
        }
        if self.browse.help_open {
            return self.help_key(e, window, cx);
        }
        if self.searching() {
            // The text takes every key it has a use for. This comes from the
            // button that closes it.
            if e.keystroke.key == "escape" && !e.is_held {
                self.escape_search(window, cx);
            }
            return;
        }
        if self.stack.pressed() {
            return;
        }
        if e.keystroke.key == "escape" && self.escape_rail(cx) {
            return;
        }
        if self.escape_experiments(e, window, cx) {
            return;
        }
        if self.settings.open && !self.browse.queue_open && self.settings_key(e, window, cx) {
            return;
        }
        if self.board_key(e, cx) {
            return;
        }
        let albums = matches!(self.browse.view(), View::Albums { .. });
        if !m.shift && self.ruler.focus.is_focused(window) && self.letter_key(&e.keystroke.key, e.is_held, cx) {
            return;
        }
        let now = Instant::now();
        let key = match e.keystroke.key.as_str() {
            "left" if !m.shift => Key::Left,
            "right" if !m.shift => Key::Right,
            "left" => Key::ShiftLeft,
            "right" => Key::ShiftRight,
            "space" => Key::Space,
            "up" if !m.shift => Key::Up,
            "down" if !m.shift => Key::Down,
            "pageup" => Key::PageUp,
            "pagedown" => Key::PageDown,
            "home" => Key::Home,
            "end" => Key::End,
            "enter" => Key::Enter,
            "escape" => Key::Esc,
            "delete" | "backspace" => {
                // A key that is held would go on through the whole queue.
                if self.queue.focus.is_focused(window) && !e.is_held {
                    self.remove_walked(cx);
                }
                return;
            }
            name => {
                let typed = e.keystroke.key_char.as_deref().unwrap_or(name);
                let mut chars = typed.chars();
                let (Some(c), None) = (chars.next(), chars.next()) else { return };
                // What was typed, since some keyboards have the digits on Shift.
                if let Some(d @ 1..=3) = c.to_digit(10) {
                    if !self.browse.queue_open {
                        self.go(KeyPress { key: Key::Digit(d as u8), shift: false, repeat: e.is_held }, window, cx);
                    }
                    return;
                }
                if c == '.' && self.trip_key(e.is_held, window, cx) {
                    return;
                }
                let sign = match c {
                    '/' => Some(Key::Slash),
                    '?' => Some(Key::Question),
                    _ => None,
                };
                if let Some(key) = sign.filter(|_| !e.is_held) {
                    let action = self.browse.handle_key_at(KeyPress::new(key), &self.snap, now);
                    self.act(action, window, cx);
                    // The slash is not the first letter of what is looked for.
                    cx.stop_propagation();
                    return;
                }
                if !c.is_alphabetic() {
                    return;
                }
                Key::Char(c)
            }
        };
        // Two letters open something, unless they go on a name that is typed.
        let opens = match key {
            Key::Char('q' | 'Q') if !m.shift => Some(self.can_queue()),
            Key::Char('f' | 'F') if !m.shift => Some(self.can_listen()),
            _ => None,
        }
        .filter(|_| !albums || !self.browse.type_jump_active(now));
        if opens == Some(false) {
            return;
        }
        let on = self.controls.iter().find(|(_, h)| h.is_focused(window)).map(|(tip, _)| *tip);
        if let Some(Tip::Deck(part)) = on
            && part.is_rail()
            && (self.rail_key(part, key, cx) || key == Key::Enter)
        {
            // Enter has no use on a rail. The covers must not take it instead.
            return;
        }
        if self.immersive_key(key, on, e, window, cx) {
            return;
        }
        let press = KeyPress { key, shift: m.shift, repeat: e.is_held };
        if self.browse.queue_open || self.listening() && key != Key::Esc {
            if on.is_some_and(|tip| !matches!(tip, Tip::Deck(part) if part.is_rail())) && matches!(key, Key::Space | Key::Enter) {
                // The button takes it when it comes up.
                return;
            }
            if !self.browse.queue_open {
                self.browse.focus = Focus::Surface;
            }
            let action = self.browse.handle_key_at(press, &self.snap, now);
            self.act(action, window, cx);
            return;
        }
        if key == Key::Esc {
            if !e.is_held && self.escape_wall(cx) {
                return;
            }
            if !e.is_held && self.fold_records(cx) {
                return;
            }
            self.go(press, window, cx);
            return;
        }
        let on_letters = self.ruler.focus.is_focused(window);
        // The strip stands for the covers: its keys move them one by one too.
        let on_strip = on == Some(Tip::Strip);
        if on_strip && matches!(key, Key::ShiftLeft | Key::ShiftRight) {
            // It has nothing to do with the songs that play.
            return;
        }
        // The deck is in every view.
        let deck = opens.is_some() || matches!(key, Key::Space | Key::ShiftLeft | Key::ShiftRight | Key::Char('m' | 'M'));
        if !albums && !deck {
            self.browse.focus = if on.is_some() || on_letters { Focus::Button } else { Focus::Surface };
            if *self.browse.view() == View::Songs {
                self.songs_key(press, window, cx);
            } else {
                self.names_key(press, window, cx);
            }
            return;
        }
        let key = match key {
            Key::Up if on_strip => Key::Right,
            Key::Down if on_strip => Key::Left,
            key => key,
        };
        let steps = on_strip
            && matches!(key, Key::Left | Key::Right | Key::Home | Key::End | Key::PageUp | Key::PageDown);
        if !self.inlay.focus.is_focused(window) {
            self.leave_inlay();
        }
        self.browse.focus = match self.browse.focus {
            _ if steps => Focus::Surface,
            _ if on_strip || matches!(on, Some(Tip::Deck(part)) if part.is_rail()) => Focus::Slider,
            _ if on.is_some() || on_letters => Focus::Button,
            Focus::Button | Focus::Slider => Focus::Surface,
            other => other,
        };
        let walking = self.browse.focus == Focus::Row;
        if walking && key == Key::Enter {
            if !e.is_held {
                self.activate_walked(cx);
            }
            return;
        }
        // Both are about the record the covers are going to.
        if (key == Key::Down && !walking) || (key == Key::Enter && (on_strip || self.browse.focus == Focus::Surface)) {
            self.flush_inlay(now, cx);
        }
        match self.browse.handle_key_at(KeyPress { key, ..press }, &self.snap, now) {
            Action::ShowAlbum(_) | Action::TypeJump(_) => {
                self.stack.go_to(self.browse.album_target as usize, self.motion_style(), now);
                cx.notify();
            }
            Action::PlayAlbum { album, from_track } => self.play_album(album, from_track),
            action => {
                if self.act(action, window, cx) {
                    return;
                }
            }
        }
        if steps {
            self.hints.focus(Tip::Strip, true, now);
            self.name_for_a_moment(cx);
        }
        if self.browse.focus == Focus::Row {
            let (w, h) = self.last_size;
            self.reveal_walked(&self.file_frame(self.frame_now(w, h)), now);
            if let Some(i) = self.browse.song_focus {
                self.hints.focus(Tip::Song(i), true, now);
                self.schedule_hint(cx);
            }
            window.focus(&self.inlay.focus, cx);
            cx.notify();
        } else if walking {
            self.hints.pointer_down();
            window.focus(&self.rail_focus, cx);
            cx.notify();
        }
    }

    /// Replaces the queue with an album and plays it from a song.
    pub(super) fn play_album(&mut self, album: u32, from: usize) {
        let id = self.snap.albums.get(album as usize).map(|a| a.id);
        if id.is_some_and(|id| self.waits_in_ink(id)) {
            return;
        }
        self.browse.mark_explicit_playback();
        let mut next = 0;
        let items = queue_for_album(&self.snap, album, &mut next);
        if !items.is_empty() {
            let start = from.min(items.len() - 1);
            self.send_queue(AudioCmd::Replace { items, start, play: true });
        }
    }
}
