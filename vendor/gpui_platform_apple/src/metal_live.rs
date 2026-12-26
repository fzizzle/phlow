//! Phlow's live pictures in this renderer. See README.md and Phlow's docs/live-pictures.md.
//!
//! An image with a reserved id gets a made-up tile that the atlas never sees. Its texture comes
//! from [`phlow_live::Slots`], which draws with wgpu on GPUI's own Metal device and command
//! queue. Work that wgpu commits to that queue before GPUI commits its frame runs before it.

use crate::metal_atlas::MetalAtlas;
use anyhow::{Context as _, Result};
use gpui::{
    AtlasKey, AtlasTextureId, AtlasTextureKind, AtlasTile, Bounds, DevicePixels, Point, Scene,
    Size, TileId, size,
};
use objc2::{
    Message,
    rc::{Retained, autoreleasepool},
    runtime::ProtocolObject,
};
use objc2_metal::{MTLCommandQueue, MTLDevice, MTLTexture};
use phlow_live::{Slots, Wanted, index_of, is_live, wgpu};
use smallvec::SmallVec;
use std::{
    sync::{
        Arc,
        mpsc::{Receiver, TryRecvError, channel},
    },
    thread,
};
use wgpu::hal::{self, api::Metal};

pub(crate) fn tile(key: &AtlasKey) -> Option<AtlasTile> {
    let AtlasKey::Image(image) = key else {
        return None;
    };
    Some(AtlasTile {
        texture_id: AtlasTextureId {
            index: index_of(image.image_id.0)?,
            kind: AtlasTextureKind::Polychrome,
        },
        tile_id: TileId(0),
        padding: 0,
        bounds: Bounds {
            origin: Point::default(),
            size: size(DevicePixels(1), DevicePixels(1)),
        },
    })
}

/// The live pictures in a scene, each once, at the largest size it is painted at.
fn wanted(scene: &Scene) -> SmallVec<[Wanted; 2]> {
    let mut wanted = SmallVec::<[Wanted; 2]>::new();
    for sprite in &scene.polychrome_sprites {
        let index = sprite.tile.texture_id.index;
        if !is_live(index) {
            continue;
        }
        let size = sprite.bounds.size;
        let place = [size.width.0.round() as u32, size.height.0.round() as u32];
        let visible = sprite.opacity > 0.0;
        match wanted.iter_mut().find(|wanted| wanted.index == index) {
            Some(known) => {
                known.place = [known.place[0].max(place[0]), known.place[1].max(place[1])];
                known.visible |= visible;
            }
            None => wanted.push(Wanted {
                index,
                place,
                visible,
            }),
        }
    }
    wanted
}

/// The live pictures of one renderer. Nothing of wgpu exists before the first one is wanted.
#[derive(Default)]
pub(crate) enum MetalLive {
    #[default]
    Unused,
    Coming(Receiver<Interop>),
    Here(Interop),
    Failed,
}

pub(crate) struct Interop {
    device: wgpu::Device,
    queue: wgpu::Queue,
    slots: Slots,
}

impl MetalLive {
    /// Draws what the scene wants. To be called before the frame's own command buffer is
    /// committed.
    pub(crate) fn draw(
        &mut self,
        device: &Retained<ProtocolObject<dyn MTLDevice>>,
        queue: &Retained<ProtocolObject<dyn MTLCommandQueue>>,
        scene: &Scene,
    ) {
        let wanted = wanted(scene);
        if let Self::Coming(interop) = self {
            match interop.try_recv() {
                Ok(interop) => *self = Self::Here(interop),
                Err(TryRecvError::Disconnected) => *self = Self::Failed,
                Err(TryRecvError::Empty) => {}
            }
        }
        match self {
            Self::Unused if !wanted.is_empty() => *self = Self::start(device.clone(), queue.clone()),
            Self::Here(interop) => interop.draw(&wanted),
            _ => {}
        }
    }

    /// Wrapping the device takes a while, so it happens on a thread of its own. The app does not
    /// know of it, so it is asked for the frame that begins to build.
    fn start(
        device: Retained<ProtocolObject<dyn MTLDevice>>,
        queue: Retained<ProtocolObject<dyn MTLCommandQueue>>,
    ) -> Self {
        let (send, interop) = channel();
        let work = move || match autoreleasepool(|_| Interop::new(device, queue)) {
            Ok(interop) => {
                if send.send(interop).is_ok() {
                    phlow_live::wake();
                }
            }
            Err(error) => log::error!("live: failed {error:#}"),
        };
        match thread::Builder::new().name("live-device".into()).spawn(work) {
            Ok(_) => Self::Coming(interop),
            Err(error) => {
                log::error!("live: failed {error}");
                Self::Failed
            }
        }
    }

    /// Whether nothing behind this texture can show through it. A live picture has alpha 1
    /// everywhere: see `phlow_live::FORMAT`.
    pub(crate) fn is_solid(&self, atlas: &MetalAtlas, id: AtlasTextureId) -> bool {
        is_live(id.index) || atlas.is_solid(id)
    }

    /// The texture behind a sprite and the size that its tile is a part of: a live picture's,
    /// which its tile of 1x1 fills, or one of the atlas.
    pub(crate) fn texture(
        &self,
        atlas: &MetalAtlas,
        id: AtlasTextureId,
    ) -> Option<(Retained<ProtocolObject<dyn MTLTexture>>, Size<DevicePixels>)> {
        if !is_live(id.index) {
            let texture = atlas.metal_texture(id)?;
            let of = size(
                DevicePixels(texture.width() as i32),
                DevicePixels(texture.height() as i32),
            );
            return Some((texture, of));
        }
        let Self::Here(interop) = self else {
            return None;
        };
        let shown = interop.slots.shown(id.index)?;
        // SAFETY: The texture is only read, by a command buffer that retains it.
        let texture = unsafe { shown.texture.as_hal::<Metal>() }?;
        let texture = texture.raw_handle().retain();
        Some((texture, size(DevicePixels(1), DevicePixels(1))))
    }
}

impl Interop {
    fn draw(&mut self, wanted: &[Wanted]) {
        if self.slots.draw(&self.device, &self.queue, wanted) {
            // GPUI's own submits do not go through wgpu, so nothing else would send what waits.
            self.queue.submit([]);
            let device = self.device.clone();
            let work = move || phlow_live::reclaim(&device);
            if let Err(error) = thread::Builder::new().name("live-reclaim".into()).spawn(work) {
                log::warn!("live: no thread to free memory on: {error}");
            }
        } else if !wanted.is_empty() {
            // Lets wgpu give back what the frames before this one have used.
            let _ = self.device.poll(wgpu::PollType::Poll);
        }
    }

    fn new(
        device: Retained<ProtocolObject<dyn MTLDevice>>,
        queue: Retained<ProtocolObject<dyn MTLCommandQueue>>,
    ) -> Result<Self> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::METAL,
            flags: wgpu::InstanceFlags::empty(),
            backend_options: wgpu::BackendOptions::default(),
            memory_budget_thresholds: wgpu::MemoryBudgetThresholds::default(),
            display: None,
        });
        let adapter = gpui::block_on(instance.enumerate_adapters(wgpu::Backends::METAL))
            .into_iter()
            .find(|adapter| {
                // SAFETY: The device is only asked for its id.
                let same = unsafe { adapter.as_hal::<Metal>() }
                    .is_some_and(|adapter| adapter.raw_device().registryID() == device.registryID());
                same
            })
            .context("wgpu does not know the device that GPUI draws on")?;
        let features = wgpu::Features::empty();
        let limits = wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits());
        // SAFETY: The device is the one of this adapter, the queue belongs to that device, and
        // both are retained by what they are wrapped in.
        let open = unsafe {
            hal::OpenDevice::<Metal> {
                device: hal::metal::Device::device_from_raw(device, features, &limits),
                queue: hal::metal::Queue::queue_from_raw(queue, 1.0),
            }
        };
        let descriptor = wgpu::DeviceDescriptor {
            label: Some("phlow live"),
            required_features: features,
            required_limits: limits,
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            ..Default::default()
        };
        // SAFETY: `open` was made from this adapter's device, and no features are asked for.
        let (device, queue) = unsafe { adapter.create_device_from_hal(open, &descriptor) }?;
        // What goes wrong in a picture is caught around it. Anything else must not end the app,
        // as it would without a handler.
        device.on_uncaptured_error(Arc::new(|error| log::error!("live: {error}")));
        Ok(Self {
            device,
            queue,
            slots: Slots::default(),
        })
    }
}
