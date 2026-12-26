//! What ties the app to the desktop around it: media keys, the sleep inhibitor
//! and the wish for little motion. Each is on threads of its own, and the app
//! does without any of them.

use crossbeam_channel::{Receiver, never};
use phlow_audio::AudioCmd;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::Desktop;

/// What the window hears from them.
pub struct Heard {
    /// See [`phlow_ui::UiInputs::media`].
    pub media: Receiver<AudioCmd>,
    /// See [`phlow_ui::UiInputs::portal`].
    pub portal: Receiver<Option<bool>>,
}

impl Heard {
    /// Nothing, ever.
    pub fn nothing() -> Self {
        Self { media: never(), portal: never() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossbeam_channel::TryRecvError;

    #[test]
    fn absent_services_leave_the_bridge_waiting() {
        let heard = Heard::nothing();
        assert!(matches!(heard.media.try_recv(), Err(TryRecvError::Empty)));
        assert!(matches!(heard.portal.try_recv(), Err(TryRecvError::Empty)));
    }
}
