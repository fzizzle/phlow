//! Still Water: the sleeve stands in water under a sky of its own colours, and the water plays
//! the song.

mod calm;
mod change;
mod day;
mod lake;
mod music;
mod tiles;
mod water;

use std::sync::Arc;
use std::time::{Duration, Instant};

use phlow_live::{Build, FORMAT, Frame, Picture, wgpu};
use wgpu::TextureFormat::{Rg16Float, Rgba16Float};

use crate::colour::mix;
use crate::kit::{Image, Kit, Levels, Look, Pass, Store, fit, half};
use crate::{Beat, Cover, Feed, Inputs, Place, Rect, Scene, Space, Stand, Touch, Words};

use lake::{Face, Lake, Stage};
use music::SHORE;
use water::{DROPS, SIGNAL};

pub const SCENE: Scene = Scene {
    build,
    place,
    fade: Duration::from_millis(900),
    button: true,
    hand: false,
    picture: true,
    edge: false,
    above_100: 2,
};

/// Pixels of a picture at most.
const MOST: f32 = 4.1e6;
const SKY: [u32; 2] = [960, 432];
const GLOW: [u32; 2] = [160, 72];
/// The sky moves slowly: so long after one the next is drawn, unless something in it hurries.
const SKY_LASTS: Duration = Duration::from_millis(45);
/// Bytes of a drop: where it fell, its age and its strength.
const DROP: usize = 16;

fn build(feed: Arc<Feed>) -> Arc<Build> {
    Arc::new(move |device, queue| Ok(Box::new(StillWater::new(feed.clone(), device, queue)?)))
}

fn place(space: &Space) -> Place {
    let [w, h] = space.size.map(|side| side.max(1.0));
    let ratio = space.ratio;
    let low = h < 480.0;
    // Where the sleeve meets the water.
    let foot = if low {
        0.665
    } else {
        mix(0.625, 0.655, ((w / h - 0.75) / 0.6).clamp(0.0, 1.0))
    };
    let foot = (h * foot).round();
    let side = (h * if low { 0.58 } else { 0.56 }).min(w * 0.74);
    let width = (side * ratio.min(1.0)).round().max(1.0);
    let height = (side / ratio.max(1.0)).round().max(1.0);
    let sleeve = Rect {
        x: ((w - width) / 2.0).round(),
        y: foot - height,
        w: width,
        h: height,
    };

    let title = (0.046 * h).clamp(26.0, 74.0);
    let x = (0.034 * w).clamp(20.0, 72.0);
    let y = foot + 8.0;
    let words = Words {
        at: Rect {
            x,
            y,
            w: (w - 24.0 - x).min(22.0 * title).max(0.0),
            h: (h - (0.042 * h).clamp(20.0, 60.0) - y).max(0.0),
        },
        stand: Stand::Bottom,
        centred: false,
        title,
        long: [title; 2],
        credit: (0.022 * h).clamp(15.0, 34.0),
        album: false,
        resting: true,
        artist: 0.77,
        swap: Duration::ZERO,
    };
    Place { sleeve, words }
}

struct Passes {
    glow: Pass,
    sky: Pass,
    waves: Pass,
    drops: Pass,
    lake: Pass,
}

/// One of the two covers, and the light it gives off.
struct Slot {
    face: Face,
    cover: Image,
    images: wgpu::BindGroup,
    glow: Image,
    /// The sides of the sleeve and the span of the sky that the glow was drawn for.
    glows: Option<[f32; 4]>,
}

struct StillWater {
    feed: Arc<Feed>,
    beat: Beat,
    kit: Kit,
    passes: Passes,
    /// The last press that was taken for a touch, or that was there before the scene.
    press: Option<Touch>,
    /// From the first picture on.
    lake: Option<Lake>,
    slots: [Slot; 2],
    grain: Image,
    signal: Image,
    shore: Image,
    drops: wgpu::Buffer,
    sky: Image,
    /// When the sky was drawn.
    skied: Option<Instant>,
    above: Option<lake::Above>,
    /// Half of each side of the picture.
    slopes: Image,
    /// For the pass of the same name; two are for the one or the other cover in front.
    sky_images: [wgpu::BindGroup; 2],
    waves_images: wgpu::BindGroup,
    drops_images: wgpu::BindGroup,
    lake_images: [wgpu::BindGroup; 2],
}

fn look<'a>(
    shader: &'a wgpu::ShaderModule,
    fragment: &'a str,
    images: usize,
    targets: &'a [wgpu::ColorTargetState],
) -> Look<'a> {
    Look {
        shader,
        vertex: "full",
        fragment,
        images,
        targets,
        instances: None,
        strip: false,
    }
}

/// The whole shader: the pace of the lake, then `water.wgsl`.
pub fn shader() -> String {
    calm::shader() + include_str!("still_water/water.wgsl")
}

fn passes(kit: &Kit) -> anyhow::Result<Passes> {
    let shader = &kit.shader(&shader())?;
    let add = wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    };
    let added = wgpu::ColorTargetState {
        blend: Some(wgpu::BlendState {
            color: add,
            alpha: add,
        }),
        ..Rg16Float.into()
    };
    Ok(Passes {
        glow: kit.pass(&look(shader, "glow", 1, &[Rgba16Float.into()])),
        sky: kit.pass(&look(shader, "sky", 4, &[Rgba16Float.into()])),
        waves: kit.pass(&look(shader, "waves", 2, &[Rg16Float.into()])),
        drops: kit.pass(&Look {
            vertex: "fall",
            instances: Some(wgpu::VertexBufferLayout {
                array_stride: DROP as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &wgpu::vertex_attr_array![0 => Float32x4],
            }),
            strip: true,
            ..look(shader, "ripple", 0, &[added])
        }),
        lake: kit.pass(&look(shader, "lake", 5, &[FORMAT.into()])),
    })
}

/// The picture of a cover on the card. One without a picture is grey.
fn upload(kit: &Kit, queue: &wgpu::Queue, cover: &Cover) -> (Face, Image) {
    let grey;
    let levels = match &cover.picture {
        Some(picture) => picture,
        None => {
            grey = Levels::new([1, 1], 4, &[0.5, 0.5, 0.5, 1.0], Store::Byte, false);
            &grey
        }
    };
    let face = Face {
        ratio: cover.ratio,
        longest: levels.size[0].max(levels.size[1]) as f32,
    };
    (face, kit.upload(queue, levels))
}

fn lake_images(
    kit: &Kit,
    pass: &Pass,
    [sky, slopes, grain]: [&Image; 3],
    slots: &[Slot; 2],
) -> [wgpu::BindGroup; 2] {
    [0, 1].map(|front| {
        let covers = [front, 1 - front].map(|slot| &slots[slot].cover.view);
        let views = [&sky.view, &slopes.view, covers[0], covers[1], &grain.view];
        kit.images(pass, &views)
    })
}

/// One row of 16-bit floats into a texture.
fn write(queue: &wgpu::Queue, image: &Image, bytes: &[u8]) {
    queue.write_texture(
        image.texture.as_image_copy(),
        bytes,
        wgpu::TexelCopyBufferLayout::default(),
        image.texture.size(),
    );
}

/// Begins a pass over a target.
fn onto<'a>(
    encoder: &'a mut wgpu::CommandEncoder,
    label: &str,
    view: &wgpu::TextureView,
    load: wgpu::LoadOp<wgpu::Color>,
) -> wgpu::RenderPass<'a> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            resolve_target: None,
            ops: wgpu::Operations {
                load,
                store: wgpu::StoreOp::Store,
            },
            depth_slice: None,
        })],
        ..Default::default()
    })
}

impl StillWater {
    fn new(feed: Arc<Feed>, device: &wgpu::Device, queue: &wgpu::Queue) -> anyhow::Result<Self> {
        let kit = Kit::new(device);
        let passes = passes(&kit)?;
        let [clouds, wind, grain] = tiles::tiles().map(|tile| kit.upload(queue, &tile));
        let line = |points: usize, channels: usize| {
            let zeros = vec![0.0; points * channels];
            let size = [points as u32, 1];
            kit.upload(
                queue,
                &Levels::new(size, channels, &zeros, Store::Half, false),
            )
        };
        let (signal, shore) = (line(SIGNAL, 1), line(SHORE, 2));
        let drops = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("drops"),
            size: (DROPS * DROP) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // Covers come with the first picture: the song can be another by then.
        let nothing = Cover::plain([0; 3]);
        let slots = [0, 1].map(|_| {
            let (face, cover) = upload(&kit, queue, &nothing);
            Slot {
                face,
                images: kit.images(&passes.glow, &[&cover.view]),
                cover,
                glow: kit.target(GLOW, Rgba16Float),
                glows: None,
            }
        });
        let sky = kit.target(SKY, Rgba16Float);
        let slopes = kit.target([1, 1], Rg16Float);
        let sky_images = [0, 1].map(|front| {
            let glows = [front, 1 - front].map(|slot| &slots[slot].glow.view);
            kit.images(
                &passes.sky,
                &[&clouds.view, glows[0], glows[1], &shore.view],
            )
        });
        let waves_images = kit.images(&passes.waves, &[&signal.view, &wind.view]);
        let drops_images = kit.images(&passes.drops, &[]);
        let lake_images = lake_images(&kit, &passes.lake, [&sky, &slopes, &grain], &slots);
        let press = feed.get().press;
        let beat = Beat::new(&feed);
        Ok(Self {
            feed,
            beat,
            kit,
            passes,
            press,
            lake: None,
            slots,
            grain,
            signal,
            shore,
            drops,
            sky,
            skied: None,
            above: None,
            slopes,
            sky_images,
            waves_images,
            drops_images,
            lake_images,
        })
    }
}

impl Picture for StillWater {
    fn size(&self, place: [u32; 2]) -> [u32; 2] {
        fit(place, MOST, self.feed.get().quality)
    }

    fn draw(&mut self, frame: &mut Frame<'_>) -> anyhow::Result<bool> {
        let Some(tick) = self.beat.next(&self.feed, frame.fresh) else {
            return Ok(false);
        };
        let Inputs {
            song,
            clock,
            layout,
            press,
            ..
        } = &*tick.inputs;
        // Where the light belongs, 0 to 1 along the song.
        let light = if song.length > 0.0 {
            (tick.at / song.length) as f32
        } else {
            0.0
        };

        // What is new.
        let (lake, cover, shore) = match &mut self.lake {
            Some(lake) => {
                let news = lake.follow(&tick);
                (lake, news.cover, news.shore)
            }
            none => (none.insert(Lake::open(&tick, light)), Some(0), true),
        };
        if *press != self.press {
            self.press = *press;
            if let Some(press) = press {
                lake.touch(press.at, layout);
            }
        }
        lake.advance(&tick, light);

        // What has to be drawn.
        let paused = !clock.playing || layout.still;
        let stands = lake.stands(layout);
        // The last picture before a rest is a whole one.
        let ends = stands && paused && lake.change.rests(light);
        let mut skies = frame.fresh
            || layout.still
            || ends
            || lake.settles(&tick)
            || lake.change.quick(light, song.length)
            || self
                .skied
                .is_none_or(|at| tick.now.saturating_duration_since(at) >= SKY_LASTS);
        if !skies && stands && !tick.changed {
            return Ok(false);
        }

        // What is made anew.
        let Passes {
            glow,
            sky,
            waves,
            drops,
            lake: whole,
        } = &self.passes;
        let half_size = frame.size.map(|side| side.div_ceil(2));
        let resized = [self.slopes.texture.width(), self.slopes.texture.height()] != half_size;
        if resized {
            self.slopes = self.kit.target(half_size, Rg16Float);
        }
        if let Some(slot) = cover {
            let slot = &mut self.slots[slot];
            (slot.face, slot.cover) = upload(&self.kit, frame.queue, &song.cover);
            slot.images = self.kit.images(glow, &[&slot.cover.view]);
            slot.glows = None;
        }
        if resized || cover.is_some() {
            let images = [&self.sky, &self.slopes, &self.grain];
            self.lake_images = lake_images(&self.kit, whole, images, &self.slots);
        }

        // What the card reads.
        if shore {
            let mut bytes = [0; SHORE * 4];
            let (from, to, _) = lake.change.shores();
            for (point, (from, to)) in bytes
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(from.iter().zip(to))
            {
                let ([a, b], [c, d]) = (half(*from).to_le_bytes(), half(*to).to_le_bytes());
                *point = [a, b, c, d];
            }
            write(frame.queue, &self.shore, &bytes);
        }
        let mut bytes = [0; SIGNAL * 2];
        for (to, v) in bytes
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .zip(&lake.water.signal)
        {
            *to = half(*v).to_le_bytes();
        }
        write(frame.queue, &self.signal, &bytes);
        let fallen = &lake.water.drops;
        if !fallen.is_empty() {
            let mut bytes = [0; DROPS * DROP];
            let numbers = bytes.as_chunks_mut::<4>().0.iter_mut();
            for (to, v) in numbers.zip(fallen.iter().flatten()) {
                *to = v.to_le_bytes();
            }
            let bytes = &bytes[..fallen.len() * DROP];
            frame.queue.write_buffer(&self.drops, 0, bytes);
        }
        let stage = Stage::new(layout);
        let faces = [self.slots[0].face, self.slots[1].face];
        let (numbers, above) = lake.numbers(&stage, layout, frame.size, faces);
        debug_assert!(numbers.iter().all(|v| v.is_finite()), "{numbers:?}");
        self.kit.begin();
        let block = self.kit.uniforms(frame.queue, &numbers)?;

        // The passes.
        let front = lake.change.front();
        for (i, slot) in self.slots.iter_mut().enumerate() {
            let sides = stage.sides(slot.face.ratio);
            let shape = [sides[0], sides[1], stage.span[0], stage.span[1]];
            // The one behind counts only while a passage is on its way.
            let shows = i == front || lake.change.back() > 0.0;
            if !shows || slot.glows == Some(shape) {
                continue;
            }
            let numbers = lake::glow(sides, stage.span, slot.face);
            let block = self.kit.uniforms(frame.queue, &numbers)?;
            let mut pass = onto(
                frame.encoder,
                "glow",
                &slot.glow.view,
                wgpu::LoadOp::default(),
            );
            self.kit.set(&mut pass, glow, block, &slot.images);
            pass.draw(0..3, 0..1);
            slot.glows = Some(shape);
            skies = true;
        }
        if skies {
            let mut pass = onto(
                frame.encoder,
                "sky",
                &self.sky.view,
                wgpu::LoadOp::default(),
            );
            self.kit.set(&mut pass, sky, block, &self.sky_images[front]);
            pass.draw(0..3, 0..1);
            self.skied = Some(tick.now);
        }
        {
            let [width, height] = half_size;
            let mut pass = onto(
                frame.encoder,
                "waves",
                &self.slopes.view,
                wgpu::LoadOp::default(),
            );
            // Up to the horizon.
            let rows = (stage.horizon * height as f32).ceil().max(0.0) as u32 + 2;
            let rows = rows.min(height);
            pass.set_scissor_rect(0, height - rows, width, rows);
            self.kit.set(&mut pass, waves, block, &self.waves_images);
            pass.draw(0..3, 0..1);
            if !fallen.is_empty() {
                self.kit.set(&mut pass, drops, block, &self.drops_images);
                pass.set_vertex_buffer(0, self.drops.slice(..));
                pass.draw(0..4, 0..fallen.len() as u32);
            }
        }
        // Keep the pixels above the waterline while their sky and shading are unchanged.
        let first = if !frame.fresh && !skies && above.is_some() && self.above == above {
            ((1.0 - stage.horizon) * frame.size[1] as f32 - 1.0)
                .clamp(0.0, frame.size[1].saturating_sub(1) as f32) as u32
        } else {
            0
        };
        let load = if first == 0 {
            wgpu::LoadOp::default()
        } else {
            wgpu::LoadOp::Load
        };
        let mut pass = onto(frame.encoder, "lake", frame.target, load);
        if first > 0 {
            let [width, height] = frame.size;
            pass.set_scissor_rect(0, first, width, height - first);
        }
        self.kit
            .set(&mut pass, whole, block, &self.lake_images[front]);
        pass.draw(0..3, 0..1);
        drop(pass);
        self.above = above;

        if ends {
            self.feed.rest(&tick);
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sleeve_stands_in_every_window() {
        for (size, ratio, want) in [
            ([1600.0, 1000.0], 1.0, [520.0, 95.0, 560.0, 560.0]),
            ([1600.0, 1000.0], 0.5, [660.0, 95.0, 280.0, 560.0]),
            ([840.0, 1400.0], 1.0, [109.0, 253.0, 622.0, 622.0]),
            ([420.0, 880.0], 2.0, [55.0, 395.0, 311.0, 155.0]),
            ([320.0, 400.0], 1.0, [44.0, 34.0, 232.0, 232.0]),
            ([3840.0, 2160.0], 1.0, [1315.0, 205.0, 1210.0, 1210.0]),
        ] {
            let bar = size[1] - if size[0] >= 900.0 { 110.0 } else { 112.0 };
            let Place { sleeve, words } = place(&Space { size, bar, ratio });
            let got = [sleeve.x, sleeve.y, sleeve.w, sleeve.h];
            let near = got
                .iter()
                .zip(want)
                .all(|(g, w): (&f32, f32)| (g - w).abs() <= 0.5);
            assert!(near, "{size:?}, {ratio}: {got:?} is not {want:?}");
            let foot = sleeve.y + sleeve.h;
            assert!(foot < bar, "{size:?}: the sleeve ends under the bar");
            let at = words.at;
            assert!(at.y > foot && at.h > 0.0 && at.w > 0.0, "{size:?}: {at:?}");
            assert!(
                at.x + at.w <= size[0] && at.y + at.h <= size[1],
                "{size:?}: {at:?}"
            );
        }
    }
}
