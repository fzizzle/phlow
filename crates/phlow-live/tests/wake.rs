//! On its own, since it calls every picture of the process.

use phlow_live::{Live, State, wake};
use std::sync::{Arc, mpsc};

#[test]
fn waking_asks_for_a_frame() {
    let (send, changes) = mpsc::channel();
    let live = Live::new(Arc::new(|_, _| anyhow::bail!("nobody builds it")), Arc::new(move || send.send(()).unwrap()));
    assert!(changes.try_recv().is_err());
    wake();
    changes.try_recv().expect("a call");
    assert_eq!(live.state(), State::Waiting);
}
