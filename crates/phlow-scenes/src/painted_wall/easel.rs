//! Carries out on the graphics card what `Course` decides, and lights the wall. A sheet is three
//! textures: the colour of the paint, its height, and the time it was laid with its band. The
//! light reads the height five times a pixel, so nothing lies beside it.

use std::sync::Arc;

use anyhow::Context;
use phlow_live::{FORMAT, Frame, wgpu};

use super::calm;
use super::course::{Act, Set, View};
use super::prepare::Prepared;
use crate::Rect;
use crate::colour::mix;
use crate::kit::{Image, Kit, Look, Pass};

const COLOUR: wgpu::TextureFormat = wgpu::TextureFormat::Rgb10a2Unorm;
const HEIGHT: wgpu::TextureFormat = wgpu::TextureFormat::R16Float;
/// The second of the song and the band. Fewer bits would not do: paint comes in small shares,
/// which would round away. A float of 16 bits holds an hour in steps of 2 s at its end.
const MARK: wgpu::TextureFormat = wgpu::TextureFormat::Rg16Float;
const SHEET: [wgpu::TextureFormat; 3] = [COLOUR, HEIGHT, MARK];
/// A bare wall: a little body; long dry, no band.
const BARE: [[f64; 4]; 2] = [[0.1, 0.0, 0.0, 1.0], [-60.0, 0.5, 0.0, 1.0]];
/// Bytes of a stroke.
const STROKE: u64 = 80;
/// Songs whose strokes are on the card: the one on screen, the one that comes, and one more.
const SONGS: usize = 3;
/// How high the lamp hangs, in units of the wall.
const LAMP: f32 = 0.9;

/// Each with what has to stand before it. `kit.wgsl` stands before them all.
pub(crate) fn shaders() -> [(&'static str, String); 3] {
    let noise = include_str!("noise.wgsl");
    let two = include_str!("two.wgsl");
    [
        ("stroke", [noise, include_str!("stroke.wgsl")].concat()),
        ("carry", [noise, two, include_str!("carry.wgsl")].concat()),
        ("light", [noise, two, include_str!("light.wgsl")].concat()),
    ]
}

/// How the wall is lit. Places are pixels of the target from the top left.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Glow {
    pub sleeve: Rect,
    /// Empty: no words.
    pub words: Rect,
    /// How much of the shade under the words is there, from 0 to 1.
    pub quiet: f32,
    pub lamp: [f32; 2],
    /// Of the wall.
    pub unit: f32,
    /// Pixels of the target in a logical one.
    pub scale: f32,
    pub calm: f32,
    pub swell: f32,
    pub glow: f32,
    pub foot: f32,
    pub bands: [f32; 6],
    /// Leaves out what the sleeve hides.
    pub skip: bool,
    /// How much of the sleeve is there, for its shadow.
    pub there: f32,
    /// The darkest the wall may be.
    pub floor: [f32; 3],
    /// The brightest it may be under the words.
    pub cap: f32,
}

struct Sheet {
    /// As in `SHEET`.
    parts: [Image; 3],
    images: wgpu::BindGroup,
}

/// The ground and the strokes of a song, in this order.
struct Paints {
    of: Arc<Prepared>,
    strokes: wgpu::Buffer,
}

pub(crate) struct Easel {
    /// Draws only the part of a stroke that can change. True but in one test.
    pub narrow: bool,
    kit: Kit,
    stroke: Pass,
    carry: Pass,
    bake: Pass,
    one: Pass,
    two: Pass,
    /// The strokes read no texture.
    nothing: wgpu::BindGroup,
    /// By their numbers.
    sheets: Vec<Option<Sheet>>,
    /// The two sheets of a change, for `bake` and `two`.
    pair: Option<([usize; 2], wgpu::BindGroup)>,
    /// The last used is the last.
    songs: Vec<Paints>,
}

impl Easel {
    pub fn new(device: &wgpu::Device) -> anyhow::Result<Self> {
        let kit = Kit::new(device);
        let [paints, carries, lights] = shaders().map(|(_, wgsl)| kit.shader(&wgsl));
        let (paints, carries, lights) = (paints?, carries?, lights?);
        let over = wgpu::BlendFactor::OneMinusSrcAlpha;
        let part = |src_factor| wgpu::BlendComponent {
            src_factor,
            dst_factor: over,
            operation: wgpu::BlendOperation::Add,
        };
        let blend = wgpu::BlendState {
            color: part(wgpu::BlendFactor::SrcAlpha),
            alpha: part(wgpu::BlendFactor::One),
        };
        // Every part takes its share of the paint by the alpha that the shader gives it, which a
        // part without alpha does not keep.
        let wet = SHEET.map(|format| wgpu::ColorTargetState {
            format,
            blend: Some(blend),
            write_mask: wgpu::ColorWrites::ALL,
        });
        let stroke = kit.pass(&Look {
            shader: &paints,
            vertex: "strip",
            fragment: "paint",
            images: 0,
            targets: &wet,
            instances: Some(wgpu::VertexBufferLayout {
                array_stride: STROKE,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &wgpu::vertex_attr_array![
                    0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4, 4 => Float32x4
                ],
            }),
            strip: true,
        });
        let full = |shader: &wgpu::ShaderModule, fragment: &str, images, targets: &[_]| {
            kit.pass(&Look {
                shader,
                vertex: "full",
                fragment,
                images,
                targets,
                instances: None,
                strip: false,
            })
        };
        let sheet: [wgpu::ColorTargetState; 3] = SHEET.map(Into::into);
        let screen: [wgpu::ColorTargetState; 1] = [FORMAT.into()];
        Ok(Self {
            narrow: true,
            carry: full(&carries, "carry", 3, &sheet),
            bake: full(&carries, "bake", 6, &sheet),
            one: full(&lights, "one", 3, &screen),
            two: full(&lights, "two", 6, &screen),
            nothing: kit.images(&stroke, &[]),
            stroke,
            kit,
            sheets: Vec::new(),
            pair: None,
            songs: Vec::new(),
        })
    }

    /// The chip shares the computer's memory.
    pub fn shared(&self) -> bool {
        self.kit.shared
    }

    /// Once before each submit, also when there is nothing to do. New sheets get this size.
    pub fn act(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        size: [u32; 2],
        acts: &[Act],
    ) -> anyhow::Result<()> {
        self.kit.begin();
        for act in acts {
            match act {
                &Act::Make(n) => self.make(n, size),
                &Act::Free(n) => {
                    self.sheets[n] = None;
                    self.pair.take_if(|(pair, _)| pair.contains(&n));
                }
                Act::Clear { sheet, of } => {
                    let [r, g, b] = of.base.map(f64::from);
                    fill(encoder, sheet_of(&self.sheets, *sheet)?, [r, g, b, 1.0]);
                }
                Act::Lay {
                    sheet,
                    of,
                    set,
                    strokes,
                    from,
                    to,
                } => {
                    let wall = &of.wall;
                    let view = [2.0 / wall.w, 2.0 / wall.h, 0.0, 2.0 * wall.cy - 1.0];
                    let span = [*from, *to, f32::from(self.narrow), calm::SOFT_STROKE];
                    let uniforms = self.kit.uniforms(queue, [view, span].as_flattened())?;
                    let first = match set {
                        Set::Ground => strokes.start,
                        Set::Song => of.ground.len() + strokes.start,
                    };
                    let instances = self.strokes(device, queue, of);
                    let sheet = sheet_of(&self.sheets, *sheet)?;
                    let mut pass = begin(encoder, sheet, [wgpu::LoadOp::Load; 3]);
                    self.kit
                        .set(&mut pass, &self.stroke, uniforms, &self.nothing);
                    let bytes = first as u64 * STROKE..(first + strokes.len()) as u64 * STROKE;
                    pass.set_vertex_buffer(0, instances.slice(bytes));
                    pass.draw(0..42, 0..strokes.len() as u32);
                }
                Act::Carry { from, to, scrape } => {
                    let (base, unit) = match scrape {
                        Some(of) => (of.base, Some(of.wall.w)),
                        None => ([0.0; 3], None),
                    };
                    let [from, to] = [*from, *to].map(|n| sheet_of(&self.sheets, n));
                    let (from, to) = (from?, to?);
                    let [w, h] = to.size();
                    let numbers = [
                        [0.0; 4],
                        [base[0], base[1], base[2], f32::from(scrape.is_some())],
                        [w, h, unit.map_or(1.0, |wall| w / wall), 0.0],
                    ];
                    let uniforms = self.kit.uniforms(queue, numbers.as_flattened())?;
                    let mut pass = fill(encoder, to, [0.0; 4]);
                    self.kit.set(&mut pass, &self.carry, uniforms, &from.images);
                    pass.draw(0..3, 0..1);
                }
                Act::Bake {
                    from,
                    to,
                    go,
                    blade,
                    clocks,
                } => {
                    self.join(*from)?;
                    let to = sheet_of(&self.sheets, *to)?;
                    let [w, h] = to.size();
                    let numbers = [change(*go, *blade, *clocks), [0.0; 4], [w, h, 1.0, 0.0]];
                    let uniforms = self.kit.uniforms(queue, numbers.as_flattened())?;
                    let (_, images) = self.pair.as_ref().context("two sheets to bake")?;
                    let mut pass = fill(encoder, to, [0.0; 4]);
                    self.kit.set(&mut pass, &self.bake, uniforms, images);
                    pass.draw(0..3, 0..1);
                }
            }
        }
        Ok(())
    }

    /// Draws the wall into the frame, after `act` in the same submit.
    pub fn light(&mut self, frame: &mut Frame, view: &View, glow: &Glow) -> anyhow::Result<()> {
        if let Some((next, ..)) = view.next {
            self.join([view.live, next])?;
        }
        let live = sheet_of(&self.sheets, view.live)?;
        let [px, py] = live.size().map(|side| 1.0 / side);
        let (next, change) = match view.next {
            Some((next, go, blade)) => {
                let [x, y] = sheet_of(&self.sheets, next)?.size().map(|side| 1.0 / side);
                ([x, y], change(go, blade, view.clocks))
            }
            None => ([px, py], change(0.0, false, view.clocks)),
        };
        let [w, h] = frame.size.map(|side| side as f32);
        let middle = |r: Rect| [r.x + r.w / 2.0, r.y + r.h / 2.0];
        let (sleeve, words) = (middle(glow.sleeve), middle(glow.words));
        let around = if glow.words.w > 0.0 && glow.words.h > 0.0 {
            [
                glow.words.w * 0.62 + 40.0 * glow.scale,
                glow.words.h * 0.85 + 14.0 * glow.scale,
            ]
        } else {
            [0.0; 2]
        };
        // A driving song's paint stands higher with the bass and answers more.
        let relief =
            (2.9 + mix(1.5, 0.6, glow.calm) * glow.swell) * (glow.unit / 500.0).clamp(0.8, 2.0);
        let answer = mix(0.62, 0.30, glow.calm);
        let [a, b, c, d, e, f] = glow.bands;
        let numbers = [
            [
                sleeve[0],
                sleeve[1],
                glow.sleeve.w / 2.0,
                glow.sleeve.h / 2.0,
            ],
            [words[0], words[1], around[0], around[1]],
            [glow.lamp[0], glow.lamp[1], LAMP, glow.unit],
            change,
            [px, py, next[0], next[1]],
            [w, h, relief, answer],
            [
                glow.glow,
                glow.foot,
                if glow.skip { 2.0 } else { glow.there },
                glow.quiet,
            ],
            [glow.floor[0], glow.floor[1], glow.floor[2], glow.cap],
            [a, b, c, d],
            [e, f, glow.words.w / 2.0, glow.words.h / 2.0],
        ];
        debug_assert!(
            numbers.as_flattened().iter().all(|v| v.is_finite()),
            "{numbers:?}"
        );
        let uniforms = self.kit.uniforms(frame.queue, numbers.as_flattened())?;
        let (look, images) = match (&view.next, &self.pair) {
            (Some(_), Some((_, images))) => (&self.two, images),
            _ => (&self.one, &live.images),
        };
        let mut pass = frame
            .encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("painted wall"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: frame.target,
                    resolve_target: None,
                    ops: wgpu::Operations::default(),
                    depth_slice: None,
                })],
                ..Default::default()
            });
        self.kit.set(&mut pass, look, uniforms, images);
        pass.draw(0..3, 0..1);
        Ok(())
    }

    #[cfg(test)]
    pub fn textures(&self, n: usize) -> [&wgpu::Texture; 3] {
        let sheet = sheet_of(&self.sheets, n).unwrap();
        sheet.parts.each_ref().map(|part| &part.texture)
    }

    fn make(&mut self, n: usize, size: [u32; 2]) {
        let parts = SHEET.map(|format| self.kit.target(size, format));
        // `one` reads the same textures, so the group fits both.
        let views = parts.each_ref().map(|part| &part.view);
        let images = self.kit.images(&self.carry, &views);
        if self.sheets.len() <= n {
            self.sheets.resize_with(n + 1, || None);
        }
        self.sheets[n] = Some(Sheet { parts, images });
    }

    /// The textures of these two sheets in one group, which stays until one of them goes.
    fn join(&mut self, [live, next]: [usize; 2]) -> anyhow::Result<()> {
        if !self
            .pair
            .as_ref()
            .is_some_and(|(pair, _)| *pair == [live, next])
        {
            let (a, b) = (sheet_of(&self.sheets, live)?, sheet_of(&self.sheets, next)?);
            let views: Vec<_> = a
                .parts
                .iter()
                .chain(&b.parts)
                .map(|part| &part.view)
                .collect();
            self.pair = Some(([live, next], self.kit.images(&self.two, &views)));
        }
        Ok(())
    }

    /// The strokes of a song on the card. They go there once.
    fn strokes(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        of: &Arc<Prepared>,
    ) -> wgpu::Buffer {
        match self.songs.iter().position(|song| Arc::ptr_eq(&song.of, of)) {
            Some(at) => self.songs[at..].rotate_left(1),
            None => {
                if self.songs.len() == SONGS {
                    self.songs.remove(0);
                }
                let all = of.ground.iter().chain(&of.plan.strokes);
                let bytes: Vec<u8> = all
                    .flat_map(|stroke| stroke.floats())
                    .flat_map(f32::to_le_bytes)
                    .collect();
                let strokes = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("strokes"),
                    size: (bytes.len() as u64).max(STROKE),
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                queue.write_buffer(&strokes, 0, &bytes);
                self.songs.push(Paints {
                    of: of.clone(),
                    strokes,
                });
            }
        }
        // Only the handle of it is copied.
        self.songs[self.songs.len() - 1].strokes.clone()
    }
}

impl Sheet {
    fn size(&self) -> [f32; 2] {
        let colour = &self.parts[0].texture;
        [colour.width(), colour.height()].map(|side| side as f32)
    }
}

fn sheet_of(sheets: &[Option<Sheet>], n: usize) -> anyhow::Result<&Sheet> {
    sheets
        .get(n)
        .and_then(Option::as_ref)
        .with_context(|| format!("there is no sheet {n}"))
}

/// As `two.wgsl` reads it.
fn change(go: f32, blade: bool, clocks: [f32; 2]) -> [f32; 4] {
    [go, f32::from(blade), clocks[0], clocks[1]]
}

/// A pass over the whole of a sheet, bare in this colour before.
fn fill<'a>(
    encoder: &'a mut wgpu::CommandEncoder,
    sheet: &Sheet,
    colour: [f64; 4],
) -> wgpu::RenderPass<'a> {
    let clear = |[r, g, b, a]: [f64; 4]| wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a });
    let [height, mark] = BARE;
    begin(encoder, sheet, [clear(colour), clear(height), clear(mark)])
}

fn begin<'a>(
    encoder: &'a mut wgpu::CommandEncoder,
    sheet: &Sheet,
    loads: [wgpu::LoadOp<wgpu::Color>; 3],
) -> wgpu::RenderPass<'a> {
    let onto: [_; 3] = std::array::from_fn(|i| {
        Some(wgpu::RenderPassColorAttachment {
            view: &sheet.parts[i].view,
            resolve_target: None,
            ops: wgpu::Operations {
                load: loads[i],
                store: wgpu::StoreOp::Store,
            },
            depth_slice: None,
        })
    });
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("paint"),
        color_attachments: &onto,
        ..Default::default()
    })
}
