//! The decoder worker: opens queue items, decodes them into the epoch's ring and records where
//! each occurrence starts. It probes the next item ahead so a join costs nothing, and it never
//! decides what is audible: the coordinator does, from the frames the sink consumed.

use crate::queue::{QueueItem, QueueKey};
use crate::sink::StreamClock;
use crate::volume::FADE_MS;
use crate::{AudioError, Decoder, StreamSpec, open};
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, TryRecvError};
use rtrb::Producer;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

/// Audio kept decoded ahead of the sink.
pub(crate) const READY_MS: u64 = 200;
/// Ring capacity; room above the ready target lets a refill land beside unplayed data.
pub(crate) const RING_MS: u64 = 500;

/// Why the worker goes to a place in an item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Goal {
    /// To play from there.
    Play,
    /// The rail is held there: the item must not be over before it is let go.
    Preview,
    /// The rail was let go there, and waits for an answer.
    Seek,
}

pub(crate) enum ToWorker {
    /// Discard everything and start at `items[index]`, `ms` in.
    Load { load_gen: u64, items: Arc<[QueueItem]>, index: usize, ms: u64, goal: Goal },
    /// The queue changed without a flush (an edit of what is to come); fix whatever no longer follows.
    Replan { items: Arc<[QueueItem]> },
    /// A new epoch's ring, after `NeedStream`.
    Stream { load_gen: u64, epoch: u64, producer: Producer<f32>, clock: Arc<StreamClock> },
    /// Reply `Synced` once the worker has nothing immediate left to do.
    Sync(u64),
    Shutdown,
}

#[derive(Debug)]
pub(crate) enum FromWorker {
    /// `end_ms` is where the item's audio ends, if a preview had to be held back from there.
    Opened {
        load_gen: u64,
        key: QueueKey,
        duration_ms: Option<u64>,
        end_ms: Option<u64>,
        position_ms: u64,
        cue: bool,
        final_seek: bool,
    },
    /// The same, found while the item played on after a preview.
    Ends { load_gen: u64, key: QueueKey, end_ms: u64 },
    /// `at` is where the item's audio ends in the epoch, if a stream was running.
    Failed { load_gen: u64, key: QueueKey, message: String, at: Option<(u64, u64)> },
    NeedStream { load_gen: u64, spec: StreamSpec },
    /// Sent before the first frame of the occurrence is written.
    Range { load_gen: u64, epoch: u64, key: QueueKey, start: u64, start_ms: u64, duration_ms: Option<u64> },
    /// The epoch ends at `end`; `more` means another item follows in a new epoch.
    End { load_gen: u64, epoch: u64, end: u64, more: bool },
    /// Nothing playable is left and no stream was running.
    Exhausted { load_gen: u64 },
    /// `kept_last` is the last occurrence still in the ring before `cut`.
    /// `at_head`: the cut began exactly where the sink had consumed to.
    Replanned { load_gen: u64, cut: Option<u64>, kept_last: Option<QueueKey>, at_head: bool, late: bool },
    Synced(u64),
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct FileStamp {
    len: u64,
    modified: SystemTime,
}

fn file_stamp(path: &Path) -> Option<FileStamp> {
    let meta = std::fs::metadata(path).ok()?;
    Some(FileStamp { len: meta.len(), modified: meta.modified().ok()? })
}

struct Active {
    item: QueueItem,
    stamp: Option<FileStamp>,
    /// The occurrence this one follows; None for the item a Load starts at.
    prev: Option<QueueKey>,
    dec: Box<dyn Decoder>,
    spec: StreamSpec,
    start_ms: u64,
    duration_ms: Option<u64>,
    gapless: bool,
    frames_read: u64,
    eof: bool,
    /// A stream of this item's spec is attached.
    streamed: bool,
    /// Its `Range` has been sent: only once it has a frame to write, so an item that yields
    /// no audio never gets a range and can never start.
    ranged: bool,
}

struct Staged {
    key: QueueKey,
    stamp: Option<FileStamp>,
    result: Result<Box<dyn Decoder>, AudioError>,
}

#[derive(Clone, Copy)]
struct WRange {
    key: QueueKey,
    frame: u64,
    ring: u64,
}

struct Stream {
    epoch: u64,
    producer: Producer<f32>,
    clock: Arc<StreamClock>,
    spec: StreamSpec,
    write_ring: u64,
    write_frame: u64,
    ranges: Vec<WRange>,
}

enum Step {
    Progress,
    Wait(Duration),
    Idle,
}

struct Worker {
    tx: Sender<FromWorker>,
    load_gen: u64,
    loaded: bool,
    plan: Arc<[QueueItem]>,
    start: Option<(usize, u64)>,
    goal: Goal,
    cue_reported: bool,
    last_key: Option<QueueKey>,
    active: Option<Active>,
    staged: Option<Staged>,
    stream: Option<Stream>,
    pending: Vec<f32>,
    pending_pos: usize,
    need_stream_sent: bool,
    exhausted: bool,
    syncs: Vec<u64>,
    /// Failures already reported in this load, with the epoch frame they were placed at.
    failed: Vec<(QueueKey, Option<u64>)>,
    /// Where the audio of the item last previewed ends, keyed by file size and modification time.
    /// Finding out can take reading all of its file, and a rail that is held comes back for it
    /// many times a second.
    end: Option<(QueueKey, FileStamp, u64)>,
}

pub(crate) fn run(rx: Receiver<ToWorker>, tx: Sender<FromWorker>) {
    let mut w = Worker {
        tx,
        load_gen: 0,
        loaded: false,
        plan: Arc::from(Vec::new()),
        start: None,
        goal: Goal::Play,
        cue_reported: false,
        last_key: None,
        active: None,
        staged: None,
        stream: None,
        pending: Vec::with_capacity(1 << 16),
        pending_pos: 0,
        need_stream_sent: false,
        exhausted: false,
        syncs: Vec::new(),
        failed: Vec::new(),
        end: None,
    };
    loop {
        loop {
            match rx.try_recv() {
                Ok(c) => {
                    if !w.handle(c) {
                        return;
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }
        let step = w.step();
        if !matches!(step, Step::Progress) {
            for id in w.syncs.drain(..) {
                let _ = w.tx.send(FromWorker::Synced(id));
            }
        }
        let next = match step {
            Step::Progress => continue,
            Step::Wait(d) => match rx.recv_timeout(d) {
                Ok(c) => Some(c),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            },
            Step::Idle => match rx.recv() {
                Ok(c) => Some(c),
                Err(_) => return,
            },
        };
        if let Some(c) = next
            && !w.handle(c)
        {
            return;
        }
    }
}

fn declick_frames(rate: u32) -> u64 {
    ((rate as u64 * FADE_MS as u64) as f64 / 1000.0).round() as u64
}

impl Worker {
    fn send(&self, m: FromWorker) {
        let _ = self.tx.send(m);
    }

    fn handle(&mut self, c: ToWorker) -> bool {
        match c {
            ToWorker::Load { load_gen, items, index, ms, goal } => {
                self.load_gen = load_gen;
                self.loaded = true;
                self.plan = items;
                self.start = Some((index, ms));
                self.goal = goal;
                self.cue_reported = false;
                self.last_key = None;
                self.active = None;
                self.staged = None;
                self.stream = None;
                self.pending.clear();
                self.pending_pos = 0;
                self.need_stream_sent = false;
                self.exhausted = false;
                self.failed.clear();
            }
            ToWorker::Replan { items } => {
                self.plan = items;
                self.replan();
            }
            ToWorker::Stream { load_gen, epoch, producer, clock } => {
                if load_gen == self.load_gen && self.stream.is_none() {
                    let spec = clock.spec();
                    self.stream =
                        Some(Stream { epoch, producer, clock, spec, write_ring: 0, write_frame: 0, ranges: Vec::new() });
                    self.need_stream_sent = false;
                }
            }
            ToWorker::Sync(id) => self.syncs.push(id),
            ToWorker::Shutdown => return false,
        }
        true
    }

    fn successor(&self, key: QueueKey) -> Option<&QueueItem> {
        let i = self.plan.iter().position(|it| it.key == key)?;
        self.plan.get(i + 1)
    }

    fn successor_key(&self, key: QueueKey) -> Option<QueueKey> {
        self.successor(key).map(|it| it.key)
    }

    fn ch(&self) -> usize {
        self.active.as_ref().map_or(1, |a| a.spec.channels.max(1) as usize)
    }

    /// Frames written but not yet consumed, not counting a region a cut will drop.
    fn buffered(&self) -> u64 {
        let Some(s) = &self.stream else { return 0 };
        let dropped = s.clock.cut_pending().map_or(0, |(from, to)| to - from);
        s.write_ring.saturating_sub(s.clock.popped()).saturating_sub(dropped)
    }

    fn target(&self) -> u64 {
        self.stream.as_ref().map_or(0, |s| s.spec.rate as u64 * READY_MS / 1000)
    }

    fn wait_time(&self) -> Duration {
        let rate = self.stream.as_ref().map_or(44_100, |s| s.spec.rate.max(1) as u64);
        let excess = self.buffered().saturating_sub(self.target() / 2);
        Duration::from_micros(excess * 1_000_000 / rate).clamp(Duration::from_millis(2), Duration::from_millis(50))
    }

    /// Samples that may be pushed now: an untrimmed file holds back its last few milliseconds
    /// until its end is known, so the tail can fade.
    fn pushable(&self) -> usize {
        match &self.active {
            Some(a) if !a.gapless && !a.eof => {
                let hold = declick_frames(a.spec.rate) as usize * self.ch();
                self.pending.len().saturating_sub(hold).max(self.pending_pos)
            }
            _ => self.pending.len(),
        }
    }

    fn step(&mut self) -> Step {
        if !self.loaded {
            return Step::Idle;
        }
        if self.pending_pos < self.pushable() {
            if self.stream.is_none() {
                return Step::Idle;
            }
            self.push();
            if self.pending_pos < self.pushable() {
                self.stage_ahead();
                return Step::Wait(self.wait_time());
            }
        }
        if self.active.is_none() {
            if self.exhausted {
                return Step::Idle;
            }
            return self.activate();
        }
        if !self.active.as_ref().unwrap().streamed && !self.ensure_stream() {
            self.stage_ahead();
            return Step::Idle;
        }
        let a = self.active.as_ref().unwrap();
        if a.eof {
            if self.pending_pos < self.pending.len() {
                return Step::Wait(self.wait_time());
            }
            self.last_key = Some(a.item.key);
            self.active = None;
            self.pending.clear();
            self.pending_pos = 0;
            return Step::Progress;
        }
        if self.buffered() >= self.target() {
            self.stage_ahead();
            return Step::Wait(self.wait_time());
        }
        self.read_more();
        Step::Progress
    }

    fn push(&mut self) {
        let end = self.pushable();
        let ch = self.ch();
        let Some(s) = self.stream.as_mut() else { return };
        let room = s.producer.slots() / ch * ch;
        let n = (end - self.pending_pos).min(room);
        if n == 0 {
            return;
        }
        if self.active.as_ref().is_some_and(|a| !a.ranged) {
            self.open_range();
        }
        let s = self.stream.as_mut().unwrap();
        let (done, _) = s.producer.push_partial_slice(&self.pending[self.pending_pos..self.pending_pos + n]);
        let n = done.len();
        self.pending_pos += n;
        s.write_ring += (n / ch) as u64;
        s.write_frame += (n / ch) as u64;
    }

    /// Where a failing item's audio ends: everything already written or decoded still plays.
    fn end_marker(&self) -> Option<(u64, u64)> {
        let s = self.stream.as_ref()?;
        let unpushed = (self.pending.len() - self.pending_pos) / self.ch();
        Some((s.epoch, s.write_frame + unpushed as u64))
    }

    fn activate(&mut self) -> Step {
        let (item, ms, prev) = match self.start {
            Some((i, ms)) => match self.plan.get(i) {
                Some(it) => (it.clone(), ms, None),
                None => return self.exhaust(),
            },
            None => match self.last_key.and_then(|k| self.successor(k)) {
                Some(it) => (it.clone(), 0, self.last_key),
                None => return self.exhaust(),
            },
        };
        self.start = None;
        let (stamp, opened) = match self.staged.take() {
            Some(st) if st.key == item.key => (st.stamp, st.result),
            _ => (file_stamp(&item.path), open(&item.path)),
        };
        let mut dec = match opened {
            Ok(d) => d,
            Err(e) => return self.fail(item.key, e),
        };
        let mut position_ms = 0;
        let preview = prev.is_none() && self.goal == Goal::Preview;
        if ms > 0 || preview {
            let end = stamp.and_then(|st| self.end.filter(|&(k, s, _)| k == item.key && s == st).map(|(_, _, e)| e));
            let landed = if preview { dec.seek_preview(ms, end) } else { dec.seek(ms) };
            match landed {
                Ok(p) => position_ms = p,
                Err(e) => return self.fail(item.key, e),
            }
        }
        let duration_ms = dec.duration_ms();
        let mut end_ms = dec.end_ms();
        if let (Some(st), Some(end)) = (stamp, end_ms) {
            self.end = Some((item.key, st, end));
        } else if self.end.is_some_and(|(k, st, _)| k == item.key && Some(st) != stamp) {
            self.end = None;
            end_ms = duration_ms;
        }
        let cue = !self.cue_reported;
        self.cue_reported = true;
        self.send(FromWorker::Opened {
            load_gen: self.load_gen,
            key: item.key,
            duration_ms,
            end_ms,
            position_ms,
            cue,
            final_seek: cue && self.goal == Goal::Seek,
        });
        self.active = Some(Active {
            spec: dec.spec(),
            gapless: dec.gapless(),
            prev,
            dec,
            item,
            stamp,
            start_ms: position_ms,
            duration_ms,
            frames_read: 0,
            eof: false,
            streamed: false,
            ranged: false,
        });
        Step::Progress
    }

    fn fail(&mut self, key: QueueKey, e: AudioError) -> Step {
        self.report_failure(key, e);
        self.last_key = Some(key);
        Step::Progress
    }

    /// Reports a failure once per load, placed where the item's audio ends in the epoch.
    fn report_failure(&mut self, key: QueueKey, e: AudioError) {
        if self.failed.iter().any(|(k, _)| *k == key) {
            return;
        }
        let at = self.end_marker();
        self.failed.push((key, at.map(|a| a.1)));
        self.send(FromWorker::Failed { load_gen: self.load_gen, key, message: e.to_string(), at });
    }

    fn exhaust(&mut self) -> Step {
        self.start = None;
        if !self.exhausted {
            self.exhausted = true;
            match &self.stream {
                Some(s) => {
                    s.clock.set_producer_done(true);
                    self.send(FromWorker::End { load_gen: self.load_gen, epoch: s.epoch, end: s.write_frame, more: false });
                }
                None => self.send(FromWorker::Exhausted { load_gen: self.load_gen }),
            }
        }
        Step::Idle
    }

    /// Attaches the active item to a stream of its spec, or asks for one.
    fn ensure_stream(&mut self) -> bool {
        let a = self.active.as_mut().unwrap();
        if let Some(s) = &self.stream
            && s.spec != a.spec
        {
            s.clock.set_producer_done(true);
            let _ = self.tx.send(FromWorker::End { load_gen: self.load_gen, epoch: s.epoch, end: s.write_frame, more: true });
            self.stream = None;
        }
        if self.stream.is_some() {
            a.streamed = true;
            return true;
        }
        if !self.need_stream_sent {
            self.need_stream_sent = true;
            let _ = self.tx.send(FromWorker::NeedStream { load_gen: self.load_gen, spec: a.spec });
        }
        false
    }

    /// Announces the active occurrence's range just before its first frame is written.
    fn open_range(&mut self) {
        let a = self.active.as_mut().unwrap();
        let s = self.stream.as_mut().unwrap();
        // Forget ranges the sink has finished with.
        let popped = s.clock.popped();
        while s.ranges.len() >= 2 && s.ranges[1].ring <= popped {
            s.ranges.remove(0);
        }
        let _ = self.tx.send(FromWorker::Range {
            load_gen: self.load_gen,
            epoch: s.epoch,
            key: a.item.key,
            start: s.write_frame,
            start_ms: a.start_ms,
            duration_ms: a.duration_ms,
        });
        s.ranges.push(WRange { key: a.item.key, frame: s.write_frame, ring: s.write_ring });
        s.clock.set_producer_done(false);
        a.ranged = true;
    }

    fn read_more(&mut self) {
        if self.pending_pos > 0 {
            self.pending.drain(..self.pending_pos);
            self.pending_pos = 0;
        }
        let ch = self.ch();
        let before = self.pending.len();
        let a = self.active.as_mut().unwrap();
        let n = declick_frames(a.spec.rate);
        let known = a.dec.end_ms();
        let got = a.dec.read(&mut self.pending);
        if let Some(end_ms) = a.dec.end_ms()
            && known.is_none()
        {
            if let Some(st) = a.stamp {
                self.end = Some((a.item.key, st, end_ms));
            }
            let _ = self.tx.send(FromWorker::Ends { load_gen: self.load_gen, key: a.item.key, end_ms });
        }
        match got {
            Ok(0) => a.eof = true,
            Ok(got) => {
                // Untrimmed audio fades in from silence over the first few milliseconds.
                if !a.gapless && a.start_ms == 0 && a.frames_read < n {
                    for (i, frame) in self.pending[before..].chunks_exact_mut(ch).enumerate() {
                        let fi = a.frames_read + i as u64;
                        if fi >= n {
                            break;
                        }
                        let g = fi as f32 / n as f32;
                        frame.iter_mut().for_each(|s| *s *= g);
                    }
                }
                a.frames_read += got as u64;
            }
            Err(e) => {
                self.pending.truncate(before);
                a.eof = true;
                let key = a.item.key;
                self.report_failure(key, e);
            }
        }
        let a = self.active.as_ref().unwrap();
        if a.eof && !a.gapless {
            // ...and fades out over its last few milliseconds.
            let frames = self.pending.len() / ch;
            let m = (n as usize).min(frames);
            for k in 0..m {
                let g = k as f32 / n as f32;
                let f = frames - 1 - k;
                self.pending[f * ch..(f + 1) * ch].iter_mut().for_each(|s| *s *= g);
            }
        }
    }

    fn stage_ahead(&mut self) {
        if self.staged.is_some() {
            return;
        }
        let Some(a) = &self.active else { return };
        let Some(next) = self.successor(a.item.key).cloned() else { return };
        self.staged = Some(Staged { key: next.key, stamp: file_stamp(&next.path), result: open(&next.path) });
    }

    /// Brings written audio, the active decoder and the staged one in line with a new plan.
    /// Buffered ranges that no longer follow are cut from the ring while the renderer is held
    /// at a frame boundary, so the unconsumed tail of the current item is kept.
    fn replan(&mut self) {
        let mut cut = None;
        let mut late = false;
        let mut at_head = false;
        let load_gen = self.load_gen;
        let mut restart_after: Option<Option<QueueKey>> = None;
        if let Some(s) = &self.stream {
            let bad = (1..s.ranges.len()).find(|&i| !self.follows(s.ranges[i - 1].key, s.ranges[i].key));
            if let Some(m) = bad {
                let clock = s.clock.clone();
                if !clock.hold() {
                    late = true;
                } else {
                    // An unapplied earlier cut that starts sooner absorbs this one.
                    let mut from = s.ranges[m].ring;
                    if let Some((pf, _)) = clock.cut_pending() {
                        from = from.min(pf);
                    }
                    if clock.popped() > from {
                        late = true;
                    } else {
                        let s = self.stream.as_mut().unwrap();
                        let t = s.ranges.iter().position(|r| r.ring >= from).unwrap_or(m);
                        let frame = s.ranges[t].frame;
                        clock.post_cut(from, s.write_ring);
                        s.ranges.truncate(t);
                        s.write_frame = frame;
                        clock.set_producer_done(false);
                        cut = Some(frame);
                        let kept = s.ranges.last().map(|r| r.key);
                        // Failures due exactly at the play head may already be reported; keep
                        // them so the item is not reported again.
                        at_head = clock.popped() == from;
                        restart_after = Some(kept);
                        // Failures placed in the dropped audio are reported again when
                        // their items are decoded again (or not at all if they were removed).
                        self.failed
                            .retain(|(k, f)| f.is_none_or(|f| f < frame || (f == frame && (at_head || Some(*k) == kept))));
                    }
                }
                clock.release();
            }
        }
        if let Some(prev) = restart_after {
            self.active = None;
            self.pending.clear();
            self.pending_pos = 0;
            self.last_key = prev;
            self.exhausted = false;
        }
        // An item opened but not yet written: is it still the right one?
        if let Some(a) = &self.active
            && !a.ranged
            && let Some(prev) = a.prev
            && !self.follows(prev, a.item.key)
        {
            self.last_key = Some(prev);
            self.active = None;
            self.pending.clear();
            self.pending_pos = 0;
        }
        let anchor = self.active.as_ref().map(|a| a.item.key).or(self.last_key);
        let expected = anchor.and_then(|k| self.successor_key(k));
        if self.staged.as_ref().is_some_and(|st| Some(st.key) != expected) {
            self.staged = None;
        }
        if self.exhausted && self.active.is_none() && expected.is_some() {
            self.exhausted = false;
        }
        let kept_last = restart_after.flatten();
        self.send(FromWorker::Replanned { load_gen, cut, kept_last, at_head, late });
    }

    /// Whether `key` comes next after `prev` in the plan, passing over items that failed
    /// (they wrote no audio, so they have no range between the two).
    fn follows(&self, prev: QueueKey, key: QueueKey) -> bool {
        let mut k = prev;
        while let Some(next) = self.successor_key(k) {
            if next == key {
                return true;
            }
            if !self.failed.iter().any(|(f, _)| *f == next) {
                return false;
            }
            k = next;
        }
        false
    }
}
