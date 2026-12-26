//! Passes, uniforms and textures.

use phlow_live::wgpu;

use crate::cover::shares;

/// Bytes of one block of uniforms. Every card takes offsets in these steps.
const BLOCK: u64 = 512;
/// Blocks for one draw.
const BLOCKS: u32 = 64;
/// Both stages may read everything.
const STAGES: wgpu::ShaderStages = wgpu::ShaderStages::VERTEX_FRAGMENT;

/// How the numbers of a texture are kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Store {
    /// 0 to 1 in 8 bits.
    Byte,
    /// Floats of 16 bits.
    Half,
}

/// A picture with its mips, ready for the card.
pub struct Levels {
    pub size: [u32; 2],
    pub format: wgpu::TextureFormat,
    pub levels: Vec<Vec<u8>>,
}

impl Levels {
    /// `values` has 1, 2 or 4 channels, by rows. For the mips see [`Rows`].
    pub fn new(size: [u32; 2], channels: usize, values: &[f32], store: Store, mips: bool) -> Self {
        let [w, h] = size.map(|side| side as usize);
        assert_eq!(values.len(), w * h * channels, "values for {w}x{h}");
        let mut rows = Rows::new(size, channels, store, mips);
        values
            .chunks_exact(w * channels)
            .for_each(|row| rows.push(row));
        rows.finish()
    }
}

/// Makes [`Levels`] row by row, so that a large picture never lies in memory as floats. Each point
/// of a mip is the mean of the area it covers: 2x2, and more along an odd side. The last is 1x1.
pub struct Rows {
    channels: usize,
    store: Store,
    made: Levels,
    /// How each level but the last goes into the next.
    mips: Vec<Mip>,
}

struct Mip {
    /// Halves of an odd side would leave out its last line, and more of it at each level.
    columns: Vec<(usize, Vec<f32>)>,
    rows: Vec<(usize, Vec<f32>)>,
    /// Rows of the level above that have come.
    come: usize,
    /// The row that is being summed, and its sums. From the numbers above, not from what was
    /// rounded for the card.
    row: usize,
    sums: Vec<f32>,
}

impl Rows {
    pub fn new(size: [u32; 2], channels: usize, store: Store, mips: bool) -> Self {
        use wgpu::TextureFormat::*;
        let format = match (channels, store) {
            (1, Store::Byte) => R8Unorm,
            (2, Store::Byte) => Rg8Unorm,
            (4, Store::Byte) => Rgba8Unorm,
            (1, Store::Half) => R16Float,
            (2, Store::Half) => Rg16Float,
            (4, Store::Half) => Rgba16Float,
            _ => panic!("no texture has {channels} channels"),
        };
        let bytes = channels * (1 + usize::from(store == Store::Half));
        let [mut w, mut h] = size.map(|side| side as usize);
        let mut levels = vec![Vec::with_capacity(w * h * bytes)];
        let mut steps = Vec::new();
        while mips && (w > 1 || h > 1) {
            let to = [w, h].map(|side| (side / 2).max(1));
            steps.push(Mip {
                columns: shares(w, to[0]),
                rows: shares(h, to[1]),
                come: 0,
                row: 0,
                sums: vec![0.0; to[0] * channels],
            });
            [w, h] = to;
            levels.push(Vec::with_capacity(w * h * bytes));
        }
        Self {
            channels,
            store,
            made: Levels {
                size,
                format,
                levels,
            },
            mips: steps,
        }
    }

    /// The next row, from the top.
    pub fn push(&mut self, row: &[f32]) {
        assert_eq!(row.len(), self.made.size[0] as usize * self.channels);
        self.add(0, row);
    }

    fn add(&mut self, level: usize, row: &[f32]) {
        let bytes = &mut self.made.levels[level];
        match self.store {
            Store::Byte => bytes.extend(row.iter().map(|v| (v * 255.0).round() as u8)),
            Store::Half => bytes.extend(row.iter().flat_map(|&v| half(v).to_le_bytes())),
        }
        let Some(mip) = self.mips.get_mut(level) else {
            return;
        };
        let y = mip.come;
        mip.come += 1;
        // Along an odd side a row can belong to two.
        while let Some(mip) = self.mips.get_mut(level)
            && let Some((first, weights)) = mip.rows.get(mip.row)
            && y >= *first
        {
            let down = weights[y - first];
            let points = mip.sums.chunks_exact_mut(self.channels);
            for ((x, across), point) in mip.columns.iter().zip(points) {
                for (x, across) in (*x..).zip(across) {
                    for (sum, value) in point.iter_mut().zip(&row[x * self.channels..]) {
                        *sum += value * down * across;
                    }
                }
            }
            if y + 1 < first + weights.len() {
                break;
            }
            mip.row += 1;
            let mut sums = std::mem::take(&mut mip.sums);
            self.add(level + 1, &sums);
            sums.fill(0.0);
            self.mips[level].sums = sums;
        }
    }

    pub fn finish(self) -> Levels {
        let [w, h] = self.made.size.map(|side| side as usize);
        let bytes = self.channels * (1 + usize::from(self.store == Store::Half));
        assert_eq!(self.made.levels[0].len(), w * h * bytes, "rows are missing");
        self.made
    }
}

/// A float of 16 bits, held to 65504, the largest there is.
pub fn half(v: f32) -> u16 {
    let v = v.clamp(-65504.0, 65504.0);
    let sign = (v.to_bits() >> 16) as u16 & 0x8000;
    let size = v.abs();
    // Below 2^-14 all steps are 2^-24.
    if size < f32::powi(2.0, -14) {
        return sign | (size * f32::powi(2.0, 24)).round_ties_even() as u16;
    }
    // The exponent counts from 15 in place of 127, and 13 bits are rounded off, half to even.
    let bits = size.to_bits() - (112 << 23);
    let (kept, rest) = (bits >> 13, bits & 0x1FFF);
    let up = rest > 0x1000 || (rest == 0x1000 && kept & 1 == 1);
    sign | (kept + u32::from(up)) as u16
}

/// What all passes of a scene share: group 0 of `kit.wgsl` and the ways to make the rest.
pub struct Kit {
    /// The card shares the computer's memory, which is then scarce. It says nothing of its speed.
    pub shared: bool,
    device: wgpu::Device,
    layout: wgpu::BindGroupLayout,
    group: wgpu::BindGroup,
    uniforms: wgpu::Buffer,
    used: u32,
}

pub struct Look<'a> {
    pub shader: &'a wgpu::ShaderModule,
    pub vertex: &'a str,
    pub fragment: &'a str,
    /// Textures in group 1.
    pub images: usize,
    pub targets: &'a [wgpu::ColorTargetState],
    pub instances: Option<wgpu::VertexBufferLayout<'a>>,
    /// A strip of triangles, not a list.
    pub strip: bool,
}

pub struct Pass {
    pipeline: wgpu::RenderPipeline,
    images: wgpu::BindGroupLayout,
}

pub struct Image {
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
}

impl Kit {
    pub fn new(device: &wgpu::Device) -> Self {
        let sampler = |label, address, filter, mipmap_filter| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some(label),
                address_mode_u: address,
                address_mode_v: address,
                mag_filter: filter,
                min_filter: filter,
                mipmap_filter,
                ..Default::default()
            })
        };
        use wgpu::{AddressMode, FilterMode, MipmapFilterMode};
        let samplers = [
            sampler(
                "clamped",
                AddressMode::ClampToEdge,
                FilterMode::Linear,
                MipmapFilterMode::Linear,
            ),
            sampler(
                "repeated",
                AddressMode::Repeat,
                FilterMode::Linear,
                MipmapFilterMode::Linear,
            ),
            sampler(
                "nearest",
                AddressMode::Repeat,
                FilterMode::Nearest,
                MipmapFilterMode::Nearest,
            ),
        ];
        let size = wgpu::BufferSize::new(BLOCK);
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: STAGES,
            ty,
            count: None,
        };
        let filtering = wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering);
        let block = wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: true,
            min_binding_size: size,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("kit"),
            entries: &[
                entry(0, block),
                entry(1, filtering),
                entry(2, filtering),
                entry(3, filtering),
            ],
        });
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("uniforms"),
            size: BLOCK * u64::from(BLOCKS),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let block = wgpu::BindingResource::Buffer(wgpu::BufferBinding {
            buffer: &uniforms,
            offset: 0,
            size,
        });
        let sampler = |i: usize| wgpu::BindGroupEntry {
            binding: i as u32 + 1,
            resource: wgpu::BindingResource::Sampler(&samplers[i]),
        };
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("kit"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: block,
                },
                sampler(0),
                sampler(1),
                sampler(2),
            ],
        });
        let shared = device.adapter_info().device_type != wgpu::DeviceType::DiscreteGpu;
        Self {
            shared,
            device: device.clone(),
            layout,
            group,
            uniforms,
            used: 0,
        }
    }

    /// `kit.wgsl` stands before the source.
    pub fn shader(&self, source: &str) -> anyhow::Result<wgpu::ShaderModule> {
        phlow_live::shader(
            &self.device,
            "scene",
            &format!("{}{source}", include_str!("kit.wgsl")),
        )
    }

    pub fn pass(&self, look: &Look) -> Pass {
        let image = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: STAGES,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let entries: Vec<_> = (0..look.images as u32).map(image).collect();
        let label = Some(look.fragment);
        let images = self
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label,
                entries: &entries,
            });
        let layout = self
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label,
                bind_group_layouts: &[Some(&self.layout), Some(&images)],
                immediate_size: 0,
            });
        let targets: Vec<_> = look.targets.iter().cloned().map(Some).collect();
        let instances: Vec<_> = look.instances.iter().cloned().map(Some).collect();
        let topology = if look.strip {
            wgpu::PrimitiveTopology::TriangleStrip
        } else {
            wgpu::PrimitiveTopology::TriangleList
        };
        let pipeline = self
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label,
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: look.shader,
                    entry_point: Some(look.vertex),
                    compilation_options: Default::default(),
                    buffers: &instances,
                },
                primitive: wgpu::PrimitiveState {
                    topology,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: look.shader,
                    entry_point: Some(look.fragment),
                    compilation_options: Default::default(),
                    targets: &targets,
                }),
                multiview_mask: None,
                cache: None,
            });
        Pass { pipeline, images }
    }

    /// A texture to draw into and to read from in a later pass.
    pub fn target(&self, size: [u32; 2], format: wgpu::TextureFormat) -> Image {
        // The copies are for tests, which read it back.
        self.image(
            size,
            1,
            format,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        )
    }

    /// It can be written again later with `queue.write_texture`.
    pub fn upload(&self, queue: &wgpu::Queue, levels: &Levels) -> Image {
        let count = levels.levels.len() as u32;
        let image = self.image(
            levels.size,
            count,
            levels.format,
            wgpu::TextureUsages::COPY_DST,
        );
        for (level, bytes) in (0..).zip(&levels.levels) {
            let [width, height] = levels.size.map(|side| (side >> level).max(1));
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    mip_level: level,
                    ..image.texture.as_image_copy()
                },
                bytes,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bytes.len() as u32 / height),
                    rows_per_image: None,
                },
                wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
            );
        }
        image
    }

    fn image(
        &self,
        size: [u32; 2],
        levels: u32,
        format: wgpu::TextureFormat,
        usage: wgpu::TextureUsages,
    ) -> Image {
        let [width, height] = size;
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("scene"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: usage | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = texture.create_view(&Default::default());
        Image { texture, view }
    }

    /// The textures of a pass from binding 0. Make it once a change of textures, not a picture.
    pub fn images(&self, pass: &Pass, views: &[&wgpu::TextureView]) -> wgpu::BindGroup {
        let entry = |(binding, view)| wgpu::BindGroupEntry {
            binding,
            resource: wgpu::BindingResource::TextureView(view),
        };
        let entries: Vec<_> = (0..).zip(views.iter().copied()).map(entry).collect();
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("images"),
            layout: &pass.images,
            entries: &entries,
        })
    }

    /// Once a draw, before its first `uniforms`: all blocks are free again.
    pub fn begin(&mut self) {
        self.used = 0;
    }

    /// Writes the next block and gives its offset for `set`. Every block keeps its values until
    /// the submit, so a pass can run twice with different ones.
    pub fn uniforms(&mut self, queue: &wgpu::Queue, values: &[f32]) -> anyhow::Result<u32> {
        anyhow::ensure!(
            values.len() as u64 * 4 <= BLOCK,
            "{} uniforms do not fit a block",
            values.len()
        );
        anyhow::ensure!(
            self.used < BLOCKS,
            "more than {BLOCKS} blocks of uniforms in one draw"
        );
        let offset = self.used * BLOCK as u32;
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        queue.write_buffer(&self.uniforms, u64::from(offset), &bytes);
        self.used += 1;
        Ok(offset)
    }

    pub fn set(
        &self,
        rp: &mut wgpu::RenderPass,
        pass: &Pass,
        uniforms: u32,
        images: &wgpu::BindGroup,
    ) {
        rp.set_pipeline(&pass.pipeline);
        rp.set_bind_group(0, &self.group, &[uniforms]);
        rp.set_bind_group(1, images, &[]);
    }
}

/// The size to draw at: `quality` times the place's area, or times `most` if that is smaller. At
/// least 1x1.
pub fn fit(place: [u32; 2], most: f32, quality: f32) -> [u32; 2] {
    let [w, h] = place.map(|side| f64::from(side.max(1)));
    let shrink = (f64::from(quality) * (f64::from(most) / (w * h)).min(1.0)).sqrt();
    [w, h].map(|side| ((side * shrink) as u32).max(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_floats() {
        let known = [
            (1.0, 0x3C00),
            (-2.0, 0xC000),
            (0.5, 0x3800),
            (0.0, 0),
            (1e6, 0x7BFF),
            (-1e6, 0xFBFF),
        ];
        let small = [
            (f32::powi(2.0, -24), 1),
            (f32::powi(2.0, -14), 0x0400),
            (0.1, 0x2E66),
            (1e-9, 0),
            (2047.5, 0x6800),
        ];
        for (v, bits) in known.into_iter().chain(small) {
            assert_eq!(half(v), bits, "{v}");
        }
    }

    #[test]
    fn mips_are_means() {
        // 3x2: the odd column counts as much as the others.
        let levels = Levels::new(
            [3, 2],
            1,
            &[0.0, 1.0, 9.0, 2.0, 3.0, 9.0],
            Store::Half,
            true,
        );
        assert_eq!(levels.format, wgpu::TextureFormat::R16Float);
        assert_eq!(levels.levels.len(), 2);
        assert_eq!(levels.levels[1], half(4.0).to_le_bytes());
        // Its middle row belongs to both rows of the mip.
        let odd = Levels::new([1, 5], 1, &[1.0, 2.0, 3.0, 4.0, 5.0], Store::Half, true);
        let means = [1.8, 4.2].map(|v| half(v).to_le_bytes()).concat();
        assert_eq!(odd.levels[1], means);
        assert_eq!(odd.levels[2], half(3.0).to_le_bytes());
        let one = Levels::new([2, 1], 2, &[0.0, 1.0, 1.0, 0.0], Store::Byte, false);
        assert_eq!(one.levels, [[0, 255, 255, 0]]);
    }
}
