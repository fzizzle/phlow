//! The cache of baked glass overlays: exact bakes by role, device size, radius
//! and theme revision, with the nearest one stretched while an exact bake is
//! on its way.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use gpui::Context;

use super::PhlowRoot;
use crate::art::to_render;
use crate::glass::{GlassKind, Overlay, bake_overlay, overlay_spec};
use crate::header::Rect;
use crate::stack::Sprite;

/// Resize settle time before panels get exact overlay bakes.
pub(super) const RESIZE_SETTLE: Duration = Duration::from_millis(120);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct OverlayKey {
    kind: GlassKind,
    w: u32,
    h: u32,
    r: u32,
    rev: u64,
}

#[derive(Default)]
pub(super) struct Overlays {
    cache: HashMap<OverlayKey, Overlay>,
    pending: HashSet<OverlayKey>,
    /// Keys asked for during the current render.
    wanted: Vec<OverlayKey>,
}

impl Overlays {
    #[cfg(test)]
    pub(super) fn images(&self) -> impl Iterator<Item = &std::sync::Arc<gpui::RenderImage>> {
        self.cache.values().map(|o| &o.image)
    }

    #[cfg(test)]
    pub(super) fn of(&self, kind: GlassKind) -> Vec<std::sync::Arc<gpui::RenderImage>> {
        self.cache.iter().filter(|(k, _)| k.kind == kind).map(|(_, o)| o.image.clone()).collect()
    }
}

/// One glass panel placed in window coordinates.
pub(super) struct PanelSpot {
    pub(super) kind: GlassKind,
    pub(super) rect: Rect,
    pub(super) radius: f32,
}

impl PhlowRoot {
    pub(super) fn resizing(&self, now: Instant) -> bool {
        self.resized_at.is_some_and(|t| now < t + RESIZE_SETTLE)
    }

    /// The overlay for a panel: the exact bake when cached, else the nearest
    /// bake of the same role, nine-sliced, while the exact one is baked (after
    /// the resize settles).
    pub(super) fn overlay(&mut self, spot: &PanelSpot, scale: f32, now: Instant, cx: &mut Context<Self>) -> Option<Overlay> {
        if self.is_flat() {
            return None;
        }
        let (w, h, r) = (spot.rect.w, spot.rect.h, spot.radius);
        let key = OverlayKey {
            kind: spot.kind,
            w: (w * scale).round() as u32,
            h: (h * scale).round() as u32,
            r: (r * scale).round() as u32,
            rev: self.theme_rev,
        };
        self.overlays.wanted.push(key);
        if let Some(o) = self.overlays.cache.get(&key) {
            return Some(o.clone());
        }
        if !self.resizing(now) && self.overlays.pending.insert(key) {
            let spec = overlay_spec(&self.theme, spot.kind, w, h, r, scale);
            let task = cx.background_executor().spawn(async move { to_render(bake_overlay(&spec)) });
            cx.spawn(async move |this, cx| {
                let image = task.await;
                let _ = this.update(cx, |this, cx| {
                    this.overlays.pending.remove(&key);
                    if key.rev == this.theme_rev {
                        this.first_paints += image.bytes();
                        this.overlays.cache.insert(key, Overlay { image, w, h, corner: r + 2.0 });
                    } else {
                        this.graveyard.push(image);
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        let dist = |k: &OverlayKey| k.w.abs_diff(key.w) + k.h.abs_diff(key.h) + 4 * k.r.abs_diff(key.r);
        self.overlays
            .cache
            .iter()
            .filter(|(k, _)| k.kind == spot.kind)
            .min_by_key(|(k, _)| dist(k))
            .map(|(_, o)| o.clone())
    }

    /// After a render: once every wanted overlay is exact, frees the rest.
    pub(super) fn settle_overlays(&mut self) -> bool {
        let wanted: HashSet<OverlayKey> = self.overlays.wanted.drain(..).collect();
        let exact = wanted.iter().all(|k| self.overlays.cache.contains_key(k));
        if exact {
            let stale: Vec<OverlayKey> = self.overlays.cache.keys().filter(|k| !wanted.contains(k)).copied().collect();
            for k in stale {
                if let Some(o) = self.overlays.cache.remove(&k) {
                    self.graveyard.push(o.image);
                }
            }
        }
        exact
    }
}
