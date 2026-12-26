//! Plays the synthetic Alpha fixture album through a native PipeWire stream for 5 s,
//! always force-muted (`spawn(..., true)`), and prints requested vs. negotiated PipeWire
//! format/rate/quantum, same-spec skip node reuse, and `underruns()`.

#[cfg(not(target_os = "linux"))]
fn main() -> Result<(), &'static str> {
    Err("the PipeWire tone example requires Linux")
}

#[cfg(target_os = "linux")]
fn main() -> Result<(), phlow_audio::AudioError> {
    use std::path::Path;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use phlow_audio::{AudioCmd, AudioEvent, PipeWireSink, QueueItem, Sink, spawn};
    use phlow_library::TrackId;

    const ALPHA: [&str; 3] = [
        "Alpha/Fixture One/01.mp3",
        "Alpha/Fixture One/02.mp3",
        "Alpha/Fixture One/03.mp3",
    ];

    let app_name = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "phlow-tone".to_string());

    let sink = PipeWireSink::new(&app_name)?;
    // Retain independently clonable handles before moving the sink into `spawn`.
    let metrics = sink.metrics();
    let info = sink.stream_info();

    // ALWAYS force-muted: the engine multiplies output by 0.0 before PipeWire.
    let (handle, rx) = spawn(Box::new(sink), true);

    let fixture_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../phlow-library/tests/fixtures/lib");
    let keys = handle.keys();
    // Queue Alpha twice (6 x 1 s tracks = 6 s) so playback stays active across the full 5 s run
    // even after a mid-run same-spec skip check.
    let mut items = Vec::with_capacity(ALPHA.len() * 2);
    for repeat in 0..2 {
        for (i, rel) in ALPHA.iter().enumerate() {
            items.push(QueueItem {
                key: keys.next(),
                track: TrackId((repeat * ALPHA.len() + i + 1) as i64),
                path: Arc::from(fixture_root.join(rel)),
            });
        }
    }

    handle.send(AudioCmd::Replace {
        items,
        start: 0,
        play: true,
    });

    let start = Instant::now();
    let run_for = Duration::from_secs(5);
    let skip_at = Duration::from_millis(1500);
    let mut skipped = false;
    let mut node_before_skip = 0u32;
    let mut node_after_skip = 0u32;
    let mut tracks_started = 0u32;

    while start.elapsed() < run_for {
        while let Ok(ev) = rx.try_recv() {
            match ev {
                AudioEvent::TrackStarted { .. } => tracks_started += 1,
                AudioEvent::Error { key, message } => {
                    eprintln!("audio error on {key:?}: {message}");
                }
                _ => {}
            }
        }

        if !skipped && start.elapsed() >= skip_at && info.node_id() != 0 {
            node_before_skip = info.node_id();
            handle.send(AudioCmd::Next);
            skipped = true;
        } else if skipped && node_after_skip == 0 && start.elapsed() >= skip_at + Duration::from_millis(300) {
            node_after_skip = info.node_id();
        }

        std::thread::sleep(Duration::from_millis(25));
    }

    if node_after_skip == 0 {
        node_after_skip = info.node_id();
    }

    println!("app_name={app_name} force_mute=true");
    println!(
        "requested: format=F32LE rate={} channels={} quantum={}",
        info.requested_rate(),
        info.requested_channels(),
        info.requested_quantum()
    );
    println!(
        "negotiated: format={} stream_rate={} graph_rate={} channels={} quantum={}",
        info.negotiated_format_name(),
        info.negotiated_stream_rate(),
        info.negotiated_graph_rate(),
        info.negotiated_channels(),
        info.negotiated_quantum()
    );
    println!(
        "node_id: before_skip={} after_skip={} reused={} stream_creations={} stream_disconnects={}",
        node_before_skip,
        node_after_skip,
        node_before_skip != 0 && node_before_skip == node_after_skip && info.stream_creations() == 1,
        info.stream_creations(),
        info.stream_disconnects()
    );
    println!(
        "tracks_started={} frames={} callbacks={} underruns={}",
        tracks_started,
        metrics.frames(),
        metrics.callbacks(),
        metrics.underruns()
    );

    handle.send(AudioCmd::Shutdown);
    std::thread::sleep(Duration::from_millis(100));
    Ok(())
}
