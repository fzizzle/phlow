//! Phlow's live pictures in this renderer. See README.md and Phlow's docs/live-pictures.md.
//!
//! An image with a reserved id gets a made-up tile that the atlas never sees, so nothing is
//! uploaded, nothing can evict it, and it is always alone in its batch. Its texture comes from
//! [`phlow_live::Slots`], and the ordinary sprite pipeline draws it.

use crate::{WgpuAtlas, WgpuTextureInfo};
use gpui::{
    AtlasKey, AtlasTextureId, AtlasTextureKind, AtlasTile, Bounds, DevicePixels, Point, Scene,
    Size, TileId,
};
use phlow_live::{Slots, Wanted, index_of, is_live};
use smallvec::SmallVec;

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
            size: Size {
                width: DevicePixels(1),
                height: DevicePixels(1),
            },
        },
    })
}

/// The live pictures in a scene, each once, at the largest size it is painted at.
pub(crate) fn wanted(scene: &Scene) -> SmallVec<[Wanted; 2]> {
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

/// The texture behind a sprite: a live picture's, or one of the atlas.
pub(crate) fn texture(
    live: &Slots,
    atlas: &WgpuAtlas,
    id: AtlasTextureId,
) -> Option<WgpuTextureInfo> {
    if !is_live(id.index) {
        return atlas.get_texture_info(id);
    }
    let shown = live.shown(id.index)?;
    Some(WgpuTextureInfo {
        view: shown.view.clone(),
        generation: shown.generation,
    })
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::WgpuHeadlessRenderer;
    use gpui::{
        BorderStyle, ContentMask, Corners, Edges, Hsla, ImageId, PlatformHeadlessRenderer,
        PolychromeSprite, Quad, RenderImageParams, ScaledPixels,
    };
    use phlow_live::{Frame, Live, Picture, State, wgpu};
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::SeqCst},
    };

    /// One colour on the left half and one on the right, at a part of the place's size.
    struct Halves {
        pipeline: wgpu::RenderPipeline,
        shrink: u32,
    }

    impl Halves {
        fn new(device: &wgpu::Device, left: &str, right: &str, shrink: u32) -> Self {
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("halves"),
                source: wgpu::ShaderSource::Wgsl(
                    format!(
                        "struct V {{ @builtin(position) at: vec4f, @location(0) x: f32 }}
                        @vertex fn vs(@builtin(vertex_index) i: u32) -> V {{
                            let p = vec2f(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0);
                            return V(vec4f(p, 0.0, 1.0), p.x);
                        }}
                        @fragment fn fs(v: V) -> @location(0) vec4f {{
                            return vec4f(select(vec3f({left}), vec3f({right}), v.x > 0.0), 1.0);
                        }}"
                    )
                    .into(),
                ),
            });
            let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("halves"),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: None,
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: None,
                    compilation_options: Default::default(),
                    targets: &[Some(phlow_live::FORMAT.into())],
                }),
                multiview_mask: None,
                cache: None,
            });
            Self { pipeline, shrink }
        }
    }

    impl Picture for Halves {
        fn size(&self, place: [u32; 2]) -> [u32; 2] {
            place.map(|side| (side / self.shrink).min(2700))
        }

        fn draw(&mut self, frame: &mut Frame<'_>) -> anyhow::Result<bool> {
            if !frame.fresh {
                return Ok(false);
            }
            let mut pass = frame.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: frame.target,
                    resolve_target: None,
                    ops: Default::default(),
                    depth_slice: None,
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.draw(0..3, 0..1);
            Ok(true)
        }
    }

    const RED: &str = "1.0, 0.0, 0.0";

    fn halves(left: &'static str, right: &'static str, shrink: u32) -> (Live, Arc<AtomicUsize>) {
        let builds = Arc::new(AtomicUsize::new(0));
        let live = Live::new(
            Arc::new({
                let builds = builds.clone();
                move |device: &wgpu::Device, _: &wgpu::Queue| {
                    builds.fetch_add(1, SeqCst);
                    Ok(Box::new(Halves::new(device, left, right, shrink)) as Box<dyn Picture>)
                }
            }),
            Arc::new(|| {}),
        );
        (live, builds)
    }

    fn rect(x: f32, y: f32, width: f32, height: f32) -> Bounds<ScaledPixels> {
        Bounds {
            origin: Point {
                x: ScaledPixels(x),
                y: ScaledPixels(y),
            },
            size: Size {
                width: ScaledPixels(width),
                height: ScaledPixels(height),
            },
        }
    }

    fn quad(bounds: Bounds<ScaledPixels>, color: Hsla) -> Quad {
        Quad {
            order: 0,
            border_style: BorderStyle::Solid,
            bounds,
            content_mask: ContentMask { bounds },
            background: color.into(),
            border_color: color,
            corner_radii: Corners::default(),
            border_widths: Edges::default(),
        }
    }

    /// What `Window::paint_image` puts into the scene.
    fn sprite(
        renderer: &WgpuHeadlessRenderer,
        image_id: usize,
        bounds: Bounds<ScaledPixels>,
    ) -> anyhow::Result<PolychromeSprite> {
        let key = AtlasKey::Image(RenderImageParams {
            image_id: ImageId(image_id),
            frame_index: 0,
        });
        let tile = renderer
            .sprite_atlas()
            .get_or_insert_with(key, &mut || panic!("a live picture was uploaded"))?;
        Ok(PolychromeSprite {
            order: 0,
            pad: 0,
            tile: tile.expect("a made-up tile"),
            grayscale: false.into(),
            opacity: 1.0,
            bounds,
            content_mask: ContentMask { bounds },
            corner_radii: Corners::default(),
        })
    }

    fn scene(paint: impl FnOnce(&mut Scene)) -> Scene {
        let mut scene = Scene::default();
        paint(&mut scene);
        scene.finish();
        scene
    }

    /// Renders until the picture is built or has failed, and once more.
    fn render(
        renderer: &mut WgpuHeadlessRenderer,
        scene: &Scene,
        live: &Live,
    ) -> anyhow::Result<image::RgbaImage> {
        let size = Size {
            width: DevicePixels(100),
            height: DevicePixels(80),
        };
        renderer.render_scene_to_image(scene, size)?;
        while live.state() == State::Waiting {
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        renderer.render_scene_to_image(scene, size)
    }

    #[track_caller]
    fn assert_pixel(image: &image::RgbaImage, x: u32, y: u32, expected: [u8; 3]) {
        let actual = image.get_pixel(x, y).0;
        assert!(
            (0..3).all(|i| actual[i].abs_diff(expected[i]) <= 2),
            "pixel ({x}, {y}) was {actual:?}, expected {expected:?}"
        );
    }

    #[test]
    fn a_live_picture_is_drawn_in_its_place() -> anyhow::Result<()> {
        let mut renderer = WgpuHeadlessRenderer::new()?;
        let (live, _) = halves(RED, RED, 1);
        let red = sprite(&renderer, live.image_id(), rect(10.0, 10.0, 40.0, 30.0))?;
        let scene = scene(|scene| {
            scene.insert_primitive(quad(rect(0.0, 0.0, 100.0, 80.0), gpui::blue()));
            scene.insert_primitive(red);
            scene.insert_primitive(quad(rect(20.0, 20.0, 10.0, 10.0), gpui::green()));
        });
        let image = render(&mut renderer, &scene, &live)?;
        for inside in [(10, 10), (49, 39), (15, 30)] {
            assert_pixel(&image, inside.0, inside.1, [255, 0, 0]);
        }
        for outside in [(9, 10), (50, 39), (10, 40), (80, 70)] {
            assert_pixel(&image, outside.0, outside.1, [0, 0, 255]);
        }
        let on_top = image.get_pixel(25, 25).0;
        assert!(on_top[0] < 3 && on_top[1] > 100, "{on_top:?}");
        Ok(())
    }

    #[test]
    fn it_takes_opacity_and_corners() -> anyhow::Result<()> {
        let mut renderer = WgpuHeadlessRenderer::new()?;
        let (live, _) = halves(RED, RED, 1);
        let mut half = sprite(&renderer, live.image_id(), rect(10.0, 10.0, 40.0, 30.0))?;
        half.opacity = 0.5;
        half.corner_radii = Corners::all(ScaledPixels(10.0));
        let scene = scene(|scene| scene.insert_primitive(half));
        let image = render(&mut renderer, &scene, &live)?;
        assert_pixel(&image, 30, 25, [128, 0, 0]);
        assert_pixel(&image, 10, 10, [0, 0, 0]);
        Ok(())
    }

    #[test]
    fn the_whole_picture_is_shown() -> anyhow::Result<()> {
        let mut renderer = WgpuHeadlessRenderer::new()?;
        let (live, _) = halves("0.0", "1.0", 2);
        let place = sprite(&renderer, live.image_id(), rect(10.0, 10.0, 80.0, 40.0))?;
        let scene = scene(|scene| scene.insert_primitive(place));
        let image = render(&mut renderer, &scene, &live)?;
        assert_pixel(&image, 30, 30, [0, 0, 0]);
        assert_pixel(&image, 70, 30, [255, 255, 255]);
        Ok(())
    }

    #[test]
    fn an_unknown_or_failed_picture_leaves_the_rest() -> anyhow::Result<()> {
        let mut renderer = WgpuHeadlessRenderer::new()?;
        let live = Live::new(
            Arc::new(|_: &wgpu::Device, _: &wgpu::Queue| anyhow::bail!("no paint")),
            Arc::new(|| {}),
        );
        for id in [live.image_id(), usize::MAX] {
            let place = sprite(&renderer, id, rect(10.0, 10.0, 40.0, 30.0))?;
            let scene = scene(|scene| {
                scene.insert_primitive(quad(rect(0.0, 0.0, 100.0, 80.0), gpui::blue()));
                scene.insert_primitive(place);
                scene.insert_primitive(quad(rect(60.0, 60.0, 10.0, 10.0), gpui::red()));
            });
            let image = if id == usize::MAX {
                renderer.render_scene_to_image(
                    &scene,
                    Size {
                        width: DevicePixels(100),
                        height: DevicePixels(80),
                    },
                )?
            } else {
                render(&mut renderer, &scene, &live)?
            };
            assert_pixel(&image, 20, 20, [0, 0, 255]);
            assert_pixel(&image, 65, 65, [255, 0, 0]);
        }
        assert_eq!(live.state(), State::Failed("no paint".into()));
        Ok(())
    }

    #[test]
    fn painted_twice_it_keeps_its_target() -> anyhow::Result<()> {
        let mut renderer = WgpuHeadlessRenderer::new()?;
        let (live, _) = halves(RED, RED, 1);
        let index = index_of(live.image_id()).expect("a reserved id");
        let small = sprite(&renderer, live.image_id(), rect(0.0, 0.0, 40.0, 30.0))?;
        let large = sprite(&renderer, live.image_id(), rect(10.0, 0.0, 80.0, 60.0))?;
        let scene = scene(|scene| {
            scene.insert_primitive(small);
            scene.insert_primitive(large);
        });
        let image = render(&mut renderer, &scene, &live)?;
        assert_pixel(&image, 5, 5, [255, 0, 0]);
        assert_pixel(&image, 85, 55, [255, 0, 0]);
        let shown = renderer.core.live.shown(index).expect("a picture");
        assert_eq!((shown.texture.width(), shown.texture.height()), (80, 60));
        let generation = shown.generation;
        render(&mut renderer, &scene, &live)?;
        let shown = renderer.core.live.shown(index).expect("a picture");
        assert_eq!(shown.generation, generation);
        Ok(())
    }

    #[test]
    fn clearing_the_atlas_does_not_touch_it() -> anyhow::Result<()> {
        let mut renderer = WgpuHeadlessRenderer::new()?;
        let (live, builds) = halves(RED, RED, 1);
        let red = sprite(&renderer, live.image_id(), rect(10.0, 10.0, 40.0, 30.0))?;
        let scene = scene(|scene| scene.insert_primitive(red));
        render(&mut renderer, &scene, &live)?;
        renderer.core.atlas.clear();
        let image = render(&mut renderer, &scene, &live)?;
        assert_pixel(&image, 30, 25, [255, 0, 0]);
        assert_eq!(builds.load(SeqCst), 1);
        Ok(())
    }

    /// What showing a picture costs GPUI's own pass by the card's clock, beside a plain ground.
    /// `SIZE=3840x2160 PACE_MS=16`, and `GPUI_DEVICE_ID` for the card.
    #[cfg(feature = "bench-support")]
    #[test]
    #[ignore = "a measurement"]
    fn what_showing_it_costs() -> anyhow::Result<()> {
        let of = std::env::var("SIZE")?;
        let (w, h) = of.split_once('x').expect("SIZE=3840x2160");
        let size = Size {
            width: DevicePixels(w.parse()?),
            height: DevicePixels(h.parse()?),
        };
        let all = rect(0.0, 0.0, size.width.0 as f32, size.height.0 as f32);
        let pace = std::time::Duration::from_millis(std::env::var("PACE_MS")?.parse()?);
        let mut renderer = WgpuHeadlessRenderer::new()?;
        let (live, _) = halves(RED, RED, 1);
        let picture = sprite(&renderer, live.image_id(), all)?;
        let shown = scene(|scene| scene.insert_primitive(picture));
        let bare = scene(|scene| scene.insert_primitive(quad(all, gpui::red())));
        for (name, scene) in [("live", &shown), ("bare", &bare)].repeat(3) {
            render(&mut renderer, scene, &live)?;
            for _ in 0..300 {
                renderer.render_scene(scene, size)?;
                std::thread::sleep(pace);
            }
            let mut times = renderer.take_gpu_stats()?.frame_times;
            times.sort();
            println!("{name} {of} {pace:?}: median {:?}, 90% {:?}", times[150], times[270]);
        }
        Ok(())
    }
}
