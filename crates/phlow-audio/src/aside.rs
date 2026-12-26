//! A second engine beside the player's own, to hear a bit of a song without
//! touching the queue: the player pauses, and goes on where it was.

use std::sync::OnceLock;

use crossbeam_channel::Receiver;

use crate::engine::{AudioEvent, AudioHandle, spawn};
use crate::sink::Sink;

type MakeSink = Box<dyn Fn() -> Box<dyn Sink> + Send + Sync>;

static ASIDE: OnceLock<(MakeSink, bool)> = OnceLock::new();

/// Says once, at the start of the program, what a second engine plays to and
/// whether it stays silent as the player's own does. Nothing is opened here.
pub fn provide_aside(sink: impl Fn() -> Box<dyn Sink> + Send + Sync + 'static, force_mute: bool) {
    let _ = ASIDE.set((Box::new(sink), force_mute));
}

/// Whether [`spawn_aside`] can give an engine.
pub fn has_aside() -> bool {
    ASIDE.get().is_some()
}

/// Starts a second engine, if the program provided for one.
pub fn spawn_aside() -> Option<(AudioHandle, Receiver<AudioEvent>)> {
    ASIDE.get().map(|(sink, force_mute)| spawn(sink(), *force_mute))
}
