#![cfg(target_os = "linux")]

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, bounded, unbounded};
use phlow_app::inhibit::{
    Clock, InhibitorGuard, Logind, SleepInhibitor, spawn_inhibitor_with,
};
use phlow_audio::{AudioEvent, PlaybackStatus};

fn status(playing: bool) -> PlaybackStatus {
    PlaybackStatus {
        key: None,
        track: None,
        playing,
        position_ms: 0,
        at: Instant::now(),
        duration_ms: 180_000,
        end_ms: None,
        volume: 1.0,
        muted: false,
        delay: Duration::ZERO,
    }
}

#[derive(Clone, Default)]
struct FakeLogindState {
    held: Arc<AtomicUsize>,
    acquires: Arc<AtomicUsize>,
    releases: Arc<AtomicUsize>,
    fail: Arc<AtomicBool>,
    last_who_why: Arc<Mutex<Option<(String, String)>>>,
    acquired_tx: Arc<Mutex<Option<Sender<()>>>>,
    released_tx: Arc<Mutex<Option<Sender<()>>>>,
}

impl FakeLogindState {
    fn watch_events(&self) -> (Receiver<()>, Receiver<()>) {
        let (atx, arx) = unbounded();
        let (rtx, rrx) = unbounded();
        *self.acquired_tx.lock().unwrap() = Some(atx);
        *self.released_tx.lock().unwrap() = Some(rtx);
        (arx, rrx)
    }
}

struct FakeGuard {
    state: FakeLogindState,
}

impl Drop for FakeGuard {
    fn drop(&mut self) {
        self.state.held.fetch_sub(1, Ordering::SeqCst);
        self.state.releases.fetch_add(1, Ordering::SeqCst);
        if let Some(tx) = self.state.released_tx.lock().unwrap().as_ref() {
            let _ = tx.send(());
        }
    }
}

struct FakeLogind {
    state: FakeLogindState,
}

impl Logind for FakeLogind {
    fn inhibit_sleep(&mut self, who: &str, why: &str) -> Result<InhibitorGuard, String> {
        self.state.acquires.fetch_add(1, Ordering::SeqCst);
        *self.state.last_who_why.lock().unwrap() = Some((who.to_owned(), why.to_owned()));
        if self.state.fail.load(Ordering::SeqCst) {
            return Err("fake logind refused".into());
        }
        self.state.held.fetch_add(1, Ordering::SeqCst);
        if let Some(tx) = self.state.acquired_tx.lock().unwrap().as_ref() {
            let _ = tx.send(());
        }
        Ok(Box::new(FakeGuard { state: self.state.clone() }))
    }
}

struct FakeClockInner {
    now: Instant,
    waiters: Vec<(Instant, Sender<Instant>)>,
    armed_tx: Option<Sender<Instant>>,
}

struct FakeClock {
    inner: Mutex<FakeClockInner>,
}

impl FakeClock {
    fn new(start: Instant) -> (Arc<Self>, Receiver<Instant>) {
        let (tx, rx) = unbounded();
        let clock = Arc::new(Self {
            inner: Mutex::new(FakeClockInner {
                now: start,
                waiters: Vec::new(),
                armed_tx: Some(tx),
            }),
        });
        (clock, rx)
    }

    fn advance(&self, delta: Duration) {
        let mut g = self.inner.lock().unwrap();
        g.now += delta;
        let now = g.now;
        let mut remaining = Vec::new();
        for (deadline, tx) in g.waiters.drain(..) {
            if now >= deadline {
                let _ = tx.send(now);
            } else {
                remaining.push((deadline, tx));
            }
        }
        g.waiters = remaining;
    }
}

impl Clock for FakeClock {
    fn now(&self) -> Instant {
        self.inner.lock().unwrap().now
    }

    fn at(&self, deadline: Instant) -> Receiver<Instant> {
        let mut g = self.inner.lock().unwrap();
        let (tx, rx) = bounded(1);
        if let Some(armed) = g.armed_tx.as_ref() {
            let _ = armed.send(deadline);
        }
        if g.now >= deadline {
            let _ = tx.send(g.now);
        } else {
            g.waiters.push((deadline, tx));
        }
        rx
    }
}

#[test]
fn inhibitor_releases_after_sixty_seconds() {
    let state = FakeLogindState::default();
    let mut inh = SleepInhibitor::with_backend(FakeLogind { state: state.clone() });
    let t0 = Instant::now();

    inh.on_status(&status(true), t0);
    assert!(inh.is_held());
    assert_eq!(state.held.load(Ordering::SeqCst), 1);
    assert_eq!(state.acquires.load(Ordering::SeqCst), 1);
    assert_eq!(inh.next_release(), None);

    // Pause at t0: still held at 59 s, released at 61 s.
    inh.on_status(&status(false), t0);
    assert!(inh.is_held());
    assert_eq!(inh.next_release(), Some(t0 + Duration::from_secs(60)));

    assert!(inh.poll(t0 + Duration::from_secs(59)));
    assert_eq!(state.held.load(Ordering::SeqCst), 1);

    assert!(!inh.poll(t0 + Duration::from_secs(61)));
    assert_eq!(state.held.load(Ordering::SeqCst), 0);
    assert_eq!(state.releases.load(Ordering::SeqCst), 1);
    assert_eq!(inh.next_release(), None);
}

#[test]
fn runner_releases_after_sixty_seconds_with_no_further_events() {
    let state = FakeLogindState::default();
    let (acquired_rx, released_rx) = state.watch_events();
    let t0 = Instant::now();
    let (clock, armed_rx) = FakeClock::new(t0);
    let (tx, rx) = unbounded();
    let inh = SleepInhibitor::with_backend(FakeLogind { state: state.clone() });
    let handle = spawn_inhibitor_with(rx, inh, clock.clone());

    tx.send(AudioEvent::Status(status(true))).unwrap();
    acquired_rx.recv_timeout(Duration::from_secs(2)).expect("acquired while playing");
    assert_eq!(state.held.load(Ordering::SeqCst), 1);

    // Pause once and send NO further events at all.
    tx.send(AudioEvent::Status(status(false))).unwrap();
    let deadline = armed_rx.recv_timeout(Duration::from_secs(2)).expect("60 s release armed");
    assert_eq!(deadline, t0 + Duration::from_secs(60));

    // At 59 s: still held.
    clock.advance(Duration::from_secs(59));
    assert!(released_rx.recv_timeout(Duration::from_millis(80)).is_err());
    assert_eq!(state.held.load(Ordering::SeqCst), 1);

    // At 61 s: released automatically with no further events.
    clock.advance(Duration::from_secs(2));
    released_rx.recv_timeout(Duration::from_secs(2)).expect("released at 61 s");
    assert_eq!(state.held.load(Ordering::SeqCst), 0);
    assert_eq!(state.releases.load(Ordering::SeqCst), 1);

    handle.stop();
}

#[test]
fn play_at_thirty_seconds_cancels_release() {
    let state = FakeLogindState::default();
    let (acquired_rx, released_rx) = state.watch_events();
    let t0 = Instant::now();
    let (clock, armed_rx) = FakeClock::new(t0);
    let (tx, rx) = unbounded();
    let inh = SleepInhibitor::with_backend(FakeLogind { state: state.clone() });
    let handle = spawn_inhibitor_with(rx, inh, clock.clone());

    tx.send(AudioEvent::Status(status(true))).unwrap();
    acquired_rx.recv_timeout(Duration::from_secs(2)).expect("acquired");

    tx.send(AudioEvent::Status(status(false))).unwrap();
    armed_rx.recv_timeout(Duration::from_secs(2)).expect("armed");

    // Resume playing at 30 s: cancels the pending release without re-acquiring.
    clock.advance(Duration::from_secs(30));
    tx.send(AudioEvent::Status(status(true))).unwrap();
    assert!(handle.sync(Duration::from_secs(2)));

    // Advance past the original 60 s deadline (to 65 s): must STILL be held.
    clock.advance(Duration::from_secs(35));
    assert!(handle.sync(Duration::from_secs(2)));
    assert!(released_rx.try_recv().is_err());
    assert_eq!(state.held.load(Ordering::SeqCst), 1);
    assert_eq!(state.acquires.load(Ordering::SeqCst), 1);
    assert_eq!(state.releases.load(Ordering::SeqCst), 0);

    // A later pause arms a fresh 60 s window from t0 + 65 s.
    tx.send(AudioEvent::Status(status(false))).unwrap();
    let deadline = armed_rx.recv_timeout(Duration::from_secs(2)).expect("fresh deadline");
    assert_eq!(deadline, t0 + Duration::from_secs(125));

    clock.advance(Duration::from_secs(59));
    assert!(released_rx.recv_timeout(Duration::from_millis(80)).is_err());
    assert_eq!(state.held.load(Ordering::SeqCst), 1);

    clock.advance(Duration::from_secs(2));
    released_rx.recv_timeout(Duration::from_secs(2)).expect("released after second pause");
    assert_eq!(state.held.load(Ordering::SeqCst), 0);

    handle.stop();
}

#[test]
fn failure_is_logged_once_and_does_not_spam() {
    let state = FakeLogindState::default();
    state.fail.store(true, Ordering::SeqCst);
    let logs: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let logs_cb = logs.clone();
    let mut inh = SleepInhibitor::with_logger(FakeLogind { state: state.clone() }, move |msg| {
        logs_cb.lock().unwrap().push(msg.to_owned());
    });
    let t0 = Instant::now();

    // Repeated playing statuses in the same play session do not re-hit logind or re-log.
    for i in 0..5 {
        inh.on_status(&status(true), t0 + Duration::from_millis(250 * i));
    }
    assert!(!inh.is_held());
    assert_eq!(state.acquires.load(Ordering::SeqCst), 1);
    assert_eq!(logs.lock().unwrap().len(), 1);

    // Pause then play again: retries logind, still fails, still logged only once overall.
    inh.on_status(&status(false), t0 + Duration::from_secs(2));
    inh.on_status(&status(true), t0 + Duration::from_secs(3));
    assert!(!inh.is_held());
    assert_eq!(state.acquires.load(Ordering::SeqCst), 2);
    assert_eq!(logs.lock().unwrap().len(), 1);
}

#[test]
fn quit_releases_immediately() {
    // Stopping the handle while playing releases immediately.
    let state = FakeLogindState::default();
    let (acquired_rx, released_rx) = state.watch_events();
    let (clock, _armed_rx) = FakeClock::new(Instant::now());
    let (tx, rx) = unbounded();
    let inh = SleepInhibitor::with_backend(FakeLogind { state: state.clone() });
    let handle = spawn_inhibitor_with(rx, inh, clock);

    tx.send(AudioEvent::Status(status(true))).unwrap();
    acquired_rx.recv_timeout(Duration::from_secs(2)).expect("acquired");
    assert_eq!(state.held.load(Ordering::SeqCst), 1);

    handle.stop();
    released_rx.recv_timeout(Duration::from_secs(2)).expect("released on stop");
    assert_eq!(state.held.load(Ordering::SeqCst), 0);

    // Dropping the audio event sender while paused (with 50 s left) also releases immediately.
    let state2 = FakeLogindState::default();
    let (acq2, rel2) = state2.watch_events();
    let (clock2, armed2) = FakeClock::new(Instant::now());
    let (tx2, rx2) = unbounded();
    let inh2 = SleepInhibitor::with_backend(FakeLogind { state: state2.clone() });
    let handle2 = spawn_inhibitor_with(rx2, inh2, clock2);

    tx2.send(AudioEvent::Status(status(true))).unwrap();
    acq2.recv_timeout(Duration::from_secs(2)).expect("acquired 2");
    tx2.send(AudioEvent::Status(status(false))).unwrap();
    armed2.recv_timeout(Duration::from_secs(2)).expect("armed 2");
    drop(tx2);

    rel2.recv_timeout(Duration::from_secs(2)).expect("released when channel closed");
    assert_eq!(state2.held.load(Ordering::SeqCst), 0);
    handle2.stop();
}

#[test]
fn repeated_paused_status_does_not_extend_deadline() {
    let state = FakeLogindState::default();
    let mut inh = SleepInhibitor::with_backend(FakeLogind { state: state.clone() });
    let t0 = Instant::now();

    inh.on_status(&status(true), t0);
    inh.on_status(&status(false), t0);
    // A pause-fade settle or seek while paused arrives at 40 s.
    inh.on_status(&status(false), t0 + Duration::from_secs(40));
    assert_eq!(inh.next_release(), Some(t0 + Duration::from_secs(60)));
    assert!(inh.poll(t0 + Duration::from_secs(59)));
    assert!(!inh.poll(t0 + Duration::from_secs(61)));
    assert_eq!(state.held.load(Ordering::SeqCst), 0);
}

/// A logind that answers only when told to, or never.
struct SilentLogind {
    state: FakeLogindState,
    answer: Receiver<()>,
}

impl Logind for SilentLogind {
    fn inhibit_sleep(&mut self, who: &str, why: &str) -> Result<InhibitorGuard, String> {
        let _ = self.answer.recv();
        FakeLogind { state: self.state.clone() }.inhibit_sleep(who, why)
    }
}

/// How long `f` takes; more than eight seconds fails the test instead of hanging it.
fn timed(f: impl FnOnce() + Send + 'static) -> Duration {
    let (tx, rx) = bounded(1);
    let asked = Instant::now();
    std::thread::spawn(move || {
        f();
        let _ = tx.send(());
    });
    rx.recv_timeout(Duration::from_secs(8)).expect("it hangs");
    asked.elapsed()
}

#[test]
fn a_logind_that_never_answers_delays_nothing() {
    let state = FakeLogindState::default();
    let logs = Arc::new(AtomicUsize::new(0));
    let (answer_tx, answer) = unbounded();
    let (clock, _armed) = FakeClock::new(Instant::now());
    let (tx, rx) = unbounded();
    let counted = logs.clone();
    let inh = SleepInhibitor::with_logger(SilentLogind { state: state.clone(), answer }, move |_| {
        counted.fetch_add(1, Ordering::SeqCst);
    });
    let handle = spawn_inhibitor_with(rx, inh, clock);
    for playing in [true, false, true, false, true] {
        tx.send(AudioEvent::Status(status(playing))).unwrap();
    }
    // The events behind the question are read all the same, so they do not pile up.
    assert!(handle.sync(Duration::from_secs(4)), "the events wait for logind");
    assert!(tx.is_empty());
    assert_eq!(logs.load(Ordering::SeqCst), 1);

    // A late answer is for a question nobody asks any more: the lock is let go at once.
    let (_, released) = state.watch_events();
    answer_tx.send(()).unwrap();
    released.recv_timeout(Duration::from_secs(2)).expect("a late lock is let go");
    assert_eq!(state.held.load(Ordering::SeqCst), 0);

    // The next time it plays, logind is asked again; it is silent again, and the app quits.
    tx.send(AudioEvent::Status(status(false))).unwrap();
    tx.send(AudioEvent::Status(status(true))).unwrap();
    let took = timed(move || handle.stop());
    assert!(took < Duration::from_secs(3), "quitting took {took:?}");
}

/// A clock whose `now` waits for a permit once `gated`.
struct GatedClock {
    clock: Arc<FakeClock>,
    gated: AtomicBool,
    asked: Sender<()>,
    permits: Receiver<()>,
}

impl Clock for GatedClock {
    fn now(&self) -> Instant {
        if self.gated.swap(false, Ordering::SeqCst) {
            let _ = self.asked.send(());
            let _ = self.permits.recv();
        }
        self.clock.now()
    }

    fn at(&self, deadline: Instant) -> Receiver<Instant> {
        self.clock.at(deadline)
    }
}

#[test]
fn a_play_that_waits_is_heard_before_the_release() {
    // Which of two ready channels is read first is random, so one round proves little.
    for round in 0..24 {
        let state = FakeLogindState::default();
        let (acquired, _released) = state.watch_events();
        let (clock, armed) = FakeClock::new(Instant::now());
        let (asked_tx, asked) = unbounded();
        let (permit, permits) = unbounded();
        let gated =
            Arc::new(GatedClock { clock: clock.clone(), gated: AtomicBool::new(false), asked: asked_tx, permits });
        let (tx, rx) = unbounded();
        let inh = SleepInhibitor::with_backend(FakeLogind { state: state.clone() });
        let handle = spawn_inhibitor_with(rx, inh, gated.clone());
        tx.send(AudioEvent::Status(status(true))).unwrap();
        acquired.recv_timeout(Duration::from_secs(2)).expect("acquired");
        tx.send(AudioEvent::Status(status(false))).unwrap();
        armed.recv_timeout(Duration::from_secs(2)).expect("armed");

        // The thread is busy with one more paused status while the 60 s pass and Play is pressed.
        gated.gated.store(true, Ordering::SeqCst);
        tx.send(AudioEvent::Status(status(false))).unwrap();
        asked.recv_timeout(Duration::from_secs(2)).expect("busy");
        tx.send(AudioEvent::Status(status(true))).unwrap();
        // Time passes for the timer, and for the clock once the thread has read it.
        clock.advance(Duration::from_secs(61));
        permit.send(()).unwrap();
        assert!(handle.sync(Duration::from_secs(2)));
        assert_eq!(state.releases.load(Ordering::SeqCst), 0, "let go and taken again in round {round}");
        assert_eq!(state.held.load(Ordering::SeqCst), 1);
        handle.stop();
    }
}
