//! Sleep inhibitor via systemd-logind (`org.freedesktop.login1`).
//!
//! Holds a `sleep` inhibitor in `block` mode while audio is playing and arms a
//! cancellable 60-second release timer when playback pauses or stops, so a
//! paused engine (which sends no periodic status) still releases the lock on
//! time. Resuming playback cancels the pending release; quitting releases
//! immediately.
//!
//! logind is asked on a thread of its own and gets [`BUS_LIMIT`] to answer, from
//! the connection to the lock, so one that hangs holds up neither the events nor
//! the quit.

use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll, Wake, Waker};
use std::thread::{JoinHandle, Thread};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, bounded, never, select, unbounded};
use phlow_audio::{AudioEvent, PlaybackStatus};

/// How long the sleep inhibitor stays held after playback pauses or stops.
pub const RELEASE_DELAY: Duration = Duration::from_secs(60);

/// Longest wait for a bus to connect, answer a call or take a message, and for
/// a thread that uses one to end.
pub(crate) const BUS_LIMIT: Duration = Duration::from_secs(2);

/// A held sleep inhibitor lock. Dropping it releases the lock.
pub type InhibitorGuard = Box<dyn Send + 'static>;

/// System backend capable of acquiring a sleep inhibitor lock.
pub trait Logind: Send + 'static {
    /// Acquires a blocking `sleep` inhibitor and returns a guard that releases
    /// it when dropped.
    fn inhibit_sleep(&mut self, who: &str, why: &str) -> Result<InhibitorGuard, String>;
}

/// Real systemd-logind backend over the system D-Bus.
#[derive(Default)]
pub struct SystemLogind {
    conn: Option<zbus::Connection>,
}

impl SystemLogind {
    pub fn new() -> Self {
        Self { conn: None }
    }
}

impl Logind for SystemLogind {
    fn inhibit_sleep(&mut self, who: &str, why: &str) -> Result<InhibitorGuard, String> {
        let until = Instant::now() + BUS_LIMIT;
        // Put back only after an answer: a connection that failed is not used again.
        let conn = match self.conn.take() {
            Some(conn) => conn,
            None => by(until, zbus::Connection::system())
                .ok_or("the system bus does not answer")?
                .map_err(|e| format!("system bus unavailable: {e}"))?,
        };
        let question = ("sleep", who, why, "block");
        let call = conn.call_method(
            Some("org.freedesktop.login1"),
            "/org/freedesktop/login1",
            Some("org.freedesktop.login1.Manager"),
            "Inhibit",
            &question,
        );
        let reply = by(until, call)
            .ok_or("logind does not answer")?
            .map_err(|e| format!("logind Inhibit failed: {e}"))?;
        let fd: zbus::OwnedFd =
            reply.body().deserialize().map_err(|e| format!("invalid logind Inhibit reply: {e}"))?;
        self.conn = Some(conn);
        Ok(Box::new(fd))
    }
}

/// A logind on a thread of its own, so that waiting for it can end.
struct Asker {
    questions: Sender<Sender<Result<InhibitorGuard, String>>>,
    /// The thread is still in a call.
    busy: Arc<AtomicBool>,
}

impl Asker {
    fn new(mut logind: impl Logind) -> Self {
        let (questions, asked) = unbounded::<Sender<Result<InhibitorGuard, String>>>();
        let busy = Arc::new(AtomicBool::new(false));
        let calling = busy.clone();
        // Without the thread every question fails, like with a logind that is not there.
        let _ = std::thread::Builder::new().name("phlow-logind".into()).spawn(move || {
            for reply in asked {
                let answer = logind.inhibit_sleep("Phlow", "Playing audio");
                calling.store(false, Ordering::Release);
                // Nobody waits for a late answer: the lock in it is dropped here.
                let _ = reply.send(answer);
            }
        });
        Self { questions, busy }
    }

    fn ask(&self) -> Result<InhibitorGuard, String> {
        if self.busy.swap(true, Ordering::AcqRel) {
            return Err("logind has not answered yet".into());
        }
        let (reply, answer) = bounded(1);
        let _ = self.questions.send(reply);
        answer.recv_timeout(BUS_LIMIT).unwrap_or_else(|_| Err("logind does not answer".into()))
    }
}

/// Time source for the background inhibitor runner (real clock or test fake).
pub trait Clock: Send + Sync + 'static {
    fn now(&self) -> Instant;
    /// Returns a channel that fires once `now() >= deadline`.
    fn at(&self, deadline: Instant) -> Receiver<Instant>;
}

/// Real monotonic clock backed by `std::time::Instant` and `crossbeam_channel::at`.
#[derive(Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Instant {
        Instant::now()
    }

    fn at(&self, deadline: Instant) -> Receiver<Instant> {
        crossbeam_channel::at(deadline)
    }
}

type LogFn = Box<dyn FnMut(&str) + Send + 'static>;

/// State machine tracking a held sleep inhibitor and its delayed release.
pub struct SleepInhibitor {
    logind: Asker,
    guard: Option<InhibitorGuard>,
    release_at: Option<Instant>,
    attempt_failed: bool,
    logged_failure: bool,
    log: LogFn,
}

impl Default for SleepInhibitor {
    fn default() -> Self {
        Self::new()
    }
}

impl SleepInhibitor {
    pub fn new() -> Self {
        Self::with_backend(SystemLogind::new())
    }

    pub fn with_backend(logind: impl Logind) -> Self {
        Self::with_logger(logind, |msg| eprintln!("phlow: {msg}"))
    }

    pub fn with_logger(logind: impl Logind, log: impl FnMut(&str) + Send + 'static) -> Self {
        Self {
            logind: Asker::new(logind),
            guard: None,
            release_at: None,
            attempt_failed: false,
            logged_failure: false,
            log: Box::new(log),
        }
    }

    /// Updates inhibitor state from an engine `PlaybackStatus` at `now`.
    pub fn on_status(&mut self, st: &PlaybackStatus, now: Instant) {
        self.note(st.playing, now);
        self.poll(now);
    }

    /// Takes the lock, or arms its release. Never releases it: a Play may be
    /// waiting right behind this status.
    fn note(&mut self, playing: bool, now: Instant) {
        if !playing {
            self.attempt_failed = false;
            if self.guard.is_some() {
                self.release_at.get_or_insert(now + RELEASE_DELAY);
            }
            return;
        }
        self.release_at = None;
        if self.guard.is_some() || self.attempt_failed {
            return;
        }
        match self.logind.ask() {
            Ok(guard) => self.guard = Some(guard),
            Err(e) => {
                self.attempt_failed = true;
                if !self.logged_failure {
                    self.logged_failure = true;
                    (self.log)(&format!("sleep inhibitor unavailable: {e}"));
                }
            }
        }
    }

    /// Releases the inhibitor if its armed pause deadline has elapsed by `now`.
    /// Returns whether an inhibitor is still held.
    pub fn poll(&mut self, now: Instant) -> bool {
        if self.release_at.is_some_and(|deadline| now >= deadline) {
            self.release();
        }
        self.is_held()
    }

    /// The deadline at which a paused inhibitor will be released, if armed.
    pub fn next_release(&self) -> Option<Instant> {
        self.release_at
    }

    /// Whether a sleep inhibitor is currently held.
    pub fn is_held(&self) -> bool {
        self.guard.is_some()
    }

    /// Immediately releases any held inhibitor and cancels any pending release.
    pub fn release(&mut self) {
        self.guard = None;
        self.release_at = None;
    }
}

enum Ctrl {
    Stop,
    Sync(Sender<()>),
}

/// Handle to a running background sleep-inhibitor thread.
/// Dropping it or calling [`Self::stop`] releases any held lock and waits for the
/// thread, though not for long when logind hangs.
pub struct InhibitorHandle {
    ctrl: Option<Sender<Ctrl>>,
    thread: Option<JoinHandle<()>>,
}

impl InhibitorHandle {
    /// Releases any held inhibitor and waits for the background thread, up to 2 s.
    pub fn stop(mut self) {
        self.shutdown();
    }

    /// Test support: waits until all audio events sent before this call have been processed.
    #[doc(hidden)]
    pub fn sync(&self, wait: Duration) -> bool {
        let Some(ctrl) = self.ctrl.as_ref() else {
            return false;
        };
        let (tx, rx) = bounded(1);
        ctrl.send(Ctrl::Sync(tx)).is_ok() && rx.recv_timeout(wait).is_ok()
    }

    /// The lock goes as soon as the thread hears this.
    pub(crate) fn ask_to_stop(&mut self) {
        if let Some(ctrl) = self.ctrl.take() {
            let _ = ctrl.send(Ctrl::Stop);
        }
    }

    /// Waits for the thread, up to `until`.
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

impl Drop for InhibitorHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Spawns the background sleep-inhibitor thread driven by `events` (typically
/// from `audio.subscribe()`), using systemd-logind and the system clock.
pub fn spawn_inhibitor(events: Receiver<AudioEvent>) -> InhibitorHandle {
    spawn_inhibitor_with(events, SleepInhibitor::new(), Arc::new(SystemClock))
}

/// Spawns the background sleep-inhibitor thread with an injected backend and clock.
pub fn spawn_inhibitor_with<C: Clock>(
    events: Receiver<AudioEvent>,
    mut inhibitor: SleepInhibitor,
    clock: Arc<C>,
) -> InhibitorHandle {
    let (ctrl_tx, ctrl_rx) = unbounded::<Ctrl>();
    let thread = std::thread::Builder::new()
        .name("phlow-inhibit".into())
        .spawn(move || {
            let mut armed: Option<(Instant, Receiver<Instant>)> = None;
            loop {
                let deadline = inhibitor.next_release();
                if deadline != armed.as_ref().map(|(d, _)| *d) {
                    armed = deadline.map(|d| (d, clock.at(d)));
                }
                let timer = armed.as_ref().map_or_else(never, |(_, timer)| timer.clone());

                let mut synced = None;
                select! {
                    recv(ctrl_rx) -> msg => match msg {
                        Ok(Ctrl::Sync(reply)) => synced = Some(reply),
                        Ok(Ctrl::Stop) | Err(_) => break,
                    },
                    recv(events) -> ev => match ev {
                        Ok(AudioEvent::Status(st)) => inhibitor.note(st.playing, clock.now()),
                        Ok(_) => {}
                        Err(_) => break,
                    },
                    recv(timer) -> _ => {}
                }
                // Everything that waits is heard before the lock is let go.
                for ev in events.try_iter() {
                    if let AudioEvent::Status(st) = ev {
                        inhibitor.note(st.playing, clock.now());
                    }
                }
                inhibitor.poll(clock.now());
                if let Some(reply) = synced {
                    let _ = reply.send(());
                }
            }
            inhibitor.release();
        })
        .expect("spawn sleep inhibitor thread");
    InhibitorHandle { ctrl: Some(ctrl_tx), thread: Some(thread) }
}

// -------------------------------------------------------------------- bounded waits

/// Runs `future` on this thread, and gives it up once `limit` has passed.
pub(crate) fn within<F: Future>(limit: Duration, future: F) -> Option<F::Output> {
    by(Instant::now() + limit, future)
}

/// Runs `future` on this thread, and gives it up at `deadline`.
fn by<F: Future>(deadline: Instant, future: F) -> Option<F::Output> {
    struct Unpark(Thread);
    impl Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = Waker::from(Arc::new(Unpark(std::thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut future = pin!(future);
    loop {
        if let Poll::Ready(output) = future.as_mut().poll(&mut cx) {
            return Some(output);
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return None;
        }
        std::thread::park_timeout(left);
    }
}

/// Waits until `deadline` for `thread` to end, and then leaves it to itself.
pub(crate) fn join_by(deadline: Instant, thread: JoinHandle<()>) {
    while !thread.is_finished() {
        if Instant::now() >= deadline {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let _ = thread.join();
}
