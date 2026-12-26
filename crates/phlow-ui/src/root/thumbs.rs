//! Small covers beside words: each scaled once to the pixels it has there, on a
//! worker, and kept for as long as rows like it come by.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui::{Context, RenderImage};
use image::imageops::{FilterType, resize};
use phlow_library::CoverKey;

use super::PhlowRoot;
use crate::art::{from_render, to_render};
use crate::stack::Sprite;

/// Thumbnails kept. At 54 device pixels that is 7 MB.
const KEPT: usize = 600;

/// A cover and the side it was made for, in device pixels.
type Size = (CoverKey, u32);

#[derive(Default)]
pub(super) struct Thumbs {
    /// With the frame that last showed each.
    made: HashMap<Size, (Arc<RenderImage>, u64)>,
    making: HashSet<Size>,
    frame: u64,
}

impl Thumbs {
    /// A frame starts. Returns what is to leave the atlas: of too many, those
    /// that have not been shown for longest.
    pub(super) fn begin_frame(&mut self) -> Vec<Arc<RenderImage>> {
        self.frame += 1;
        if self.made.len() <= KEPT {
            return Vec::new();
        }
        let mut old: Vec<(u64, Size)> = self.made.iter().map(|(size, (_, shown))| (*shown, *size)).collect();
        old.sort_unstable_by_key(|(shown, _)| *shown);
        // Some more than needed, so that this is not done in every frame.
        old.truncate(self.made.len() - KEPT * 3 / 4);
        old.retain(|(shown, _)| *shown + 1 < self.frame);
        old.iter().filter_map(|(_, size)| Some(self.made.remove(size)?.0)).collect()
    }

    /// Whether the cover `key` is made at `side` device pixels.
    pub(super) fn ready(&self, key: CoverKey, side: u32) -> bool {
        self.made.contains_key(&(key, side))
    }

    /// The cover `key` as it was made at `side`, if it still is.
    pub(super) fn made(&mut self, key: CoverKey, side: u32) -> Option<Arc<RenderImage>> {
        let (image, shown) = self.made.get_mut(&(key, side))?;
        *shown = self.frame;
        Some(image.clone())
    }

    /// Whether none is on its way.
    pub(super) fn settled(&self) -> bool {
        self.making.is_empty()
    }
}

impl PhlowRoot {
    /// The cover `key` at `side` device pixels, once a worker has made it.
    pub(super) fn thumb(&mut self, key: CoverKey, side: u32, cx: &mut Context<Self>) -> Option<Arc<RenderImage>> {
        let size = (key, side);
        if let Some(image) = self.thumbs.made(key, side) {
            return Some(image);
        }
        if !self.thumbs.making.contains(&size)
            && let Some(source) = self.covers.source(key)
        {
            self.thumbs.making.insert(size);
            let task = cx.background_executor().spawn(async move {
                let cover = from_render(&source)?;
                Some(to_render(resize(&cover, side, side, FilterType::CatmullRom)))
            });
            cx.spawn(async move |this, cx| {
                let image = task.await;
                let _ = this.update(cx, |this, cx| {
                    this.thumbs.making.remove(&size);
                    let Some(image) = image else { return };
                    this.first_paints += image.bytes();
                    let shown = this.thumbs.frame;
                    if let Some((old, _)) = this.thumbs.made.insert(size, (image, shown)) {
                        this.graveyard.push(old);
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        None
    }
}
