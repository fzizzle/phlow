//! Delivery from the engine threads to the GPUI thread.
//!
//! A bridge thread blocks on the receivers of the library, the audio engine, the
//! theme, the desktop's settings and the media keys with crossbeam selection, folds
//! what arrives into an [`Inbox`] and sends one wake on a bounded asynchronous channel. A
//! retained foreground task wakes on it and takes bounded batches. The GPUI
//! thread therefore never blocks on a receiver and never polls an empty queue.
//!
//! Coalescing keeps the newest of each repeatable state and never reorders
//! anything that carries meaning:
//! - scan progress folds into the latest until a snapshot, scan result or error;
//! - playback status folds into the latest until a queue change, track start,
//!   seek or error;
//! - consecutive snapshots fold into the newest, so the UI rebases once;
//! - search results keep only the newest query;
//! - repeated cover answers for one key and size keep the last;
//! - good themes fold into the newest until a theme error;
//! - what the desktop says about reduced motion keeps the last word;
//! - errors, media keys and every other transition stay in order and are never
//!   merged.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use crossbeam_channel::{Receiver, Sender, bounded, never, select};
use phlow_audio::{AudioCmd, AudioEvent};
use phlow_library::{CoverKey, LibraryEvent, VariantSize};
use phlow_theme::{Theme, ThemeError};

use crate::settings::SettingsEvent;

/// Largest number of events one foreground batch applies.
pub const BATCH: usize = 64;

/// Most events the bridge thread folds in before it wakes the UI.
const DRAIN: usize = 4096;

/// One event for the GPUI thread.
#[derive(Clone, Debug)]
pub enum UiEvent {
    Library(LibraryEvent),
    Audio(AudioEvent),
    Theme(Result<Arc<Theme>, ThemeError>),
    /// What the desktop says about reduced motion, if it says anything.
    ReducedMotion(Option<bool>),
    /// A command from outside the window, which the engine has already.
    Media(AudioCmd),
    /// What the keeper of `config.toml` says.
    Settings(SettingsEvent),
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Class {
    Progress,
    Status,
    Queue,
    Snapshot,
    Search,
    Photos,
    Theme,
    Motion,
    Cover(CoverKey, VariantSize),
}

impl UiEvent {
    /// The class this event may be folded into, if any.
    fn class(&self) -> Option<Class> {
        Some(match self {
            UiEvent::Library(LibraryEvent::ScanProgress(_)) => Class::Progress,
            UiEvent::Library(LibraryEvent::Snapshot(_)) => Class::Snapshot,
            UiEvent::Library(LibraryEvent::SearchResults { .. }) => Class::Search,
            UiEvent::Library(LibraryEvent::ArtistPhotos(_)) => Class::Photos,
            UiEvent::Library(LibraryEvent::Cover { key, size, .. })
            | UiEvent::Library(LibraryEvent::CoverFailed { key, size }) => Class::Cover(*key, *size),
            UiEvent::Audio(AudioEvent::Status(_)) => Class::Status,
            UiEvent::Audio(AudioEvent::Queue { .. }) => Class::Queue,
            UiEvent::Theme(Ok(_)) => Class::Theme,
            UiEvent::ReducedMotion(_) => Class::Motion,
            _ => return None,
        })
    }

    /// Whether applying this event changes what the window shows. `empty` is
    /// whether the library has no albums yet, the only time scan state shows.
    ///
    /// Covers show once baked and a failed cover only when it was wanted, so
    /// those handlers ask for their own frame. So does the deck: most of what
    /// the engine says is what it shows already.
    pub fn redraws(&self, empty: bool) -> bool {
        match self {
            UiEvent::Library(LibraryEvent::ScanProgress(_) | LibraryEvent::ScanFinished(_)) => empty,
            UiEvent::Library(LibraryEvent::Snapshot(_) | LibraryEvent::ArtistPhotos(_) | LibraryEvent::Error(_)) => true,
            UiEvent::Library(_) => false,
            UiEvent::Audio(e) => matches!(e, AudioEvent::Error { .. }),
            UiEvent::Theme(_) | UiEvent::ReducedMotion(_) | UiEvent::Settings(_) => true,
            // Where there is no song it means nothing; see `PhlowRoot::on_media`.
            UiEvent::Media(_) => false,
        }
    }

    /// Classes this event closes: a later event of that class must not jump
    /// back over it.
    fn barriers(&self) -> &'static [Class] {
        match self {
            UiEvent::Library(LibraryEvent::Snapshot(_)) => &[Class::Progress],
            // An error may end a scan, so progress after it belongs to the next one.
            UiEvent::Library(LibraryEvent::ScanFinished(_) | LibraryEvent::Error(_)) => &[Class::Progress],
            UiEvent::Audio(AudioEvent::Queue { .. }) => &[Class::Status],
            UiEvent::Audio(AudioEvent::TrackStarted { .. })
            | UiEvent::Audio(AudioEvent::Seeked { .. })
            | UiEvent::Audio(AudioEvent::Error { .. }) => &[Class::Status, Class::Queue],
            UiEvent::Theme(Err(_)) => &[Class::Theme],
            _ => &[],
        }
    }
}

/// Ordered, coalescing event queue shared by the bridge thread and the UI.
#[derive(Default)]
pub struct Inbox {
    events: VecDeque<UiEvent>,
    /// Sequence number of `events[0]`.
    head: u64,
    /// Where the newest still-foldable event of each class sits.
    slots: HashMap<Class, u64>,
}

impl Inbox {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.events.len()
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    pub fn push(&mut self, e: UiEvent) {
        for c in e.barriers() {
            self.slots.remove(c);
        }
        let Some(class) = e.class() else {
            self.events.push_back(e);
            return;
        };
        if let Some(&seq) = self.slots.get(&class)
            && seq >= self.head
        {
            let i = (seq - self.head) as usize;
            if keep_newer(&self.events[i], &e) {
                self.events[i] = e;
            }
            return;
        }
        let seq = self.head + self.events.len() as u64;
        self.events.push_back(e);
        self.slots.insert(class, seq);
    }

    /// Up to `max` events from the front, in order.
    pub fn take(&mut self, max: usize) -> Vec<UiEvent> {
        let n = max.min(self.events.len());
        self.head += n as u64;
        let head = self.head;
        self.slots.retain(|_, seq| *seq >= head);
        self.events.drain(..n).collect()
    }
}

/// Search results only ever move forward; everything else takes the newer event.
fn keep_newer(old: &UiEvent, new: &UiEvent) -> bool {
    match (old, new) {
        (
            UiEvent::Library(LibraryEvent::SearchResults { stamp: a, .. }),
            UiEvent::Library(LibraryEvent::SearchResults { stamp: b, .. }),
        ) => b.query >= a.query,
        _ => true,
    }
}

/// The running bridge thread. Dropping it stops and joins the thread, which
/// also drops the theme watcher it owns.
pub struct Bridge {
    stop: Option<Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.stop.take();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Starts the bridge thread. Each batch of arrivals ends with one non-blocking
/// `try_send` on `wake`; a full channel already holds a wake, so nothing is lost.
#[allow(clippy::too_many_arguments)]
pub fn spawn_bridge(
    library: Receiver<LibraryEvent>,
    audio: Receiver<AudioEvent>,
    themes: Receiver<Result<Arc<Theme>, ThemeError>>,
    settings: Receiver<SettingsEvent>,
    portal: Receiver<Option<bool>>,
    media: Receiver<AudioCmd>,
    inbox: Arc<Mutex<Inbox>>,
    mut wake: futures::channel::mpsc::Sender<()>,
) -> Bridge {
    let (stop_tx, stop_rx) = bounded::<()>(0);
    let thread = std::thread::Builder::new()
        .name("phlow-ui-bridge".into())
        .spawn(move || {
            let mut library = library;
            let mut audio = audio;
            let mut portal = portal;
            let mut media = media;
            let mut theme = themes;
            let mut settings = settings;
            loop {
                let first = select! {
                    recv(stop_rx) -> _ => break,
                    recv(library) -> e => match e {
                        Ok(e) => UiEvent::Library(e),
                        Err(_) => { library = never(); continue; }
                    },
                    recv(audio) -> e => match e {
                        Ok(e) => UiEvent::Audio(e),
                        Err(_) => { audio = never(); continue; }
                    },
                    recv(theme) -> e => match e {
                        Ok(e) => UiEvent::Theme(e),
                        Err(_) => { theme = never(); continue; }
                    },
                    recv(settings) -> e => match e {
                        Ok(e) => UiEvent::Settings(e),
                        Err(_) => { settings = never(); continue; }
                    },
                    recv(portal) -> e => match e {
                        Ok(e) => UiEvent::ReducedMotion(e),
                        Err(_) => { portal = never(); continue; }
                    },
                    // Closed when there is no bus, or one that was given up.
                    recv(media) -> e => match e {
                        Ok(e) => UiEvent::Media(e),
                        Err(_) => { media = never(); continue; }
                    },
                };
                {
                    let mut inbox = inbox.lock().unwrap_or_else(|p| p.into_inner());
                    // Media keys go before what the engine says: it may be about
                    // them, and a Play would clear the failure that it caused.
                    let mut put = |e| {
                        if matches!(e, UiEvent::Audio(_)) {
                            media.try_iter().for_each(|cmd| inbox.push(UiEvent::Media(cmd)));
                        }
                        inbox.push(e);
                    };
                    put(first);
                    let mut n = 1;
                    while n < DRAIN {
                        let next = library
                            .try_recv()
                            .map(UiEvent::Library)
                            .or_else(|_| audio.try_recv().map(UiEvent::Audio))
                            .or_else(|_| theme.try_recv().map(UiEvent::Theme))
                            .or_else(|_| settings.try_recv().map(UiEvent::Settings))
                            .or_else(|_| portal.try_recv().map(UiEvent::ReducedMotion))
                            .or_else(|_| media.try_recv().map(UiEvent::Media));
                        match next {
                            Ok(e) => put(e),
                            Err(_) => break,
                        }
                        n += 1;
                    }
                }
                if let Err(e) = wake.try_send(())
                    && e.is_disconnected()
                {
                    break;
                }
            }
        })
        .expect("spawn phlow-ui-bridge thread");
    Bridge { stop: Some(stop_tx), thread: Some(thread) }
}
