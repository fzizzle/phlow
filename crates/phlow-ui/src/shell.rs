//! The UI's entry point. The app crate supplies plain values and channel
//! endpoints in [`UiInputs`]; this module owns `application().run`, the window
//! options and every window callback.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Instant;

use crossbeam_channel::{Receiver, Sender};
use gpui::{
    App, AppContext, Bounds, KeyBinding, TextRenderingMode, TitlebarOptions, WindowBounds, WindowDecorations,
    WindowOptions, px, size,
};
use gpui_platform::application;
use phlow_audio::{AudioCmd, AudioEvent, AudioHandle};
use phlow_library::{LibraryEvent, LibraryHandle, Snapshot};
use phlow_theme::Theme;

use crate::experiments::Experiments;
use crate::flat::Finish;
use crate::player::SavedVolume;
use crate::root::{FocusNext, FocusPrev, Paced, PhlowRoot};
use crate::settings::SettingsInputs;
use crate::state::SavedBrowse;

/// The newest snapshot, readable from other threads (MPRIS). The UI
/// swaps it under a short write lock whenever a snapshot arrives.
pub type SharedSnapshot = Arc<RwLock<Arc<Snapshot>>>;

/// An empty shared snapshot for startup.
pub fn empty_shared_snapshot() -> SharedSnapshot {
    Arc::new(RwLock::new(Arc::new(Snapshot::from_parts(vec![], vec![], vec![], 0))))
}

/// The configured motion preference. `System` follows the desktop's setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum MotionPref {
    #[default]
    System,
    Full,
    Reduced,
}

/// Whether animations are reduced, given what the user configured and what the
/// desktop's settings say, where they say anything. `System` follows those, and
/// means full motion without them.
pub fn reduced_motion(pref: MotionPref, portal: Option<bool>) -> bool {
    match pref {
        MotionPref::Reduced => true,
        MotionPref::Full => false,
        MotionPref::System => portal.unwrap_or(false),
    }
}

/// Settings of a run that measures.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct BenchSettings {
    /// How long a pose that measures goes on; ten seconds without it.
    pub seconds: Option<f32>,
}

/// Everything the UI needs from the app.
pub struct UiInputs {
    pub library: LibraryHandle,
    pub library_events: Receiver<LibraryEvent>,
    pub audio: AudioHandle,
    pub audio_events: Receiver<AudioEvent>,
    /// What stands in `config.toml`, and the ends of the channels to its keeper.
    pub settings: SettingsInputs,
    pub shared: SharedSnapshot,
    /// Requested window size in logical pixels.
    pub viewport: (f32, f32),
    /// The configured music folders, for the empty-library message.
    pub roots: Vec<PathBuf>,
    /// The theme for the first frame.
    pub theme: Arc<Theme>,
    pub motion: MotionPref,
    /// What the desktop says about reduced motion, at first and whenever that
    /// changes: `None` where it says nothing.
    pub portal: Receiver<Option<bool>>,
    /// The commands that media keys and other programs have given the engine.
    pub media: Receiver<AudioCmd>,
    /// Whether the machine runs on its battery, where the listening scenes move at 30 pictures a
    /// second. Asked for each of them, so it has to be cheap.
    pub on_battery: fn() -> bool,
    /// The volume to start with.
    pub volume: SavedVolume,
    /// Gets the volume whenever the user has settled on another one.
    pub save_volume: Sender<SavedVolume>,
    /// Where the last run was in the library, to open there.
    pub browse: Option<SavedBrowse>,
    /// Gets the place whenever it is another one and stays so.
    pub save_browse: Sender<SavedBrowse>,
    /// The experiments that were chosen, and whether they are on.
    pub experiments: Experiments,
    /// Gets them whenever they change.
    pub save_experiments: Sender<Experiments>,
    /// What the surfaces are made of.
    pub finish: Finish,
    /// Gets it whenever it changes.
    pub save_finish: Sender<Finish>,
    /// Done at the end, once everything to remember is sent, where the process ends inside
    /// [`run`]: on a Mac.
    pub at_quit: Option<Box<dyn FnOnce()>>,
    /// Process start, for startup timing.
    pub started: Instant,
    /// A deterministic state for screenshots (`rest`).
    pub pose: Option<String>,
    pub bench: Option<BenchSettings>,
}

/// How the UI ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UiExit {
    /// The window was closed.
    Closed,
    /// The window could not open, and why.
    Failed(String),
}

/// The keys that are GPUI's to take. All others come to `PhlowRoot::on_key`.
pub(crate) fn key_bindings() -> [KeyBinding; 2] {
    [KeyBinding::new("tab", FocusNext, None), KeyBinding::new("shift-tab", FocusPrev, None)]
}

/// Opens the window and runs the UI until it closes. Without a window it prints
/// why, quits and returns [`UiExit::Failed`].
pub fn run(inputs: UiInputs) -> UiExit {
    let exit: Arc<Mutex<UiExit>> = Arc::new(Mutex::new(UiExit::Closed));
    let outcome = exit.clone();
    let (w, h) = inputs.viewport;
    application().run(move |cx: &mut App| {
        // GPUI's subpixel text has no filter and leaves coloured edges on every
        // stem. At this density plain grey edges are sharper, and they are what
        // the design was drawn with.
        cx.set_text_rendering_mode(TextRenderingMode::Grayscale);
        // One at a time: a line shaped meanwhile waits for one face at most.
        let (text, faces) = (cx.text_system().clone(), crate::text::faces(&inputs.theme));
        cx.background_executor()
            .spawn(async move { faces.into_iter().for_each(|face| text.prewarm_fonts(&[face])) })
            .detach();
        cx.bind_keys(key_bindings());
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let bounds = Bounds::centered(None, size(px(w), px(h)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("Phlow".into()),
                appears_transparent: cfg!(target_os = "macos"),
                ..Default::default()
            }),
            app_id: Some("phlow".into()),
            window_decorations: Some(WindowDecorations::Server),
            window_min_size: Some(size(px(320.0), px(400.0))),
            focus: true,
            show: true,
            // GPUI draws a window without focus at 30 fps. The covers are often
            // scrolled while another window has the keyboard, and an idle
            // window asks for no frames anyway.
            inactive_frame_interval: None,
            ..Default::default()
        };
        // Without a display server GPUI opens a window nobody can see.
        let opened = if cx.compositor_name() == "headless" {
            Err("no display server (neither WAYLAND_DISPLAY nor DISPLAY is set)".to_owned())
        } else {
            Ok(cx.open_window(options, move |window, cx| {
                let root = cx.new(|cx| PhlowRoot::new(window, cx, inputs));
                cx.new(|cx| Paced::new(root, cx))
            }))
        };
        // A quit before the event loop runs is lost, so the failure is handled on it.
        cx.spawn(async move |cx| {
            let why = match opened {
                Ok(window) => match window.await {
                    Ok(_) => return,
                    Err(e) => format!("{e:#}"),
                },
                Err(why) => why,
            };
            eprintln!("phlow: could not open the window: {why}");
            *outcome.lock().unwrap_or_else(|p| p.into_inner()) = UiExit::Failed(why);
            cx.update(|cx| cx.quit());
        })
        .detach();
        cx.activate(true);
    });
    exit.lock().map(|e| e.clone()).unwrap_or(UiExit::Closed)
}
