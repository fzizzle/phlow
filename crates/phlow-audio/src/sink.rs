//! The output side: the `Sink` contract, the per-epoch stream clock and the real-time renderer
//! every sink calls. The renderer is the only code that runs in an audio callback; it never
//! allocates, locks, logs or sends messages. It talks to the engine through atomics only.

use crate::volume::{FADE_MS, Ramp};
use crate::{AudioError, StreamSpec};
use rtrb::Consumer;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering, fence};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// An audio output. `start` begins a stream epoch that renders from `consumer` with a fresh
/// `clock`; `stop` ends it. The metrics handle is the same object across epochs.
///
/// A sink that loses its device mid-epoch says so with [`SinkMetrics::report_failure`], tagged
/// with the epoch's [`StreamClock::epoch`]; the engine polls for it and pauses.
pub trait Sink: Send {
    fn start(&mut self, spec: StreamSpec, consumer: Consumer<f32>, clock: Arc<StreamClock>) -> Result<(), AudioError>;
    /// Ends the current epoch. When it returns, no new audio callback starts on the old
    /// consumer, but a callback already running may finish its block: up to one device
    /// quantum more may be read from the old consumer and published on the old clock after
    /// `stop` returns. Callers must treat a stopped epoch's clock as dead, as the engine does
    /// (it drops the epoch before calling `stop`). `stop` does not wait for that block, so that
    /// it never blocks the caller on the audio thread, and never hangs on a graph that has
    /// stopped calling back.
    fn stop(&mut self);
    fn metrics(&self) -> Arc<SinkMetrics>;
}

/// Counters that outlive stream restarts. Paused silence and the silence after the last track
/// are not underruns.
#[derive(Debug, Default)]
pub struct SinkMetrics {
    callbacks: AtomicU64,
    frames: AtomicU64,
    underruns: AtomicU64,
    underrun_frames: AtomicU64,
    held_blocks: AtomicU64,
    held_frames: AtomicU64,
    failures: AtomicU64,
    failure: Mutex<Option<(u64, String)>>,
}

impl SinkMetrics {
    pub fn callbacks(&self) -> u64 {
        self.callbacks.load(Ordering::Relaxed)
    }
    /// Media frames rendered, over all epochs.
    pub fn frames(&self) -> u64 {
        self.frames.load(Ordering::Relaxed)
    }
    /// Callbacks that ran short of audio while playing.
    pub fn underruns(&self) -> u64 {
        self.underruns.load(Ordering::Relaxed)
    }
    pub fn underrun_frames(&self) -> u64 {
        self.underrun_frames.load(Ordering::Relaxed)
    }
    /// Callbacks that output silence because the engine held the renderer for a cut.
    pub fn held_blocks(&self) -> u64 {
        self.held_blocks.load(Ordering::Relaxed)
    }
    pub fn held_frames(&self) -> u64 {
        self.held_frames.load(Ordering::Relaxed)
    }

    /// Reports that epoch `epoch`'s output failed (the device or the sound server went away).
    /// The latest report replaces an unread one. Locks and allocates: never call it from an
    /// audio callback.
    pub fn report_failure(&self, epoch: u64, message: impl Into<String>) {
        let mut slot = self.failure.lock().unwrap_or_else(|e| e.into_inner());
        *slot = Some((epoch, message.into()));
        self.failures.fetch_add(1, Ordering::Release);
    }

    /// Failures reported so far, over all epochs.
    pub fn failures(&self) -> u64 {
        self.failures.load(Ordering::Acquire)
    }

    /// Takes the unread failure report, if any: the failed epoch and why.
    pub(crate) fn take_failure(&self) -> Option<(u64, String)> {
        self.failure.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}

/// A point on an epoch's sample clock, read coherently: `consumed` media frames had been
/// consumed when the block that began at frame `block_start` started at `anchor`.
#[derive(Clone, Copy, Debug)]
pub struct ClockSnapshot {
    pub epoch: u64,
    pub consumed: u64,
    pub block_start: u64,
    pub anchor: Instant,
    pub rate: u32,
}

impl ClockSnapshot {
    /// When epoch frame `frame` was (or will be) consumed, assuming continuous playback from the
    /// anchor. Frames before the block extrapolate backwards, which covers a late reader.
    pub fn time_of(&self, frame: u64) -> Instant {
        let off = (frame as i128 - self.block_start as i128) * 1_000_000_000 / self.rate.max(1) as i128;
        add_ns(self.anchor, off)
    }
}

fn add_ns(t: Instant, ns: i128) -> Instant {
    if ns >= 0 {
        t + Duration::from_nanos(ns as u64)
    } else {
        t.checked_sub(Duration::from_nanos((-ns) as u64)).unwrap_or(t)
    }
}

/// No output is later than this. A longer delay is a wrong report.
const LONGEST_DELAY: Duration = Duration::from_secs(1);

/// How long it is until the host time `host`, for a clock whose ticks last `timebase.0 /
/// timebase.1` nanoseconds. Zero for a time that has passed. Core Audio tells times like this;
/// it stands here so that every system tests it.
#[cfg(any(test, target_os = "macos"))]
pub(crate) fn until(host: u64, now: u64, (numer, denom): (u32, u32)) -> Duration {
    let ticks = u128::from(host.saturating_sub(now));
    let ns = (ticks * u128::from(numer)).checked_div(denom.into()).unwrap_or(0);
    Duration::from_nanos(ns.min(u64::MAX.into()) as u64)
}

/// Shared atomic state for one stream epoch. Frame indices count complete media frames from the
/// start of the epoch; underrun and paused silence are not counted.
#[derive(Debug)]
pub struct StreamClock {
    epoch: u64,
    spec: StreamSpec,
    base: Instant,
    force_mute: AtomicBool,
    fade_in: AtomicBool,
    // Published by the renderer.
    seq: AtomicU64,
    consumed: AtomicU64,
    block_start: AtomicU64,
    anchor_ns: AtomicI64,
    pub(crate) popped: AtomicU64,
    in_block: AtomicBool,
    faded_out: AtomicBool,
    pub(crate) cut_applied: AtomicU64,
    /// In microseconds. 0: not known.
    delay: AtomicU32,
    // Written by the engine.
    hold: AtomicBool,
    playing: AtomicBool,
    gain: AtomicU32,
    producer_done: AtomicBool,
    cut_seq: AtomicU64,
    cut_from: AtomicU64,
    cut_to: AtomicU64,
}

impl StreamClock {
    pub fn new(epoch: u64, spec: StreamSpec) -> StreamClock {
        StreamClock {
            epoch,
            spec,
            base: Instant::now(),
            force_mute: AtomicBool::new(false),
            fade_in: AtomicBool::new(false),
            seq: AtomicU64::new(0),
            consumed: AtomicU64::new(0),
            block_start: AtomicU64::new(0),
            anchor_ns: AtomicI64::new(0),
            popped: AtomicU64::new(0),
            in_block: AtomicBool::new(false),
            faded_out: AtomicBool::new(false),
            cut_applied: AtomicU64::new(0),
            delay: AtomicU32::new(0),
            hold: AtomicBool::new(false),
            playing: AtomicBool::new(true),
            gain: AtomicU32::new(1.0f32.to_bits()),
            producer_done: AtomicBool::new(false),
            cut_seq: AtomicU64::new(0),
            cut_from: AtomicU64::new(0),
            cut_to: AtomicU64::new(0),
        }
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    pub fn spec(&self) -> StreamSpec {
        self.spec
    }

    /// The latest published (epoch, consumed, anchor) triple, never torn.
    pub fn snapshot(&self) -> ClockSnapshot {
        loop {
            let s1 = self.seq.load(Ordering::Acquire);
            if s1 & 1 == 1 {
                std::hint::spin_loop();
                continue;
            }
            let consumed = self.consumed.load(Ordering::Relaxed);
            let block_start = self.block_start.load(Ordering::Relaxed);
            let anchor = self.anchor_ns.load(Ordering::Relaxed);
            fence(Ordering::Acquire);
            if self.seq.load(Ordering::Relaxed) == s1 {
                return ClockSnapshot {
                    epoch: self.epoch,
                    consumed,
                    block_start,
                    anchor: add_ns(self.base, anchor as i128),
                    rate: self.spec.rate,
                };
            }
        }
    }

    fn publish(&self, block_start: u64, consumed: u64, anchor: Instant) {
        let ns = match anchor.checked_duration_since(self.base) {
            Some(d) => d.as_nanos() as i64,
            None => -(self.base.duration_since(anchor).as_nanos() as i64),
        };
        let s = self.seq.load(Ordering::Relaxed);
        self.seq.store(s + 1, Ordering::Relaxed);
        fence(Ordering::Release);
        self.block_start.store(block_start, Ordering::Relaxed);
        self.consumed.store(consumed, Ordering::Relaxed);
        self.anchor_ns.store(ns, Ordering::Relaxed);
        self.seq.store(s + 2, Ordering::Release);
    }

    /// From the audio callback: how long until its first frame is heard. Safe in real time. The
    /// first value is taken as it is and later ones little by little, so that the jitter of a
    /// resampler does not reach the picture.
    pub fn set_delay(&self, delay: Duration) {
        let to = delay.min(LONGEST_DELAY).as_micros() as i64;
        let now = i64::from(self.delay.load(Ordering::Relaxed));
        let next = if now == 0 { to } else { now + (to - now) / 8 };
        self.delay.store(next as u32, Ordering::Relaxed);
    }

    /// How long after its time on this clock a frame is heard. Zero: not known.
    pub fn delay(&self) -> Duration {
        Duration::from_micros(self.delay.load(Ordering::Relaxed).into())
    }

    // ----- engine side ------------------------------------------------------------------------

    pub(crate) fn set_force_mute(&self, on: bool) {
        self.force_mute.store(on, Ordering::Release);
    }

    /// Whether a new renderer starts silent and fades in (a seek or a resume mid-song).
    pub(crate) fn set_fade_in(&self, on: bool) {
        self.fade_in.store(on, Ordering::Release);
    }

    pub(crate) fn set_playing(&self, on: bool) {
        self.playing.store(on, Ordering::Release);
    }

    pub(crate) fn set_gain(&self, gain: f32) {
        self.gain.store(gain.to_bits(), Ordering::Release);
    }

    pub(crate) fn set_producer_done(&self, done: bool) {
        self.producer_done.store(done, Ordering::Release);
    }

    /// The renderer has finished a pause fade and stopped consuming.
    pub(crate) fn faded_out(&self) -> bool {
        self.faded_out.load(Ordering::Acquire)
    }

    pub(crate) fn popped(&self) -> u64 {
        self.popped.load(Ordering::Acquire)
    }

    /// Stops the renderer at a block boundary so `popped` and `consumed` stay still until
    /// `release`. Returns false if a block did not finish in time.
    pub(crate) fn hold(&self) -> bool {
        self.hold.store(true, Ordering::SeqCst);
        let deadline = Instant::now() + Duration::from_millis(200);
        while self.in_block.load(Ordering::SeqCst) {
            if Instant::now() > deadline {
                return false;
            }
            std::hint::spin_loop();
            std::thread::yield_now();
        }
        true
    }

    pub(crate) fn release(&self) {
        self.hold.store(false, Ordering::SeqCst);
    }

    /// While held: when the renderer reaches ring frame `from` it drops frames up to `to`.
    /// A newer cut replaces an unapplied one.
    pub(crate) fn post_cut(&self, from: u64, to: u64) -> u64 {
        let seq = self.cut_seq.load(Ordering::Relaxed) + 1;
        self.cut_from.store(from, Ordering::Relaxed);
        self.cut_to.store(to, Ordering::Relaxed);
        self.cut_seq.store(seq, Ordering::Release);
        seq
    }

    pub(crate) fn cut_pending(&self) -> Option<(u64, u64)> {
        let seq = self.cut_seq.load(Ordering::Acquire);
        if seq == 0 || self.cut_applied.load(Ordering::Acquire) >= seq {
            return None;
        }
        Some((self.cut_from.load(Ordering::Relaxed), self.cut_to.load(Ordering::Relaxed)))
    }
}

/// Pulls media frames from the ring for one epoch, applies the volume ramp, pause/resume fades
/// and the safety mute, and publishes the clock. Call `render` from the audio callback.
pub struct Renderer {
    consumer: Consumer<f32>,
    clock: Arc<StreamClock>,
    metrics: Arc<SinkMetrics>,
    ch: usize,
    popped: u64,
    consumed: u64,
    vol: Ramp,
    fade: Ramp,
    cut_seen: u64,
    cut: Option<(u64, u64, u64)>,
}

impl Renderer {
    pub fn new(consumer: Consumer<f32>, clock: Arc<StreamClock>, metrics: Arc<SinkMetrics>) -> Renderer {
        let spec = clock.spec();
        let gain = f32::from_bits(clock.gain.load(Ordering::Acquire));
        let start = if clock.fade_in.load(Ordering::Acquire) { 0.0 } else { 1.0 };
        Renderer {
            consumer,
            ch: spec.channels.max(1) as usize,
            popped: 0,
            consumed: 0,
            vol: Ramp::with_duration(spec.rate, crate::volume::VOLUME_RAMP_MS, gain),
            fade: Ramp::with_duration(spec.rate, FADE_MS, start),
            cut_seen: 0,
            cut: None,
            clock,
            metrics,
        }
    }

    pub fn spec(&self) -> StreamSpec {
        self.clock.spec()
    }

    /// Hands the output's delay to the clock: see [`StreamClock::set_delay`].
    pub fn set_delay(&self, delay: Duration) {
        self.clock.set_delay(delay);
    }

    /// Fills `out` (interleaved, whole frames) and returns how many media frames lead it; the
    /// rest is silence. Real-time safe.
    pub fn render(&mut self, out: &mut [f32], now: Instant) -> usize {
        self.render_part(out, now, &mut Block::default())
    }

    /// Renders one part of a device callback that is split into several `out` slices because
    /// it is bigger than the caller's scratch buffer. `block` carries what was counted for
    /// the callback so far, so it counts as one callback and at most one underrun.
    pub(crate) fn render_part(&mut self, out: &mut [f32], now: Instant, block: &mut Block) -> usize {
        let first = !block.started;
        block.started = true;
        let c = &*self.clock;
        c.in_block.store(true, Ordering::SeqCst);
        if c.hold.load(Ordering::SeqCst) {
            out.fill(0.0);
            if first {
                self.metrics.held_blocks.fetch_add(1, Ordering::Relaxed);
            }
            self.metrics.held_frames.fetch_add((out.len() / self.ch) as u64, Ordering::Relaxed);
            c.in_block.store(false, Ordering::SeqCst);
            return 0;
        }
        if first {
            self.metrics.callbacks.fetch_add(1, Ordering::Relaxed);
        }
        let ch = self.ch;
        let playing = c.playing.load(Ordering::Acquire);
        self.fade.set_target(if playing { 1.0 } else { 0.0 });
        self.vol.set_target(f32::from_bits(c.gain.load(Ordering::Acquire)));
        let mute = c.force_mute.load(Ordering::Acquire);
        let seq = c.cut_seq.load(Ordering::Acquire);
        if seq != self.cut_seen {
            self.cut_seen = seq;
            self.cut = Some((seq, c.cut_from.load(Ordering::Relaxed), c.cut_to.load(Ordering::Relaxed)));
        }

        let frames = out.len() / ch;
        let block_start = self.consumed;
        let mut done = 0usize;
        let mut silent = false;
        while done < frames {
            if !playing && self.fade.current() == 0.0 {
                silent = true;
                break;
            }
            if let Some((s, from, to)) = self.cut
                && self.popped >= from
            {
                let drop = to.saturating_sub(self.popped) as usize * ch;
                let drop = drop.min(self.consumer.slots() / ch * ch);
                if drop > 0
                    && let Ok(chunk) = self.consumer.read_chunk(drop)
                {
                    chunk.commit_all();
                }
                self.popped += (drop / ch) as u64;
                if self.popped >= to {
                    self.cut = None;
                    c.cut_applied.store(s, Ordering::Release);
                    continue;
                }
                break; // the dropped region is not all written yet; cannot happen in practice
            }
            let limit = self.cut.map_or(usize::MAX, |(_, from, _)| (from - self.popped) as usize);
            let avail = self.consumer.slots() / ch;
            let n = (frames - done).min(avail).min(limit);
            if n == 0 {
                // Silence before the epoch's first frame is startup, not a loss.
                if playing && self.consumed > 0 && !c.producer_done.load(Ordering::Acquire) {
                    if !block.underrun {
                        block.underrun = true;
                        self.metrics.underruns.fetch_add(1, Ordering::Relaxed);
                    }
                    self.metrics.underrun_frames.fetch_add((frames - done) as u64, Ordering::Relaxed);
                }
                break;
            }
            let Ok(chunk) = self.consumer.read_chunk(n * ch) else { break };
            let (a, b) = chunk.as_slices();
            let dst = &mut out[done * ch..(done + n) * ch];
            let mut taken = 0usize;
            for src in a.chunks_exact(ch).chain(b.chunks_exact(ch)) {
                if !playing && self.fade.current() == 0.0 {
                    break;
                }
                let g = self.vol.next_gain() * self.fade.next_gain();
                let d = &mut dst[taken * ch..(taken + 1) * ch];
                if mute {
                    d.fill(0.0);
                } else {
                    for (o, s) in d.iter_mut().zip(src) {
                        *o = s * g;
                    }
                }
                taken += 1;
            }
            chunk.commit(taken * ch);
            self.popped += taken as u64;
            self.consumed += taken as u64;
            done += taken;
            if taken < n {
                silent = true;
                break;
            }
        }
        out[done * ch..].fill(0.0);
        c.publish(block_start, self.consumed, now);
        c.popped.store(self.popped, Ordering::Release);
        c.faded_out.store(silent || (!playing && self.fade.current() == 0.0), Ordering::Release);
        self.metrics.frames.fetch_add(done as u64, Ordering::Relaxed);
        c.in_block.store(false, Ordering::SeqCst);
        done
    }

    /// Ring frames written so far (popped plus readable), for test support.
    #[doc(hidden)]
    pub fn readable_through(&self) -> u64 {
        self.popped + (self.consumer.slots() / self.ch) as u64
    }
}

/// What one device callback has counted so far, across the parts it is rendered in.
#[derive(Default)]
pub(crate) struct Block {
    started: bool,
    underrun: bool,
}

/// Renders without an output device. Tests drain the ring as fast as it fills
/// by default. Interactive previews can follow the stream's sample rate.
pub struct NullSink {
    metrics: Arc<SinkMetrics>,
    run: Option<(Arc<AtomicBool>, JoinHandle<()>)>,
    realtime: bool,
}

impl NullSink {
    pub fn new() -> NullSink {
        NullSink { metrics: Arc::new(SinkMetrics::default()), run: None, realtime: false }
    }

    /// Simulate a device callback about every 10 ms, including during pauses.
    pub fn realtime() -> NullSink {
        let mut sink = Self::new();
        sink.realtime = true;
        sink
    }
}

impl Default for NullSink {
    fn default() -> Self {
        NullSink::new()
    }
}

impl Sink for NullSink {
    fn start(&mut self, spec: StreamSpec, consumer: Consumer<f32>, clock: Arc<StreamClock>) -> Result<(), AudioError> {
        self.stop();
        let stop = Arc::new(AtomicBool::new(false));
        let mut r = Renderer::new(consumer, clock, self.metrics.clone());
        let flag = stop.clone();
        let rate = spec.rate.max(1);
        let frames = if self.realtime { (rate / 100).max(1) } else { 1024 };
        let period = self.realtime.then(|| Duration::from_secs_f64(frames as f64 / rate as f64));
        let mut buf = vec![0.0f32; frames as usize * spec.channels.max(1) as usize];
        let t = std::thread::Builder::new()
            .name("phlow-null-sink".into())
            .spawn(move || {
                let mut next = Instant::now();
                while !flag.load(Ordering::Acquire) {
                    let now = Instant::now();
                    if let Some(period) = period {
                        if now < next {
                            std::thread::park_timeout(next - now);
                            continue;
                        }
                        // Keep small scheduling delays from accumulating, but
                        // never race through missed blocks after system sleep.
                        next += period;
                        if next <= now {
                            next = now + period;
                        }
                    }
                    if r.render(&mut buf, now) == 0 && period.is_none() {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                }
            })
            .map_err(AudioError::Io)?;
        self.run = Some((stop, t));
        Ok(())
    }

    fn stop(&mut self) {
        if let Some((flag, t)) = self.run.take() {
            flag.store(true, Ordering::Release);
            t.thread().unpark();
            let _ = t.join();
        }
    }

    fn metrics(&self) -> Arc<SinkMetrics> {
        self.metrics.clone()
    }
}

impl Drop for NullSink {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Test support: a memory sink stepped by the test, a permit of exactly N frames at a time.
#[doc(hidden)]
pub mod testing {
    use super::*;
    use crossbeam_channel::{Receiver, Sender, unbounded};

    enum StepMsg {
        Start(Renderer),
        Stop,
    }

    /// The engine's side of the stepped sink.
    pub struct StepSink {
        tx: Sender<StepMsg>,
        metrics: Arc<SinkMetrics>,
    }

    /// The test's side: consumes frames on demand and records what was rendered.
    pub struct StepControl {
        rx: Receiver<StepMsg>,
        r: Option<Renderer>,
        scratch: Vec<f32>,
        samples: Vec<f32>,
        specs: Vec<StreamSpec>,
        metrics: Arc<SinkMetrics>,
    }

    impl StepSink {
        pub fn new() -> (StepSink, StepControl) {
            let (tx, rx) = unbounded();
            let metrics = Arc::new(SinkMetrics::default());
            let ctl = StepControl {
                rx,
                r: None,
                scratch: vec![0.0; 1 << 16],
                samples: Vec::new(),
                specs: Vec::new(),
                metrics: metrics.clone(),
            };
            (StepSink { tx, metrics }, ctl)
        }
    }

    impl Sink for StepSink {
        fn start(&mut self, _spec: StreamSpec, consumer: Consumer<f32>, clock: Arc<StreamClock>) -> Result<(), AudioError> {
            let r = Renderer::new(consumer, clock, self.metrics.clone());
            self.tx.send(StepMsg::Start(r)).map_err(|_| AudioError::Device("step control dropped".into()))
        }

        fn stop(&mut self) {
            let _ = self.tx.send(StepMsg::Stop);
        }

        fn metrics(&self) -> Arc<SinkMetrics> {
            self.metrics.clone()
        }
    }

    impl StepControl {
        fn pump(&mut self) {
            while let Ok(m) = self.rx.try_recv() {
                match m {
                    StepMsg::Start(r) => {
                        self.specs.push(r.spec());
                        self.r = Some(r);
                    }
                    StepMsg::Stop => self.r = None,
                }
            }
        }

        /// Renders up to `frames` frames in one block at `anchor`; returns the media frames.
        fn block(&mut self, frames: usize, anchor: Instant) -> usize {
            let Some(r) = self.r.as_mut() else { return 0 };
            let ch = r.spec().channels.max(1) as usize;
            let n = frames.min(self.scratch.len() / ch);
            let got = r.render(&mut self.scratch[..n * ch], anchor);
            self.samples.extend_from_slice(&self.scratch[..got * ch]);
            got
        }

        fn readable(&self) -> u64 {
            self.r.as_ref().map_or(0, |r| (r.consumer.slots() / r.ch) as u64)
        }

        /// Consumes exactly `frames` media frames, waiting for the engine to provide them.
        pub fn consume(&mut self, frames: u64, wait: Duration) -> Result<(), String> {
            let deadline = Instant::now() + wait;
            let mut left = frames;
            while left > 0 {
                self.pump();
                let ready = self.readable().min(left);
                let got = if ready > 0 { self.block(ready as usize, Instant::now()) as u64 } else { 0 };
                left -= got;
                if got == 0 {
                    if Instant::now() > deadline {
                        return Err(format!("only {} of {frames} frames arrived", frames - left));
                    }
                    std::thread::sleep(Duration::from_micros(200));
                }
            }
            Ok(())
        }

        /// Waits until `frames` frames are buffered, then consumes them as one block that
        /// started at `anchor`.
        pub fn consume_block_at(&mut self, frames: u64, anchor: Instant, wait: Duration) -> Result<(), String> {
            let deadline = Instant::now() + wait;
            loop {
                self.pump();
                if self.readable() >= frames {
                    break;
                }
                if Instant::now() > deadline {
                    return Err(format!("{frames} frames never buffered"));
                }
                std::thread::sleep(Duration::from_micros(200));
            }
            let got = self.block(frames as usize, anchor) as u64;
            if got == frames { Ok(()) } else { Err(format!("block rendered {got} of {frames} frames")) }
        }

        /// Renders small blocks until the renderer stops yielding media (a finished pause fade).
        pub fn consume_until_silent(&mut self, max: u64, wait: Duration) -> Result<u64, String> {
            let deadline = Instant::now() + wait;
            let mut total = 0;
            while total < max {
                self.pump();
                if self.readable() == 0 {
                    if Instant::now() > deadline {
                        return Err("no audio to fade".into());
                    }
                    std::thread::sleep(Duration::from_micros(200));
                    continue;
                }
                let got = self.block(64.min((max - total) as usize), Instant::now()) as u64;
                total += got;
                if got < 64 && self.r.as_ref().is_some_and(|r| r.clock.faded_out()) {
                    return Ok(total);
                }
            }
            Err(format!("still audible after {total} frames"))
        }

        /// Renders one block of `frames` frames now, whatever the ring holds, as a device would.
        pub fn render_now(&mut self, frames: usize) -> usize {
            self.pump();
            self.block(frames, Instant::now())
        }

        /// Waits until the engine has stopped the stream.
        pub fn wait_stopped(&mut self, wait: Duration) -> bool {
            let deadline = Instant::now() + wait;
            loop {
                self.pump();
                if self.r.is_none() {
                    return true;
                }
                if Instant::now() > deadline {
                    return false;
                }
                std::thread::sleep(Duration::from_micros(200));
            }
        }

        /// Waits until the ring holds audio through ring frame `frame`.
        pub fn wait_buffered(&mut self, frame: u64, wait: Duration) -> bool {
            let deadline = Instant::now() + wait;
            loop {
                self.pump();
                if self.r.as_ref().is_some_and(|r| r.readable_through() >= frame) {
                    return true;
                }
                if Instant::now() > deadline {
                    return false;
                }
                std::thread::sleep(Duration::from_micros(200));
            }
        }

        /// Says how late the running stream is heard, as a real sink would.
        pub fn set_delay(&mut self, delay: Duration) {
            self.pump();
            self.r.as_ref().expect("a stream").set_delay(delay);
        }

        pub fn samples(&self) -> &[f32] {
            &self.samples
        }

        /// The spec of every stream started so far.
        pub fn specs(&mut self) -> Vec<StreamSpec> {
            self.pump();
            self.specs.clone()
        }

        pub fn metrics(&self) -> Arc<SinkMetrics> {
            self.metrics.clone()
        }

        /// Reports that the running stream's output failed, as a real sink would when its
        /// device goes away. Returns false if no stream is running.
        pub fn fail(&mut self, message: &str) -> bool {
            self.pump();
            match &self.r {
                Some(r) => {
                    self.metrics.report_failure(r.clock.epoch(), message);
                    true
                }
                None => false,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn a_new_delay_is_reached_smoothly() {
        let clock = StreamClock::new(1, StreamSpec { rate: 44_100, channels: 2 });
        assert_eq!(clock.delay(), Duration::ZERO, "not known yet");
        clock.set_delay(Duration::ZERO);
        clock.set_delay(ms(200));
        assert_eq!(clock.delay(), ms(200));
        clock.set_delay(ms(280));
        assert_eq!(clock.delay(), ms(210));
        (0..60).for_each(|_| clock.set_delay(ms(280)));
        assert!(clock.delay().abs_diff(ms(280)) <= ms(1), "{:?}", clock.delay());
        for _ in 0..200 {
            clock.set_delay(ms(5000));
            assert!(clock.delay() <= ms(1000));
        }
        let fresh = StreamClock::new(2, StreamSpec { rate: 44_100, channels: 2 });
        fresh.set_delay(ms(5000));
        assert_eq!(fresh.delay(), ms(1000));
    }

    #[test]
    fn a_host_time_in_time() {
        assert_eq!(until(2400, 0, (125, 3)), Duration::from_micros(100));
        assert_eq!(until(2400, 2401, (125, 3)), Duration::ZERO);
        assert_eq!(until(2400, 0, (125, 0)), Duration::ZERO);
    }
}
