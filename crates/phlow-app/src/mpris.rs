//! The MPRIS service: media keys and players on the session bus.
//!
//! One thread reads the engine's events into [`NowPlaying`] and tells the bus
//! what changed. `Position` is computed when it is asked for. Covers are
//! written on a second thread, into this run's own folder. The bus gets
//! [`BUS_LIMIT`] to connect and to take each signal: one that stops answering
//! is given up, and the app goes on without media keys.

mod bus;
mod covers;
mod now_playing;

use std::fmt;
use std::path::PathBuf;
use std::sync::{Arc, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, at, bounded, never, select, unbounded};
use image::RgbaImage;
use phlow_audio::{AudioCmd, AudioEvent, AudioHandle};
use phlow_library::{ArtStore, CoverKey, VariantSize};
use phlow_ui::SharedSnapshot;

use crate::inhibit::{BUS_LIMIT, join_by};
use bus::{Bus, Player};
use covers::{CoverFolder, ExportedCover};
use now_playing::NowPlaying;

pub use covers::MAX_EXPORTED_COVERS;
pub use now_playing::DETAILS_LIMIT;

/// Bus name suffix registered as `org.mpris.MediaPlayer2.phlow`. A second
/// Phlow adds `.instance<pid>` to it.
pub const BUS_NAME_SUFFIX: &str = "phlow";

/// What can keep the MPRIS service from running.
#[derive(Debug)]
pub enum MprisError {
    /// The session bus is missing or refused. Only ever logged: the bus is
    /// connected after the start has returned.
    Bus(zbus::Error),
    /// The session bus does not answer. Only ever logged.
    Silent,
    Thread(std::io::Error),
}

impl fmt::Display for MprisError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MprisError::Bus(e) => write!(f, "D-Bus error: {e}"),
            MprisError::Silent => write!(f, "the session bus does not answer"),
            MprisError::Thread(e) => write!(f, "could not spawn MPRIS thread: {e}"),
        }
    }
}

impl std::error::Error for MprisError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            MprisError::Bus(e) => Some(e),
            MprisError::Silent => None,
            MprisError::Thread(e) => Some(e),
        }
    }
}

/// Handle to a running MPRIS service thread.
///
/// Dropping it stops the service, which releases the bus name and removes this
/// run's covers; call [`Self::detach`] to keep it running until the audio
/// engine shuts down.
pub struct MprisHandle {
    stop: Option<Sender<()>>,
    thread: Option<JoinHandle<()>>,
    name: Receiver<String>,
}

impl MprisHandle {
    /// Stops the service and waits for it, up to 2 s.
    pub fn stop(mut self) {
        self.shutdown();
    }

    /// Leaves the MPRIS thread running until the audio engine closes its event stream.
    pub fn detach(mut self) {
        // Closing the channel without a message tells the thread that nobody will stop it.
        self.stop = None;
        self.thread = None;
    }

    /// Test support: the bus name once there is one, or `None` when there will not be.
    #[doc(hidden)]
    pub fn bus_name(&self, wait: Duration) -> Option<String> {
        self.name.recv_timeout(wait).ok()
    }

    /// Test support: whether the service still runs.
    #[doc(hidden)]
    pub fn is_running(&self) -> bool {
        self.thread.as_ref().is_some_and(|t| !t.is_finished())
    }

    pub(crate) fn ask_to_stop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }

    /// Waits for the service, up to `until`.
    pub(crate) fn wait(&mut self, until: Instant) {
        if let Some(thread) = self.thread.take() {
            join_by(until, thread);
        }
    }

    fn shutdown(&mut self) {
        self.ask_to_stop();
        self.wait(Instant::now() + BUS_LIMIT);
    }
}

impl Drop for MprisHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Spawns the MPRIS service on its own thread, subscribing to `audio` events.
///
/// Returns at once. A bus that is missing or does not answer is logged once,
/// and the app goes on without it. `art` is the data folder that holds `art.db`.
/// Each command that is accepted from the bus goes to `commands`, if there is
/// room, and then to the engine.
pub fn spawn_mpris(
    audio: AudioHandle,
    snapshot: SharedSnapshot,
    art: PathBuf,
    commands: Sender<AudioCmd>,
) -> Result<(), MprisError> {
    spawn_mpris_handle(audio, snapshot, art, commands).map(MprisHandle::detach)
}

/// Like [`spawn_mpris`], and returns a handle that stops the service.
pub fn spawn_mpris_handle(
    audio: AudioHandle,
    snapshot: SharedSnapshot,
    art: PathBuf,
    commands: Sender<AudioCmd>,
) -> Result<MprisHandle, MprisError> {
    let mut store = None;
    let load = move |key| {
        if store.is_none() {
            store = ArtStore::open(&art).ok();
        }
        store.as_ref()?.variant(key, VariantSize::S512).ok()?
    };
    spawn_mpris_with_covers(audio, snapshot, load, commands, DETAILS_LIMIT)
}

/// Test support: [`spawn_mpris_handle`] with covers from `load`, for which a new song waits up to
/// `details_limit`.
#[doc(hidden)]
pub fn spawn_mpris_with_covers(
    audio: AudioHandle,
    snapshot: SharedSnapshot,
    load: impl FnMut(CoverKey) -> Option<RgbaImage> + Send + 'static,
    commands: Sender<AudioCmd>,
    details_limit: Duration,
) -> Result<MprisHandle, MprisError> {
    let events = audio.subscribe();
    let (name_tx, name) = bounded(1);
    let (stop_tx, stop) = bounded(1);
    let state = Arc::new(State(RwLock::new(NowPlaying::new(details_limit))));
    let player = Player { audio, commands, state: state.clone() };
    let thread = std::thread::Builder::new()
        .name("phlow-mpris".into())
        .spawn(move || {
            let bus = match Bus::connect(player) {
                Ok(bus) => bus,
                Err(e) => {
                    // One that was slow may be there after all.
                    state.write().close();
                    return eprintln!("phlow: MPRIS unavailable: {e}");
                }
            };
            let _ = name_tx.send(bus.name().to_owned());
            let covers = CoverThread::start(load);
            if !serve(&bus, &state, &events, &snapshot, covers.as_ref(), stop) {
                eprintln!("phlow: the session bus stopped answering; media keys are off");
            }
            // No key reaches the engine from here on, whatever the bus still delivers.
            state.write().close();
            // The name goes first, so no player is left with the address of a removed cover.
            bus.close();
            if let Some(covers) = covers {
                covers.finish();
            }
        })
        .map_err(MprisError::Thread)?;
    Ok(MprisHandle { stop: Some(stop_tx), thread: Some(thread), name })
}

/// The song state, shared by the service thread and the calls from the bus.
struct State(RwLock<NowPlaying>);

impl State {
    fn read(&self) -> RwLockReadGuard<'_, NowPlaying> {
        self.0.read().unwrap_or_else(|p| p.into_inner())
    }

    fn write(&self) -> RwLockWriteGuard<'_, NowPlaying> {
        self.0.write().unwrap_or_else(|p| p.into_inner())
    }
}

/// Follows the engine until it or the handle stops. False when the bus is gone.
fn serve(
    bus: &Bus,
    state: &State,
    events: &Receiver<AudioEvent>,
    snapshot: &SharedSnapshot,
    covers: Option<&CoverThread>,
    mut stop: Receiver<()>,
) -> bool {
    let mut exported = covers.map_or_else(never, |c| c.exported.clone());
    let hear = |event| {
        let snap = snapshot.read().unwrap_or_else(|p| p.into_inner()).clone();
        let wanted = state.write().hear(event, &snap, covers.is_some(), Instant::now());
        if let (Some(key), Some(covers)) = (wanted, covers)
            && covers.wanted.send(key).is_err()
        {
            state.write().no_more_covers();
        }
    };
    loop {
        let overdue = state.read().overdue_at().map_or_else(never, at);
        select! {
            recv(stop) -> msg => match msg {
                Ok(()) => return true,
                Err(_) => stop = never(), // detached
            },
            recv(events) -> event => match event {
                Ok(event) => hear(event),
                Err(_) => return true,
            },
            recv(exported) -> cover => match cover {
                Ok(cover) => state.write().cover_exported(cover),
                Err(_) => {
                    exported = never();
                    state.write().no_more_covers();
                }
            },
            recv(overdue) -> _ => {}
        }
        // All that waits is heard before the bus is told, so a slow bus gets
        // fewer signals and the events behind it do not pile up.
        for event in events.try_iter() {
            hear(event);
        }
        let news = state.write().news(Instant::now());
        if !bus.tell(news) {
            return false;
        }
    }
}

/// The thread that writes covers.
struct CoverThread {
    wanted: Sender<CoverKey>,
    exported: Receiver<ExportedCover>,
    thread: JoinHandle<()>,
}

impl CoverThread {
    /// `None`, once logged, where there is no runtime folder to write to.
    fn start(mut load: impl FnMut(CoverKey) -> Option<RgbaImage> + Send + 'static) -> Option<Self> {
        let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|dir| dir.is_absolute());
        let Some(runtime) = runtime.filter(|dir| dir.is_dir()) else {
            eprintln!("phlow: no XDG_RUNTIME_DIR; players on the bus get no covers");
            return None;
        };
        let (wanted, jobs) = unbounded::<CoverKey>();
        let (done, exported) = unbounded();
        let thread = std::thread::Builder::new()
            .name("phlow-mpris-art".into())
            .spawn(move || {
                let mut folder = match CoverFolder::claim(&runtime) {
                    Ok(folder) => folder,
                    Err(e) => return eprintln!("phlow: players on the bus get no covers: {e}"),
                };
                while let Ok(key) = jobs.recv() {
                    // After quick skips only the last cover is still wanted.
                    let key = jobs.try_iter().last().unwrap_or(key);
                    let url = folder.export(key, &mut load);
                    if done.send(ExportedCover { key, url }).is_err() {
                        break;
                    }
                }
            })
            .ok()?;
        Some(Self { wanted, exported, thread })
    }

    /// Removes this run's covers, unless the thread is stuck in one.
    fn finish(self) {
        drop(self.wanted);
        join_by(Instant::now() + BUS_LIMIT, self.thread);
    }
}
