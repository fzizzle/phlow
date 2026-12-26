//! Audio decoding and playback for Phlow.

mod aside;
#[cfg(target_os = "macos")]
mod coreaudio_sink;
mod decode;
mod engine;
mod loudness;
#[cfg(all(target_os = "linux", feature = "pipewire"))]
mod pipewire_sink;
mod queue;
mod rows;
mod sink;
mod volume;
mod worker;

pub use aside::{has_aside, provide_aside, spawn_aside};
#[cfg(target_os = "macos")]
pub use coreaudio_sink::CoreAudioSink;
pub use decode::{Decoder, PREVIEW_CLEAR_MS, StreamSpec, open};
pub use loudness::Loudness;
pub use engine::{AudioCmd, AudioEvent, AudioHandle, PlaybackStatus, Timing, spawn, spawn_with};
#[cfg(all(target_os = "linux", feature = "pipewire"))]
pub use pipewire_sink::{DEFAULT_LINGER, DEFAULT_QUANTUM, PipeWireSink, PipeWireStreamInfo};
pub use queue::{KeySeq, PrevAction, Queue, QueueItem, QueueKey};
pub use rows::{ROWS_PER_SECOND, Row, RowsBuilder, SongRows};
pub use sink::{ClockSnapshot, NullSink, Renderer, Sink, SinkMetrics, StreamClock};
pub use volume::{FADE_MS, Ramp, VOLUME_RAMP_MS, cube_gain};

/// Test support: the stepped memory sink. Not part of the stable interface.
#[doc(hidden)]
pub use sink::testing;

use std::fmt;

/// Everything that can go wrong in the audio crate.
#[derive(Debug)]
pub enum AudioError {
    Io(std::io::Error),
    Unsupported(String),
    Decode(String),
    Device(String),
}

impl fmt::Display for AudioError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AudioError::Io(e) => write!(f, "i/o error: {e}"),
            AudioError::Unsupported(s) => write!(f, "unsupported: {s}"),
            AudioError::Decode(s) => write!(f, "decode error: {s}"),
            AudioError::Device(s) => write!(f, "audio device error: {s}"),
        }
    }
}

impl std::error::Error for AudioError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            AudioError::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<std::io::Error> for AudioError {
    fn from(e: std::io::Error) -> Self {
        AudioError::Io(e)
    }
}
