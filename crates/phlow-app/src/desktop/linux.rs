use std::path::PathBuf;
use std::time::Instant;

use crossbeam_channel::bounded;
use phlow_audio::AudioHandle;
use phlow_ui::SharedSnapshot;

use super::Heard;
use crate::inhibit::{BUS_LIMIT, InhibitorHandle, spawn_inhibitor};
use crate::mpris::{MprisHandle, spawn_mpris_handle};
use crate::portal::{PortalWatch, watch_reduced_motion};

/// More presses than a window that is busy can be behind with.
const PRESSES: usize = 64;

/// The running services. Dropping them lets the bus name and the lock go, and
/// removes the covers that players were shown. That takes up to [`BUS_LIMIT`] in
/// all, however many buses hang.
pub struct Desktop {
    mpris: Option<MprisHandle>,
    inhibitor: InhibitorHandle,
    portal: PortalWatch,
}

impl Drop for Desktop {
    fn drop(&mut self) {
        // All of them hear it before any is waited for.
        if let Some(mpris) = &mut self.mpris {
            mpris.ask_to_stop();
        }
        self.inhibitor.ask_to_stop();
        self.portal.ask_to_stop();
        let until = Instant::now() + BUS_LIMIT;
        if let Some(mpris) = &mut self.mpris {
            mpris.wait(until);
        }
        self.inhibitor.wait(until);
        self.portal.wait(until);
    }
}

impl Desktop {
    /// Starts them, before the window can ask the engine for anything: what they
    /// missed is not said again. `data` is the folder with `art.db`.
    pub fn start(audio: &AudioHandle, snapshot: SharedSnapshot, data: PathBuf) -> (Self, Heard) {
        let (commands, media) = bounded(PRESSES);
        let mpris = spawn_mpris_handle(audio.clone(), snapshot, data, commands)
            .inspect_err(|e| eprintln!("phlow: no media keys: {e}"))
            .ok();
        let inhibitor = spawn_inhibitor(audio.subscribe());
        let portal = watch_reduced_motion();
        let heard = Heard { media, portal: portal.rx().clone() };
        (Self { mpris, inhibitor, portal }, heard)
    }
}
