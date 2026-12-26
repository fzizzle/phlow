//! macOS output. DefaultOutput does the conversion from the song's sample
//! rate to the current device. Only the control thread owns AudioUnits.
use std::cell::UnsafeCell;
use std::ffi::c_void;
use std::ptr::{self, NonNull};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, bounded, unbounded};
use objc2_audio_toolbox as au;
use objc2_core_audio_types as ca;
use rtrb::Consumer;

use crate::sink::until;
use crate::{AudioError, Renderer, Sink, SinkMetrics, StreamClock, StreamSpec};

/// Opens the default output only on the first Play. A search preview gets
/// its own sink, control thread and clock.
#[derive(Default)]
pub struct CoreAudioSink {
    metrics: Arc<SinkMetrics>,
    commands: Option<Sender<Command>>,
    playing: Option<Arc<Signals>>,
}

#[derive(Default)]
struct Signals {
    stopped: AtomicBool,
    failed: AtomicBool,
    pulls: AtomicU64,
}

enum Command {
    Start {
        renderer: Box<Renderer>,
        epoch: u64,
        signals: Arc<Signals>,
        reply: Sender<Result<(), AudioError>>,
    },
    Stop,
}

impl Sink for CoreAudioSink {
    fn start(&mut self, spec: StreamSpec, consumer: Consumer<f32>, clock: Arc<StreamClock>) -> Result<(), AudioError> {
        self.stop();
        if spec != clock.spec() || spec.rate == 0 || !(1..=2).contains(&spec.channels) {
            return Err(AudioError::Unsupported(format!(
                "Core Audio expects mono or stereo PCM, got {spec:?}"
            )));
        }
        let commands = match &self.commands {
            Some(tx) => tx,
            None => {
                let (tx, rx) = unbounded();
                let metrics = self.metrics.clone();
                thread::Builder::new()
                    .name("phlow-coreaudio".into())
                    .spawn(move || control(rx, metrics))?;
                self.commands.insert(tx)
            }
        };
        let signals = Arc::new(Signals::default());
        let (reply, result) = bounded(1);
        let start = Command::Start {
            epoch: clock.epoch(),
            renderer: Box::new(Renderer::new(consumer, clock, self.metrics.clone())),
            signals: signals.clone(),
            reply,
        };
        if commands.send(start).is_ok()
            && let Ok(status) = result.recv_timeout(Duration::from_secs(5))
        {
            status?;
            self.playing = Some(signals);
            return Ok(());
        }
        // A late start must never play. A retry gets a fresh control thread.
        signals.stopped.store(true, Ordering::Release);
        self.commands = None;
        Err(AudioError::Device("Core Audio control thread did not respond".into()))
    }

    fn stop(&mut self) {
        if let Some(signals) = self.playing.take() {
            signals.stopped.store(true, Ordering::Release);
            if let Some(tx) = &self.commands {
                let _ = tx.send(Command::Stop);
            }
        }
    }

    fn metrics(&self) -> Arc<SinkMetrics> {
        self.metrics.clone()
    }
}

impl Drop for CoreAudioSink {
    fn drop(&mut self) {
        self.stop();
        // Closing the channel releases the unit even if callbacks have stalled.
    }
}

fn control(rx: Receiver<Command>, metrics: Arc<SinkMetrics>) {
    let mut unit: Option<Unit> = None;
    let mut active: Option<(u64, Arc<Signals>, u64)> = None;
    loop {
        let command = if let Some((epoch, ref signals, ref mut last)) = active {
            match rx.recv_timeout(Duration::from_secs(3)) {
                Ok(command) => command,
                Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => {
                    let pulls = signals.pulls.load(Ordering::Acquire);
                    let reason = if signals.failed.load(Ordering::Acquire) {
                        "Core Audio could not render the output buffer"
                    } else if pulls == *last {
                        "Core Audio stopped requesting audio"
                    } else {
                        *last = pulls;
                        continue;
                    };
                    if !signals.stopped.swap(true, Ordering::AcqRel) {
                        metrics.report_failure(epoch, reason);
                    }
                    active = None;
                    unit = None;
                    continue;
                }
            }
        } else if unit.is_some() {
            // Let the device play its queued tail in silence. A new Start
            // interrupts this wait immediately, including on a rate change.
            match rx.recv_timeout(Duration::from_millis(500)) {
                Ok(command) => command,
                Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => {
                    unit = None;
                    continue;
                }
            }
        } else {
            let Ok(command) = rx.recv() else { return };
            command
        };
        match command {
            Command::Stop => active = None,
            Command::Start {
                renderer,
                epoch,
                signals,
                reply,
            } => {
                // Stop leaves a short grace period for a seek or skip. A
                // successful handoff keeps the device and converter running.
                let result = match unit.take() {
                    Some(mut old) => match old.replace(renderer, signals.clone()) {
                        Ok(()) => Ok(old),
                        Err(renderer) => {
                            drop(old);
                            Unit::open(au::kAudioUnitSubType_DefaultOutput, renderer, signals.clone())
                        }
                    },
                    None => Unit::open(au::kAudioUnitSubType_DefaultOutput, renderer, signals.clone()),
                };
                match result {
                    Ok(opened) => {
                        unit = Some(opened);
                        active = Some((epoch, signals, 0));
                        if reply.send(Ok(())).is_err() {
                            return;
                        }
                    }
                    Err(error) => {
                        let _ = reply.send(Err(error));
                    }
                }
            }
        }
    }
}

/// What a tick of the host's clock is worth: `numer / denom` nanoseconds.
#[repr(C)]
struct Timebase {
    numer: u32,
    denom: u32,
}

unsafe extern "C" {
    safe fn mach_absolute_time() -> u64;
    fn mach_timebase_info(info: *mut Timebase) -> i32;
}

/// The timebase as `until` takes it. A denominator of 0, if there is none, means no delay.
fn timebase() -> (u32, u32) {
    let mut info = Timebase { numer: 0, denom: 0 };
    // SAFETY: the out-parameter is local and has the layout of the C struct.
    match unsafe { mach_timebase_info(&raw mut info) } {
        0 => (info.numer, info.denom),
        _ => (0, 0),
    }
}

struct Playback {
    signals: Arc<Signals>,
    renderer: Box<Renderer>,
}

struct Callback {
    channels: u32,
    timebase: (u32, u32),
    busy: AtomicBool,
    playback: UnsafeCell<Playback>,
}

// SAFETY: all accesses to playback require an exclusive, nonblocking claim.
// A contended render produces silence. Only the control thread frees a renderer.
unsafe impl Sync for Callback {}

impl Callback {
    fn fail(&self) -> i32 {
        self.try_with(|playback| playback.signals.failed.store(true, Ordering::Release));
        au::kAudioUnitErr_InvalidParameter
    }

    fn try_with<T>(&self, f: impl FnOnce(&mut Playback) -> T) -> Option<T> {
        if self.busy.compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed).is_err() {
            return None;
        }
        // SAFETY: we alone own this slot until the release below.
        let result = f(unsafe { &mut *self.playback.get() });
        self.busy.store(false, Ordering::Release);
        Some(result)
    }
}

unsafe extern "C-unwind" fn render(
    context: NonNull<c_void>,
    _: NonNull<au::AudioUnitRenderActionFlags>,
    time: NonNull<ca::AudioTimeStamp>,
    _: u32,
    frames: u32,
    data: *mut ca::AudioBufferList,
) -> i32 {
    // SAFETY: Unit owns this allocation until after disposal. The AU supplies
    // a writable buffer list for this call and only this call.
    let cb = unsafe { context.cast::<Callback>().as_ref() };
    if frames == 0 {
        return 0;
    }
    let Some(list) = (unsafe { data.as_mut() }) else {
        return cb.fail();
    };
    if list.mNumberBuffers != 1 {
        return cb.fail();
    }
    let buf = &mut list.mBuffers[0];
    let samples = frames as usize * cb.channels as usize;
    let dst = buf.mData.cast::<f32>();
    if dst.is_null()
        || !dst.is_aligned()
        || buf.mNumberChannels != cb.channels
        || (buf.mDataByteSize as usize) < samples * size_of::<f32>()
    {
        return cb.fail();
    }
    // SAFETY: packed Float32 was negotiated before initialization. Initialize
    // the full requested range before creating a Rust slice over AU memory.
    let out = unsafe {
        dst.write_bytes(0, samples);
        std::slice::from_raw_parts_mut(dst, samples)
    };
    buf.mDataByteSize = size_of_val(out) as u32;
    cb.try_with(|playback| {
        let signals = &playback.signals;
        if signals.stopped.load(Ordering::Acquire) || signals.failed.load(Ordering::Acquire) {
            return 0;
        }
        signals.pulls.fetch_add(1, Ordering::Release);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            // SAFETY: the AU supplies a valid timestamp for this call.
            let time = unsafe { time.as_ref() };
            if time.mFlags.contains(ca::AudioTimeStampFlags::HostTimeValid) {
                // When the first frame leaves for the device. What the device itself adds, such as
                // wireless headphones, is not in this number.
                playback.renderer.set_delay(until(time.mHostTime, mach_absolute_time(), cb.timebase));
            }
            playback.renderer.render(out, Instant::now());
        }));
        if let Err(payload) = result {
            // Never unwind through the audio unit or drop a panic payload on RT.
            std::mem::forget(payload);
            out.fill(0.0);
            signals.failed.store(true, Ordering::Release);
            return au::kAudioUnitErr_InvalidParameter;
        }
        0
    }).unwrap_or(0)
}

fn check(status: i32, operation: &str) -> Result<(), AudioError> {
    if status == 0 {
        Ok(())
    } else {
        Err(AudioError::Device(format!(
            "Core Audio {operation} failed (OSStatus {status})"
        )))
    }
}

struct Unit {
    raw: au::AudioUnit,
    callback: *mut Callback,
    initialized: bool,
    started: bool,
}

impl Unit {
    fn replace(&mut self, renderer: Box<Renderer>, signals: Arc<Signals>) -> Result<(), Box<Renderer>> {
        // SAFETY: the control thread owns the unit until after disposal.
        let cb = unsafe { &*self.callback };
        let mut next = Some(Playback { signals, renderer });
        let old = cb.try_with(|current| {
            if current.renderer.spec() == next.as_ref().unwrap().renderer.spec()
                && current.signals.stopped.load(Ordering::Acquire)
                && !current.signals.failed.load(Ordering::Acquire)
            {
                return Some(std::mem::replace(current, next.take().unwrap()));
            }
            None
        });
        // Drop the previous ring and clock here, after releasing the slot.
        drop(old);
        match next {
            Some(playback) => Err(playback.renderer),
            None => Ok(()),
        }
    }

    fn open(subtype: u32, renderer: Box<Renderer>, signals: Arc<Signals>) -> Result<Self, AudioError> {
        let mut desc = au::AudioComponentDescription {
            componentType: au::kAudioUnitType_Output,
            componentSubType: subtype,
            componentManufacturer: au::kAudioUnitManufacturer_Apple,
            componentFlags: 0,
            componentFlagsMask: 0,
        };
        let mut raw = ptr::null_mut();
        // SAFETY: both out-parameters are local and the description is live.
        unsafe {
            let component = au::AudioComponentFindNext(ptr::null_mut(), NonNull::from(&mut desc));
            if component.is_null() {
                return Err(AudioError::Device("Core Audio output component missing".into()));
            }
            check(
                au::AudioComponentInstanceNew(component, NonNull::from(&mut raw)),
                "create output",
            )?;
        }
        let spec = renderer.spec();
        let channels = u32::from(spec.channels);
        let callback = Box::into_raw(Box::new(Callback {
            channels,
            timebase: timebase(),
            busy: AtomicBool::new(false),
            playback: UnsafeCell::new(Playback { signals, renderer }),
        }));
        let mut unit = Self {
            raw,
            callback,
            initialized: false,
            started: false,
        };
        let format = ca::AudioStreamBasicDescription {
            mSampleRate: f64::from(spec.rate),
            mFormatID: ca::kAudioFormatLinearPCM,
            mFormatFlags: ca::kAudioFormatFlagIsFloat | ca::kAudioFormatFlagIsPacked,
            mBytesPerPacket: 4 * channels,
            mFramesPerPacket: 1,
            mBytesPerFrame: 4 * channels,
            mChannelsPerFrame: channels,
            mBitsPerChannel: 32,
            mReserved: 0,
        };
        let proc = au::AURenderCallbackStruct {
            inputProc: Some(render),
            inputProcRefCon: callback.cast(),
        };
        // SAFETY: the AU copies both property values. Its callback context
        // remains allocated through stop, uninitialization and disposal.
        unsafe {
            if subtype == au::kAudioUnitSubType_GenericOutput {
                // In-memory tests pull exactly the source format on bus 0.
                check(
                    au::AudioUnitSetProperty(
                        raw,
                        au::kAudioUnitProperty_StreamFormat,
                        au::kAudioUnitScope_Output,
                        0,
                        (&raw const format).cast(),
                        size_of_val(&format) as u32,
                    ),
                    "set offline format",
                )?;
            }
            check(
                au::AudioUnitSetProperty(
                    raw,
                    au::kAudioUnitProperty_StreamFormat,
                    au::kAudioUnitScope_Input,
                    0,
                    (&raw const format).cast(),
                    size_of_val(&format) as u32,
                ),
                "set input format",
            )?;
            check(
                au::AudioUnitSetProperty(
                    raw,
                    au::kAudioUnitProperty_SetRenderCallback,
                    au::kAudioUnitScope_Input,
                    0,
                    (&raw const proc).cast(),
                    size_of_val(&proc) as u32,
                ),
                "install callback",
            )?;
            check(au::AudioUnitInitialize(raw), "initialize")?;
            unit.initialized = true;
            if subtype == au::kAudioUnitSubType_DefaultOutput {
                check(au::AudioOutputUnitStart(raw), "start")?;
                unit.started = true;
            }
        }
        Ok(unit)
    }
}

impl Drop for Unit {
    fn drop(&mut self) {
        // SAFETY: the control thread is the sole owner of the instance.
        // On failed disposal retain the context rather than freeing memory
        // a still-registered callback could dereference.
        unsafe {
            (&*self.callback).try_with(|p| p.signals.stopped.store(true, Ordering::Release));
            if self.started {
                au::AudioOutputUnitStop(self.raw);
            }
            if self.initialized {
                au::AudioUnitUninitialize(self.raw);
            }
            if au::AudioComponentInstanceDispose(self.raw) == 0 {
                drop(Box::from_raw(self.callback));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rtrb::RingBuffer;

    // Run Apple's GenericOutput in process. There is no hardware start here.
    fn pull(unit: &Unit, channels: u32, at: u32, frames: u32) -> Vec<f32> {
        let mut out = vec![f32::NAN; (channels * frames) as usize];
        let mut list = ca::AudioBufferList {
            mNumberBuffers: 1,
            mBuffers: [ca::AudioBuffer {
                mNumberChannels: channels,
                mDataByteSize: size_of_val(out.as_slice()) as u32,
                mData: out.as_mut_ptr().cast(),
            }],
        };
        // SAFETY: the C timestamp consists of numeric fields, all zero-valid.
        let mut time: ca::AudioTimeStamp = unsafe { std::mem::zeroed() };
        time.mFlags = ca::AudioTimeStampFlags::SampleTimeValid;
        time.mSampleTime = f64::from(at);
        // SAFETY: all pointers are valid through this synchronous pull.
        let status = unsafe {
            au::AudioUnitRender(
                unit.raw,
                ptr::null_mut(),
                NonNull::from(&mut time),
                0,
                frames,
                NonNull::from(&mut list),
            )
        };
        assert_eq!(status, 0);
        out
    }

    #[test]
    fn offline_unit_preserves_frames_and_releases_the_epoch() {
        for rate in [44_100, 48_000] {
            for channels in [1, 2] {
                let spec = StreamSpec { rate, channels };
                let clock = Arc::new(StreamClock::new(1, spec));
                let metrics = Arc::new(SinkMetrics::default());
                let signals = Arc::new(Signals::default());
                let (mut producer, consumer) = RingBuffer::new(1024);
                let samples: Vec<_> = (0..300 * channels).map(|i| (f32::from(i) - 300.0) / 512.0).collect();
                for &sample in &samples {
                    producer.push(sample).unwrap();
                }
                let renderer = Renderer::new(consumer, clock.clone(), metrics.clone());
                let unit =
                    Unit::open(au::kAudioUnitSubType_GenericOutput, Box::new(renderer), signals.clone()).unwrap();
                let ch = u32::from(channels);
                let mut out = pull(&unit, ch, 0, 127);
                out.extend(pull(&unit, ch, 127, 200));
                assert_eq!(&out[..samples.len()], samples);
                assert!(out[samples.len()..].iter().all(|v| *v == 0.0));
                assert_eq!(clock.snapshot().consumed, 300);
                assert_eq!(metrics.underruns(), 1);
                assert_eq!(metrics.underrun_frames(), 27);
                for _ in 0..64 * channels {
                    producer.push(0.25).unwrap();
                }
                clock.set_force_mute(true);
                assert!(pull(&unit, ch, 327, 32).iter().all(|v| *v == 0.0));
                assert_eq!(clock.snapshot().consumed, 332);
                clock.set_force_mute(false);
                signals.stopped.store(true, Ordering::Release);
                assert!(pull(&unit, ch, 359, 32).iter().all(|v| *v == 0.0));
                assert_eq!(clock.snapshot().consumed, 332);
                assert_eq!(metrics.callbacks(), 3);
                drop(unit);
                assert_eq!(Arc::strong_count(&clock), 1);
                assert_eq!(Arc::strong_count(&signals), 1);
            }
        }
    }

    #[test]
    fn offline_unit_reuses_only_matching_formats_and_releases_old_clocks() {
        let spec = StreamSpec { rate: 48_000, channels: 2 };
        let metrics = Arc::new(SinkMetrics::default());
        let make = |epoch, format| {
            let clock = Arc::new(StreamClock::new(epoch, format));
            let (mut writer, reader) = RingBuffer::new(64);
            for _ in 0..64 {
                writer.push(epoch as f32 / 128.0).unwrap();
            }
            (clock.clone(), Box::new(Renderer::new(reader, clock, metrics.clone())))
        };
        let (mut clock, renderer) = make(1, spec);
        let mut signals = Arc::new(Signals::default());
        let mut unit = Unit::open(au::kAudioUnitSubType_GenericOutput, renderer, signals.clone()).unwrap();
        for epoch in 2..=101 {
            signals.stopped.store(true, Ordering::Release);
            signals = Arc::new(Signals::default());
            let (next, renderer) = make(epoch, spec);
            assert!(unit.replace(renderer, signals.clone()).is_ok());
            assert_eq!(Arc::strong_count(&clock), 1);
            clock = next;
            let out = pull(&unit, 2, (epoch as u32 - 2) * 32, 32);
            assert!(out.iter().all(|v| *v == epoch as f32 / 128.0));
            assert_eq!(clock.snapshot().consumed, 32);
        }
        let (_, other) = make(102, StreamSpec { rate: 44100, ..spec });
        assert!(unit.replace(other, Arc::default()).is_err());
    }

    #[test]
    fn invalid_start_never_opens_output() {
        let mut sink = CoreAudioSink::default();
        for (rate, channels) in [(0, 2), (44_100, 0), (48_000, 6)] {
            let spec = StreamSpec { rate, channels };
            let (_, consumer) = RingBuffer::new(64);
            assert!(sink.start(spec, consumer, Arc::new(StreamClock::new(1, spec))).is_err());
            assert!(sink.commands.is_none());
            sink.stop();
        }
    }
}
