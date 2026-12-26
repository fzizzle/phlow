//! Desktop portal settings reader: reduced motion preference.
//!
//! Reads `org.freedesktop.appearance` / `reduced-motion` once at start via
//! `ashpd`'s settings interface and follows its `SettingChanged` signal on a
//! background thread, never touching the GPUI thread.

use std::thread::JoinHandle;
use std::time::Instant;

use ashpd::desktop::settings::{ReducedMotion, Settings};
use crossbeam_channel::{Receiver, Sender, unbounded};
use futures::StreamExt;
use futures::channel::oneshot;
use futures::future::FutureExt;

use crate::inhibit::{BUS_LIMIT, join_by};

pub use phlow_ui::reduced_motion;

/// Handle to a running background watcher for the portal's reduced-motion
/// setting. Dropping it stops the watcher thread cleanly.
pub struct PortalWatch {
    rx: Receiver<Option<bool>>,
    stop: Option<oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl PortalWatch {
    /// Channel delivering the initial portal value (`Some(bool)`, or `None`
    /// when the portal or key is unavailable) followed by any later changes.
    pub fn rx(&self) -> &Receiver<Option<bool>> {
        &self.rx
    }

    /// Stops the background watcher thread and waits for it, up to 2 s.
    pub fn stop(mut self) {
        self.shutdown();
    }

    pub(crate) fn ask_to_stop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }

    /// Waits for the thread, up to `until`.
    pub(crate) fn wait(&mut self, until: Instant) {
        if let Some(thread) = self.thread.take() {
            join_by(until, thread);
        }
    }

    fn shutdown(&mut self) {
        self.ask_to_stop();
        self.wait(Instant::now() + BUS_LIMIT);
    }
}

impl Drop for PortalWatch {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Starts reading and watching the desktop portal's `reduced-motion` setting
/// on a dedicated background thread using the session bus.
pub fn watch_reduced_motion() -> PortalWatch {
    spawn_watcher(None)
}

/// Starts reading and watching the desktop portal's `reduced-motion` setting
/// on a dedicated background thread using an existing D-Bus connection.
pub fn watch_reduced_motion_on(connection: zbus::Connection) -> PortalWatch {
    spawn_watcher(Some(connection))
}

fn spawn_watcher(connection: Option<zbus::Connection>) -> PortalWatch {
    let (tx, rx) = unbounded();
    let (stop_tx, stop_rx) = oneshot::channel::<()>();
    let thread = std::thread::Builder::new()
        .name("phlow-portal".into())
        .spawn(move || {
            futures::executor::block_on(run_watcher(connection, tx, stop_rx));
        })
        .expect("spawn portal watcher");
    PortalWatch { rx, stop: Some(stop_tx), thread: Some(thread) }
}

async fn run_watcher(
    connection: Option<zbus::Connection>,
    tx: Sender<Option<bool>>,
    stop_rx: oneshot::Receiver<()>,
) {
    let mut stop = stop_rx.fuse();
    let connect = async {
        match connection {
            Some(conn) => Settings::with_connection(conn).await,
            None => Settings::new().await,
        }
    }
    .fuse();
    futures::pin_mut!(connect);

    let settings = futures::select_biased! {
        _ = stop => return,
        res = connect => match res {
            Ok(s) => s,
            Err(e) => {
                eprintln!("phlow: desktop portal settings unavailable: {e}");
                let _ = tx.send(None);
                return;
            }
        },
    };

    // Subscribe to changes before reading the initial value so no transition
    // between read and subscribe can be lost.
    let sub = settings.receive_reduced_motion_changed().fuse();
    futures::pin_mut!(sub);
    let stream = futures::select_biased! {
        _ = stop => return,
        res = sub => match res {
            Ok(s) => Some(s),
            Err(e) => {
                eprintln!("phlow: desktop portal reduced-motion signal unavailable: {e}");
                None
            }
        },
    };

    let read = settings.reduced_motion().fuse();
    futures::pin_mut!(read);
    let initial = futures::select_biased! {
        _ = stop => return,
        res = read => match res {
            Ok(v) => Some(matches!(v, ReducedMotion::ReducedMotion)),
            Err(_) => None,
        },
    };

    if tx.send(initial).is_err() {
        return;
    }

    let Some(stream) = stream else {
        return;
    };
    let mut last = initial;
    futures::pin_mut!(stream);

    loop {
        let next = futures::select_biased! {
            _ = stop => break,
            item = stream.next().fuse() => item,
        };
        let Some(value) = next else {
            break;
        };
        let reduced = Some(matches!(value, ReducedMotion::ReducedMotion));
        if reduced != last {
            last = reduced;
            if tx.send(reduced).is_err() {
                break;
            }
        }
    }
}
