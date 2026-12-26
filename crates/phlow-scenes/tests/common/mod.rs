//! Draws a scene at a set time to pixels, without a window.
// Each test file uses a part of it.
#![allow(dead_code)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use phlow_audio::{RowsBuilder, SongRows, StreamSpec};
use phlow_live::{FORMAT, Frame, Picture, wgpu};
use phlow_scenes::{Clock, Cover, Feed, Inputs, Layout, Rect, Scene, Song};

pub struct Card {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
}

impl Card {
    /// A device with the limits that GPUI asks of its weakest cards.
    pub fn open() -> Self {
        let (device, queue) = futures::executor::block_on(async {
            let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
                backends: wgpu::Backends::VULKAN | wgpu::Backends::GL | wgpu::Backends::METAL,
                // Without names for the driver: the Vulkan loader of Ubuntu 26.04 crashes when one test
                // names a buffer while another one opens an instance of its own.
                flags: wgpu::InstanceFlags::default() | wgpu::InstanceFlags::DISCARD_HAL_LABELS,
                backend_options: wgpu::BackendOptions::default(),
                memory_budget_thresholds: wgpu::MemoryBudgetThresholds::default(),
                display: None,
            });
            let adapter = instance
                .request_adapter(&wgpu::RequestAdapterOptions {
                    power_preference: wgpu::PowerPreference::LowPower,
                    compatible_surface: None,
                    force_fallback_adapter: false,
                    apply_limit_buckets: false,
                })
                .await
                .expect("a graphics card");
            adapter
                .request_device(&wgpu::DeviceDescriptor {
                    label: Some("scene test"),
                    required_features: wgpu::Features::empty(),
                    required_limits: wgpu::Limits::downlevel_webgl2_defaults()
                        .using_resolution(adapter.limits())
                        .using_alignment(adapter.limits()),
                    memory_hints: wgpu::MemoryHints::MemoryUsage,
                    trace: wgpu::Trace::Off,
                    experimental_features: wgpu::ExperimentalFeatures::disabled(),
                    default_queue: wgpu::QueueDescriptor::default(),
                })
                .await
                .expect("a device")
        });
        Self { device, queue }
    }

    /// The bytes of a texture's first level, by rows.
    pub fn read(&self, texture: &wgpu::Texture) -> Vec<u8> {
        let (width, height) = (texture.width(), texture.height());
        let line = width * texture.format().block_copy_size(None).expect("one plane");
        let row = line.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("pixels"),
            size: u64::from(row) * u64::from(height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: None,
                },
            },
            texture.size(),
        );
        self.queue.submit([encoder.finish()]);
        buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, |done| done.unwrap());
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        let bytes = buffer.slice(..).get_mapped_range().unwrap();
        bytes
            .chunks_exact(row as usize)
            .flat_map(|full| &full[..line as usize])
            .copied()
            .collect()
    }
}

/// A scene on a card, and the place it is drawn in, in device pixels.
pub struct Bench {
    pub feed: Arc<Feed>,
    pub card: Card,
    /// Can be changed between two pictures.
    pub place: [u32; 2],
    picture: Box<dyn Picture>,
    target: Option<wgpu::Texture>,
}

impl Bench {
    pub fn new(scene: &Scene, inputs: Inputs, size: [u32; 2]) -> Self {
        let card = Card::open();
        let feed = Feed::new(inputs, Arc::new(|| {}));
        let picture = (scene.build)(feed.clone())(&card.device, &card.queue).expect("a scene");
        Self {
            feed,
            card,
            picture,
            place: size,
            target: None,
        }
    }

    /// Draws one picture at the feed's time, as `phlow_live::Slots` does. False: the last one is
    /// still right.
    pub fn draw(&mut self) -> bool {
        let Card { device, queue } = &self.card;
        let size = self.picture.size(self.place);
        let fits = |target: &wgpu::Texture| [target.width(), target.height()] == size;
        let fresh = !self.target.as_ref().is_some_and(fits);
        if fresh {
            self.target = Some(device.create_texture(&wgpu::TextureDescriptor {
                label: Some("bench"),
                size: wgpu::Extent3d {
                    width: size[0],
                    height: size[1],
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
                texture_binding_view_dimension: None,
            }));
        }
        let target = self
            .target
            .as_ref()
            .unwrap()
            .create_view(&Default::default());
        let mut encoder = device.create_command_encoder(&Default::default());
        let mut frame = Frame {
            device,
            queue,
            encoder: &mut encoder,
            target: &target,
            size,
            fresh,
        };
        let drawn = self.picture.draw(&mut frame).expect("a picture");
        assert!(drawn || !fresh, "it left a new target empty");
        if drawn {
            queue.submit([encoder.finish()]);
            device.poll(wgpu::PollType::Poll).unwrap();
        }
        drawn
    }

    /// Holds the feed's time and lets it go on for so long, with 60 pictures a second.
    pub fn run(&mut self, seconds: f64) {
        let start = self.feed.now();
        for i in 1..=(seconds * 60.0).round() as u32 {
            self.feed
                .hold(start + Duration::from_secs_f64(f64::from(i) / 60.0));
            self.draw();
        }
    }

    /// Of the last picture, which can be smaller than its place.
    pub fn size(&self) -> [u32; 2] {
        let target = self.target.as_ref().expect("a picture");
        [target.width(), target.height()]
    }

    pub fn pixels(&self) -> Vec<[u8; 4]> {
        let bytes = self.card.read(self.target.as_ref().expect("a picture"));
        bytes.as_chunks().0.to_vec()
    }

    /// The relative luminance at the 1st and the 99th percentile of a part of the window, in
    /// logical pixels.
    pub fn range(&self, part: Rect) -> (f32, f32) {
        let ([w, h], layout) = (self.size(), self.feed.get().layout);
        let (x, y) = (w as f32 / layout.size[0], h as f32 / layout.size[1]);
        let across =
            (part.x * x) as usize..(((part.x + part.w) * x).ceil() as usize).min(w as usize);
        let down = (part.y * y) as usize..(((part.y + part.h) * y).ceil() as usize).min(h as usize);
        let pixels = self.pixels();
        let mut light: Vec<f32> = down
            .flat_map(|row| across.clone().map(move |x| row * w as usize + x))
            .map(|at| luminance(pixels[at]))
            .collect();
        assert!(!light.is_empty(), "{part:?} is not in the window");
        light.sort_by(f32::total_cmp);
        let at = |share: f32| light[((light.len() - 1) as f32 * share).round() as usize];
        (at(0.01), at(0.99))
    }
}

/// As WCAG has it.
pub fn luminance([r, g, b, _]: [u8; 4]) -> f32 {
    let [r, g, b] = [r, g, b].map(|v| {
        let v = f32::from(v) / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// The rows of a made-up song in mono: `sound` gives its sample at each second.
pub fn rows(seconds: f64, sound: impl Fn(f64) -> f32) -> Arc<SongRows> {
    let rate = 48_000;
    let mut builder = RowsBuilder::new(StreamSpec { rate, channels: 1 });
    let samples: Vec<f32> = (0..(seconds * f64::from(rate)) as usize)
        .map(|i| sound(i as f64 / f64::from(rate)))
        .collect();
    builder.feed(&samples);
    Arc::new(builder.finish().expect("rows"))
}

/// The same in stereo: `sound` gives the left and the right sample. At half the usual rate, which
/// a debug build measures in half the time.
pub fn stereo(seconds: f64, sound: impl Fn(f64) -> [f32; 2]) -> Arc<SongRows> {
    let rate = 24_000;
    let mut builder = RowsBuilder::new(StreamSpec { rate, channels: 2 });
    let samples: Vec<f32> = (0..(seconds * f64::from(rate)) as usize)
        .flat_map(|i| sound(i as f64 / f64::from(rate)))
        .collect();
    builder.feed(&samples);
    Arc::new(builder.finish().expect("rows"))
}

pub fn song(key: u64, cover: Cover, rows: Option<Arc<SongRows>>, length: f64) -> Arc<Song> {
    let record: Arc<str> = "Nobody\nA Record".into();
    let seed = format!("{record}\nSong {key}").into();
    Arc::new(Song {
        key,
        record,
        seed,
        cover: Arc::new(cover),
        rows,
        length,
        place: (0, 1),
    })
}

/// The song plays from its beginning in a window of this size, at rest, with nothing on top.
pub fn inputs(song: Arc<Song>, size: [f32; 2]) -> Inputs {
    let layout = Layout {
        size,
        scale: 1.0,
        sleeve: Rect::default(),
        words: Rect::default(),
        bar: size[1] - 90.0,
        awake: false,
        still: false,
        flat: false,
        covered: false,
        there: 1.0,
    };
    let clock = Clock {
        position: 0.0,
        at: Instant::now(),
        playing: true,
    };
    let every = Duration::from_secs(1) / 60;
    Inputs {
        song,
        next: None,
        clock,
        layout,
        hand: None,
        press: None,
        every,
        quality: 1.0,
    }
}
