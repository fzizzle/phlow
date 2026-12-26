//! Live pictures: images whose pixels our own shader passes draw on the graphics card.
//!
//! The app makes a [`Live`] and paints an ordinary 1x1 image with its [`Live::image_id`]. The
//! renderer owns one [`Slots`] a window, tells it before each frame which pictures the frame
//! shows, and draws the textures it gets back where the images were painted. Everything else,
//! from building in the background to freeing the memory, is decided here.
//! `docs/live-pictures.md` has the whole story.

mod slots;

pub use slots::{Shown, Slots, Wanted, reclaim, take_longest_hold};
pub use wgpu;

use futures::FutureExt;
use std::collections::HashMap;
use std::sync::{
    Arc, LazyLock, Mutex, MutexGuard, PoisonError,
    atomic::{AtomicBool, Ordering},
};

/// What every live picture is drawn into. Colours sRGB-encoded, alpha 1.
pub const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// Image ids from here up belong to live pictures. GPUI counts its own up from 0.
pub const FIRST_ID: usize = usize::MAX - 0xFFFF;

/// The texture index for a reserved image id, or `None` for an ordinary image.
pub fn index_of(image_id: usize) -> Option<u32> {
    (image_id >= FIRST_ID).then_some(image_id as u32)
}

/// Whether a texture index is one that [`index_of`] gave out.
pub fn is_live(texture_index: u32) -> bool {
    texture_index >= FIRST_ID as u32
}

/// Something that draws itself. It lives in one renderer, on one device.
pub trait Picture: Send {
    /// The size to draw at, for a place of this many device pixels. It is stretched to fit.
    fn size(&self, place: [u32; 2]) -> [u32; 2] {
        place
    }

    /// Records passes that end in `frame.target`. `Ok(false)`: the last picture is still right.
    ///
    /// This runs on the window's thread while GPUI holds the app, so it must not call GPUI.
    fn draw(&mut self, frame: &mut Frame<'_>) -> anyhow::Result<bool>;
}

pub struct Frame<'a> {
    pub device: &'a wgpu::Device,
    pub queue: &'a wgpu::Queue,
    pub encoder: &'a mut wgpu::CommandEncoder,
    pub target: &'a wgpu::TextureView,
    pub size: [u32; 2],
    /// The target is new and empty: draw, whatever has or has not changed.
    pub fresh: bool,
}

/// Makes the picture for one renderer. It runs on a thread of its own.
pub type Build = dyn Fn(&wgpu::Device, &wgpu::Queue) -> anyhow::Result<Box<dyn Picture>> + Send + Sync;

/// A shader module, or what the compiler has to say. A module made by the device itself fails
/// too, but its error only says that there was one.
pub fn shader(device: &wgpu::Device, label: &str, wgsl: &str) -> anyhow::Result<wgpu::ShaderModule> {
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let source = wgpu::ShaderSource::Wgsl(wgsl.into());
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some(label), source });
    if let Some(error) = scope.pop().now_or_never().flatten() {
        let info = module.get_compilation_info().now_or_never();
        let said = info.into_iter().flat_map(|info| info.messages).map(|message| message.message);
        let said = said.collect::<Vec<_>>().join("\n");
        anyhow::bail!("{label}: {}", if said.is_empty() { error.to_string() } else { said });
    }
    Ok(module)
}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Waiting,
    Ready,
    /// It is not tried again on this device. Keep painting it all the same: that costs
    /// nothing, and after a lost graphics card it is built anew.
    Failed(String),
}

/// The app's end. Dropping it takes the picture away in every renderer.
pub struct Live(Arc<Shared>);

/// What the app's end and the renderers have in common.
struct Shared {
    index: u32,
    build: Arc<Build>,
    changed: Arc<dyn Fn() + Send + Sync>,
    state: Mutex<State>,
    /// The handle was dropped.
    gone: AtomicBool,
}

static PICTURES: LazyLock<Mutex<Register>> = LazyLock::new(Default::default);

#[derive(Default)]
struct Register {
    next: u16,
    pictures: HashMap<u32, Arc<Shared>>,
}

impl Live {
    /// `changed` is called whenever `state` changes, at the end of every build and by [`wake`]:
    /// ask for a frame each time, also if the state is the same as before. The call comes from
    /// any thread, also inside a frame while GPUI holds the app, so it may only send a message.
    /// No lock is held during it.
    ///
    /// Give each window a `Live` of its own. Its state is that of one window: with two, one of
    /// them would hear that the picture is ready, has failed or is gone when only the other's is.
    pub fn new(build: Arc<Build>, changed: Arc<dyn Fn() + Send + Sync>) -> Self {
        let mut register = lock(&PICTURES);
        assert!(register.pictures.len() < 0xFFFF, "too many live pictures");
        let index = loop {
            let index = FIRST_ID as u32 + u32::from(register.next);
            register.next = register.next.wrapping_add(1);
            if !register.pictures.contains_key(&index) {
                break index;
            }
        };
        let shared = Arc::new(Shared { index, build, changed, state: Mutex::new(State::Waiting), gone: AtomicBool::new(false) });
        register.pictures.insert(index, shared.clone());
        Self(shared)
    }

    pub fn image_id(&self) -> usize {
        FIRST_ID + (self.0.index - FIRST_ID as u32) as usize
    }

    pub fn state(&self) -> State {
        lock(&self.0.state).clone()
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.0.gone.store(true, Ordering::Release);
        lock(&PICTURES).pictures.remove(&self.0.index);
    }
}

/// For a renderer that could not draw until now: has the app ask for a frame.
pub fn wake() {
    let pictures: Vec<_> = lock(&PICTURES).pictures.values().cloned().collect();
    for picture in pictures {
        (picture.changed)();
    }
}

impl Shared {
    fn find(index: u32) -> Option<Arc<Self>> {
        lock(&PICTURES).pictures.get(&index).cloned()
    }

    fn is_gone(&self) -> bool {
        self.gone.load(Ordering::Acquire)
    }

    /// Its picture was freed. The app paints its ground when it shows it again, and need not hear
    /// of it before.
    fn rest(&self) {
        let mut state = lock(&self.state);
        if *state == State::Ready {
            *state = State::Waiting;
        }
    }

    /// The state it had.
    fn replace(&self, state: State) -> State {
        std::mem::replace(&mut *lock(&self.state), state)
    }

    fn set(&self, state: State) {
        if self.replace(state.clone()) != state {
            (self.changed)();
        }
    }
}

/// A panic elsewhere leaves nothing half done in what these locks guard.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
