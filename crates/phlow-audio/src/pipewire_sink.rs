//! Native PipeWire audio output sink.
//!
//! Runs one dedicated PipeWire main-loop thread and maintains at most one long-lived
//! playback stream per [`StreamSpec`]. The stream is created and connected on the first
//! [`Sink::start`] (no audio node exists before playback begins), lingers for a short time
//! ([`DEFAULT_LINGER`], 2 s) after [`Sink::stop`] while emitting silence without counting
//! underruns, and disconnects once the linger timer expires or the spec changes.
//!
//! The linger only bridges the stop()/start() gap of a skip or seek, so a same-spec restart
//! keeps the node. The engine owns the 30 s pause hold and calls `stop()` when it ends, so a
//! pause releases the device about 32 s after it starts.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU16, AtomicU32, AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use pipewire as pw;
use pw::properties::properties;
use pw::spa;
use pw::stream::{Stream, StreamFlags, StreamListener, StreamRc, StreamState};
use spa::param::audio::{AudioFormat, AudioInfoRaw, MAX_CHANNELS};
use spa::pod::Pod;

use crate::sink::{Block, Renderer, Sink, SinkMetrics, StreamClock};
use crate::{AudioError, StreamSpec};

/// Default requested quantum in frames (`node.latency = 512/<rate>`).
pub const DEFAULT_QUANTUM: u32 = 512;

/// How long the stream stays connected after [`Sink::stop`] before disconnecting. Long enough
/// to bridge the stop()/start() gap of a skip or seek (milliseconds); the engine owns the pause
/// hold.
pub const DEFAULT_LINGER: Duration = Duration::from_secs(2);

/// Preallocated scratch capacity (in frames) for the RT callback's `f32` render buffer.
/// Matches PipeWire's standard `default.clock.quantum-limit = 8192` so any normal quantum
/// renders in a single `Renderer::render` call with zero RT allocations.
const RT_SCRATCH_FRAMES: usize = 8192;

/// Capacity of the ring that carries retired sessions from the RT callback back to the main
/// loop to be freed. See the bound argued in `fill_output_buffer`.
const RETURN_RING: usize = 16;

/// Sentinel address stored in [`RtMailbox`] to instruct the RT callback to pause (emit silence).
///
/// Points to a static byte so it is guaranteed non-null and can never alias any heap allocation
/// produced by `Box::into_raw`. It is never dereferenced.
static PAUSE_TAG: u8 = 0;

#[inline]
fn pause_sentinel() -> *mut RtSession {
    (&raw const PAUSE_TAG) as *mut RtSession
}

/// Independently clonable diagnostics for a [`PipeWireSink`].
///
/// Tracks requested stream parameters separately from the values PipeWire actually
/// negotiated, as well as connection and lifecycle counts. All fields are updated with
/// wait-free atomics so the RT `process` callback can update them without locking or
/// allocating.
#[derive(Debug)]
pub struct PipeWireStreamInfo {
    requested_rate: AtomicU32,
    requested_channels: AtomicU16,
    requested_quantum: AtomicU32,
    negotiated_format: AtomicU32,
    negotiated_stream_rate: AtomicU32,
    negotiated_channels: AtomicU32,
    negotiated_graph_rate: AtomicU32,
    negotiated_quantum: AtomicU32,
    node_id: AtomicU32,
    connected: AtomicBool,
    streaming: AtomicBool,
    state_error: AtomicBool,
    process_callbacks: AtomicU64,
    longest_callback: AtomicU64,
    stream_creations: AtomicU64,
    stream_disconnects: AtomicU64,
}

impl PipeWireStreamInfo {
    fn new() -> Self {
        Self {
            requested_rate: AtomicU32::new(0),
            requested_channels: AtomicU16::new(0),
            requested_quantum: AtomicU32::new(DEFAULT_QUANTUM),
            negotiated_format: AtomicU32::new(0),
            negotiated_stream_rate: AtomicU32::new(0),
            negotiated_channels: AtomicU32::new(0),
            negotiated_graph_rate: AtomicU32::new(0),
            negotiated_quantum: AtomicU32::new(0),
            node_id: AtomicU32::new(0),
            connected: AtomicBool::new(false),
            streaming: AtomicBool::new(false),
            state_error: AtomicBool::new(false),
            process_callbacks: AtomicU64::new(0),
            longest_callback: AtomicU64::new(0),
            stream_creations: AtomicU64::new(0),
            stream_disconnects: AtomicU64::new(0),
        }
    }

    fn reset_negotiated(&self) {
        self.negotiated_format.store(0, Ordering::Relaxed);
        self.negotiated_stream_rate.store(0, Ordering::Relaxed);
        self.negotiated_channels.store(0, Ordering::Relaxed);
        self.negotiated_graph_rate.store(0, Ordering::Relaxed);
        self.negotiated_quantum.store(0, Ordering::Relaxed);
        self.node_id.store(0, Ordering::Relaxed);
        self.connected.store(false, Ordering::Release);
        self.streaming.store(false, Ordering::Release);
        self.state_error.store(false, Ordering::Release);
    }

    pub fn requested_rate(&self) -> u32 {
        self.requested_rate.load(Ordering::Relaxed)
    }

    pub fn requested_channels(&self) -> u16 {
        self.requested_channels.load(Ordering::Relaxed)
    }

    pub fn requested_quantum(&self) -> u32 {
        self.requested_quantum.load(Ordering::Relaxed)
    }

    pub fn negotiated_format(&self) -> AudioFormat {
        AudioFormat::from_raw(self.negotiated_format.load(Ordering::Relaxed))
    }

    pub fn negotiated_format_name(&self) -> &'static str {
        let fmt = self.negotiated_format();
        if fmt == AudioFormat::F32LE {
            "F32LE"
        } else if fmt == AudioFormat::F32P {
            "F32P"
        } else if fmt == AudioFormat::S16LE {
            "S16LE"
        } else if fmt == AudioFormat::S32LE {
            "S32LE"
        } else if fmt == AudioFormat::Unknown {
            "Unknown"
        } else {
            "Other"
        }
    }

    /// Stream sample rate negotiated via `SPA_PARAM_Format`.
    pub fn negotiated_stream_rate(&self) -> u32 {
        self.negotiated_stream_rate.load(Ordering::Relaxed)
    }

    /// Channel count negotiated via `SPA_PARAM_Format`.
    pub fn negotiated_channels(&self) -> u32 {
        self.negotiated_channels.load(Ordering::Relaxed)
    }

    /// Graph/driver clock rate observed via `pw_stream_get_time_n` (`pw_time.rate.denom`).
    ///
    /// Differs from [`Self::negotiated_stream_rate`] when the hardware or active graph
    /// cannot switch to the track rate and PipeWire's adapter resamples.
    pub fn negotiated_graph_rate(&self) -> u32 {
        self.negotiated_graph_rate.load(Ordering::Relaxed)
    }

    /// Quantum in stream frames observed in the RT `process` callback (`buffer.requested()`).
    pub fn negotiated_quantum(&self) -> u32 {
        self.negotiated_quantum.load(Ordering::Relaxed)
    }

    /// PipeWire node ID assigned to the active stream, or `0` when disconnected.
    pub fn node_id(&self) -> u32 {
        self.node_id.load(Ordering::Relaxed)
    }

    pub fn is_connected(&self) -> bool {
        self.connected.load(Ordering::Acquire)
    }

    pub fn is_streaming(&self) -> bool {
        self.streaming.load(Ordering::Acquire)
    }

    pub fn process_callbacks(&self) -> u64 {
        self.process_callbacks.load(Ordering::Relaxed)
    }

    /// The most time that one RT `process` callback has taken, over all streams.
    pub fn longest_callback(&self) -> Duration {
        Duration::from_nanos(self.longest_callback.load(Ordering::Relaxed))
    }

    pub fn stream_creations(&self) -> u64 {
        self.stream_creations.load(Ordering::Relaxed)
    }

    pub fn stream_disconnects(&self) -> u64 {
        self.stream_disconnects.load(Ordering::Relaxed)
    }
}

/// Active playback epoch state owned by the RT `process` callback while streaming.
///
/// Always allocated and dropped on the PipeWire main-loop thread, never on the RT thread.
struct RtSession {
    renderer: Renderer,
    cancelled: Arc<AtomicBool>,
}

/// Lock-free single-slot mailbox for handing a new [`RtSession`] (or a pause sentinel)
/// from the PipeWire main-loop thread to the RT `process` callback.
struct RtMailbox {
    pending: AtomicPtr<RtSession>,
}

impl RtMailbox {
    fn new() -> Self {
        Self {
            pending: AtomicPtr::new(std::ptr::null_mut()),
        }
    }

    /// Installs a new session for the RT thread to pick up on its next callback.
    ///
    /// Any previously queued session that the RT thread had not yet taken is dropped
    /// immediately on the caller (main-loop) thread.
    fn install(&self, session: Box<RtSession>) {
        let raw = Box::into_raw(session);
        let prev = self.pending.swap(raw, Ordering::AcqRel);
        Self::reclaim(prev);
    }

    /// Requests that the RT thread pause (output silence) and return its active session.
    fn pause(&self) {
        let prev = self.pending.swap(pause_sentinel(), Ordering::AcqRel);
        Self::reclaim(prev);
    }

    /// Clears any unconsumed pending session (called on the main-loop thread during teardown).
    fn clear(&self) {
        let prev = self.pending.swap(std::ptr::null_mut(), Ordering::AcqRel);
        Self::reclaim(prev);
    }

    /// Polls the mailbox from the RT thread (wait-free, zero allocations).
    #[inline]
    fn take_rt(&self) -> *mut RtSession {
        self.pending.swap(std::ptr::null_mut(), Ordering::AcqRel)
    }

    fn reclaim(ptr: *mut RtSession) {
        if !ptr.is_null() && ptr != pause_sentinel() {
            // SAFETY: non-null, non-sentinel pointers in `pending` were created by `Box::into_raw`
            // in `install` and ownership is transferred exclusively via `swap`.
            unsafe {
                drop(Box::from_raw(ptr));
            }
        }
    }
}

impl Drop for RtMailbox {
    fn drop(&mut self) {
        self.clear();
    }
}

struct ProcessUserData {
    channels: usize,
    mailbox: Arc<RtMailbox>,
    active: Option<Box<RtSession>>,
    ret_tx: rtrb::Producer<Box<RtSession>>,
    scratch: Vec<f32>,
    info: Arc<PipeWireStreamInfo>,
}

struct ActiveStream {
    spec: StreamSpec,
    current_cancelled: Option<Arc<AtomicBool>>,
    mailbox: Arc<RtMailbox>,
    ret_rx: rtrb::Consumer<Box<RtSession>>,
    info: Arc<PipeWireStreamInfo>,
    // Field drop order is critical:
    // 1. `ActiveStream::drop` disconnects `stream` first (synchronizing with PipeWire's RT loop
    //    so `process` will never fire again), then drains `mailbox` and `ret_rx`.
    // 2. `listener` drops BEFORE `stream` so `spa_hook_remove` unlinks from a live `pw_stream`
    //    and drops `ProcessUserData` (including any remaining `active` session) on the main loop.
    // 3. `stream` drops last (`pw_stream_destroy`).
    _listener: StreamListener<ProcessUserData>,
    stream: StreamRc,
}

impl ActiveStream {
    fn drain_returned(&mut self) {
        while let Ok(old) = self.ret_rx.pop() {
            drop(old);
        }
    }

    fn is_reusable_for(&self, spec: StreamSpec) -> bool {
        if self.spec != spec || self.info.state_error.load(Ordering::Acquire) {
            return false;
        }
        !matches!(
            self.stream.state(),
            StreamState::Unconnected | StreamState::Error(_)
        )
    }
}

impl Drop for ActiveStream {
    fn drop(&mut self) {
        if let Some(c) = self.current_cancelled.take() {
            c.store(true, Ordering::Release);
        }
        let _ = self.stream.disconnect();
        self.mailbox.clear();
        self.drain_returned();
        self.info.reset_negotiated();
        self.info.stream_disconnects.fetch_add(1, Ordering::Relaxed);
    }
}

enum LoopCmd {
    Start {
        spec: StreamSpec,
        consumer: rtrb::Consumer<f32>,
        clock: Arc<StreamClock>,
        reply: mpsc::SyncSender<Result<(), AudioError>>,
    },
    Stop {
        reply: mpsc::SyncSender<()>,
    },
    Shutdown,
}

/// Native PipeWire audio output sink implementing [`Sink`].
pub struct PipeWireSink {
    app_name: String,
    remote: Option<String>,
    linger: Duration,
    /// The main-loop thread; `None` until the first connection succeeds.
    running: Option<MainLoop>,
    metrics: Arc<SinkMetrics>,
    info: Arc<PipeWireStreamInfo>,
}

/// The running PipeWire main-loop thread. Dropping it shuts the loop down and joins it.
struct MainLoop {
    tx: pw::channel::Sender<LoopCmd>,
    thread: Option<JoinHandle<()>>,
}

/// How often somebody who waits for an answer looks whether the loop still runs.
const LOOK: Duration = Duration::from_millis(20);

impl MainLoop {
    fn ended(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }

    /// What the loop answers to the command that `cmd` makes. The channel also
    /// takes what nobody reads any more, so a loop that ended has no answer.
    fn ask<T>(&self, cmd: impl FnOnce(mpsc::SyncSender<T>) -> LoopCmd) -> Option<T> {
        let (tx, rx) = mpsc::sync_channel(1);
        self.tx.send(cmd(tx)).ok()?;
        loop {
            match rx.recv_timeout(LOOK) {
                Ok(answer) => return Some(answer),
                // It may have answered last of all.
                Err(mpsc::RecvTimeoutError::Timeout) if self.ended() => return rx.try_recv().ok(),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return None,
            }
        }
    }
}

impl Drop for MainLoop {
    fn drop(&mut self) {
        let _ = self.tx.send(LoopCmd::Shutdown);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

impl PipeWireSink {
    /// A sink that leaves PipeWire alone until the first [`Sink::start`], which connects.
    ///
    /// A failed connection fails that `start` (the engine reports it as an error event) and
    /// the next `start` tries again. The metrics and stream info are the same objects
    /// throughout.
    pub fn lazy(app_name: &str) -> Self {
        Self::lazy_with_remote_and_linger(app_name, None, DEFAULT_LINGER)
    }

    /// Like [`PipeWireSink::lazy`], for an explicit remote socket and linger. Used by isolated
    /// test graphs.
    pub fn lazy_with_remote_and_linger(app_name: &str, remote: Option<&str>, linger: Duration) -> Self {
        Self {
            app_name: app_name.to_owned(),
            remote: remote.map(str::to_owned),
            linger,
            running: None,
            metrics: Arc::new(SinkMetrics::default()),
            info: Arc::new(PipeWireStreamInfo::new()),
        }
    }

    /// Starts the PipeWire main-loop thread and connects to the PipeWire daemon.
    ///
    /// No audio stream or node is created until the first [`Sink::start`] call.
    /// Uses [`DEFAULT_LINGER`] (2 s) before disconnecting a stopped stream.
    pub fn new(app_name: &str) -> Result<Self, AudioError> {
        Self::with_linger(app_name, DEFAULT_LINGER)
    }

    /// Like [`PipeWireSink::new`], with a custom linger after `stop` (useful for tests).
    pub fn with_linger(app_name: &str, linger: Duration) -> Result<Self, AudioError> {
        Self::with_remote_and_linger(app_name, None, linger)
    }

    /// Connects to an explicit PipeWire remote socket (or the default remote when `None`)
    /// with a configurable linger after `stop`. Used by isolated test graphs.
    pub fn with_remote_and_linger(
        app_name: &str,
        remote: Option<&str>,
        linger: Duration,
    ) -> Result<Self, AudioError> {
        let mut sink = Self::lazy_with_remote_and_linger(app_name, remote, linger);
        sink.main_loop()?;
        Ok(sink)
    }

    /// The running main loop, started and connected if it is not running yet, or
    /// no more.
    fn main_loop(&mut self) -> Result<&MainLoop, AudioError> {
        if self.running.as_ref().is_none_or(MainLoop::ended) {
            self.running = None;
            self.running = Some(self.connect()?);
        }
        Ok(self.running.as_ref().expect("connected above"))
    }

    fn connect(&self) -> Result<MainLoop, AudioError> {
        if self.app_name.is_empty() || self.app_name.bytes().any(|b| b == 0) {
            return Err(AudioError::Device("invalid PipeWire app name".into()));
        }

        let (tx, rx) = pw::channel::channel::<LoopCmd>();
        let (init_tx, init_rx) = mpsc::sync_channel::<Result<(), AudioError>>(1);

        let app_name = self.app_name.clone();
        let remote = self.remote.clone();
        let linger = self.linger;
        let metrics = Arc::clone(&self.metrics);
        let info = Arc::clone(&self.info);

        let thread = thread::Builder::new()
            .name("phlow-pipewire".into())
            .spawn(move || run_main_loop(app_name, remote, linger, rx, init_tx, metrics, info))
            .map_err(|e| AudioError::Device(format!("failed to spawn PipeWire thread: {e}")))?;

        match init_rx.recv() {
            Ok(Ok(())) => Ok(MainLoop { tx, thread: Some(thread) }),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => {
                let _ = thread.join();
                Err(AudioError::Device(
                    "PipeWire main-loop thread exited during initialization".into(),
                ))
            }
        }
    }

    /// Total number of underrun callbacks observed across all stream epochs.
    pub fn underruns(&self) -> u64 {
        self.metrics.underruns()
    }

    /// Returns a clonable handle for inspecting requested vs. negotiated PipeWire parameters.
    pub fn stream_info(&self) -> Arc<PipeWireStreamInfo> {
        Arc::clone(&self.info)
    }
}

impl Sink for PipeWireSink {
    fn start(
        &mut self,
        spec: StreamSpec,
        consumer: rtrb::Consumer<f32>,
        clock: Arc<StreamClock>,
    ) -> Result<(), AudioError> {
        let answer = self.main_loop()?.ask(|reply| LoopCmd::Start { spec, consumer, clock, reply });
        answer.unwrap_or_else(|| {
            // The main loop is gone; the next start runs a new one.
            self.running = None;
            Err(AudioError::Device("PipeWire main loop is not running".into()))
        })
    }

    fn stop(&mut self) {
        // Nothing to stop before the first connection.
        let Some(running) = &self.running else { return };
        let _ = running.ask(|reply| LoopCmd::Stop { reply });
    }

    fn metrics(&self) -> Arc<SinkMetrics> {
        Arc::clone(&self.metrics)
    }
}

fn run_main_loop(
    app_name: String,
    remote: Option<String>,
    linger: Duration,
    rx: pw::channel::Receiver<LoopCmd>,
    init_tx: mpsc::SyncSender<Result<(), AudioError>>,
    metrics: Arc<SinkMetrics>,
    info: Arc<PipeWireStreamInfo>,
) {
    pw::init();

    let mainloop = match pw::main_loop::MainLoopRc::new(None) {
        Ok(m) => m,
        Err(e) => {
            let _ = init_tx.send(Err(AudioError::Device(format!(
                "PipeWire MainLoop::new failed: {e}"
            ))));
            return;
        }
    };

    let context = match pw::context::ContextRc::new(&mainloop, None) {
        Ok(c) => c,
        Err(e) => {
            let _ = init_tx.send(Err(AudioError::Device(format!(
                "PipeWire Context::new failed: {e}"
            ))));
            return;
        }
    };

    let mut conn = Conn {
        core: None,
        dead: Rc::new(Cell::new(false)),
        reporting: Rc::new(Cell::new(None)),
        remote,
        context: context.clone(),
        metrics: Arc::clone(&metrics),
    };
    if let Err(e) = conn.ensure_core() {
        let _ = init_tx.send(Err(e));
        return;
    }
    let conn = Rc::new(RefCell::new(conn));

    let active_stream: Rc<RefCell<Option<ActiveStream>>> = Rc::new(RefCell::new(None));
    let linger_deadline: Rc<Cell<Option<Instant>>> = Rc::new(Cell::new(None));
    let quit = Rc::new(Cell::new(false));

    let _attached = rx.attach(mainloop.loop_(), {
        let conn = Rc::clone(&conn);
        let active_stream = Rc::clone(&active_stream);
        let linger_deadline = Rc::clone(&linger_deadline);
        let quit = Rc::clone(&quit);
        let metrics = Arc::clone(&metrics);
        let info = Arc::clone(&info);

        move |cmd| match cmd {
            LoopCmd::Start {
                spec,
                consumer,
                clock,
                reply,
            } => {
                let res = handle_start(
                    &mut conn.borrow_mut(),
                    &app_name,
                    spec,
                    consumer,
                    clock,
                    &mut active_stream.borrow_mut(),
                    &linger_deadline,
                    &metrics,
                    &info,
                );
                let _ = reply.send(res);
            }
            LoopCmd::Stop { reply } => {
                conn.borrow().reporting.set(None);
                handle_stop(&mut active_stream.borrow_mut(), &linger_deadline, linger);
                let _ = reply.send(());
            }
            LoopCmd::Shutdown => {
                conn.borrow().reporting.set(None);
                linger_deadline.set(None);
                *active_stream.borrow_mut() = None;
                quit.set(true);
            }
        }
    });

    if init_tx.send(Ok(())).is_err() {
        return;
    }

    while !quit.get() {
        let timeout = match linger_deadline.get() {
            None => pw::loop_::Timeout::Infinite,
            Some(deadline) => {
                let now = Instant::now();
                if now >= deadline {
                    linger_deadline.set(None);
                    let mut slot = active_stream.borrow_mut();
                    if slot
                        .as_ref()
                        .is_some_and(|active| active.current_cancelled.is_none())
                    {
                        *slot = None;
                    }
                    continue;
                }
                pw::loop_::Timeout::Finite(
                    deadline
                        .saturating_duration_since(now)
                        .max(Duration::from_millis(1)),
                )
            }
        };
        mainloop.loop_().iterate(timeout);
    }

    // Ensure any active stream is torn down before `core`, `context`, and `mainloop` drop.
    conn.borrow().reporting.set(None);
    *active_stream.borrow_mut() = None;
    conn.borrow_mut().core = None;
}

/// The connection to the PipeWire daemon, rebuilt on the next start after the daemon goes away.
struct Conn {
    /// `None` only between losing a dead core and reconnecting.
    core: Option<CoreConn>,
    /// Set by the core error listener when the daemon connection is lost.
    dead: Rc<Cell<bool>>,
    /// The epoch whose failure the listeners report, while one is playing. Cleared before
    /// every disconnect the sink makes itself, so only unexpected losses are reported, once.
    reporting: Rc<Cell<Option<u64>>>,
    remote: Option<String>,
    context: pw::context::ContextRc,
    metrics: Arc<SinkMetrics>,
}

struct CoreConn {
    // The listener unhooks from the core before the core drops.
    _listener: pw::core::Listener,
    core: pw::core::CoreRc,
}

impl Conn {
    /// Connects if there is no live connection. The caller drops every stream on a dead core
    /// first.
    fn ensure_core(&mut self) -> Result<&pw::core::CoreRc, AudioError> {
        if self.dead.get() {
            self.core = None;
        }
        if self.core.is_none() {
            let props = self.remote.as_deref().map(|r| {
                properties! {
                    *pw::keys::REMOTE_NAME => r,
                }
            });
            let core = self
                .context
                .connect_rc(props)
                .map_err(|e| AudioError::Device(format!("PipeWire connect failed: {e}")))?;
            let dead = Rc::clone(&self.dead);
            let reporting = Rc::clone(&self.reporting);
            let metrics = Arc::clone(&self.metrics);
            let listener = core
                .add_listener_local()
                .error(move |id, _seq, res, message| {
                    // Errors on other objects reach them through their own listeners. On the
                    // core, only -EPIPE means the connection is gone (as in PipeWire's own
                    // clients); other core errors are not fatal.
                    if id == pw::core::PW_ID_CORE && res == -libc_epipe() {
                        dead.set(true);
                        report_failure(&reporting, &metrics, format!("PipeWire connection lost: {message}"));
                    }
                })
                .register();
            self.dead.set(false);
            self.core = Some(CoreConn { _listener: listener, core });
        }
        Ok(&self.core.as_ref().expect("connected above").core)
    }
}

/// Reports the playing epoch's failure to the engine, once. Main-loop thread only.
fn report_failure(reporting: &Cell<Option<u64>>, metrics: &SinkMetrics, message: String) {
    if let Some(epoch) = reporting.take() {
        metrics.report_failure(epoch, message);
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_start(
    conn: &mut Conn,
    app_name: &str,
    spec: StreamSpec,
    consumer: rtrb::Consumer<f32>,
    clock: Arc<StreamClock>,
    slot: &mut Option<ActiveStream>,
    linger_deadline: &Cell<Option<Instant>>,
    metrics: &Arc<SinkMetrics>,
    info: &Arc<PipeWireStreamInfo>,
) -> Result<(), AudioError> {
    validate_spec(spec)?;

    // Cancel any pending pause-linger disconnect.
    linger_deadline.set(None);
    // The previous epoch is over; nothing the old stream does now is a playback failure.
    conn.reporting.set(None);
    let epoch = clock.epoch();

    // A lost daemon connection takes its streams with it: drop them and reconnect, or fail
    // this start so the engine reports it.
    if conn.dead.get() {
        *slot = None;
    }
    let core = conn.ensure_core()?.clone();

    info.requested_rate.store(spec.rate, Ordering::Relaxed);
    info.requested_channels
        .store(spec.channels, Ordering::Relaxed);
    info.requested_quantum
        .store(DEFAULT_QUANTUM, Ordering::Relaxed);

    let renderer = Renderer::new(consumer, clock, Arc::clone(metrics));

    // Fast path: reuse the long-lived stream if it matches `spec` and is healthy.
    if let Some(active) = slot.as_mut()
        && active.is_reusable_for(spec)
    {
        if let Some(prev_cancel) = active.current_cancelled.take() {
            prev_cancel.store(true, Ordering::Release);
        }
        active.drain_returned();

        let cancelled = Arc::new(AtomicBool::new(false));
        active.mailbox.install(Box::new(RtSession {
            renderer,
            cancelled: Arc::clone(&cancelled),
        }));
        active.current_cancelled = Some(cancelled);
        let _ = active.stream.set_active(true);
        conn.reporting.set(Some(epoch));
        return Ok(());
    }

    // Spec changed or no healthy stream exists: tear down the old stream first.
    *slot = None;

    let latency_prop = format!("{DEFAULT_QUANTUM}/{}", spec.rate);
    let rate_prop = format!("1/{}", spec.rate);
    let channels_prop = spec.channels.to_string();

    let props = properties! {
        *pw::keys::MEDIA_TYPE => "Audio",
        *pw::keys::MEDIA_CATEGORY => "Playback",
        *pw::keys::MEDIA_ROLE => "Music",
        *pw::keys::APP_NAME => app_name,
        *pw::keys::NODE_NAME => app_name,
        *pw::keys::NODE_LATENCY => latency_prop.as_str(),
        *pw::keys::NODE_RATE => rate_prop.as_str(),
        *pw::keys::AUDIO_CHANNELS => channels_prop.as_str(),
    };

    let stream = StreamRc::new(core, app_name, props)
        .map_err(|e| AudioError::Device(format!("PipeWire stream creation failed: {e}")))?;

    let (ret_tx, ret_rx) = rtrb::RingBuffer::<Box<RtSession>>::new(RETURN_RING);
    let mailbox = Arc::new(RtMailbox::new());
    let cancelled = Arc::new(AtomicBool::new(false));
    mailbox.install(Box::new(RtSession {
        renderer,
        cancelled: Arc::clone(&cancelled),
    }));

    let channels = spec.channels as usize;
    let user_data = ProcessUserData {
        channels,
        mailbox: Arc::clone(&mailbox),
        active: None,
        ret_tx,
        scratch: vec![0.0f32; RT_SCRATCH_FRAMES * channels],
        info: Arc::clone(info),
    };

    let state_info = Arc::clone(info);
    let param_info = Arc::clone(info);
    let reporting = Rc::clone(&conn.reporting);
    let state_metrics = Arc::clone(metrics);

    // The state_changed and param_changed closures run on the main loop while `process` may be
    // running on the RT thread with `&mut ProcessUserData` (RT_PROCESS). They must never touch
    // their `_data` argument: that would alias the RT callback's exclusive borrow.
    let listener = stream
        .add_local_listener_with_user_data(user_data)
        .state_changed(move |stream, _data, _old, new| {
            let node_id = stream.node_id();
            if node_id != pw::constants::ID_ANY {
                state_info.node_id.store(node_id, Ordering::Relaxed);
            }
            match new {
                StreamState::Streaming => {
                    state_info.connected.store(true, Ordering::Release);
                    state_info.streaming.store(true, Ordering::Release);
                    state_info.state_error.store(false, Ordering::Release);
                }
                StreamState::Paused | StreamState::Connecting => {
                    state_info.connected.store(true, Ordering::Release);
                    state_info.streaming.store(false, Ordering::Release);
                }
                StreamState::Unconnected => {
                    state_info.connected.store(false, Ordering::Release);
                    state_info.streaming.store(false, Ordering::Release);
                    // The sink clears `reporting` before it disconnects, so an Unconnected
                    // while an epoch plays is a loss: the node was removed or the daemon left.
                    if reporting.get().is_some() {
                        state_info.state_error.store(true, Ordering::Release);
                        report_failure(&reporting, &state_metrics, "PipeWire stream disconnected".into());
                    }
                }
                StreamState::Error(e) => {
                    state_info.connected.store(false, Ordering::Release);
                    state_info.streaming.store(false, Ordering::Release);
                    state_info.state_error.store(true, Ordering::Release);
                    report_failure(&reporting, &state_metrics, format!("PipeWire stream failed: {e}"));
                }
            }
        })
        .param_changed(move |_stream, _data, id, param| {
            let Some(param) = param else {
                return;
            };
            if id != spa::param::ParamType::Format.as_raw() {
                return;
            }
            let Ok((media_type, media_subtype)) =
                spa::param::format_utils::parse_format(param)
            else {
                return;
            };
            if media_type != spa::param::format::MediaType::Audio
                || media_subtype != spa::param::format::MediaSubtype::Raw
            {
                return;
            }
            let mut raw = AudioInfoRaw::new();
            if raw.parse(param).is_ok() {
                param_info
                    .negotiated_format
                    .store(raw.format().as_raw(), Ordering::Relaxed);
                param_info
                    .negotiated_stream_rate
                    .store(raw.rate(), Ordering::Relaxed);
                param_info
                    .negotiated_channels
                    .store(raw.channels(), Ordering::Relaxed);
            }
        })
        .process(process_callback)
        .register()
        .map_err(|e| AudioError::Device(format!("PipeWire listener registration failed: {e}")))?;

    let format_bytes = build_audio_format_pod(spec)?;
    let pod = Pod::from_bytes(&format_bytes)
        .ok_or_else(|| AudioError::Device("failed to build SPA audio format pod".into()))?;
    let mut params = [pod];

    if let Err(e) = stream.connect(
        spa::utils::Direction::Output,
        None,
        StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS | StreamFlags::RT_PROCESS,
        &mut params,
    ) {
        drop(listener);
        mailbox.clear();
        return Err(AudioError::Device(format!(
            "PipeWire stream connect failed: {e}"
        )));
    }

    let node_id = stream.node_id();
    if node_id != pw::constants::ID_ANY {
        info.node_id.store(node_id, Ordering::Relaxed);
    }
    info.connected.store(true, Ordering::Release);
    info.stream_creations.fetch_add(1, Ordering::Relaxed);

    *slot = Some(ActiveStream {
        spec,
        current_cancelled: Some(cancelled),
        mailbox,
        ret_rx,
        info: Arc::clone(info),
        _listener: listener,
        stream,
    });
    conn.reporting.set(Some(epoch));

    Ok(())
}

fn handle_stop(
    slot: &mut Option<ActiveStream>,
    linger_deadline: &Cell<Option<Instant>>,
    linger: Duration,
) {
    let Some(active) = slot.as_mut() else {
        linger_deadline.set(None);
        return;
    };

    if let Some(c) = active.current_cancelled.take() {
        c.store(true, Ordering::Release);
    }
    active.mailbox.pause();
    active.drain_returned();

    if linger.is_zero() {
        linger_deadline.set(None);
        *slot = None;
    } else {
        linger_deadline.set(Some(Instant::now() + linger));
    }
}

/// Real-time PipeWire process callback.
///
/// Never allocates, never deallocates, never locks, never logs, and never sends on a channel.
fn process_callback(stream: &Stream, data: &mut ProcessUserData) {
    let began = Instant::now();
    fill_next_buffer(stream, data);
    data.info.longest_callback.fetch_max(began.elapsed().as_nanos() as u64, Ordering::Relaxed);
}

fn fill_next_buffer(stream: &Stream, data: &mut ProcessUserData) {
    // Query the graph's clock (RT-safe per PipeWire documentation).
    let time = stream.time().ok();
    if let Some(time) = &time {
        let denom = time.rate().denom;
        if denom > 0 {
            data.info
                .negotiated_graph_rate
                .store(denom, Ordering::Relaxed);
        }
    }

    let Some(mut buffer) = stream.dequeue_buffer() else {
        return;
    };

    let requested = buffer.requested() as usize;
    let datas = buffer.datas_mut();
    if datas.is_empty() {
        return;
    }

    let channels = data.channels;
    let stride = channels * std::mem::size_of::<f32>();
    let buf_data = &mut datas[0];

    let n_frames = if let Some(slice) = buf_data.data() {
        let max_frames = slice.len() / stride;
        let frames_wanted = if requested > 0 {
            requested.min(max_frames)
        } else {
            max_frames.min(DEFAULT_QUANTUM as usize)
        };

        if frames_wanted > 0 {
            data.info
                .negotiated_quantum
                .store(frames_wanted as u32, Ordering::Relaxed);
            data.info.process_callbacks.fetch_add(1, Ordering::Relaxed);

            fill_output_buffer(
                &mut data.active,
                &data.mailbox,
                &mut data.ret_tx,
                &mut data.scratch,
                channels,
                frames_wanted,
                &mut slice[..frames_wanted * stride],
                Instant::now(),
            );
            // Bytes that are queued are not counted: nobody sets the size they are added up
            // from, so they are always 0.
            if let (Some(time), Some(session)) = (&time, &data.active) {
                let (graph, rate) = (time.rate(), session.renderer.spec().rate);
                let delay = heard_after(time.delay(), graph.num, graph.denom, time.buffered(), rate);
                session.renderer.set_delay(delay);
            }
        }
        frames_wanted
    } else {
        0
    };

    let chunk = buf_data.chunk_mut();
    *chunk.offset_mut() = 0;
    *chunk.stride_mut() = stride as i32;
    *chunk.size_mut() = (n_frames * stride) as u32;
}

/// How long after the callback its first frame is heard: the graph's delay, in ticks of
/// `num / denom` seconds, and the frames that the resampler holds back, at the stream's rate.
fn heard_after(ticks: i64, num: u32, denom: u32, buffered: u64, rate: u32) -> Duration {
    let micros = |n: u128, denom: u32| (n * 1_000_000).checked_div(denom.into()).unwrap_or(0);
    let graph = micros(ticks.max(0) as u128 * u128::from(num), denom);
    let all = graph.saturating_add(micros(buffered.into(), rate));
    Duration::from_micros(all.min(u64::MAX.into()) as u64)
}

/// Pure, allocation-free, lock-free RT fill routine.
///
/// Renders complete frames through [`Renderer::render`] into the preallocated `scratch`
/// slice and writes F32LE interleaved bytes into `out_bytes`. Returns the number of
/// complete media frames consumed (excluding pause and underrun silence).
#[allow(clippy::too_many_arguments)]
fn fill_output_buffer(
    active: &mut Option<Box<RtSession>>,
    mailbox: &RtMailbox,
    ret_tx: &mut rtrb::Producer<Box<RtSession>>,
    scratch: &mut [f32],
    channels: usize,
    frames_wanted: usize,
    out_bytes: &mut [u8],
    now: Instant,
) -> usize {
    // 1. Poll mailbox for a Start or Pause transition.
    let ptr = mailbox.take_rt();
    if !ptr.is_null() {
        if let Some(old) = active.take()
            && let Err(rtrb::PushError::Full(old)) = ret_tx.push(old)
        {
            // Capacity bound: the RT side pushes one session per mailbox value it takes, and
            // the main loop posts at most one mailbox value per Start or Stop command and
            // drains this ring in every one of them, so at most two sessions are ever in
            // flight against a capacity of `RETURN_RING` (16). A full ring is a bug; leaking
            // the session is still better than freeing memory on the real-time thread.
            debug_assert!(false, "return ring full: leaking an RtSession instead of freeing it on the RT thread");
            std::mem::forget(old);
        }
        if ptr != pause_sentinel() {
            // SAFETY: non-null, non-sentinel pointer came from `Box::into_raw` on the main loop.
            *active = Some(unsafe { Box::from_raw(ptr) });
        }
    }

    let stride = channels * std::mem::size_of::<f32>();
    debug_assert_eq!(out_bytes.len(), frames_wanted * stride);

    // 2. If paused/lingering or cancelled, emit silence without counting underrun or advancing clock.
    let Some(session) = active.as_mut() else {
        out_bytes.fill(0);
        return 0;
    };

    if session.cancelled.load(Ordering::Acquire) {
        out_bytes.fill(0);
        return 0;
    }

    // 3. Render through the RT-safe `Renderer` (chunked only if buffer > scratch). The
    // chunks are one device callback: one callback and at most one underrun are counted, and
    // each chunk's clock anchor is the time its first frame plays.
    let max_chunk_frames = (scratch.len() / channels).max(1);
    let rate = session.renderer.spec().rate.max(1) as u64;
    let mut block = Block::default();
    let mut rendered_media = 0usize;
    let mut offset_frames = 0usize;

    while offset_frames < frames_wanted {
        let chunk_frames = (frames_wanted - offset_frames).min(max_chunk_frames);
        let samples = chunk_frames * channels;
        let slice = &mut scratch[..samples];
        let at = now + Duration::from_nanos(offset_frames as u64 * 1_000_000_000 / rate);
        let media = session.renderer.render_part(slice, at, &mut block);
        rendered_media += media;

        let byte_start = offset_frames * stride;
        let byte_end = byte_start + chunk_frames * stride;
        copy_f32_le(slice, &mut out_bytes[byte_start..byte_end]);
        offset_frames += chunk_frames;
    }

    rendered_media
}

#[inline]
fn copy_f32_le(src: &[f32], dst: &mut [u8]) {
    debug_assert_eq!(std::mem::size_of_val(src), dst.len());
    #[cfg(target_endian = "little")]
    {
        // SAFETY: `f32` has no invalid bit patterns for reading as `u8`, and `dst` has exact length.
        let bytes = unsafe {
            std::slice::from_raw_parts(src.as_ptr().cast::<u8>(), std::mem::size_of_val(src))
        };
        dst.copy_from_slice(bytes);
    }
    #[cfg(not(target_endian = "little"))]
    {
        for (sample, out) in src.iter().zip(dst.chunks_exact_mut(4)) {
            out.copy_from_slice(&sample.to_le_bytes());
        }
    }
}

fn validate_spec(spec: StreamSpec) -> Result<(), AudioError> {
    if spec.rate == 0 {
        return Err(AudioError::Unsupported("sample rate must be > 0".into()));
    }
    if spec.channels == 0 || (spec.channels as usize) > MAX_CHANNELS {
        return Err(AudioError::Unsupported(format!(
            "unsupported channel count: {}",
            spec.channels
        )));
    }
    Ok(())
}

fn channel_positions(channels: u16) -> [u32; MAX_CHANNELS] {
    use spa::sys::{
        SPA_AUDIO_CHANNEL_FC, SPA_AUDIO_CHANNEL_FL, SPA_AUDIO_CHANNEL_FR, SPA_AUDIO_CHANNEL_LFE,
        SPA_AUDIO_CHANNEL_MONO, SPA_AUDIO_CHANNEL_RC, SPA_AUDIO_CHANNEL_RL, SPA_AUDIO_CHANNEL_RR,
        SPA_AUDIO_CHANNEL_SL, SPA_AUDIO_CHANNEL_SR,
    };

    let mut pos = [0u32; MAX_CHANNELS];
    match channels {
        1 => {
            pos[0] = SPA_AUDIO_CHANNEL_MONO;
        }
        2 => {
            pos[0] = SPA_AUDIO_CHANNEL_FL;
            pos[1] = SPA_AUDIO_CHANNEL_FR;
        }
        3 => {
            pos[0] = SPA_AUDIO_CHANNEL_FL;
            pos[1] = SPA_AUDIO_CHANNEL_FR;
            pos[2] = SPA_AUDIO_CHANNEL_FC;
        }
        4 => {
            pos[0] = SPA_AUDIO_CHANNEL_FL;
            pos[1] = SPA_AUDIO_CHANNEL_FR;
            pos[2] = SPA_AUDIO_CHANNEL_RL;
            pos[3] = SPA_AUDIO_CHANNEL_RR;
        }
        5 => {
            pos[0] = SPA_AUDIO_CHANNEL_FL;
            pos[1] = SPA_AUDIO_CHANNEL_FR;
            pos[2] = SPA_AUDIO_CHANNEL_FC;
            pos[3] = SPA_AUDIO_CHANNEL_RL;
            pos[4] = SPA_AUDIO_CHANNEL_RR;
        }
        6 => {
            pos[0] = SPA_AUDIO_CHANNEL_FL;
            pos[1] = SPA_AUDIO_CHANNEL_FR;
            pos[2] = SPA_AUDIO_CHANNEL_FC;
            pos[3] = SPA_AUDIO_CHANNEL_LFE;
            pos[4] = SPA_AUDIO_CHANNEL_RL;
            pos[5] = SPA_AUDIO_CHANNEL_RR;
        }
        7 => {
            pos[0] = SPA_AUDIO_CHANNEL_FL;
            pos[1] = SPA_AUDIO_CHANNEL_FR;
            pos[2] = SPA_AUDIO_CHANNEL_FC;
            pos[3] = SPA_AUDIO_CHANNEL_LFE;
            pos[4] = SPA_AUDIO_CHANNEL_RC;
            pos[5] = SPA_AUDIO_CHANNEL_SL;
            pos[6] = SPA_AUDIO_CHANNEL_SR;
        }
        8 => {
            pos[0] = SPA_AUDIO_CHANNEL_FL;
            pos[1] = SPA_AUDIO_CHANNEL_FR;
            pos[2] = SPA_AUDIO_CHANNEL_FC;
            pos[3] = SPA_AUDIO_CHANNEL_LFE;
            pos[4] = SPA_AUDIO_CHANNEL_RL;
            pos[5] = SPA_AUDIO_CHANNEL_RR;
            pos[6] = SPA_AUDIO_CHANNEL_SL;
            pos[7] = SPA_AUDIO_CHANNEL_SR;
        }
        _ => {}
    }
    pos
}

fn build_audio_format_pod(spec: StreamSpec) -> Result<Vec<u8>, AudioError> {
    validate_spec(spec)?;

    let mut audio_info = AudioInfoRaw::new();
    audio_info.set_format(AudioFormat::F32LE);
    audio_info.set_rate(spec.rate);
    audio_info.set_channels(spec.channels as u32);
    audio_info.set_position(channel_positions(spec.channels));

    let obj = spa::pod::Value::Object(spa::pod::Object {
        type_: spa::sys::SPA_TYPE_OBJECT_Format,
        id: spa::sys::SPA_PARAM_EnumFormat,
        properties: audio_info.into(),
    });

    spa::pod::serialize::PodSerializer::serialize(std::io::Cursor::new(Vec::new()), &obj)
        .map(|(cursor, _)| cursor.into_inner())
        .map_err(|e| AudioError::Device(format!("failed to serialize SPA format pod: {e:?}")))
}

/// `EPIPE` from errno.h; Linux value, which is all PipeWire runs on.
const fn libc_epipe() -> i32 {
    32
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sink whose main loop has ended behind its back. What is sent there is
    /// taken and never answered. Its remote is nowhere, so no sound server is
    /// ever reached.
    fn orphaned() -> (PipeWireSink, pw::channel::Receiver<LoopCmd>) {
        let mut sink =
            PipeWireSink::lazy_with_remote_and_linger("phlow", Some("/nowhere/pipewire-0"), DEFAULT_LINGER);
        let (tx, rx) = pw::channel::channel::<LoopCmd>();
        let thread = thread::spawn(|| {});
        while !thread.is_finished() {
            thread::yield_now();
        }
        sink.running = Some(MainLoop { tx, thread: Some(thread) });
        (sink, rx)
    }

    /// What `ask` comes to, if it comes to anything within five seconds.
    fn answers<T: Send + 'static>(ask: impl FnOnce() -> T + Send + 'static) -> Option<T> {
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || tx.send(ask()));
        rx.recv_timeout(Duration::from_secs(5)).ok()
    }

    #[test]
    fn a_main_loop_that_ended_is_not_asked_again() {
        let (mut sink, _held) = orphaned();
        let (_, consumer) = rtrb::RingBuffer::new(64);
        let started = answers(move || {
            let spec = StreamSpec { rate: 48_000, channels: 2 };
            let started = sink.start(spec, consumer, Arc::new(StreamClock::new(1, spec)));
            (started.map_err(|e| e.to_string()), sink.running.is_some())
        });
        let (started, running) = started.expect("an answer");
        let error = started.expect_err("there is no server");
        assert!(!error.contains("not running") && !running, "it connected anew: {error}");
    }

    #[test]
    fn a_main_loop_that_ends_before_it_answers_holds_nobody_up() {
        let (mut sink, _held) = orphaned();
        assert!(answers(move || sink.stop()).is_some(), "stop returns");
        // It ends after it was asked.
        let (tx, held) = pw::channel::channel::<LoopCmd>();
        let thread = thread::spawn(|| thread::sleep(Duration::from_millis(150)));
        let running = MainLoop { tx, thread: Some(thread) };
        let answer = answers(move || running.ask(|reply| LoopCmd::Stop { reply }));
        assert_eq!(answer, Some(None));
        drop(held);
    }

    #[test]
    fn format_pod_round_trips_f32le_stereo_and_mono() {
        for &(rate, channels, expected_pos0) in &[
            (44_100u32, 2u16, spa::sys::SPA_AUDIO_CHANNEL_FL),
            (48_000u32, 1u16, spa::sys::SPA_AUDIO_CHANNEL_MONO),
            (96_000u32, 6u16, spa::sys::SPA_AUDIO_CHANNEL_FL),
        ] {
            let bytes = build_audio_format_pod(StreamSpec { rate, channels }).unwrap();
            let pod = Pod::from_bytes(&bytes).expect("valid SPA pod");
            let mut parsed = AudioInfoRaw::new();
            parsed.parse(pod).expect("parse AudioInfoRaw");
            assert_eq!(parsed.format(), AudioFormat::F32LE);
            assert_eq!(parsed.rate(), rate);
            assert_eq!(parsed.channels(), channels as u32);
            assert_eq!(parsed.position()[0], expected_pos0);
        }
    }

    #[test]
    fn the_graphs_delay_in_time() {
        let ms = Duration::from_millis;
        assert_eq!(heard_after(9600, 1, 48_000, 0, 44_100), ms(200));
        assert_eq!(heard_after(9600, 1, 48_000, 441, 44_100), ms(210));
        assert_eq!(heard_after(-5, 1, 48_000, 441, 44_100), ms(10));
        assert_eq!(heard_after(9600, 1, 0, 441, 44_100), ms(10));
        assert_eq!(heard_after(i64::MAX, u32::MAX, 1, u64::MAX, 1), Duration::from_micros(u64::MAX));
    }

    #[test]
    fn default_linger_only_bridges_a_skip() {
        // The engine owns the 30 s pause hold; the sink only bridges a stop()/start() gap.
        assert_eq!(DEFAULT_LINGER, Duration::from_secs(2));
    }

    #[test]
    fn validate_spec_rejects_invalid_values() {
        assert!(validate_spec(StreamSpec { rate: 0, channels: 2 }).is_err());
        assert!(validate_spec(StreamSpec { rate: 44_100, channels: 0 }).is_err());
        assert!(validate_spec(StreamSpec {
            rate: 44_100,
            channels: (MAX_CHANNELS + 1) as u16
        })
        .is_err());
    }

    #[test]
    fn rt_fill_renders_full_frames_and_advances_clock() {
        let spec = StreamSpec {
            rate: 44_100,
            channels: 2,
        };
        let (mut prod, cons) = rtrb::RingBuffer::<f32>::new(64);
        for i in 0..16 {
            prod.push((i as f32) * 0.05).unwrap();
        }

        let metrics = Arc::new(SinkMetrics::default());
        let clock = Arc::new(StreamClock::new(1, spec));
        let renderer = Renderer::new(cons, Arc::clone(&clock), Arc::clone(&metrics));

        let mailbox = RtMailbox::new();
        mailbox.install(Box::new(RtSession {
            renderer,
            cancelled: Arc::new(AtomicBool::new(false)),
        }));

        let (mut ret_tx, _ret_rx) = rtrb::RingBuffer::new(4);
        let mut active = None;
        let mut scratch = vec![0.0f32; 64];
        let mut out = vec![0xFFu8; 8 * 2 * 4];

        let media = fill_output_buffer(
            &mut active,
            &mailbox,
            &mut ret_tx,
            &mut scratch,
            2,
            8,
            &mut out,
            Instant::now(),
        );
        assert_eq!(media, 8);
        assert_eq!(clock.snapshot().consumed, 8);
        assert_eq!(metrics.underruns(), 0);

        for (i, bytes) in out.as_chunks::<4>().0.iter().enumerate() {
            let got = f32::from_le_bytes(*bytes);
            let expected = (i as f32) * 0.05;
            assert!((got - expected).abs() < 1e-6, "sample {i}: {got} != {expected}");
        }
    }

    #[test]
    fn rt_fill_counts_underrun_and_zero_fills_shortfall() {
        let spec = StreamSpec {
            rate: 44_100,
            channels: 2,
        };
        let (mut prod, cons) = rtrb::RingBuffer::<f32>::new(64);
        // Push only 3 stereo frames (6 samples), plus 1 stray half-frame sample that must not be popped.
        for _ in 0..6 {
            prod.push(0.25).unwrap();
        }
        prod.push(0.99).unwrap();

        let metrics = Arc::new(SinkMetrics::default());
        let clock = Arc::new(StreamClock::new(1, spec));
        let renderer = Renderer::new(cons, Arc::clone(&clock), Arc::clone(&metrics));

        let mailbox = RtMailbox::new();
        mailbox.install(Box::new(RtSession {
            renderer,
            cancelled: Arc::new(AtomicBool::new(false)),
        }));

        let (mut ret_tx, _ret_rx) = rtrb::RingBuffer::new(4);
        let mut active = None;
        let mut scratch = vec![0.0f32; 64];
        let mut out = vec![0xFFu8; 8 * 2 * 4];

        let media = fill_output_buffer(
            &mut active,
            &mailbox,
            &mut ret_tx,
            &mut scratch,
            2,
            8,
            &mut out,
            Instant::now(),
        );
        assert_eq!(media, 3);
        assert_eq!(clock.snapshot().consumed, 3);
        assert_eq!(metrics.underruns(), 1);
        assert_eq!(metrics.underrun_frames(), 5);

        let samples: Vec<f32> = out
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect();
        assert!(samples[..6].iter().all(|&s| (s - 0.25).abs() < 1e-6));
        assert!(samples[6..].iter().all(|&s| s == 0.0));
    }

    #[test]
    fn rt_fill_pause_emits_silence_without_underrun_or_clock_advance() {
        let spec = StreamSpec {
            rate: 44_100,
            channels: 2,
        };
        let (mut prod, cons) = rtrb::RingBuffer::<f32>::new(64);
        // One stereo frame: silence after the first frame is an underrun (startup is not).
        prod.push(0.1).unwrap();
        prod.push(0.1).unwrap();
        let metrics = Arc::new(SinkMetrics::default());
        let clock = Arc::new(StreamClock::new(1, spec));
        let renderer = Renderer::new(cons, Arc::clone(&clock), Arc::clone(&metrics));

        let mailbox = RtMailbox::new();
        mailbox.install(Box::new(RtSession {
            renderer,
            cancelled: Arc::new(AtomicBool::new(false)),
        }));

        let (mut ret_tx, mut ret_rx) = rtrb::RingBuffer::new(4);
        let mut active = None;
        let mut scratch = vec![0.0f32; 64];
        let mut out = vec![0xAAu8; 8 * 2 * 4];

        // First callback picks up the session, plays one frame, then runs dry (1 underrun).
        let _ = fill_output_buffer(
            &mut active,
            &mailbox,
            &mut ret_tx,
            &mut scratch,
            2,
            8,
            &mut out,
            Instant::now(),
        );
        assert_eq!(metrics.underruns(), 1);

        // Now pause via mailbox: next callback must return old session to ret_tx,
        // emit pure silence, and NOT increment underruns or clock.
        mailbox.pause();
        out.fill(0xAA);
        let media = fill_output_buffer(
            &mut active,
            &mailbox,
            &mut ret_tx,
            &mut scratch,
            2,
            8,
            &mut out,
            Instant::now(),
        );
        assert_eq!(media, 0);
        assert!(out.iter().all(|&b| b == 0));
        assert_eq!(metrics.underruns(), 1);
        assert_eq!(clock.snapshot().consumed, 1);
        assert!(active.is_none());
        assert!(
            ret_rx.pop().is_ok(),
            "old RtSession must be returned to main-loop ring instead of dropped on RT thread"
        );
    }

    #[test]
    fn rt_fill_cancelled_session_emits_silence() {
        let spec = StreamSpec {
            rate: 44_100,
            channels: 2,
        };
        let (mut prod, cons) = rtrb::RingBuffer::<f32>::new(64);
        for _ in 0..16 {
            prod.push(0.5).unwrap();
        }
        let metrics = Arc::new(SinkMetrics::default());
        let clock = Arc::new(StreamClock::new(1, spec));
        let cancelled = Arc::new(AtomicBool::new(true));
        let renderer = Renderer::new(cons, Arc::clone(&clock), Arc::clone(&metrics));

        let mailbox = RtMailbox::new();
        mailbox.install(Box::new(RtSession {
            renderer,
            cancelled: Arc::clone(&cancelled),
        }));

        let (mut ret_tx, _ret_rx) = rtrb::RingBuffer::new(4);
        let mut active = None;
        let mut scratch = vec![0.0f32; 64];
        let mut out = vec![0xFFu8; 8 * 2 * 4];

        let media = fill_output_buffer(
            &mut active,
            &mailbox,
            &mut ret_tx,
            &mut scratch,
            2,
            8,
            &mut out,
            Instant::now(),
        );
        assert_eq!(media, 0);
        assert!(out.iter().all(|&b| b == 0));
        assert_eq!(clock.snapshot().consumed, 0);
        assert_eq!(metrics.underruns(), 0);
    }

    #[test]
    fn rt_fill_counts_one_underrun_per_callback_when_split_into_chunks() {
        let spec = StreamSpec {
            rate: 44_100,
            channels: 2,
        };
        let (mut prod, cons) = rtrb::RingBuffer::<f32>::new(64);
        // Two stereo frames, then the ring runs dry inside a callback that needs three chunks.
        for _ in 0..4 {
            prod.push(0.5).unwrap();
        }
        let metrics = Arc::new(SinkMetrics::default());
        let clock = Arc::new(StreamClock::new(1, spec));
        let renderer = Renderer::new(cons, Arc::clone(&clock), Arc::clone(&metrics));
        let mailbox = RtMailbox::new();
        mailbox.install(Box::new(RtSession {
            renderer,
            cancelled: Arc::new(AtomicBool::new(false)),
        }));
        let (mut ret_tx, _ret_rx) = rtrb::RingBuffer::new(4);
        let mut active = None;
        // Scratch holds 4 frames; the callback wants 12, so it renders in three chunks.
        let mut scratch = vec![0.0f32; 8];
        let mut out = vec![0xFFu8; 12 * 2 * 4];

        let media = fill_output_buffer(
            &mut active,
            &mailbox,
            &mut ret_tx,
            &mut scratch,
            2,
            12,
            &mut out,
            Instant::now(),
        );
        assert_eq!(media, 2);
        assert_eq!(metrics.underruns(), 1, "one callback, one underrun");
        assert_eq!(metrics.underrun_frames(), 10);
        assert_eq!(metrics.callbacks(), 1, "one device callback");
        assert!(out[2 * 2 * 4..].iter().all(|&b| b == 0));
    }

    #[test]
    fn rt_fill_chunks_anchor_at_their_own_start_time() {
        let spec = StreamSpec {
            rate: 44_100,
            channels: 1,
        };
        let (mut prod, cons) = rtrb::RingBuffer::<f32>::new(64);
        for _ in 0..16 {
            prod.push(0.5).unwrap();
        }
        let metrics = Arc::new(SinkMetrics::default());
        let clock = Arc::new(StreamClock::new(1, spec));
        let renderer = Renderer::new(cons, Arc::clone(&clock), Arc::clone(&metrics));
        let mailbox = RtMailbox::new();
        mailbox.install(Box::new(RtSession {
            renderer,
            cancelled: Arc::new(AtomicBool::new(false)),
        }));
        let (mut ret_tx, _ret_rx) = rtrb::RingBuffer::new(4);
        let mut active = None;
        let mut scratch = vec![0.0f32; 4];
        let mut out = vec![0u8; 8 * 4];
        let now = Instant::now();
        fill_output_buffer(&mut active, &mailbox, &mut ret_tx, &mut scratch, 1, 8, &mut out, now);
        let snap = clock.snapshot();
        assert_eq!((snap.block_start, snap.consumed), (4, 8));
        // Frame 0 was consumed at the callback's start.
        let t0 = snap.time_of(0);
        let diff = t0.max(now) - t0.min(now);
        assert!(diff < Duration::from_micros(1), "frame 0 anchored {diff:?} away from the callback");
    }

    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "return ring")]
    fn rt_fill_never_drops_a_session_when_the_return_ring_is_full() {
        let spec = StreamSpec {
            rate: 44_100,
            channels: 2,
        };
        let metrics = Arc::new(SinkMetrics::default());
        let mailbox = RtMailbox::new();
        let (mut ret_tx, _ret_rx) = rtrb::RingBuffer::new(1);
        let mut active = None;
        let mut scratch = vec![0.0f32; 16];
        let mut out = vec![0u8; 4 * 2 * 4];
        for epoch in 1..=3 {
            let (_prod, cons) = rtrb::RingBuffer::<f32>::new(16);
            let clock = Arc::new(StreamClock::new(epoch, spec));
            mailbox.install(Box::new(RtSession {
                renderer: Renderer::new(cons, clock, Arc::clone(&metrics)),
                cancelled: Arc::new(AtomicBool::new(false)),
            }));
            fill_output_buffer(&mut active, &mailbox, &mut ret_tx, &mut scratch, 2, 4, &mut out, Instant::now());
        }
    }
}
