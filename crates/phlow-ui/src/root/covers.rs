//! Feeds the cover stream: plans what the window needs, sends the one merged
//! batch, bakes what arrives on workers, and gives the room light its pixels.

use std::sync::Arc;
use std::time::Instant;

use gpui::{Context, RenderImage};
use image::RgbaImage;
use phlow_library::{CoverKey, LibraryCmd, VariantSize};

use super::{PhlowRoot, RoomField, RoomImage};
use crate::art::{bake_dim, bake_reflection, bake_room, from_render, to_render};
use crate::glass::{pad_edges, row_profile};
use crate::ground;
use crate::layout::Frame;
use crate::light::{Art, RoomKey};
use crate::stack::{Baked, Plan, Reach, Sprite, mounted_span};
use crate::state::View;

impl Sprite for Arc<RenderImage> {
    fn bytes(&self) -> usize {
        self.as_bytes(0).map_or(0, <[u8]>::len)
    }
}

/// Where a room field is baked from.
pub(super) enum Pixels {
    Loaded(Arc<RgbaImage>),
    Held(Arc<RenderImage>),
}

impl PhlowRoot {
    /// Asks for the covers the window needs now. This is the only sender of
    /// `LoadCovers`: a batch drops whatever the one before it still had queued,
    /// so it holds the stack's demand, the room's, the playing record, the queue's and
    /// those of what a search found.
    pub(super) fn request_covers(&mut self, f: &Frame, scale: f32) {
        let order = self.browse.order(&self.snap);
        let snap = &self.snap;
        let listening = self.listening();
        let playing = self.player.cover();
        let next = self.next_cover().filter(|_| listening);
        let small: Vec<CoverKey> = playing.into_iter().chain(self.queue_covers(f)).chain(self.hit_covers()).chain(self.help.board.covers()).chain(self.name_pictures(f)).collect();
        let reach = Reach {
            front: self.stack.nearest().unwrap_or(0),
            count: order.len(),
            span: mounted_span(f.w, f.cover, self.theme.flow(self.compact(f)), f.class),
            travel: self.stack.travel(),
            face_px: f.cover * scale,
            rev: self.browse.order_rev,
            hidden: !matches!(self.browse.view(), View::Albums { .. }),
        };
        let cover_at = |slot: usize| order.album(slot).and_then(|a| snap.albums[a as usize].cover);
        let mut plan = Plan::new(&reach, cover_at, self.room.waiting(), &small);
        if listening {
            // The large record comes first, and then the one that follows it.
            let side = self.stage_side(f, scale);
            plan = plan.feature(playing, next, side).without_large(|key| self.scene_has_whole(key));
        }
        let plan = self.plan_records(plan, f, scale);
        let batch = self.covers.demand(plan);
        // The wall over the songs comes last, and does not wait for the rest.
        if self.wall_demand(f, scale) || batch.is_some() {
            let mut batch = batch.unwrap_or_else(|| self.covers.queued().to_vec());
            batch.extend_from_slice(self.wall_covers());
            self.library.send(LibraryCmd::LoadCovers(batch));
        }
    }

    /// A cover arrived: the room light may take its field from it, the stack
    /// its sprites.
    pub(super) fn cover_arrived(
        &mut self,
        key: CoverKey,
        size: VariantSize,
        image: Arc<RgbaImage>,
        cx: &mut Context<Self>,
    ) {
        self.wall_cover(key, size, Some(&image));
        if size.px() >= VariantSize::S256.px()
            && let Some(wanted) = self.room.cover(key)
        {
            self.bake_field(wanted, Pixels::Loaded(image.clone()), cx);
        }
        let Some(job) = self.covers.arrived(key, size, image.as_raw().len()) else { return };
        let task = cx.background_executor().spawn(async move {
            let dim = job.derive.then(|| to_render(pad_edges(&bake_dim(&image))));
            let mirror = job.derive.then(|| to_render(pad_edges(&bake_reflection(&image))));
            Baked { face: to_render(Arc::unwrap_or_clone(image)), dim, mirror }
        });
        cx.spawn(async move |this, cx| {
            let done = task.await;
            let _ = this.update(cx, |this, cx| {
                this.covers.baked(job, done);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn cover_failed(&mut self, key: CoverKey, size: VariantSize, cx: &mut Context<Self>) {
        self.wall_cover(key, size, None);
        self.covers.failed(key, size);
        if size == VariantSize::S256 && self.room.cover_failed(key) {
            self.update_room(Instant::now(), cx);
        }
        cx.notify();
    }

    /// A cover already in the stack serves the room at once.
    pub(super) fn feed_room(&mut self, cx: &mut Context<Self>) {
        if let Some(key) = self.room.waiting()
            && let Some(face) = self.covers.source(key)
            && let Some(wanted) = self.room.cover(key)
        {
            self.bake_field(wanted, Pixels::Held(face), cx);
        }
    }

    fn bake_field(&mut self, wanted: RoomKey, pixels: Pixels, cx: &mut Context<Self>) {
        let RoomKey::Cover(Art { bg, light, tinge, .. }) = wanted else { return };
        // The low light is finer than the shade, and would lose its dither to it.
        let shade = self.shade_pixels.clone().filter(|_| tinge.is_none_or(|t| t.low.is_none()));
        let task = cx.background_executor().spawn(async move {
            let cover = match pixels {
                Pixels::Loaded(image) => Some(image),
                Pixels::Held(image) => from_render(&image).map(Arc::new),
            };
            let mut field = bake_room(cover.as_deref(), bg, light);
            if let Some(tinge) = tinge {
                field = ground::tinge(field, cover.as_deref(), tinge);
            }
            let profile: Arc<[[u8; 3]]> = row_profile(&field).into();
            let shaded = shade.map(|s| to_render(pad_edges(&crate::art::shade_field(&field, &s))));
            (to_render(pad_edges(&field)), Arc::new(field), profile, shaded)
        });
        cx.spawn(async move |this, cx| {
            let (image, pixels, profile, shaded) = task.await;
            let _ = this.update(cx, |this, cx| {
                let field = RoomField::Baked { image: image.clone(), pixels, profile, shaded: shaded.clone() };
                if this.room.baked(wanted, field, Instant::now()) {
                    this.room_images.push(RoomImage { key: wanted, image, painted: false, shaded, shaded_painted: false });
                } else {
                    this.graveyard.push(image);
                }
                this.schedule_room(cx);
                cx.notify();
            });
        })
        .detach();
    }
}
