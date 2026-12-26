//! A window with a live picture that moves, for looks and for numbers. `qa/live.sh` runs it.
//!
//! Space pauses. Options: `--still` asks for no frames, `--bare` puts a plain ground in place
//! of the picture, `--pace N` draws every Nth refresh, `--leave S` removes the picture after S
//! seconds and draws no more, `--hold` has the picture hold textures of 13 and 27 MiB while
//! small images load, `--fail` has a shader that does not compile, `--seconds S` ends it. The
//! last line it prints is JSON with the numbers.

use futures::{StreamExt, channel::mpsc};
use gpui::{
    App, Bounds, Context, Corners, FocusHandle, ImageId, IntoElement, KeyDownEvent, ObjectFit, Render, RenderImage,
    Task, TitlebarOptions, Window, WindowBounds, WindowOptions, canvas, div, img, prelude::*, px, rgb, rgba, size,
};
use phlow_live::{FORMAT, Frame, Live, Picture, State, take_longest_hold, wgpu};
use std::{
    env,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const SHADER: &str = include_str!("proof.wgsl");

/// The song, as far as the picture knows: how much of it has played and since when it plays on.
struct Clock {
    played: Duration,
    since: Option<Instant>,
}

impl Clock {
    fn now(&self) -> f32 {
        (self.played + self.since.map_or(Duration::ZERO, |since| since.elapsed())).as_secs_f32()
    }

    fn toggle(&mut self) {
        match self.since.take() {
            Some(since) => self.played += since.elapsed(),
            None => self.since = Some(Instant::now()),
        }
    }
}

struct Gradient {
    clock: Arc<Mutex<Clock>>,
    pipeline: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    drawn: f32,
    /// What `--hold` holds.
    _ballast: Vec<wgpu::Texture>,
}

impl Gradient {
    fn new(device: &wgpu::Device, shader: &str, hold: bool, clock: Arc<Mutex<Clock>>) -> anyhow::Result<Self> {
        let module = phlow_live::shader(device, "proof", shader)?;
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("proof"),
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
                targets: &[Some(FORMAT.into())],
            }),
            multiview_mask: None,
            cache: None,
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("proof"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("proof"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() }],
        });
        // 2048 pixels of 4 bytes are 8 KiB a row.
        let heights: &[u32] = if hold { &[13 * 128, 27 * 128] } else { &[] };
        let ballast = heights.iter().map(|height| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some("ballast"),
                size: wgpu::Extent3d { width: 2048, height: *height, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        });
        let ballast = ballast.collect();
        Ok(Self { clock, pipeline, uniform, bind_group, drawn: -1.0, _ballast: ballast })
    }
}

impl Picture for Gradient {
    /// At most 4.1 million pixels, which is what the scenes will allow themselves.
    fn size(&self, [w, h]: [u32; 2]) -> [u32; 2] {
        let shrink = (4_100_000.0 / (f64::from(w) * f64::from(h))).sqrt().min(1.0);
        [w, h].map(|side| (f64::from(side) * shrink) as u32)
    }

    fn draw(&mut self, frame: &mut Frame<'_>) -> anyhow::Result<bool> {
        let now = self.clock.lock().unwrap().now();
        if now == self.drawn && !frame.fresh {
            return Ok(false);
        }
        self.drawn = now;
        let bytes: Vec<u8> = [now, 0.0, 0.0, 0.0].into_iter().flat_map(f32::to_le_bytes).collect();
        frame.queue.write_buffer(&self.uniform, 0, &bytes);
        let mut pass = frame.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("proof"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: frame.target,
                resolve_target: None,
                ops: wgpu::Operations::default(),
                depth_slice: None,
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.draw(0..3, 0..1);
        Ok(true)
    }
}

struct Options {
    still: bool,
    bare: bool,
    fail: bool,
    hold: bool,
    pace: u32,
    leave: Option<f32>,
    seconds: Option<f32>,
}

impl Options {
    fn read() -> Self {
        let args: Vec<String> = env::args().skip(1).collect();
        let has = |name: &str| args.iter().any(|arg| arg == name);
        let value = |name: &str| {
            let at = args.iter().position(|arg| arg == name)?;
            Some(args.get(at + 1).and_then(|v| v.parse::<f32>().ok()).unwrap_or_else(|| panic!("{name} needs a number")))
        };
        Self {
            still: has("--still"),
            bare: has("--bare"),
            fail: has("--fail"),
            hold: has("--hold"),
            pace: value("--pace").map_or(1, |n| n.max(1.0) as u32),
            leave: value("--leave"),
            seconds: value("--seconds"),
        }
    }
}

struct Proof {
    options: Options,
    clock: Arc<Mutex<Clock>>,
    live: Option<Live>,
    marker: Option<Arc<RenderImage>>,
    cover: Arc<RenderImage>,
    /// Small covers that load one by one with `--hold`.
    shelf: Vec<Arc<RenderImage>>,
    focus: FocusHandle,
    /// The picture was taken away, and nothing asks for frames any more.
    left: bool,
    due: Option<Instant>,
    timer: Option<Task<()>>,
    refresh: Duration,
    frames: Vec<Instant>,
    /// How many frames were drawn before the picture was ready.
    before: Option<usize>,
    ready: Arc<Mutex<Option<Instant>>>,
    hold_building: Duration,
    holds: Vec<Duration>,
    /// All states of the computer during the run in which GPUI may show fewer frames.
    power_modes: Vec<String>,
    thermal_states: Vec<String>,
}

fn picture(width: u32, height: u32, pixel: impl Fn(u32, u32) -> [u8; 3]) -> RenderImage {
    // GPUI wants blue first.
    let image = image::RgbaImage::from_fn(width, height, |x, y| {
        let [r, g, b] = pixel(x, y);
        image::Rgba([b, g, r, 255])
    });
    RenderImage::new(vec![image::Frame::new(image)])
}

impl Proof {
    fn new(options: Options, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let clock = Arc::new(Mutex::new(Clock { played: Duration::ZERO, since: Some(Instant::now()) }));
        let ready = Arc::new(Mutex::new(None));
        let live = (!options.bare).then(|| {
            let shader = if options.fail { SHADER.replace("in.uv.y + drift", "missing_name") } else { SHADER.into() };
            let (send, mut changes) = mpsc::unbounded();
            let build = {
                let (clock, hold) = (clock.clone(), options.hold);
                move |device: &wgpu::Device, _: &wgpu::Queue| {
                    Ok(Box::new(Gradient::new(device, &shader, hold, clock.clone())?) as Box<dyn Picture>)
                }
            };
            let changed = move || {
                let _ = send.unbounded_send(Instant::now());
            };
            cx.spawn(async move |this, cx| {
                while let Some(at) = changes.next().await {
                    let _ = this.update(cx, |this, cx| this.changed(at, cx));
                }
            })
            .detach();
            Live::new(Arc::new(build), Arc::new(changed))
        });
        let marker = live.as_ref().map(|live| {
            let mut marker = picture(1, 1, |_, _| [30, 30, 40]);
            marker.id = ImageId(live.image_id());
            Arc::new(marker)
        });
        if let Some(seconds) = options.leave {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs_f32(seconds)).await;
                let _ = this.update(cx, |this, cx| {
                    (this.live, this.marker, this.left, this.timer) = (None, None, true, None);
                    cx.notify();
                });
            })
            .detach();
        }
        if let Some(seconds) = options.seconds {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs_f32(seconds)).await;
                let _ = this.update(cx, |this, cx| {
                    this.note_health(cx);
                    this.report();
                    cx.quit();
                });
            })
            .detach();
        }
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let cover = Arc::new(picture(600, 600, |x, y| {
            let ring = (x as f32 - 300.0).hypot(y as f32 - 300.0);
            if ((ring / 40.0) as u32).is_multiple_of(2) { [235, 120, 70] } else { [250, 225, 190] }
        }));
        Self {
            options,
            clock,
            live,
            marker,
            cover,
            shelf: Vec::new(),
            focus,
            left: false,
            due: None,
            timer: None,
            refresh: Duration::ZERO,
            frames: Vec::new(),
            before: None,
            ready,
            hold_building: Duration::ZERO,
            holds: Vec::new(),
            power_modes: Vec::new(),
            thermal_states: Vec::new(),
        }
    }

    fn changed(&mut self, at: Instant, cx: &mut Context<Self>) {
        match self.live.as_ref().map(Live::state) {
            Some(State::Ready) => {
                self.ready.lock().unwrap().get_or_insert(at);
            }
            Some(State::Failed(text)) => eprintln!("live: failed {}", text.split_whitespace().collect::<Vec<_>>().join(" ")),
            _ => {}
        }
        cx.notify();
    }

    fn playing(&self) -> bool {
        !self.options.still && !self.left && self.clock.lock().unwrap().since.is_some()
    }

    /// The next frame, a whole number of refreshes after this one and without drifting.
    fn ask(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.timer = None;
        self.refresh = window.refresh_interval(cx).unwrap_or(Duration::from_nanos(16_666_667));
        if !self.playing() || !window.is_visible() {
            self.due = None;
            return;
        }
        if self.options.pace == 1 {
            let this = cx.weak_entity();
            window.on_next_frame(move |_, cx| {
                let _ = this.update(cx, |_, cx| cx.notify());
            });
            return;
        }
        let (now, interval) = (Instant::now(), self.refresh * self.options.pace);
        let due = match self.due {
            // Something else asked for this frame, and the one planned is still to come.
            Some(due) if due > now => due,
            Some(due) if due + interval > now => due + interval,
            _ => now + interval,
        };
        self.due = Some(due);
        self.timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(due.saturating_duration_since(Instant::now())).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        }));
    }

    /// What the frame before this one has cost the window's thread.
    fn count(&mut self) {
        self.frames.push(Instant::now());
        let hold = take_longest_hold();
        // The first frame with the picture makes its target, which belongs to the building.
        if self.before.is_some_and(|before| self.frames.len() > before + 1) {
            self.holds.push(hold);
        } else {
            self.hold_building = self.hold_building.max(hold);
        }
        if self.before.is_none() && self.ready.lock().unwrap().is_some() {
            self.before = Some(self.frames.len());
        }
    }

    fn note_health(&mut self, cx: &App) {
        let now = [format!("{:?}", cx.power_mode()), format!("{:?}", cx.thermal_state())];
        for (seen, now) in [&mut self.power_modes, &mut self.thermal_states].into_iter().zip(now) {
            if !seen.contains(&now) {
                seen.push(now);
            }
        }
    }

    fn report(&self) {
        let ms = |d: Duration| d.as_secs_f64() * 1e3;
        let at = |sorted: &[f64], part: f64| sorted.get(((sorted.len() as f64 - 1.0) * part).round() as usize).copied();
        let show = |value: Option<f64>| value.map_or("null".into(), |v| format!("{v:.3}"));
        // From the first second on: before it, the window opens.
        let begin = self.frames.first().map(|first| *first + Duration::from_secs(1));
        let steady: Vec<Instant> = self.frames.iter().copied().filter(|at| Some(*at) >= begin).collect();
        let mut gaps: Vec<f64> = steady.windows(2).map(|pair| ms(pair[1] - pair[0])).collect();
        let aim = ms(self.refresh * self.options.pace);
        let mut off: Vec<f64> = gaps.iter().map(|gap| (gap - aim).abs()).collect();
        let mut holds: Vec<f64> = self.holds.iter().copied().map(ms).collect();
        for list in [&mut gaps, &mut off, &mut holds] {
            list.sort_by(f64::total_cmp);
        }
        // How far the last picture lies off the grid that the first steady one began.
        let drift = steady.first().zip(steady.last()).filter(|(first, last)| first != last).map(|(first, last)| {
            let steps = ms(*last - *first) / aim;
            (steps - steps.round()) * aim
        });
        let ready = self.ready.lock().unwrap().zip(self.frames.first().copied()).map(|(at, first)| ms(at.saturating_duration_since(first)));
        if self.ready.lock().unwrap().is_some() {
            println!("live: ready");
        }
        println!(
            "{{\"frames\": {}, \"frames_after_first_second\": {}, \"aim_ms\": {aim:.3}, \"median_ms\": {}, \"p99_ms\": {}, \
             \"p99_off_aim_ms\": {}, \"longest_ms\": {}, \"drift_ms\": {}, \"ready_ms\": {}, \"hold_building_ms\": {:.3}, \
             \"hold_after_median_ms\": {}, \"hold_after_p99_ms\": {}, \"hold_after_longest_ms\": {}, \
             \"power_modes\": {:?}, \"thermal_states\": {:?}}}",
            self.frames.len(),
            steady.len(),
            show(at(&gaps, 0.5)),
            show(at(&gaps, 0.99)),
            show(at(&off, 0.99)),
            show(at(&gaps, 1.0)),
            show(drift),
            show(ready),
            ms(self.hold_building),
            show(at(&holds, 0.5)),
            show(at(&holds, 0.99)),
            show(at(&holds, 1.0)),
            self.power_modes,
            self.thermal_states,
        );
    }
}

impl Render for Proof {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.count();
        if self.frames.len() % 60 == 1 {
            self.note_health(cx);
        }
        if self.options.hold && !self.left && self.shelf.len() < 12 && self.frames[0].elapsed() > Duration::from_secs(1) {
            let shade = self.shelf.len() as u8 * 20;
            self.shelf.push(Arc::new(picture(300, 300, |x, y| [(x / 2) as u8, (y / 2) as u8, shade])));
        }
        self.ask(window, cx);
        let shows = self.live.as_ref().is_some_and(|live| live.state() == State::Ready);
        let ground = self.marker.clone().map(|marker| {
            canvas(
                |_, _, _| {},
                move |bounds: Bounds<_>, _, window: &mut Window, _: &mut App| {
                    let _ = window.paint_image(bounds, bounds, Corners::default(), marker, 0, false);
                },
            )
            .absolute()
            .size_full()
        });
        div()
            .size_full()
            .relative()
            // In place of the picture and not beneath it, where it would only cost time.
            .when(!shows, |ground| ground.bg(rgb(0x1e1e28)))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "space" {
                    this.clock.lock().unwrap().toggle();
                    cx.notify();
                }
            }))
            .children(ground)
            .child(
                div()
                    .absolute()
                    .size_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_4()
                    .text_color(rgb(0xffffff))
                    .child(img(self.cover.clone()).size(px(300.0)).rounded(px(6.0)).object_fit(ObjectFit::Cover))
                    .child(div().text_2xl().child("A made-up song"))
                    .child(div().text_lg().child("Nobody in particular"))
                    .child(div().flex().gap_2().children(self.shelf.iter().map(|cover| img(cover.clone()).size(px(40.0))))),
            )
            .child(div().absolute().bottom_0().left_0().right_0().h(px(72.0)).bg(rgba(0x00000080)))
    }
}

/// Prints every warning and error, for `qa/live.sh` and `qa/macos.sh --live`.
struct Said;

impl log::Log for Said {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::Level::Warn
    }

    fn log(&self, record: &log::Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let text = record.args().to_string();
        if text.starts_with("live:") {
            eprintln!("{text}");
        } else {
            eprintln!("{} {}: {text}", record.level(), record.target());
        }
    }

    fn flush(&self) {}
}

/// The number by which `screencapture` finds the window.
#[cfg(target_os = "macos")]
fn say_window_number(window: &Window) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(RawWindowHandle::AppKit(handle)) = HasWindowHandle::window_handle(window).map(|handle| handle.as_raw()) else {
        return;
    };
    // SAFETY: The view lives as long as the window, and this is the main thread.
    let number: isize = unsafe {
        let view = handle.ns_view.cast::<objc2::runtime::AnyObject>().as_ref();
        let window: *mut objc2::runtime::AnyObject = objc2::msg_send![view, window];
        objc2::msg_send![window, windowNumber]
    };
    println!("live: window {number}");
}

fn main() {
    let _ = log::set_logger(&Said).map(|()| log::set_max_level(log::LevelFilter::Warn));
    let options = Options::read();
    gpui_platform::application().run(move |cx: &mut App| {
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let options_for_window = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(1100.0), px(700.0)), cx))),
            titlebar: Some(TitlebarOptions { title: Some("Live picture".into()), ..Default::default() }),
            app_id: Some("phlow-live-proof".into()),
            inactive_frame_interval: None,
            ..Default::default()
        };
        let opened = cx.open_window(options_for_window, move |window, cx| {
            #[cfg(target_os = "macos")]
            say_window_number(window);
            cx.new(|cx| Proof::new(options, window, cx))
        });
        cx.spawn(async move |cx| {
            if let Err(error) = opened.await {
                eprintln!("no window: {error:#}");
                std::process::exit(1);
            }
            cx.update(|cx| cx.activate(true));
        })
        .detach();
    });
}
