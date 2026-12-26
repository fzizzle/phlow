//! What a renderer and the app can count on, on a real device and without a window.

use phlow_live::{Build, FIRST_ID, Frame, Live, Picture, Slots, State, Wanted, index_of, is_live, shader, wgpu};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
    mpsc,
};
use std::time::Duration;

const RED: wgpu::Color = wgpu::Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 };

/// A device with the limits that GPUI asks for.
fn device() -> (wgpu::Device, wgpu::Queue) {
    futures::executor::block_on(async {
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
                label: Some("live test"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::downlevel_defaults()
                    .using_resolution(adapter.limits())
                    .using_alignment(adapter.limits()),
                memory_hints: wgpu::MemoryHints::MemoryUsage,
                trace: wgpu::Trace::Off,
                experimental_features: wgpu::ExperimentalFeatures::disabled(),
                default_queue: wgpu::QueueDescriptor::default(),
            })
            .await
            .expect("a device")
    })
}

/// What the pictures of a test were asked to do.
#[derive(Default)]
struct Seen {
    built: AtomicUsize,
    draws: AtomicUsize,
    drops: AtomicUsize,
    fresh: Mutex<Vec<bool>>,
}

/// Fills its target with one colour, and only a fresh target.
struct Flat {
    seen: Arc<Seen>,
    shrink: u32,
    fails: Arc<AtomicBool>,
}

impl Picture for Flat {
    fn size(&self, place: [u32; 2]) -> [u32; 2] {
        place.map(|side| side / self.shrink)
    }

    fn draw(&mut self, frame: &mut Frame<'_>) -> anyhow::Result<bool> {
        self.seen.draws.fetch_add(1, SeqCst);
        self.seen.fresh.lock().unwrap().push(frame.fresh);
        anyhow::ensure!(!self.fails.load(SeqCst), "no paint left");
        if frame.fresh {
            frame.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: frame.target,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(RED), store: wgpu::StoreOp::Store },
                    depth_slice: None,
                })],
                ..Default::default()
            });
        }
        Ok(frame.fresh)
    }
}

impl Drop for Flat {
    fn drop(&mut self) {
        self.seen.drops.fetch_add(1, SeqCst);
    }
}

/// One live picture and all that a test wants to know about it.
struct Subject {
    live: Live,
    seen: Arc<Seen>,
    fails: Arc<AtomicBool>,
    changes: mpsc::Receiver<()>,
}

impl Subject {
    fn with(shrink: u32, before: impl Fn() + Send + Sync + 'static) -> Self {
        let (seen, fails) = (Arc::new(Seen::default()), Arc::new(AtomicBool::new(false)));
        let build = {
            let (seen, fails) = (seen.clone(), fails.clone());
            move |_: &wgpu::Device, _: &wgpu::Queue| {
                before();
                seen.built.fetch_add(1, SeqCst);
                Ok(Box::new(Flat { seen: seen.clone(), shrink, fails: fails.clone() }) as Box<dyn Picture>)
            }
        };
        let (live, changes) = live(Arc::new(build));
        Self { live, seen, fails, changes }
    }

    fn new() -> Self {
        Self::with(1, || {})
    }

    fn index(&self) -> u32 {
        index_of(self.live.image_id()).unwrap()
    }

    fn at(&self, place: [u32; 2]) -> Wanted {
        Wanted { index: self.index(), place, visible: true }
    }

    fn counts(&self) -> (usize, usize, usize) {
        (self.seen.built.load(SeqCst), self.seen.draws.load(SeqCst), self.seen.drops.load(SeqCst))
    }
}

fn live(build: Arc<Build>) -> (Live, mpsc::Receiver<()>) {
    let (send, changes) = mpsc::channel();
    let changed = move || {
        let _ = send.send(());
    };
    (Live::new(build, Arc::new(changed)), changes)
}

/// Lets the renderer meet the picture and waits until it is built, or has failed.
fn settle(slots: &mut Slots, gpu: &(wgpu::Device, wgpu::Queue), wanted: &[Wanted], live: &Live, changes: &mpsc::Receiver<()>) {
    slots.draw(&gpu.0, &gpu.1, wanted);
    while live.state() == State::Waiting {
        changes.recv_timeout(Duration::from_secs(20)).expect("a change");
    }
    slots.draw(&gpu.0, &gpu.1, wanted);
}

fn read((device, queue): &(wgpu::Device, wgpu::Queue), texture: &wgpu::Texture) -> Vec<[u8; 4]> {
    let (width, height) = (texture.width(), texture.height());
    let row = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(row * height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None },
        },
        texture.size(),
    );
    queue.submit([encoder.finish()]);
    buffer.slice(..).map_async(wgpu::MapMode::Read, |done| done.unwrap());
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let bytes = buffer.slice(..).get_mapped_range().unwrap();
    bytes
        .chunks_exact(row as usize)
        .flat_map(|line| line[..width as usize * 4].as_chunks::<4>().0)
        .copied()
        .collect()
}

fn all_red(pixels: &[[u8; 4]]) -> bool {
    !pixels.is_empty() && pixels.iter().all(|pixel| *pixel == [255, 0, 0, 255])
}

#[test]
fn it_is_built_elsewhere_and_says_when_it_is_ready() {
    let gpu = device();
    let (go, gate) = mpsc::channel::<()>();
    let gate = Mutex::new(gate);
    let it = Subject::with(1, move || gate.lock().unwrap().recv().unwrap());
    let mut slots = Slots::default();

    slots.draw(&gpu.0, &gpu.1, &[it.at([64, 40])]);
    assert!(slots.shown(it.index()).is_none());
    assert_eq!(it.live.state(), State::Waiting);

    go.send(()).unwrap();
    it.changes.recv_timeout(Duration::from_secs(20)).unwrap();
    assert_eq!(it.live.state(), State::Ready);
    slots.draw(&gpu.0, &gpu.1, &[it.at([64, 40])]);
    let shown = slots.shown(it.index()).expect("a picture");
    assert_eq!((shown.texture.width(), shown.texture.height()), (64, 40));
    assert!(all_red(&read(&gpu, shown.texture)));
}

#[test]
fn nothing_new_means_no_work() {
    let gpu = device();
    let it = Subject::new();
    let mut slots = Slots::default();
    settle(&mut slots, &gpu, &[it.at([64, 40])], &it.live, &it.changes);
    let generation = slots.shown(it.index()).unwrap().generation;
    assert_eq!(slots.submits(), 1);

    assert!(!slots.draw(&gpu.0, &gpu.1, &[it.at([64, 40])]));
    assert_eq!(slots.submits(), 1);
    assert_eq!(*it.seen.fresh.lock().unwrap(), [true, false]);
    let shown = slots.shown(it.index()).unwrap();
    assert_eq!(shown.generation, generation);
    assert!(all_red(&read(&gpu, shown.texture)));
}

#[test]
fn a_new_place_gets_a_new_target() {
    let gpu = device();
    for (shrink, first, second) in [(1, (64, 40), (96, 40)), (2, (32, 20), (48, 20))] {
        let it = Subject::with(shrink, || {});
        let mut slots = Slots::default();
        settle(&mut slots, &gpu, &[it.at([64, 40])], &it.live, &it.changes);
        let shown = slots.shown(it.index()).unwrap();
        assert_eq!((shown.texture.width(), shown.texture.height()), first);
        let generation = shown.generation;

        assert!(slots.draw(&gpu.0, &gpu.1, &[it.at([96, 40])]), "the old target is freed");
        let shown = slots.shown(it.index()).unwrap();
        assert_eq!((shown.texture.width(), shown.texture.height()), second);
        assert!(shown.generation > generation);
        assert_eq!(*it.seen.fresh.lock().unwrap(), [true, true]);
    }
}

#[test]
fn a_picture_that_is_gone_is_freed() {
    let gpu = device();
    let it = Subject::new();
    let mut slots = Slots::default();
    settle(&mut slots, &gpu, &[it.at([64, 40])], &it.live, &it.changes);

    assert!(slots.draw(&gpu.0, &gpu.1, &[]));
    assert_eq!(it.counts(), (1, 1, 1));
    assert!(slots.shown(it.index()).is_none());
    // So that the app paints its ground when it shows the picture again.
    assert_eq!(it.live.state(), State::Waiting);
    assert!(!slots.draw(&gpu.0, &gpu.1, &[]));

    settle(&mut slots, &gpu, &[it.at([64, 40])], &it.live, &it.changes);
    assert!(slots.shown(it.index()).is_some());
    assert_eq!(it.counts(), (2, 2, 1));
}

#[test]
fn a_build_that_nobody_took_is_freed() {
    let gpu = device();
    let it = Subject::new();
    let mut slots = Slots::default();
    slots.draw(&gpu.0, &gpu.1, &[it.at([64, 40])]);
    it.changes.recv_timeout(Duration::from_secs(20)).unwrap();
    assert_eq!(it.live.state(), State::Ready);

    assert!(slots.draw(&gpu.0, &gpu.1, &[]));
    assert_eq!(it.counts(), (1, 0, 1));
    assert_eq!(it.live.state(), State::Waiting);
    assert!(it.changes.try_recv().is_err());
}

/// As after a lost graphics card, when the renderer starts again with new ones.
#[test]
fn dropped_slots_leave_it_waiting() {
    let gpu = device();
    for (fails, left) in [(false, State::Waiting), (true, State::Failed("no paint left".into()))] {
        let it = Subject::new();
        it.fails.store(fails, SeqCst);
        let mut slots = Slots::default();
        settle(&mut slots, &gpu, &[it.at([64, 40])], &it.live, &it.changes);
        assert_eq!(it.live.state() == State::Ready, !fails);
        drop(slots);
        assert_eq!(it.counts().2, 1);
        assert_eq!(it.live.state(), left);
    }
}

#[test]
fn a_faded_picture_is_kept() {
    let gpu = device();
    let it = Subject::new();
    let mut slots = Slots::default();
    settle(&mut slots, &gpu, &[it.at([64, 40])], &it.live, &it.changes);

    assert!(!slots.draw(&gpu.0, &gpu.1, &[Wanted { visible: false, ..it.at([64, 40]) }]));
    assert_eq!(it.counts(), (1, 1, 0));
    slots.draw(&gpu.0, &gpu.1, &[it.at([64, 40])]);
    assert_eq!(*it.seen.fresh.lock().unwrap(), [true, false]);
}

#[test]
fn an_invisible_picture_is_built() {
    let gpu = device();
    let it = Subject::new();
    let mut slots = Slots::default();
    let hidden = Wanted { visible: false, ..it.at([64, 40]) };
    settle(&mut slots, &gpu, &[hidden], &it.live, &it.changes);
    assert_eq!(it.live.state(), State::Ready);
    assert_eq!(it.counts(), (1, 0, 0));
    assert!(slots.shown(it.index()).is_none());

    slots.draw(&gpu.0, &gpu.1, &[it.at([64, 40])]);
    assert_eq!(*it.seen.fresh.lock().unwrap(), [true]);
    assert!(slots.shown(it.index()).is_some());
}

#[test]
fn a_late_build_is_dropped() {
    let gpu = device();
    let (go, gate) = mpsc::channel::<()>();
    let gate = Mutex::new(gate);
    let (begun, begins) = mpsc::channel();
    let it = Subject::with(1, move || {
        begun.send(()).unwrap();
        gate.lock().unwrap().recv().unwrap();
    });
    let mut slots = Slots::default();
    slots.draw(&gpu.0, &gpu.1, &[it.at([64, 40])]);
    begins.recv_timeout(Duration::from_secs(20)).unwrap();
    slots.draw(&gpu.0, &gpu.1, &[]);

    go.send(()).unwrap();
    for _ in 0..2000 {
        if it.counts().2 == 1 {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(it.counts(), (1, 0, 1));
    assert!(it.changes.recv_timeout(Duration::from_millis(50)).is_err());
    assert_eq!(it.live.state(), State::Waiting);
}

#[test]
fn every_window_hears_of_its_own_build() {
    let gpu = device();
    let (go, gate) = mpsc::channel::<()>();
    let gate = Mutex::new(gate);
    let it = Subject::with(1, move || gate.lock().unwrap().recv().unwrap());
    let wanted = [it.at([64, 40])];
    let mut windows = [Slots::default(), Slots::default()];
    for slots in &mut windows {
        slots.draw(&gpu.0, &gpu.1, &wanted);
    }
    for shown in 1..=2 {
        go.send(()).unwrap();
        it.changes.recv_timeout(Duration::from_secs(20)).expect("a call for each build");
        for slots in &mut windows {
            slots.draw(&gpu.0, &gpu.1, &wanted);
        }
        assert_eq!(windows.iter().filter(|slots| slots.shown(it.index()).is_some()).count(), shown);
    }
}

#[test]
fn the_frame_that_takes_a_build_asks_for_a_poll() {
    let gpu = device();
    for works in [true, false] {
        let (live, changes) = live(Arc::new(move |device: &wgpu::Device, queue: &wgpu::Queue| {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d { width: 64, height: 64, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: phlow_live::FORMAT,
                usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(256), rows_per_image: None };
            queue.write_texture(texture.as_image_copy(), &[0; 256 * 64], layout, texture.size());
            anyhow::ensure!(works, "no paint left");
            Ok(Box::new(Flat { seen: Default::default(), shrink: 1, fails: Default::default() }) as Box<dyn Picture>)
        }));
        // Invisible, so that nothing but the build itself can be the reason.
        let wanted = [Wanted { index: index_of(live.image_id()).unwrap(), place: [64, 40], visible: false }];
        let mut slots = Slots::default();
        assert!(!slots.draw(&gpu.0, &gpu.1, &wanted));
        changes.recv_timeout(Duration::from_secs(20)).unwrap();
        assert!(slots.draw(&gpu.0, &gpu.1, &wanted), "works: {works}");
        assert!(!slots.draw(&gpu.0, &gpu.1, &wanted));
    }
}

/// Counts how many of its kind there are, and the most there have been.
struct Counted(Arc<Mutex<(usize, usize)>>);

impl Picture for Counted {
    fn draw(&mut self, _: &mut Frame<'_>) -> anyhow::Result<bool> {
        Ok(false)
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        self.0.lock().unwrap().0 -= 1;
    }
}

#[test]
fn only_what_is_still_wanted_is_built_and_one_at_a_time() {
    let gpu = device();
    let there = Arc::new(Mutex::new((0, 0)));
    let built = Arc::new(AtomicUsize::new(0));
    let (begun, begins) = mpsc::channel();
    let (go, gate) = mpsc::channel::<()>();
    let gate = Arc::new(Mutex::new(gate));
    let pictures: Vec<_> = (0..10)
        .map(|_| {
            let (there, built, begun, gate) = (there.clone(), built.clone(), begun.clone(), gate.clone());
            live(Arc::new(move |_: &wgpu::Device, _: &wgpu::Queue| {
                {
                    let mut there = there.lock().unwrap();
                    there.0 += 1;
                    there.1 = there.1.max(there.0);
                }
                let picture = Counted(there.clone());
                built.fetch_add(1, SeqCst);
                begun.send(()).unwrap();
                gate.lock().unwrap().recv().unwrap();
                Ok(Box::new(picture) as Box<dyn Picture>)
            }))
        })
        .collect();
    let mut slots = Slots::default();
    for (at, (live, _)) in pictures.iter().enumerate() {
        let wanted = Wanted { index: index_of(live.image_id()).unwrap(), place: [64, 40], visible: false };
        slots.draw(&gpu.0, &gpu.1, &[wanted]);
        if at == 0 {
            begins.recv_timeout(Duration::from_secs(20)).unwrap();
        }
    }
    // Time for builds that ought not to begin.
    std::thread::sleep(Duration::from_millis(100));
    for _ in &pictures {
        go.send(()).unwrap();
    }
    let (last, changes) = pictures.last().unwrap();
    changes.recv_timeout(Duration::from_secs(20)).unwrap();
    assert_eq!(last.state(), State::Ready);
    assert_eq!(built.load(SeqCst), 2, "the first, which had begun, and the last");
    assert_eq!(there.lock().unwrap().1, 1, "at once");
}

#[test]
fn dropping_the_handle_takes_it_away() {
    let gpu = device();
    let it = Subject::new();
    let mut slots = Slots::default();
    let wanted = [it.at([64, 40])];
    settle(&mut slots, &gpu, &wanted, &it.live, &it.changes);

    let Subject { live, seen, .. } = it;
    drop(live);
    assert!(slots.draw(&gpu.0, &gpu.1, &wanted));
    assert_eq!(seen.drops.load(SeqCst), 1);
    assert!(slots.shown(wanted[0].index).is_none());
}

/// WGSL that names something it does not have.
const BROKEN: &str = "@vertex fn vs() -> @builtin(position) vec4f { return missing_name; }";

#[test]
fn a_shader_that_does_not_compile_says_why() {
    let gpu = device();
    let (live, changes) = live(Arc::new(|device: &wgpu::Device, _: &wgpu::Queue| {
        shader(device, "lake", BROKEN)?;
        unreachable!()
    }));
    let wanted = [Wanted { index: index_of(live.image_id()).unwrap(), place: [64, 40], visible: true }];
    settle(&mut Slots::default(), &gpu, &wanted, &live, &changes);
    let State::Failed(text) = live.state() else { panic!("{:?}", live.state()) };
    assert!(text.contains("lake") && text.contains("missing_name"), "{text}");
}

#[test]
fn a_broken_shader_fails_alone() {
    let gpu = device();
    let uncaught = Arc::new(AtomicUsize::new(0));
    gpu.0.on_uncaptured_error({
        let uncaught = uncaught.clone();
        Arc::new(move |_: wgpu::Error| {
            uncaught.fetch_add(1, SeqCst);
        })
    });
    let good = Subject::new();
    let (broken, changes) = live(Arc::new(|device: &wgpu::Device, _: &wgpu::Queue| {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("broken"),
            source: wgpu::ShaderSource::Wgsl(BROKEN.into()),
        });
        let _ = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("broken"),
            layout: None,
            vertex: wgpu::VertexState { module: &module, entry_point: None, compilation_options: Default::default(), buffers: &[] },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: None,
            multiview_mask: None,
            cache: None,
        });
        Ok(Box::new(Flat { seen: Default::default(), shrink: 1, fails: Default::default() }))
    }));
    let index = index_of(broken.image_id()).unwrap();
    let wanted = [Wanted { index, place: [64, 40], visible: true }, good.at([64, 40])];
    let mut slots = Slots::default();
    settle(&mut slots, &gpu, &wanted, &broken, &changes);
    settle(&mut slots, &gpu, &wanted, &good.live, &good.changes);

    let State::Failed(text) = broken.state() else { panic!("{:?}", broken.state()) };
    assert!(text.contains("broken"), "{text}");
    assert!(slots.shown(index).is_none());
    assert!(all_red(&read(&gpu, slots.shown(good.index()).unwrap().texture)));
    assert_eq!(uncaught.load(SeqCst), 0);
}

#[test]
fn a_failing_draw_is_not_repeated() {
    let gpu = device();
    let it = Subject::new();
    it.fails.store(true, SeqCst);
    let mut slots = Slots::default();
    settle(&mut slots, &gpu, &[it.at([64, 40])], &it.live, &it.changes);
    assert_eq!(it.live.state(), State::Failed("no paint left".into()));
    for wanted in [&[it.at([64, 40])][..], &[], &[it.at([64, 40])], &[it.at([64, 40])], &[it.at([9, 9])]] {
        slots.draw(&gpu.0, &gpu.1, wanted);
        assert!(slots.shown(it.index()).is_none());
    }
    assert_eq!(it.counts(), (1, 1, 1));
}

#[test]
fn a_panic_while_building_is_a_failure() {
    let gpu = device();
    let it = Subject::with(1, || panic!("the paint ran out"));
    let mut slots = Slots::default();
    settle(&mut slots, &gpu, &[it.at([64, 40])], &it.live, &it.changes);
    let State::Failed(text) = it.live.state() else { panic!("{:?}", it.live.state()) };
    assert!(text.contains("the paint ran out"), "{text}");
}

#[test]
fn a_new_device_builds_it_again() {
    let it = Subject::new();
    for built in 1..=2 {
        let gpu = device();
        let mut slots = Slots::default();
        settle(&mut slots, &gpu, &[it.at([64, 40])], &it.live, &it.changes);
        assert!(all_red(&read(&gpu, slots.shown(it.index()).unwrap().texture)));
        assert_eq!(it.counts().0, built);
    }
}

#[test]
fn ordinary_images_are_not_ours() {
    for id in [0, 1 << 40, FIRST_ID - 1] {
        assert_eq!(index_of(id), None);
    }
    let it = Subject::new();
    assert!(is_live(index_of(it.live.image_id()).unwrap()));
    assert!(!is_live(0));
}

/// What is a mistake here would only show on a Mac otherwise.
#[test]
fn the_shaders_become_metal() {
    use naga::{back::msl, valid};
    for (name, wgsl) in [("proof", include_str!("../examples/proof.wgsl"))] {
        let module = naga::front::wgsl::parse_str(wgsl).unwrap_or_else(|error| panic!("{name}: {error}"));
        let mut validator = valid::Validator::new(valid::ValidationFlags::all(), valid::Capabilities::empty());
        let info = validator.validate(&module).unwrap_or_else(|error| panic!("{name}: {error:?}"));
        let options = msl::Options { lang_version: (2, 4), ..Default::default() };
        let (text, translated) = msl::write_string(&module, &info, &options, &Default::default())
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        for entry in translated.entry_point_names {
            assert!(text.contains(&entry.unwrap_or_else(|error| panic!("{name}: {error}"))));
        }
    }
}
