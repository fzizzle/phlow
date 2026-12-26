//! The command coordinator. It owns the queue, the sink and the subscribers, and it decides
//! what is audible from one source of truth: the frames the sink has consumed. The decoder
//! worker only reports where each occurrence starts in the ring.

use crate::queue::{KeySeq, PrevAction, Queue, QueueItem, QueueKey};
use crate::sink::{ClockSnapshot, Sink, SinkMetrics, StreamClock};
use crate::volume::cube_gain;
use crate::worker::{self, FromWorker, Goal, RING_MS, ToWorker};
use crate::StreamSpec;
use crossbeam_channel::{Receiver, Sender, bounded, select, unbounded};
use phlow_library::TrackId;
use std::collections::VecDeque;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// A paused stream is kept this long before it is closed.
const PAUSE_HOLD: Duration = Duration::from_secs(30);
const STATUS_EVERY: Duration = Duration::from_millis(250);
/// Longest wait for a disruptive fade-out before the switch happens anyway.
const FADE_DEADLINE: Duration = Duration::from_millis(25);
/// While a song plays the clock is looked at again when something is due there. In between no
/// later than this, as a sink that fails only counts it up.
const LOOK_AGAIN: Duration = Duration::from_millis(100);
/// Something that is due but not heard yet: a song that is about to start, or an underrun.
const LOOK_SOON: Duration = Duration::from_millis(10);

#[derive(Debug, Clone)]
pub enum AudioCmd {
    Replace { items: Vec<QueueItem>, start: usize, play: bool },
    Append(Vec<QueueItem>),
    Remove(QueueKey),
    /// Adds after `after`, or next where that is `None` or no longer to come. What plays goes on.
    Insert { items: Vec<QueueItem>, after: Option<QueueKey> },
    /// Moves an entry that is still to come, to where `Insert` would put it.
    Move { key: QueueKey, after: Option<QueueKey> },
    /// Everything that is to come after the current entry. Those of `items` that have been
    /// reached meanwhile are left out.
    SetUpcoming(Vec<QueueItem>),
    Jump(QueueKey),
    Toggle,
    Play,
    Pause,
    Next,
    Previous,
    /// Seek within the current item.
    Seek(u64),
    /// Seek `key` if it is still current. A final seek is confirmed with `Seeked`; any other is
    /// the preview of one, and leaves at least [`crate::PREVIEW_CLEAR_MS`] of the song to play.
    /// Where it is held back for that, and where the song runs out from there, the status says
    /// when the song ends.
    SeekTo { key: QueueKey, ms: u64, final_seek: bool },
    SetVolume(f32),
    SetMuted(bool),
    Shutdown,
}

/// Position `position_ms` held at instant `at`; while playing it advances in real time.
#[derive(Debug, Clone, PartialEq)]
pub struct PlaybackStatus {
    pub key: Option<QueueKey>,
    pub track: Option<TrackId>,
    pub playing: bool,
    pub position_ms: u64,
    pub at: Instant,
    /// As the file says.
    pub duration_ms: u64,
    /// Where the song really ends, once a preview came so close to it that the engine knows:
    /// see [`AudioCmd::SeekTo`]. Said for as long as the song is the current one.
    pub end_ms: Option<u64>,
    pub volume: f32,
    pub muted: bool,
    /// How long after `at` this position is heard. Only for pictures: positions do not contain
    /// it. Zero: not known.
    pub delay: Duration,
}

#[derive(Debug, Clone)]
pub enum AudioEvent {
    Status(PlaybackStatus),
    Queue { items: Arc<[QueueItem]>, cursor: Option<usize> },
    /// The occurrence's first frame was consumed; `first_frame` is its index in the epoch.
    TrackStarted { key: QueueKey, track: TrackId, first_frame: u64 },
    Seeked { key: QueueKey, position_ms: u64 },
    Error { key: QueueKey, message: String },
}

enum Msg {
    Cmd(AudioCmd),
    Subscribe(Sender<AudioEvent>),
    Sync(Sender<()>),
}

#[derive(Clone)]
pub struct AudioHandle {
    tx: Sender<Msg>,
    keys: KeySeq,
}

impl AudioHandle {
    pub fn send(&self, c: AudioCmd) {
        let _ = self.tx.send(Msg::Cmd(c));
    }

    /// Another receiver of every event from now on.
    pub fn subscribe(&self) -> Receiver<AudioEvent> {
        let (tx, rx) = unbounded();
        let _ = self.tx.send(Msg::Subscribe(tx));
        rx
    }

    /// The engine's occurrence-key sequence.
    pub fn keys(&self) -> &KeySeq {
        &self.keys
    }

    /// Test support: waits until every command sent so far is handled, the decoder has settled
    /// and the coordinator has processed the sink's clock as it stands.
    #[doc(hidden)]
    pub fn sync(&self, wait: Duration) -> bool {
        let (tx, rx) = bounded(1);
        self.tx.send(Msg::Sync(tx)).is_ok() && rx.recv_timeout(wait).is_ok()
    }
}

/// Engine timings; tests shorten them.
#[doc(hidden)]
#[derive(Clone, Copy, Debug)]
pub struct Timing {
    /// A paused stream is kept this long before it is closed.
    pub pause_hold: Duration,
    /// Status interval while playing.
    pub status_every: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Timing { pause_hold: PAUSE_HOLD, status_every: STATUS_EVERY }
    }
}

/// Starts the engine. `force_mute` silences everything at the last stage, whatever the volume.
pub fn spawn(sink: Box<dyn Sink>, force_mute: bool) -> (AudioHandle, Receiver<AudioEvent>) {
    spawn_with(sink, force_mute, Timing::default())
}

/// `spawn` with explicit timings.
#[doc(hidden)]
pub fn spawn_with(sink: Box<dyn Sink>, force_mute: bool, timing: Timing) -> (AudioHandle, Receiver<AudioEvent>) {
    spawn_with_worker(sink, force_mute, timing, worker::run)
}

fn spawn_with_worker(
    sink: Box<dyn Sink>,
    force_mute: bool,
    timing: Timing,
    worker_fn: impl FnOnce(Receiver<ToWorker>, Sender<FromWorker>) + Send + 'static,
) -> (AudioHandle, Receiver<AudioEvent>) {
    spawn_with_worker_inner(sink, force_mute, timing, worker_fn, None)
}

fn spawn_with_worker_inner(
    sink: Box<dyn Sink>,
    force_mute: bool,
    timing: Timing,
    worker_fn: impl FnOnce(Receiver<ToWorker>, Sender<FromWorker>) + Send + 'static,
    wakes: Option<Arc<std::sync::atomic::AtomicU64>>,
) -> (AudioHandle, Receiver<AudioEvent>) {
    let (tx, rx) = unbounded();
    let (etx, erx) = unbounded();
    let (wtx, wrx_worker) = unbounded();
    let (wtx_back, wrx) = unbounded();
    let metrics = sink.metrics();
    let worker = std::thread::Builder::new()
        .name("phlow-decode".into())
        .spawn(move || worker_fn(wrx_worker, wtx_back))
        .expect("spawn decoder thread");
    let mut c = Coordinator {
        rx,
        wtx,
        wrx,
        worker: Some(worker),
        worker_dead: false,
        subs: vec![etx],
        timing,
        sink,
        failures_seen: metrics.failures(),
        metrics,
        force_mute,
        queue: Queue::default(),
        playing: false,
        volume: 1.0,
        muted: false,
        delay: Duration::ZERO,
        load_gen: 0,
        epoch_seq: 0,
        epoch: None,
        ready: None,
        loaded: false,
        cue: Cue::default(),
        last_started: None,
        started_gen: 0,
        announce: None,
        pending: None,
        paused_at: None,
        last_status: Instant::now(),
        status_mark: (0, 0),
        sync_seq: 0,
        syncs: Vec::new(),
        synced: Vec::new(),
        deferred_syncs: Vec::new(),
        wakes,
    };
    std::thread::Builder::new().name("phlow-audio".into()).spawn(move || c.run()).expect("spawn audio thread");
    (AudioHandle { tx, keys: KeySeq::new() }, erx)
}

#[derive(Default, Clone)]
struct Cue {
    key: Option<QueueKey>,
    track: Option<TrackId>,
    position_ms: u64,
    duration_ms: u64,
    end_ms: Option<u64>,
}

#[derive(Clone)]
struct Range {
    key: QueueKey,
    start: u64,
    start_ms: u64,
    duration_ms: Option<u64>,
}

struct Epoch {
    id: u64,
    clock: Arc<StreamClock>,
    spec: StreamSpec,
    /// Front is the audible occurrence once `started`; later entries are buffered ahead.
    ranges: VecDeque<Range>,
    started: bool,
    end: Option<(u64, bool)>,
    /// Read errors reported when playback reaches the frame where the item's audio stops.
    errors: VecDeque<(u64, QueueKey, String)>,
}

struct Pending {
    deadline: Instant,
    key: QueueKey,
    ms: u64,
    goal: Goal,
}

struct Coordinator {
    rx: Receiver<Msg>,
    wtx: Sender<ToWorker>,
    wrx: Receiver<FromWorker>,
    worker: Option<JoinHandle<()>>,
    worker_dead: bool,
    subs: Vec<Sender<AudioEvent>>,
    timing: Timing,
    sink: Box<dyn Sink>,
    metrics: Arc<SinkMetrics>,
    /// The sink's failure count when it was last checked.
    failures_seen: u64,
    force_mute: bool,
    queue: Queue,
    playing: bool,
    volume: f32,
    muted: bool,
    /// What the last stream said of its delay, for the time until the next one knows its own.
    delay: Duration,
    load_gen: u64,
    epoch_seq: u64,
    epoch: Option<Epoch>,
    /// The worker's request for a stream of this spec, for the current load.
    ready: Option<StreamSpec>,
    /// A load is live in the worker (not exhausted).
    loaded: bool,
    cue: Cue,
    last_started: Option<QueueKey>,
    /// The load in which `last_started` started.
    started_gen: u64,
    /// An intended restart of this occurrence (Previous or Jump): its next start is announced
    /// even though it is the occurrence that last started.
    announce: Option<QueueKey>,
    pending: Option<Pending>,
    paused_at: Option<Instant>,
    last_status: Instant,
    status_mark: (u64, u64),
    sync_seq: u64,
    syncs: Vec<(u64, Sender<()>)>,
    synced: Vec<u64>,
    deferred_syncs: Vec<Sender<()>>,
    wakes: Option<Arc<std::sync::atomic::AtomicU64>>,
}

impl Coordinator {
    fn run(&mut self) {
        loop {
            if let Some(w) = &self.wakes {
                w.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            let timeout = self.timeout();
            select! {
                recv(self.rx) -> m => match m {
                    Ok(Msg::Cmd(AudioCmd::Shutdown)) | Err(_) => break,
                    Ok(m) => {
                        self.observe();
                        self.on_msg(m);
                    }
                },
                recv(self.wrx) -> m => match m {
                    Ok(m) => self.on_worker(m),
                    Err(_) => self.on_worker_closed(),
                },
                default(timeout) => {}
            }
            self.observe();
        }
        self.stop_epoch();
        let _ = self.wtx.send(ToWorker::Shutdown);
        if let Some(t) = self.worker.take() {
            let _ = t.join();
        }
    }

    fn timeout(&self) -> Duration {
        if self.pending.is_some() {
            return Duration::from_millis(2);
        }
        match &self.epoch {
            Some(ep) if self.playing => self.until_due(ep, Instant::now()),
            Some(_) => Duration::from_millis(50),
            None => Duration::from_millis(500),
        }
    }

    /// How long nothing happens to a song that plays: until the next regular status, or until
    /// the next song, error or end is heard.
    fn until_due(&self, ep: &Epoch, now: Instant) -> Duration {
        let snap = ep.clock.snapshot();
        // As `advance` has it: a song counts as started once its first frame was consumed.
        let start = ep.ranges.get(usize::from(ep.started)).map(|r| r.start + 1);
        let block = snap.consumed.saturating_sub(snap.block_start);
        let end = ep.end.map(|(frame, more)| if more { frame.saturating_sub(block) } else { frame });
        let error = ep.errors.front().map(|(frame, ..)| *frame);
        let heard = [start, end, error].into_iter().flatten().min().map(|frame| snap.time_of(frame));
        let status = self.last_status + self.timing.status_every;
        let due = heard.map_or(status, |at| at.min(status));
        due.saturating_duration_since(now).clamp(LOOK_SOON, LOOK_AGAIN)
    }

    /// The decoder thread died and closed its channel: stop playback cleanly, report the failure
    /// once, and replace `wrx` with `never()` so `select!` does not spin.
    fn on_worker_closed(&mut self) {
        self.wrx = crossbeam_channel::never();
        if self.worker_dead {
            return;
        }
        self.worker_dead = true;
        let mut pos = self.position_ms();
        if self.cue.duration_ms > 0 {
            pos = pos.min(self.cue.duration_ms);
        }
        self.pending = None;
        self.stop_epoch();
        self.playing = false;
        self.ready = None;
        self.loaded = false;
        self.cue.position_ms = pos;
        for (_, tx) in std::mem::take(&mut self.syncs) {
            let _ = tx.send(());
        }
        for tx in std::mem::take(&mut self.deferred_syncs) {
            let _ = tx.send(());
        }
        let key = self.cue.key.unwrap_or(QueueKey(0));
        self.emit(AudioEvent::Error { key, message: "decoder stopped unexpectedly".into() });
        self.publish_status();
    }

    fn emit(&mut self, e: AudioEvent) {
        self.subs.retain(|s| s.send(e.clone()).is_ok());
    }

    fn emit_queue(&mut self) {
        let e = AudioEvent::Queue { items: self.queue.snapshot(), cursor: self.queue.cursor() };
        self.emit(e);
    }

    fn target_gain(&self) -> f32 {
        if self.muted { 0.0 } else { cube_gain(self.volume) }
    }

    // ----- the clock ------------------------------------------------------------------------

    /// Reads the clock, then drains the worker (so every consumed frame's range is known), then
    /// applies what was consumed.
    fn observe(&mut self) {
        let snap = self.epoch.as_ref().map(|e| e.clock.snapshot());
        loop {
            match self.wrx.try_recv() {
                Ok(m) => self.on_worker(m),
                Err(crossbeam_channel::TryRecvError::Empty) => break,
                Err(crossbeam_channel::TryRecvError::Disconnected) => {
                    self.on_worker_closed();
                    break;
                }
            }
        }
        if let Some(p) = &self.pending {
            let faded = self.epoch.as_ref().is_none_or(|e| e.clock.faded_out());
            if faded || Instant::now() >= p.deadline {
                self.run_pending();
            }
        }
        if self.pending.is_none()
            && let Some(snap) = snap
            && self.epoch.as_ref().is_some_and(|e| e.id == snap.epoch)
        {
            self.advance(snap);
        }
        self.check_sink();
        self.housekeeping();
        if !self.synced.is_empty() {
            let done: Vec<u64> = std::mem::take(&mut self.synced);
            self.syncs.retain(|(id, tx)| {
                if done.contains(id) {
                    let _ = tx.send(());
                    false
                } else {
                    true
                }
            });
        }
    }

    fn advance(&mut self, snap: ClockSnapshot) {
        let mut started = Vec::new();
        let mut errors = Vec::new();
        let mut end = None;
        {
            let ep = self.epoch.as_mut().unwrap();
            while ep.errors.front().is_some_and(|e| snap.consumed >= e.0) {
                errors.push(ep.errors.pop_front().unwrap());
            }
            loop {
                let next = if ep.started { 1 } else { 0 };
                match ep.ranges.get(next) {
                    Some(r) if snap.consumed > r.start => {
                        if ep.started {
                            ep.ranges.pop_front();
                        }
                        ep.started = true;
                        started.push(ep.ranges[0].clone());
                    }
                    _ => break,
                }
            }
            if let Some((frame, more)) = ep.end
                && snap.consumed >= frame
                && ep.ranges.len() <= ep.started as usize
            {
                end = Some(more);
            }
        }
        for (_, key, message) in errors {
            self.emit(AudioEvent::Error { key, message });
        }
        for r in started {
            self.on_started(&r, &snap);
        }
        match end {
            Some(true) if self.ready.is_some() => {
                // A spec change: the old epoch has drained; continue in a fresh one.
                self.stop_epoch();
                if self.playing {
                    self.start_epoch(false);
                }
            }
            Some(false) => self.natural_end(),
            _ => {}
        }
    }

    fn on_started(&mut self, r: &Range, snap: &ClockSnapshot) {
        let Some(i) = self.queue.index_of(r.key) else { return }; // removed: no spurious start
        let track = self.queue.items()[i].track;
        let moved = self.queue.cursor() != Some(i);
        self.queue.jump(r.key);
        self.cue = Cue {
            key: Some(r.key),
            track: Some(track),
            position_ms: r.start_ms,
            duration_ms: r.duration_ms.unwrap_or(0),
            end_ms: self.end_of(r.key),
        };
        if self.last_started != Some(r.key) || self.announce == Some(r.key) {
            self.announce = None;
            self.emit(AudioEvent::TrackStarted { key: r.key, track, first_frame: r.start });
        }
        self.last_started = Some(r.key);
        self.started_gen = self.load_gen;
        if moved {
            self.emit_queue();
        }
        let mut s = self.status();
        s.position_ms = r.start_ms;
        s.at = snap.time_of(r.start);
        self.emit_status(s, snap);
    }

    fn natural_end(&mut self) {
        // The last song heard in this load, even if the final epoch (a spec change into a bad
        // tail) never started one. A song left behind by a skip or jump is not rewound to.
        let last = self
            .epoch
            .as_ref()
            .and_then(|e| if e.started { e.ranges.front().map(|r| r.key) } else { None })
            .or(self.last_started.filter(|_| self.started_gen == self.load_gen));
        let errors: Vec<_> = self.epoch.as_mut().map(|e| e.errors.drain(..).collect()).unwrap_or_default();
        for (_, key, message) in errors {
            self.emit(AudioEvent::Error { key, message });
        }
        self.stop_epoch();
        self.playing = false;
        self.cue.position_ms = 0;
        // Rewind: the last song stays cued at its start.
        if let Some(key) = last
            && let Some(i) = self.queue.index_of(key)
        {
            if self.queue.jump(key) {
                self.emit_queue();
            }
            let track = self.queue.items()[i].track;
            let duration_ms = if self.cue.key == Some(key) { self.cue.duration_ms } else { 0 };
            self.cue = Cue { key: Some(key), track: Some(track), position_ms: 0, duration_ms, end_ms: self.end_of(key) };
            self.load(i, 0, Goal::Play);
        }
        // The song finished: playing it again is a new start.
        self.last_started = None;
        self.publish_status();
    }

    /// The sink lost the running stream (its device or sound server went away): report it and
    /// stay paused where the audio stopped. Play opens a new stream there.
    fn check_sink(&mut self) {
        let n = self.metrics.failures();
        if n == self.failures_seen {
            return;
        }
        self.failures_seen = n;
        let Some((epoch, message)) = self.metrics.take_failure() else { return };
        // A failure of a stream already replaced, or of one a switch is about to replace, is
        // moot: the next stream starts afresh.
        if self.pending.is_some() || self.epoch.as_ref().is_none_or(|e| e.id != epoch) {
            return;
        }
        // Catch up with frames consumed since this tick's snapshot, so a gapless boundary
        // crossed in the meantime moves the cursor before the position is read.
        if let Some(snap) = self.epoch.as_ref().map(|e| e.clock.snapshot()) {
            self.advance(snap);
        }
        let mut pos = self.position_ms();
        if self.cue.duration_ms > 0 {
            pos = pos.min(self.cue.duration_ms);
        }
        self.stop_epoch();
        self.playing = false;
        self.cue.position_ms = pos;
        if let Some(key) = self.cue.key {
            self.emit(AudioEvent::Error { key, message });
        }
        if let Some(i) = self.queue.cursor() {
            self.load(i, pos, Goal::Play);
        }
        self.publish_status();
    }

    fn housekeeping(&mut self) {
        let now = Instant::now();
        if self.epoch.is_some() && !self.playing && self.pending.is_none() {
            // The paused stream is released after a while; resuming reopens at the position.
            if self.paused_at.is_some_and(|t| now.duration_since(t) >= self.timing.pause_hold) {
                let pos = self.position_ms();
                self.stop_epoch();
                self.cue.position_ms = pos;
                if let Some(i) = self.queue.cursor() {
                    self.load(i, pos, Goal::Play);
                }
                return;
            }
            // A pause fade consumed a few more frames: say where it settled.
            let snap = self.epoch.as_ref().unwrap().clock.snapshot();
            if (snap.epoch, snap.consumed) != self.status_mark {
                self.publish_status();
            }
        }
        if self.epoch.is_some() && self.playing && now.duration_since(self.last_status) >= self.timing.status_every {
            self.publish_status();
        }
    }

    // ----- epochs ---------------------------------------------------------------------------

    fn start_epoch(&mut self, fade_in: bool) {
        let Some(spec) = self.ready.take() else { return };
        self.epoch_seq += 1;
        let id = self.epoch_seq;
        let ch = spec.channels.max(1) as usize;
        let frames = (spec.rate as u64 * RING_MS / 1000).max(4096) as usize;
        let (producer, consumer) = rtrb::RingBuffer::new(frames * ch);
        let clock = Arc::new(StreamClock::new(id, spec));
        clock.set_force_mute(self.force_mute);
        clock.set_gain(self.target_gain());
        clock.set_fade_in(fade_in);
        clock.set_playing(self.playing);
        clock.set_delay(self.delay);
        if let Err(e) = self.sink.start(spec, consumer, clock.clone()) {
            // The worker still waits for this stream: the next Play tries again.
            self.ready = Some(spec);
            if let Some(key) = self.cue.key {
                self.emit(AudioEvent::Error { key, message: e.to_string() });
            }
            self.playing = false;
            self.publish_status();
            return;
        }
        let _ = self.wtx.send(ToWorker::Stream { load_gen: self.load_gen, epoch: id, producer, clock: clock.clone() });
        self.epoch = Some(Epoch {
            id,
            clock,
            spec,
            ranges: VecDeque::new(),
            started: false,
            end: None,
            errors: VecDeque::new(),
        });
    }

    fn stop_epoch(&mut self) {
        if let Some(ep) = self.epoch.take() {
            self.delay = ep.clock.delay();
            self.sink.stop();
        }
        self.paused_at = None;
    }

    /// Tells the worker to discard everything and start at `index`, `ms` in.
    fn load(&mut self, index: usize, ms: u64, goal: Goal) {
        self.load_gen += 1;
        self.ready = None;
        self.loaded = true;
        let _ = self.wtx.send(ToWorker::Load { load_gen: self.load_gen, items: self.queue.snapshot(), index, ms, goal });
    }

    /// Switches to `index` at `ms`. While audible it fades out first; while paused or stopped
    /// it switches at once and opens no stream until Play.
    fn transition(&mut self, index: usize, ms: u64, goal: Goal, play: bool) {
        let item = self.queue.items()[index].clone();
        let duration = if self.cue.key == Some(item.key) { self.cue.duration_ms } else { 0 };
        let end_ms = self.end_of(item.key);
        self.cue = Cue { key: Some(item.key), track: Some(item.track), position_ms: ms, duration_ms: duration, end_ms };
        if self.worker_dead {
            self.playing = false;
            self.pending = None;
            self.stop_epoch();
            self.publish_status();
            return;
        }
        let audible = self.epoch.is_some() && self.playing;
        self.playing = play;
        self.announce = None;
        if audible || self.pending.is_some() {
            if let Some(ep) = &self.epoch {
                ep.clock.set_playing(false);
            }
            let deadline = self.pending.as_ref().map_or(Instant::now() + FADE_DEADLINE, |p| p.deadline);
            self.pending = Some(Pending { deadline, key: item.key, ms, goal });
        } else {
            self.stop_epoch();
            self.load(index, ms, goal);
        }
        self.publish_status();
    }

    fn run_pending(&mut self) {
        let Some(p) = self.pending.take() else { return };
        self.stop_epoch();
        if let Some(i) = self.queue.index_of(p.key) {
            self.load(i, p.ms, p.goal);
        }
        for tx in std::mem::take(&mut self.deferred_syncs) {
            self.forward_sync(tx);
        }
    }

    // ----- commands -------------------------------------------------------------------------

    fn on_msg(&mut self, m: Msg) {
        match m {
            Msg::Subscribe(tx) => self.subs.push(tx),
            Msg::Sync(tx) => {
                if self.pending.is_some() {
                    self.deferred_syncs.push(tx);
                } else {
                    self.forward_sync(tx);
                }
            }
            Msg::Cmd(c) => self.command(c),
        }
    }

    fn forward_sync(&mut self, tx: Sender<()>) {
        if self.worker_dead {
            let _ = tx.send(());
            return;
        }
        self.sync_seq += 1;
        let _ = self.wtx.send(ToWorker::Sync(self.sync_seq));
        self.syncs.push((self.sync_seq, tx));
    }

    fn command(&mut self, c: AudioCmd) {
        match c {
            AudioCmd::Replace { items, start, play } => {
                self.queue.replace(items, start);
                self.emit_queue();
                match self.queue.cursor() {
                    Some(i) => self.transition(i, 0, Goal::Play, play),
                    None => {
                        self.pending = None;
                        self.stop_epoch();
                        self.playing = false;
                        self.loaded = false;
                        self.load_gen += 1;
                        self.cue = Cue::default();
                        self.publish_status();
                    }
                }
            }
            AudioCmd::Append(items) => {
                let was_empty = self.queue.is_empty();
                self.queue.append(items);
                if was_empty {
                    if let Some(first) = self.queue.items().first().map(|i| i.key) {
                        self.queue.jump(first);
                        self.emit_queue();
                        self.transition(0, 0, Goal::Play, false);
                    }
                } else {
                    self.emit_queue();
                    let _ = self.wtx.send(ToWorker::Replan { items: self.queue.snapshot() });
                }
            }
            AudioCmd::Remove(key) => {
                if self.queue.remove(key) {
                    self.emit_queue();
                    let _ = self.wtx.send(ToWorker::Replan { items: self.queue.snapshot() });
                }
            }
            AudioCmd::Insert { items, .. } if self.queue.is_empty() => self.command(AudioCmd::Append(items)),
            AudioCmd::Insert { items, after } => {
                let changed = self.queue.insert(items, after);
                self.upcoming_changed(changed);
            }
            AudioCmd::Move { key, after } => {
                let changed = self.queue.move_after(key, after);
                self.upcoming_changed(changed);
            }
            AudioCmd::SetUpcoming(items) => {
                let changed = self.queue.set_upcoming(items);
                self.upcoming_changed(changed);
            }
            AudioCmd::Jump(key) => {
                if let Some(i) = self.queue.index_of(key) {
                    self.queue.jump(key);
                    self.emit_queue();
                    self.transition(i, 0, Goal::Play, true);
                    self.announce = Some(key);
                }
            }
            AudioCmd::Toggle => {
                if self.playing {
                    self.pause()
                } else {
                    self.play()
                }
            }
            AudioCmd::Play => self.play(),
            AudioCmd::Pause => self.pause(),
            AudioCmd::Next => {
                let play = self.playing;
                if self.queue.next().is_some() {
                    self.emit_queue();
                    self.transition(self.queue.cursor().unwrap(), 0, Goal::Play, play);
                } else if let Some(i) = self.queue.cursor() {
                    // Past the last entry: stop and rewind it, as at the natural end.
                    self.transition(i, 0, Goal::Play, false);
                    self.last_started = None;
                }
            }
            AudioCmd::Previous => {
                let play = self.playing;
                let pos = self.position_ms();
                if self.queue.cursor().is_none() {
                    return;
                }
                if self.queue.previous(pos) == PrevAction::Previous {
                    self.emit_queue();
                }
                self.transition(self.queue.cursor().unwrap(), 0, Goal::Play, play);
                self.announce = self.cue.key;
            }
            AudioCmd::Seek(ms) => {
                if let Some(k) = self.queue.current().map(|i| i.key) {
                    self.seek(k, ms, true);
                }
            }
            AudioCmd::SeekTo { key, ms, final_seek } => self.seek(key, ms, final_seek),
            AudioCmd::SetVolume(v) => {
                self.volume = if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) };
                self.apply_gain();
            }
            AudioCmd::SetMuted(m) => {
                self.muted = m;
                self.apply_gain();
            }
            AudioCmd::Shutdown => {}
        }
    }

    /// What comes after the current entry is another now, which plays on.
    fn upcoming_changed(&mut self, changed: bool) {
        if changed {
            self.emit_queue();
            let _ = self.wtx.send(ToWorker::Replan { items: self.queue.snapshot() });
        }
    }

    fn apply_gain(&mut self) {
        if let Some(ep) = &self.epoch {
            ep.clock.set_gain(self.target_gain());
        }
        self.publish_status();
    }

    fn seek(&mut self, key: QueueKey, ms: u64, final_seek: bool) {
        if self.queue.current().map(|i| i.key) != Some(key) {
            return; // aimed at an occurrence that is no longer current
        }
        let i = self.queue.cursor().unwrap();
        let goal = if final_seek { Goal::Seek } else { Goal::Preview };
        self.transition(i, ms, goal, self.playing);
    }

    fn play(&mut self) {
        if self.worker_dead || self.queue.current().is_none() || (self.playing && (self.epoch.is_some() || self.pending.is_some())) {
            return;
        }
        self.playing = true;
        self.paused_at = None;
        if self.pending.is_some() {
            // The switch in progress will start the new stream.
        } else if let Some(ep) = &self.epoch {
            ep.clock.set_playing(true);
        } else if self.ready.is_some() {
            self.start_epoch(self.cue.position_ms > 0);
        } else if !self.loaded {
            let i = self.queue.cursor().unwrap();
            self.load(i, self.cue.position_ms, Goal::Play);
        }
        self.publish_status();
    }

    fn pause(&mut self) {
        if !self.playing {
            return;
        }
        self.playing = false;
        if self.pending.is_none()
            && let Some(ep) = &self.epoch
        {
            ep.clock.set_playing(false);
            self.paused_at = Some(Instant::now());
        }
        self.publish_status();
    }

    // ----- worker reports -------------------------------------------------------------------

    fn on_worker(&mut self, m: FromWorker) {
        match m {
            FromWorker::Synced(id) => self.synced.push(id),
            FromWorker::Opened { load_gen, key, duration_ms, end_ms, position_ms, cue, final_seek } => {
                if load_gen != self.load_gen || !cue {
                    return;
                }
                if self.queue.cursor() != self.queue.index_of(key) && self.queue.jump(key) {
                    self.emit_queue();
                }
                let track = self.queue.current().map(|i| i.track);
                let end_ms = end_ms.or(self.end_of(key));
                self.cue = Cue { key: Some(key), track, position_ms, duration_ms: duration_ms.unwrap_or(0), end_ms };
                if final_seek {
                    self.emit(AudioEvent::Seeked { key, position_ms });
                }
                self.publish_status();
            }
            FromWorker::Ends { load_gen, key, end_ms } => {
                if load_gen == self.load_gen && self.cue.key == Some(key) && self.cue.end_ms != Some(end_ms) {
                    self.cue.end_ms = Some(end_ms);
                    self.publish_status();
                }
            }
            FromWorker::Failed { load_gen, key, message, at } => {
                if load_gen != self.load_gen {
                    return;
                }
                match (at, self.epoch.as_mut()) {
                    (Some((epoch, frame)), Some(ep)) if ep.id == epoch => ep.errors.push_back((frame, key, message)),
                    _ => self.emit(AudioEvent::Error { key, message }),
                }
            }
            FromWorker::NeedStream { load_gen, spec } => {
                if load_gen != self.load_gen {
                    return;
                }
                self.ready = Some(spec);
                if self.epoch.is_none() && self.playing && self.pending.is_none() {
                    self.start_epoch(self.cue.position_ms > 0);
                }
            }
            FromWorker::Range { load_gen, epoch, key, start, start_ms, duration_ms } => {
                if load_gen != self.load_gen {
                    return;
                }
                if let Some(ep) = self.epoch.as_mut()
                    && ep.id == epoch
                {
                    ep.ranges.push_back(Range { key, start, start_ms, duration_ms });
                    ep.end = None;
                }
            }
            FromWorker::End { load_gen, epoch, end, more } => {
                if load_gen != self.load_gen {
                    return;
                }
                if let Some(ep) = self.epoch.as_mut()
                    && ep.id == epoch
                {
                    ep.end = Some((end, more));
                }
            }
            FromWorker::Exhausted { load_gen } => {
                if load_gen != self.load_gen {
                    return;
                }
                self.loaded = false;
                if self.epoch.is_none() {
                    self.playing = false;
                    self.cue.position_ms = 0;
                    self.publish_status();
                }
            }
            FromWorker::Replanned { load_gen, cut, kept_last, at_head, late } => {
                if load_gen != self.load_gen {
                    return;
                }
                if let Some(frame) = cut
                    && let Some(ep) = self.epoch.as_mut()
                {
                    let keep = if ep.started { 1 } else { 0 };
                    let mut i = keep;
                    while i < ep.ranges.len() {
                        if ep.ranges[i].start >= frame {
                            ep.ranges.remove(i);
                        } else {
                            i += 1;
                        }
                    }
                    ep.end = None;
                    // Errors placed in the dropped audio go; their items report again if they
                    // are decoded again.
                    // A cut at the play head keeps failures due right there: they may be reported
                    // already, and the worker does not report them again.
                    ep.errors.retain(|e| e.0 < frame || (e.0 == frame && (at_head || Some(e.1) == kept_last)));
                }
                if late {
                    // The removed item began playing before the cut: move past it.
                    let play = self.playing;
                    if self.queue.next().is_some() {
                        self.emit_queue();
                        self.transition(self.queue.cursor().unwrap(), 0, Goal::Play, play);
                    } else if let Some(i) = self.queue.cursor() {
                        self.transition(i, 0, Goal::Play, false);
                    }
                }
            }
        }
    }

    // ----- status ---------------------------------------------------------------------------

    /// Where the song `key` ends, if it is the current one and that is known.
    fn end_of(&self, key: QueueKey) -> Option<u64> {
        self.cue.end_ms.filter(|_| self.cue.key == Some(key))
    }

    fn position_ms(&self) -> u64 {
        match &self.epoch {
            Some(ep) if ep.started && self.pending.is_none() => {
                let snap = ep.clock.snapshot();
                let r = &ep.ranges[0];
                r.start_ms + snap.consumed.saturating_sub(r.start) * 1000 / ep.spec.rate.max(1) as u64
            }
            _ => self.cue.position_ms,
        }
    }

    fn status(&self) -> PlaybackStatus {
        let (position_ms, at) = match &self.epoch {
            Some(ep) if ep.started && self.pending.is_none() => {
                let snap = ep.clock.snapshot();
                let r = &ep.ranges[0];
                let pos = r.start_ms + snap.consumed.saturating_sub(r.start) * 1000 / ep.spec.rate.max(1) as u64;
                (pos, snap.time_of(snap.consumed))
            }
            _ => (self.cue.position_ms, Instant::now()),
        };
        PlaybackStatus {
            key: self.cue.key,
            track: self.cue.track,
            playing: self.playing,
            position_ms,
            at,
            duration_ms: self.cue.duration_ms,
            end_ms: self.cue.end_ms,
            volume: self.volume,
            muted: self.muted,
            delay: self.epoch.as_ref().map_or(self.delay, |ep| ep.clock.delay()),
        }
    }

    fn publish_status(&mut self) {
        let s = self.status();
        let snap = self.epoch.as_ref().map(|e| e.clock.snapshot());
        match snap {
            Some(snap) => self.emit_status(s, &snap),
            None => {
                self.last_status = Instant::now();
                self.emit(AudioEvent::Status(s));
            }
        }
    }

    fn emit_status(&mut self, s: PlaybackStatus, snap: &ClockSnapshot) {
        self.last_status = Instant::now();
        self.status_mark = (snap.epoch, snap.consumed);
        self.emit(AudioEvent::Status(s));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sink::{NullSink, Renderer, testing::StepSink};
    use std::path::Path;
    use std::sync::atomic::{AtomicU64, Ordering};

    struct ShutdownGuard(AudioHandle);
    impl Drop for ShutdownGuard {
        fn drop(&mut self) {
            self.0.send(AudioCmd::Shutdown);
        }
    }

    /// Builds a Coordinator and an Epoch whose StreamClock has rendered two blocks of `block`
    /// frames at `rate`, with the second block anchored at `anchor` (`block_start = block`,
    /// `consumed = 2 * block`).
    fn controlled_epoch(rate: u32, block: u64, anchor: Instant) -> (Coordinator, Epoch) {
        let (_tx, rx) = unbounded();
        let (wtx, _wrx_worker) = unbounded();
        let (_wtx_back, wrx) = unbounded();
        let sink: Box<dyn Sink> = Box::new(NullSink::new());
        let metrics = sink.metrics();
        let spec = StreamSpec { rate, channels: 1 };
        let (mut producer, consumer) = rtrb::RingBuffer::new((block as usize * 4).max(16));
        for _ in 0..(block * 2) {
            producer.push(0.0).unwrap();
        }
        let clock = Arc::new(StreamClock::new(1, spec));
        let mut r = Renderer::new(consumer, clock.clone(), metrics.clone());
        let mut out = vec![0.0f32; block as usize];
        let prev = anchor - Duration::from_nanos((block as u128 * 1_000_000_000 / rate as u128) as u64);
        assert_eq!(r.render(&mut out, prev), block as usize);
        assert_eq!(r.render(&mut out, anchor), block as usize);
        let ep = Epoch {
            id: 1,
            clock,
            spec,
            ranges: VecDeque::from([Range { key: QueueKey(1), start: 0, start_ms: 0, duration_ms: Some(1_000) }]),
            started: true,
            end: None,
            errors: VecDeque::new(),
        };
        let c = Coordinator {
            rx,
            wtx,
            wrx,
            worker: None,
            worker_dead: false,
            subs: Vec::new(),
            timing: Timing { pause_hold: PAUSE_HOLD, status_every: Duration::from_secs(5) },
            sink,
            failures_seen: 0,
            metrics,
            force_mute: true,
            queue: Queue::default(),
            playing: true,
            volume: 1.0,
            muted: false,
            delay: Duration::ZERO,
            load_gen: 1,
            epoch_seq: 1,
            epoch: None,
            ready: None,
            loaded: true,
            cue: Cue::default(),
            last_started: Some(QueueKey(1)),
            started_gen: 1,
            announce: None,
            pending: None,
            paused_at: None,
            last_status: anchor,
            status_mark: (1, 0),
            sync_seq: 0,
            syncs: Vec::new(),
            synced: Vec::new(),
            deferred_syncs: Vec::new(),
            wakes: None,
        };
        (c, ep)
    }

    #[test]
    fn until_due_rate_change_wakes_one_block_early() {
        // 8 kHz, 320-frame (40 ms) blocks: block_start = 320, consumed = 640 at anchor `t0`.
        // One more block remains until end = 960; the final block runs at t0 + 40 ms.
        let t0 = Instant::now();
        let (c, mut ep) = controlled_epoch(8_000, 320, t0);
        ep.end = Some((960, true));
        assert_eq!(
            c.until_due(&ep, t0),
            Duration::from_millis(40),
            "rate change must wake one audio block early when the final block is consumed"
        );
    }

    #[test]
    fn until_due_natural_end_waits_for_final_frame() {
        // Same 40 ms blocks, but natural end (more = false): wakes when frame 960 finishes playing (80 ms).
        let t0 = Instant::now();
        let (c, mut ep) = controlled_epoch(8_000, 320, t0);
        ep.end = Some((960, false));
        assert_eq!(c.until_due(&ep, t0), Duration::from_millis(80));
    }

    #[test]
    fn until_due_next_track_and_delayed_error_and_caps() {
        let t0 = Instant::now();
        let (mut c, mut ep) = controlled_epoch(8_000, 320, t0);
        // Nothing due within LOOK_AGAIN: caps at LOOK_AGAIN (100 ms), bounding sink-failure detection.
        assert_eq!(c.until_due(&ep, t0), LOOK_AGAIN);

        // Next track queued at frame 800 (60 ms after block_start 320 -> frame 801 is 60.125 ms).
        ep.ranges.push_back(Range { key: QueueKey(2), start: 800, start_ms: 0, duration_ms: Some(1_000) });
        assert_eq!(c.until_due(&ep, t0), Duration::from_micros(60_125));

        // Delayed read error at frame 720 (50 ms after block_start 320) wins over later next track.
        ep.errors.push_back((720, QueueKey(2), "read failed".into()));
        assert_eq!(c.until_due(&ep, t0), Duration::from_millis(50));

        // Status timer sooner than audio events wins.
        c.timing.status_every = Duration::from_millis(25);
        assert_eq!(c.until_due(&ep, t0), Duration::from_millis(25));

        // Already past due clamps to LOOK_SOON (10 ms).
        assert_eq!(c.until_due(&ep, t0 + Duration::from_millis(100)), LOOK_SOON);
    }

    #[test]
    fn dying_worker_reports_once_stops_cleanly_and_does_not_spin() {
        let (sink, mut ctl) = StepSink::new();
        let wakes = Arc::new(AtomicU64::new(0));
        let (kill_tx, kill_rx) = bounded::<()>(1);
        let (h, rx) = spawn_with_worker_inner(
            Box::new(sink),
            true,
            Timing::default(),
            move |wrx, wtx| {
                let spec = StreamSpec { rate: 8_000, channels: 1 };
                while let Ok(cmd) = wrx.recv() {
                    match cmd {
                        ToWorker::Load { load_gen, items, index, .. } => {
                            let key = items[index].key;
                            let _ = wtx.send(FromWorker::Opened {
                                load_gen,
                                key,
                                duration_ms: Some(5_000),
                                end_ms: None,
                                position_ms: 0,
                                cue: true,
                                final_seek: false,
                            });
                            let _ = wtx.send(FromWorker::NeedStream { load_gen, spec });
                        }
                        ToWorker::Stream { load_gen, epoch, mut producer, .. } => {
                            let _ = wtx.send(FromWorker::Range {
                                load_gen,
                                epoch,
                                key: QueueKey(1),
                                start: 0,
                                start_ms: 0,
                                duration_ms: Some(5_000),
                            });
                            for _ in 0..1_000 {
                                let _ = producer.push(0.0);
                            }
                        }
                        ToWorker::Sync(id) => {
                            let _ = wtx.send(FromWorker::Synced(id));
                            if kill_rx.try_recv().is_ok() {
                                panic!("simulated decoder panic");
                            }
                        }
                        ToWorker::Replan { .. } => {}
                        ToWorker::Shutdown => break,
                    }
                }
            },
            Some(wakes.clone()),
        );
        let _guard = ShutdownGuard(h.clone());

        let item = h.keys().item(TrackId(1), Arc::from(Path::new("fake.wav")));
        let key = item.key;
        h.send(AudioCmd::Replace { items: vec![item], start: 0, play: true });
        assert!(h.sync(Duration::from_secs(2)));
        ctl.consume(100, Duration::from_secs(2)).unwrap();
        assert!(h.sync(Duration::from_secs(2)));
        while rx.try_recv().is_ok() {}

        // Trigger the decoder worker to panic after acknowledging Sync.
        kill_tx.send(()).unwrap();
        assert!(h.sync(Duration::from_secs(2)));

        let deadline = Instant::now() + Duration::from_secs(2);
        let mut errors = Vec::new();
        let mut stopped = false;
        while Instant::now() < deadline && (errors.is_empty() || !stopped) {
            let left = deadline.saturating_duration_since(Instant::now());
            match rx.recv_timeout(left.min(Duration::from_millis(50))) {
                Ok(AudioEvent::Error { key: k, message }) => errors.push((k, message)),
                Ok(AudioEvent::Status(s)) if !s.playing => stopped = true,
                Ok(_) => {}
                Err(_) => {}
            }
        }
        assert_eq!(errors.len(), 1, "expected exactly one error on worker death, got {errors:?}");
        assert_eq!(errors[0].0, key);
        assert!(stopped, "playback did not stop when worker died");
        assert!(ctl.wait_stopped(Duration::from_secs(2)), "sink was not stopped when worker died");

        // Verify the engine does not spin a core and does not emit duplicate errors.
        let before = wakes.load(Ordering::Relaxed);
        std::thread::sleep(Duration::from_millis(200));
        let delta = wakes.load(Ordering::Relaxed) - before;
        while let Ok(e) = rx.try_recv() {
            if let AudioEvent::Error { key: k, message } = e {
                errors.push((k, message));
            }
        }
        assert_eq!(errors.len(), 1, "error must be reported only once, got {errors:?}");
        assert!(delta <= 5, "engine spun after worker death ({delta} wakes in 200 ms)");
        // Sync after worker death must not hang.
        assert!(h.sync(Duration::from_secs(2)), "sync hung after worker death");
    }
}
