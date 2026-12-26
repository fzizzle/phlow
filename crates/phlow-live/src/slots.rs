//! One renderer's pictures: build, draw, resize, fail, free.

use crate::{FORMAT, Frame, Picture, Shared, State, lock};
use futures::FutureExt;
use std::{
    any::Any,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

/// A renderer's end: one per window and device.
#[derive(Default)]
pub struct Slots {
    slots: Vec<Slot>,
    submits: u64,
}

/// A picture that a frame shows, once a frame however often it is painted.
/// `visible: false` (opacity 0, as in a fade) builds and keeps the picture but does not draw it.
#[derive(Clone, Copy)]
pub struct Wanted {
    pub index: u32,
    pub place: [u32; 2],
    pub visible: bool,
}

pub struct Shown<'a> {
    pub texture: &'a wgpu::Texture,
    pub view: &'a wgpu::TextureView,
    /// Differs between any two targets, also those of different pictures.
    pub generation: u64,
}

struct Slot {
    live: Arc<Shared>,
    stage: Stage,
}

enum Stage {
    Building(Building),
    Ready { picture: Box<dyn Picture>, target: Option<Target> },
    /// Kept without anything on the card until the handle is dropped, so that it is not tried again.
    Failed,
}

struct Target {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    generation: u64,
    drawn: bool,
}

/// The renderer's hold on a build that runs on another thread.
struct Building(Arc<Mutex<Build>>);

enum Build {
    Running,
    Done(Box<dyn Picture>),
    Failed,
    /// The slot is gone: nobody waits for the result.
    Unwanted,
}

impl Slots {
    /// Draws the wanted pictures that have something new and frees those no longer wanted.
    /// Submits its own work, and nothing at all when nothing changed. True: something was freed
    /// or built, and after its next submit the caller has to poll the device until its queue is
    /// empty to get the memory back.
    pub fn draw(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, wanted: &[Wanted]) -> bool {
        if self.slots.is_empty() && wanted.is_empty() {
            return false;
        }
        let start = Instant::now();
        let mut freed = false;
        let mut gone = Vec::new();
        self.slots.retain(|slot| {
            let failed = matches!(slot.stage, Stage::Failed);
            let keep = !slot.live.is_gone() && (failed || wanted.iter().any(|w| w.index == slot.live.index));
            if !keep && !failed {
                freed = true;
                gone.push(slot.live.clone());
            }
            keep
        });
        // Not before the slots are dropped, as until then a build may still say that it is ready.
        for live in gone {
            live.rest();
        }
        for wanted in wanted {
            match self.slots.iter_mut().find(|slot| slot.live.index == wanted.index) {
                Some(slot) => freed |= slot.draw(device, queue, wanted, &mut self.submits),
                None => self.slots.extend(Shared::find(wanted.index).map(|live| Slot::new(live, device, queue))),
            }
        }
        LONGEST_HOLD.fetch_max(start.elapsed().as_nanos() as u64, Relaxed);
        freed
    }

    /// How often it has submitted work, for tests and measurements.
    pub fn submits(&self) -> u64 {
        self.submits
    }

    /// The picture as last drawn, or `None` as long as there is none.
    pub fn shown(&self, index: u32) -> Option<Shown<'_>> {
        let slot = self.slots.iter().find(|slot| slot.live.index == index)?;
        match &slot.stage {
            Stage::Ready { target: Some(target), .. } if target.drawn => {
                Some(Shown { texture: &target.texture, view: &target.view, generation: target.generation })
            }
            _ => None,
        }
    }
}

impl Drop for Slots {
    /// As in `draw`: the slots go first, since until then a build may still say that it is ready.
    fn drop(&mut self) {
        let lives: Vec<_> = self.slots.iter().map(|slot| slot.live.clone()).collect();
        self.slots.clear();
        for live in lives {
            live.rest();
        }
    }
}

impl Slot {
    fn new(live: Arc<Shared>, device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        live.set(State::Waiting);
        let build = Arc::new(Mutex::new(Build::Running));
        let work = {
            let (live, build) = (live.clone(), build.clone());
            let (device, queue) = (device.clone(), queue.clone());
            move || {
                // One build at a time for the whole app, so that quick changes between pictures
                // do not pile up on the card.
                static TURN: Mutex<()> = Mutex::new(());
                let turn = lock(&TURN);
                if matches!(*lock(&build), Build::Unwanted) {
                    return;
                }
                let (built, state) = match guarded(&device, || (live.build)(&device, &queue)) {
                    Ok(picture) => (Build::Done(picture), State::Ready),
                    Err(error) => (Build::Failed, State::Failed(error)),
                };
                let mut place = lock(&build);
                if matches!(*place, Build::Unwanted) {
                    drop(place);
                    drop(built);
                    // What it uploaded waits for a submit, and the next frame may be far away.
                    let _ = guarded(&device, || Ok(queue.submit([])));
                    reclaim(&device);
                    return;
                }
                *place = built;
                // Before anybody can take the build, or this would overwrite what they say of it.
                live.replace(state);
                drop(place);
                drop(turn);
                // Also when another window's build had the same result: this one is new to its own.
                (live.changed)();
            }
        };
        let stage = match std::thread::Builder::new().name("live-picture".into()).spawn(work) {
            Ok(_) => Stage::Building(Building(build)),
            Err(error) => {
                live.set(State::Failed(format!("no thread to build it on: {error}")));
                Stage::Failed
            }
        };
        Self { live, stage }
    }

    /// True if something was freed, or if a build has ended: what it uploaded from is free after
    /// the next submit.
    fn draw(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, wanted: &Wanted, submits: &mut u64) -> bool {
        let mut ended = false;
        if let Stage::Building(building) = &self.stage {
            self.stage = match building.take() {
                Some(Build::Done(picture)) => Stage::Ready { picture, target: None },
                Some(_) => Stage::Failed,
                None => return false,
            };
            ended = true;
        }
        let Stage::Ready { picture, target } = &mut self.stage else { return ended };
        if !wanted.visible {
            return ended;
        }
        match draw(picture.as_mut(), target, device, queue, wanted.place, submits) {
            Ok(freed) => freed || ended,
            Err(error) => {
                self.stage = Stage::Failed;
                self.live.set(State::Failed(error));
                true
            }
        }
    }
}

fn draw(
    picture: &mut dyn Picture,
    kept: &mut Option<Target>,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    place: [u32; 2],
    submits: &mut u64,
) -> Result<bool, String> {
    let mut freed = false;
    let commands = guarded(device, || {
        let most = device.limits().max_texture_dimension_2d;
        let size = picture.size(place).map(|side| side.clamp(1, most));
        if kept.as_ref().is_none_or(|target| [target.texture.width(), target.texture.height()] != size) {
            freed = kept.take().is_some();
            *kept = Some(Target::new(device, size));
        }
        let target = kept.as_mut().expect("made above");
        let fresh = !target.drawn;
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("live picture") });
        let drawn = picture.draw(&mut Frame { device, queue, encoder: &mut encoder, target: &target.view, size, fresh })?;
        anyhow::ensure!(drawn || !fresh, "it left a new target empty");
        target.drawn = true;
        Ok(drawn.then(|| encoder.finish()))
    })?;
    if let Some(commands) = commands {
        *submits += 1;
        guarded(device, || Ok(queue.submit([commands])))?;
    }
    Ok(freed)
}

impl Target {
    fn new(device: &wgpu::Device, [width, height]: [u32; 2]) -> Self {
        static GENERATION: AtomicU64 = AtomicU64::new(1);
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("live picture"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = texture.create_view(&Default::default());
        Self { texture, view, generation: GENERATION.fetch_add(1, Relaxed), drawn: false }
    }
}

impl Building {
    /// The result, once there is one.
    fn take(&self) -> Option<Build> {
        let mut build = lock(&self.0);
        match &*build {
            Build::Running => None,
            _ => Some(std::mem::replace(&mut *build, Build::Unwanted)),
        }
    }
}

impl Drop for Building {
    fn drop(&mut self) {
        *lock(&self.0) = Build::Unwanted;
    }
}

/// Runs a piece of work so that whatever goes wrong in it, a panic and errors of the card
/// included, comes back as a text and reaches nobody else. The scopes hold for this thread only.
fn guarded<T>(device: &wgpu::Device, work: impl FnOnce() -> anyhow::Result<T>) -> Result<T, String> {
    use wgpu::ErrorFilter::{Internal, OutOfMemory, Validation};
    let scopes = [Validation, OutOfMemory, Internal].map(|filter| device.push_error_scope(filter));
    let result = catch_unwind(AssertUnwindSafe(work));
    // The first one pushed is the last one to pop. What the card says explains more than what
    // the work made of it.
    let error = scopes.into_iter().rev().filter_map(|scope| scope.pop().now_or_never().flatten()).last();
    match (error, result) {
        (Some(error), _) => Err(error.to_string()),
        (None, Ok(result)) => result.map_err(|error| format!("{error:#}")),
        (None, Err(panic)) => Err(format!("it panicked: {}", said(panic.as_ref()))),
    }
}

fn said(panic: &(dyn Any + Send)) -> &str {
    let text = panic.downcast_ref::<&str>().copied();
    text.or_else(|| panic.downcast_ref::<String>().map(String::as_str)).unwrap_or("no message")
}

/// Polls until the card is done with all that was submitted, which gives freed memory back.
/// It sleeps in between, so it belongs on a thread of its own. After a second it leaves the rest
/// to the frames that keep the card so busy: each of their submits gives memory back too.
pub fn reclaim(device: &wgpu::Device) {
    for _ in 0..100 {
        // On a lost device wgpu panics here.
        match catch_unwind(AssertUnwindSafe(|| device.poll(wgpu::PollType::Poll))) {
            Ok(Ok(status)) if !status.is_queue_empty() => std::thread::sleep(Duration::from_millis(10)),
            _ => break,
        }
    }
}

static LONGEST_HOLD: AtomicU64 = AtomicU64::new(0);

/// For measurements: the longest that one [`Slots::draw`] has held its thread since the last call.
pub fn take_longest_hold() -> Duration {
    Duration::from_nanos(LONGEST_HOLD.swap(0, Relaxed))
}
