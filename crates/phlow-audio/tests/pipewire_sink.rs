#![cfg(target_os = "linux")]

//! Integration tests for [`PipeWireSink`] running against a private, isolated
//! PipeWire + WirePlumber graph with two virtual null sinks (zero hardware audio,
//! zero effect on the desktop's session).

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use phlow_audio::{
    AudioCmd, AudioEvent, PipeWireSink, QueueItem, Sink, StreamClock, StreamSpec, spawn,
};
use phlow_library::TrackId;

const WAIT: Duration = Duration::from_secs(8);

/// Private PipeWire + WirePlumber daemon pair with two null sinks (`phlow-null-sink-a`
/// and `phlow-null-sink-b`) and all hardware/D-Bus monitors disabled.
struct IsolatedPipeWire {
    dir: tempfile::TempDir,
    pw: Child,
    wp: Child,
}

impl IsolatedPipeWire {
    fn start() -> Self {
        let dir = tempfile::Builder::new()
            .prefix("phlow-pw-")
            .tempdir_in("/tmp")
            .expect("create short tempdir for PipeWire socket");
        let root = dir.path();
        let run_dir = root.join("run");
        let cfg_dir = root.join("cfg");
        let state_dir = root.join("state");
        let wp_conf_dir = cfg_dir.join("wireplumber/wireplumber.conf.d");
        fs::create_dir_all(&run_dir).unwrap();
        fs::create_dir_all(&wp_conf_dir).unwrap();
        fs::create_dir_all(&state_dir).unwrap();

        let pw_conf = root.join("iso-pipewire.conf");
        fs::write(
            &pw_conf,
            r#"
context.properties = {
    link.max-buffers = 16
    core.daemon = true
    core.name = pipewire-0
    support.dbus = false
    default.clock.rate = 48000
    default.clock.allowed-rates = [ 44100 48000 88200 96000 ]
    default.clock.quantum = 1024
    default.clock.min-quantum = 32
    default.clock.max-quantum = 2048
    settings.check-quantum = true
    settings.check-rate = true
}

context.spa-libs = {
    audio.convert.* = audioconvert/libspa-audioconvert
    audio.adapt = audioconvert/libspa-audioconvert
    support.* = support/libspa-support
}

context.modules = [
    { name = libpipewire-module-protocol-native
        args = {
            sockets = [ { name = "pipewire-0" }, { name = "pipewire-0-manager" } ]
        }
    }
    { name = libpipewire-module-profiler }
    { name = libpipewire-module-metadata }
    { name = libpipewire-module-spa-node-factory }
    { name = libpipewire-module-client-node }
    { name = libpipewire-module-access }
    { name = libpipewire-module-adapter }
    { name = libpipewire-module-link-factory }
    { name = libpipewire-module-session-manager }
]

stream.properties = {
    adapter.auto-port-config = { mode = dsp }
}

context.objects = [
    { factory = spa-node-factory
        args = {
            factory.name = support.node.driver
            node.name = Dummy-Driver
            node.group = pipewire.dummy
            priority.driver = 20000
        }
    }
    { factory = adapter
        args = {
            factory.name = support.null-audio-sink
            node.name = "phlow-null-sink-a"
            node.description = "Phlow Isolated Null Sink A"
            media.class = "Audio/Sink"
            audio.channels = 2
            audio.position = [ FL FR ]
            monitor.channel-volumes = true
            adapter.auto-port-config = { mode = dsp monitor = false control = false position = preserve }
        }
    }
    { factory = adapter
        args = {
            factory.name = support.null-audio-sink
            node.name = "phlow-null-sink-b"
            node.description = "Phlow Isolated Null Sink B"
            media.class = "Audio/Sink"
            audio.channels = 2
            audio.position = [ FL FR ]
            monitor.channel-volumes = true
            adapter.auto-port-config = { mode = dsp monitor = false control = false position = preserve }
        }
    }
]
"#,
        )
        .unwrap();

        fs::write(
            wp_conf_dir.join("99-isolated.conf"),
            r#"
wireplumber.profiles = {
  main = {
    monitor.alsa = disabled
    monitor.alsa-midi = disabled
    monitor.bluez = disabled
    monitor.bluez-midi = disabled
    monitor.v4l2 = disabled
    monitor.libcamera = disabled
    hardware.audio = disabled
    hardware.bluetooth = disabled
    hardware.video-capture = disabled
    support.dbus = disabled
    support.reserve-device = disabled
    support.portal-permissionstore = disabled
    support.logind = disabled
  }
}
"#,
        )
        .unwrap();

        let (pw, wp) = Self::spawn_daemons(root);
        let graph = Self { dir, pw, wp };
        graph.wait_ready();
        graph
    }

    /// Starts the private pipewire and wireplumber in `root`, after the config is written.
    fn spawn_daemons(root: &Path) -> (Child, Child) {
        let pw = Self::cmd(root, "pipewire")
            .arg("-c")
            .arg(root.join("iso-pipewire.conf"))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn isolated pipewire");

        let socket = root.join("run/pipewire-0");
        let deadline = Instant::now() + WAIT;
        while !socket.exists() {
            assert!(
                Instant::now() < deadline,
                "isolated pipewire socket never appeared at {}",
                socket.display()
            );
            std::thread::sleep(Duration::from_millis(20));
        }

        let wp = Self::cmd(root, "wireplumber")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn isolated wireplumber");
        (pw, wp)
    }

    /// Kills the private daemons, as a crash would, and removes their stale sockets.
    fn kill_daemons(&mut self) {
        let _ = self.wp.kill();
        let _ = self.pw.kill();
        let _ = self.wp.wait();
        let _ = self.pw.wait();
        for name in ["pipewire-0", "pipewire-0.lock", "pipewire-0-manager", "pipewire-0-manager.lock"] {
            let _ = fs::remove_file(self.dir.path().join("run").join(name));
        }
    }

    /// Starts the private daemons again after `kill_daemons`.
    fn restart_daemons(&mut self) {
        let (pw, wp) = Self::spawn_daemons(self.dir.path());
        self.pw = pw;
        self.wp = wp;
        self.wait_ready();
    }

    fn wait_ready(&self) {
        let graph = self;
        // Wait until WirePlumber has registered both null sinks in the graph.
        let deadline = Instant::now() + WAIT;
        loop {
            let dump = graph.pw_dump();
            if find_node_by_name(&dump, "phlow-null-sink-a").is_some()
                && find_node_by_name(&dump, "phlow-null-sink-b").is_some()
            {
                // Also verify wpctl can talk to WirePlumber's metadata.
                let out = graph.wpctl(&["status"]);
                if out.contains("Phlow Isolated Null Sink A")
                    && out.contains("Phlow Isolated Null Sink B")
                {
                    break;
                }
            }
            assert!(
                Instant::now() < deadline,
                "isolated WirePlumber never published both null sinks"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn cmd(root: &Path, bin: &str) -> Command {
        let mut c = Command::new(bin);
        c.env_clear()
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .env("HOME", root)
            .env("XDG_RUNTIME_DIR", root.join("run"))
            .env("XDG_CONFIG_HOME", root.join("cfg"))
            .env("XDG_STATE_HOME", root.join("state"));
        c
    }

    fn socket_path(&self) -> PathBuf {
        self.dir.path().join("run/pipewire-0")
    }

    fn socket_str(&self) -> String {
        self.socket_path().to_string_lossy().into_owned()
    }

    fn pw_dump(&self) -> String {
        let out = Self::cmd(self.dir.path(), "pw-dump")
            .output()
            .expect("run pw-dump");
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    fn wpctl(&self, args: &[&str]) -> String {
        let out = Self::cmd(self.dir.path(), "wpctl")
            .args(args)
            .output()
            .expect("run wpctl");
        String::from_utf8_lossy(&out.stdout).into_owned()
    }
}

impl Drop for IsolatedPipeWire {
    fn drop(&mut self) {
        let _ = self.wp.kill();
        let _ = self.pw.kill();
        let _ = self.wp.wait();
        let _ = self.pw.wait();
    }
}

/// Splits top-level JSON objects in `pw-dump` output.
fn split_top_level_objects(json: &str) -> Vec<&str> {
    let mut objects = Vec::new();
    let mut depth = 0usize;
    let mut in_str = false;
    let mut escape = false;
    let mut start = None;

    for (i, ch) in json.char_indices() {
        if in_str {
            if escape {
                escape = false;
            } else if ch == '\\' {
                escape = true;
            } else if ch == '"' {
                in_str = false;
            }
            continue;
        }
        match ch {
            '"' => in_str = true,
            '{' => {
                if depth == 0 {
                    start = Some(i);
                }
                depth += 1;
            }
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0
                    && let Some(s) = start.take()
                {
                    objects.push(&json[s..=i]);
                }
            }
            _ => {}
        }
    }
    objects
}

fn json_u32_field(obj: &str, key: &str) -> Option<u32> {
    let needle = format!("\"{key}\":");
    let pos = obj.find(&needle)? + needle.len();
    let rest = obj[pos..].trim_start();
    let end = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    rest[..end].parse().ok()
}

fn json_str_field<'a>(obj: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("\"{key}\":");
    let pos = obj.find(&needle)? + needle.len();
    let rest = obj[pos..].trim_start();
    let rest = rest.strip_prefix('"')?;
    let end = rest.find('"')?;
    Some(&rest[..end])
}

#[derive(Debug)]
struct NodeInfo<'a> {
    id: u32,
    raw: &'a str,
}

fn find_node_by_name<'a>(dump: &'a str, name: &str) -> Option<NodeInfo<'a>> {
    for obj in split_top_level_objects(dump) {
        if json_str_field(obj, "type") != Some("PipeWire:Interface:Node") {
            continue;
        }
        if json_str_field(obj, "node.name") == Some(name)
            && let Some(id) = json_u32_field(obj, "id")
        {
            return Some(NodeInfo { id, raw: obj });
        }
    }
    None
}

/// Returns all input node IDs that `output_node_id` is currently linked to.
fn linked_target_nodes(dump: &str, output_node_id: u32) -> Vec<u32> {
    let mut targets = Vec::new();
    for obj in split_top_level_objects(dump) {
        if json_str_field(obj, "type") != Some("PipeWire:Interface:Link") {
            continue;
        }
        if json_u32_field(obj, "output-node-id") == Some(output_node_id)
            && let Some(target) = json_u32_field(obj, "input-node-id")
            && !targets.contains(&target)
        {
            targets.push(target);
        }
    }
    targets
}

fn wait_until(timeout: Duration, mut pred: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if pred() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    pred()
}

fn alpha_items(keys: &phlow_audio::KeySeq) -> Vec<QueueItem> {
    common::ALPHA
        .iter()
        .enumerate()
        .map(|(i, rel)| QueueItem {
            key: keys.next(),
            track: TrackId(i as i64 + 1),
            path: Arc::from(common::fx(rel)),
        })
        .collect()
}

#[test]
fn no_node_created_until_first_start() {
    let pw = IsolatedPipeWire::start();
    let sink = PipeWireSink::with_remote_and_linger(
        "phlow-test-lazy",
        Some(&pw.socket_str()),
        Duration::from_millis(300),
    )
    .expect("create PipeWireSink");
    let info = sink.stream_info();

    assert!(!info.is_connected(), "must not connect before first start");
    assert_eq!(info.node_id(), 0);
    assert_eq!(info.stream_creations(), 0);
    assert_eq!(sink.underruns(), 0);

    // Give the PipeWire daemon a moment and verify no node was registered.
    std::thread::sleep(Duration::from_millis(100));
    let dump = pw.pw_dump();
    assert!(
        find_node_by_name(&dump, "phlow-test-lazy").is_none(),
        "no audio node should exist before first start"
    );
}

#[test]
fn connects_with_expected_properties_and_negotiates_f32le() {
    let pw = IsolatedPipeWire::start();
    let app_name = "phlow-test-props";
    let sink = PipeWireSink::with_remote_and_linger(
        app_name,
        Some(&pw.socket_str()),
        Duration::from_millis(300),
    )
    .expect("create PipeWireSink");

    // Retain both handles BEFORE moving the sink into `spawn`.
    let metrics = sink.metrics();
    let info = sink.stream_info();

    let (handle, rx) = spawn(Box::new(sink), true);
    let items = alpha_items(handle.keys());
    handle.send(AudioCmd::Replace {
        items,
        start: 0,
        play: true,
    });

    assert!(
        wait_until(WAIT, || {
            info.is_streaming()
                && info.negotiated_stream_rate() > 0
                && info.negotiated_quantum() > 0
                && metrics.frames() > 2048
        }),
        "stream never started streaming; info={info:?}, metrics={metrics:?}"
    );

    // Check requested parameters separately from negotiated parameters.
    assert_eq!(info.requested_rate(), 44_100);
    assert_eq!(info.requested_quantum(), 512);
    assert_eq!(info.negotiated_format_name(), "F32LE");
    assert_eq!(info.negotiated_stream_rate(), 44_100);
    assert_eq!(info.negotiated_channels(), info.requested_channels() as u32);
    assert_eq!(info.negotiated_graph_rate(), 44_100);
    assert_eq!(info.negotiated_quantum(), 512);
    assert_eq!(metrics.underruns(), 0, "expected zero underruns");

    let dump = pw.pw_dump();
    let node = find_node_by_name(&dump, app_name).expect("node should appear in pw-dump");
    assert_eq!(node.id, info.node_id());
    assert_eq!(json_str_field(node.raw, "media.type"), Some("Audio"));
    assert_eq!(json_str_field(node.raw, "media.category"), Some("Playback"));
    assert_eq!(json_str_field(node.raw, "media.role"), Some("Music"));
    assert_eq!(json_str_field(node.raw, "node.latency"), Some("512/44100"));

    // Confirm at least one TrackStarted event fired from consumed frames.
    let mut saw_start = false;
    while let Ok(ev) = rx.try_recv() {
        if matches!(ev, AudioEvent::TrackStarted { .. }) {
            saw_start = true;
        }
    }
    assert!(saw_start, "expected TrackStarted event");

    handle.send(AudioCmd::Shutdown);
}

#[test]
fn skip_with_same_spec_reuses_stream_and_keeps_node_id() {
    let pw = IsolatedPipeWire::start();
    let app_name = "phlow-test-skip";
    let sink = PipeWireSink::with_remote_and_linger(
        app_name,
        Some(&pw.socket_str()),
        Duration::from_secs(5),
    )
    .expect("create PipeWireSink");

    let metrics = sink.metrics();
    let info = sink.stream_info();

    let (handle, rx) = spawn(Box::new(sink), true);
    let items = alpha_items(handle.keys());
    let second_key = items[1].key;
    handle.send(AudioCmd::Replace {
        items,
        start: 0,
        play: true,
    });

    assert!(
        wait_until(WAIT, || {
            info.is_streaming() && info.node_id() != 0 && metrics.frames() > 1024
        }),
        "initial track never started"
    );

    let node_id_before = info.node_id();
    let dump_before = pw.pw_dump();
    let node_before = find_node_by_name(&dump_before, app_name).expect("initial node in pw-dump");
    assert_eq!(node_before.id, node_id_before);
    let serial_before = json_u32_field(node_before.raw, "object.serial")
        .expect("object.serial present before skip");

    // Skip to track 2 (same 44.1 kHz spec) -> engine calls stop() + start().
    handle.send(AudioCmd::Next);

    let mut started_second = false;
    let deadline = Instant::now() + WAIT;
    while Instant::now() < deadline {
        if let Ok(AudioEvent::TrackStarted { key, .. }) = rx.recv_timeout(Duration::from_millis(50))
            && key == second_key
        {
            started_second = true;
            break;
        }
    }
    assert!(started_second, "second track never started after skip");

    let frames_after_skip = metrics.frames();
    assert!(
        wait_until(WAIT, || metrics.frames() > frames_after_skip + 1024),
        "stream did not keep consuming frames after skip"
    );

    let node_id_after = info.node_id();
    let dump_after = pw.pw_dump();
    let node_after = find_node_by_name(&dump_after, app_name).expect("node in pw-dump after skip");
    assert_eq!(
        node_id_after, node_id_before,
        "skip with same spec must keep the same PipeWire node ID"
    );
    assert_eq!(node_after.id, node_id_before);
    assert_eq!(
        json_u32_field(node_after.raw, "object.serial"),
        Some(serial_before),
        "skip with same spec must keep the same PipeWire object.serial"
    );
    assert_eq!(
        info.stream_creations(),
        1,
        "stream should not have been recreated on same-spec skip"
    );
    assert_eq!(info.stream_disconnects(), 0);

    handle.send(AudioCmd::Shutdown);
}

#[test]
fn pause_linger_holds_stream_without_underruns_then_disconnects() {
    let pw = IsolatedPipeWire::start();
    let app_name = "phlow-test-linger";
    let linger = Duration::from_millis(400);
    let mut sink =
        PipeWireSink::with_remote_and_linger(app_name, Some(&pw.socket_str()), linger)
            .expect("create PipeWireSink");

    let metrics = sink.metrics();
    let info = sink.stream_info();
    let spec = StreamSpec {
        rate: 44_100,
        channels: 2,
    };

    // Start epoch 1 with plenty of pre-filled silence (force-muted).
    let (mut prod1, cons1) = rtrb::RingBuffer::<f32>::new(44_100 * 2);
    for _ in 0..(22_050 * 2) {
        let _ = prod1.push(0.0);
    }
    let clock1 = Arc::new(StreamClock::new(1, spec));
    sink.start(spec, cons1, Arc::clone(&clock1))
        .expect("start epoch 1");

    assert!(
        wait_until(WAIT, || info.is_streaming() && clock1.snapshot().consumed > 1024),
        "epoch 1 never streamed"
    );
    let node_id = info.node_id();
    assert_ne!(node_id, 0);
    assert_eq!(info.stream_creations(), 1);
    assert_eq!(metrics.underruns(), 0);

    // Pause (stop): stream must stay connected during linger and emit silence without underruns.
    sink.stop();
    let callbacks_at_stop = info.process_callbacks();
    std::thread::sleep(Duration::from_millis(150));

    assert!(
        info.is_connected(),
        "stream must stay connected during linger window"
    );
    assert_eq!(info.node_id(), node_id);
    assert!(
        info.process_callbacks() > callbacks_at_stop,
        "stream should remain active and running callbacks during linger"
    );
    assert_eq!(
        metrics.underruns(),
        0,
        "paused silence during linger must not count as underruns"
    );

    // Resume within linger with same spec: must reuse existing stream and node ID.
    let (mut prod2, cons2) = rtrb::RingBuffer::<f32>::new(44_100 * 2);
    for _ in 0..(22_050 * 2) {
        let _ = prod2.push(0.0);
    }
    let clock2 = Arc::new(StreamClock::new(2, spec));
    sink.start(spec, cons2, Arc::clone(&clock2))
        .expect("resume epoch 2");

    assert!(
        wait_until(WAIT, || clock2.snapshot().consumed > 1024),
        "epoch 2 never consumed frames"
    );
    assert_eq!(info.stream_creations(), 1, "resume within linger must reuse stream");
    assert_eq!(info.node_id(), node_id);

    // Now stop and wait past the linger timeout: stream must disconnect and node disappear.
    sink.stop();
    assert!(
        wait_until(Duration::from_secs(3), || {
            !info.is_connected() && info.stream_disconnects() == 1
        }),
        "stream did not disconnect after linger timeout; info={info:?}"
    );
    assert!(
        wait_until(Duration::from_secs(2), || {
            find_node_by_name(&pw.pw_dump(), app_name).is_none()
        }),
        "node did not disappear from pw-dump after linger disconnect"
    );
}

#[test]
fn spec_change_recreates_stream_with_new_rate() {
    let pw = IsolatedPipeWire::start();
    let app_name = "phlow-test-rate-change";
    let sink = PipeWireSink::with_remote_and_linger(
        app_name,
        Some(&pw.socket_str()),
        Duration::from_secs(5),
    )
    .expect("create PipeWireSink");

    let metrics = sink.metrics();
    let info = sink.stream_info();

    let (handle, rx) = spawn(Box::new(sink), true);
    let keys = handle.keys();
    let items = vec![
        QueueItem {
            key: keys.next(),
            track: TrackId(1),
            path: Arc::from(common::fx("Alpha/Fixture One/01.mp3")), // 44.1 kHz
        },
        QueueItem {
            key: keys.next(),
            track: TrackId(2),
            path: Arc::from(common::fx("Beta/Two CD1/01.flac")), // 48 kHz
        },
    ];
    let second_key = items[1].key;

    handle.send(AudioCmd::Replace {
        items,
        start: 0,
        play: true,
    });

    assert!(
        wait_until(WAIT, || {
            info.is_streaming() && info.negotiated_stream_rate() == 44_100 && metrics.frames() > 512
        }),
        "44.1 kHz track never started; info={info:?}"
    );
    let dump_first = pw.pw_dump();
    let first_node = find_node_by_name(&dump_first, app_name).expect("first node in pw-dump");
    let first_serial = json_u32_field(first_node.raw, "object.serial")
        .expect("first node object.serial");
    assert_eq!(json_str_field(first_node.raw, "node.latency"), Some("512/44100"));
    assert_eq!(info.stream_creations(), 1);

    // Advance to the 48 kHz FLAC track.
    handle.send(AudioCmd::Next);

    let mut started_second = false;
    let deadline = Instant::now() + WAIT;
    while Instant::now() < deadline {
        if let Ok(AudioEvent::TrackStarted { key, .. }) = rx.recv_timeout(Duration::from_millis(50))
            && key == second_key
        {
            started_second = true;
            break;
        }
    }
    assert!(started_second, "48 kHz track never started");

    assert!(
        wait_until(WAIT, || {
            info.is_streaming() && info.negotiated_stream_rate() == 48_000
        }),
        "48 kHz format never negotiated; info={info:?}"
    );

    assert_eq!(info.requested_rate(), 48_000);
    assert_eq!(info.negotiated_stream_rate(), 48_000);
    assert_eq!(info.stream_creations(), 2);
    assert_eq!(info.stream_disconnects(), 1);

    let dump = pw.pw_dump();
    let node = find_node_by_name(&dump, app_name).expect("new node in pw-dump");
    assert_eq!(json_str_field(node.raw, "node.latency"), Some("512/48000"));
    let second_serial = json_u32_field(node.raw, "object.serial")
        .expect("second node object.serial");
    assert_ne!(
        second_serial, first_serial,
        "spec change must create a new PipeWire node (new object.serial)"
    );

    handle.send(AudioCmd::Shutdown);
}

#[test]
fn default_sink_switch_moves_stream_without_crash() {
    let pw = IsolatedPipeWire::start();
    let dump0 = pw.pw_dump();
    let sink_a = find_node_by_name(&dump0, "phlow-null-sink-a")
        .expect("null sink A")
        .id;
    let sink_b = find_node_by_name(&dump0, "phlow-null-sink-b")
        .expect("null sink B")
        .id;

    // Ensure sink A is the initial default in the isolated graph.
    pw.wpctl(&["set-default", &sink_a.to_string()]);
    std::thread::sleep(Duration::from_millis(100));

    let app_name = "phlow-test-switch";
    let sink = PipeWireSink::with_remote_and_linger(
        app_name,
        Some(&pw.socket_str()),
        Duration::from_secs(5),
    )
    .expect("create PipeWireSink");

    let metrics = sink.metrics();
    let info = sink.stream_info();

    let (handle, _rx) = spawn(Box::new(sink), true);
    let items = alpha_items(handle.keys());
    handle.send(AudioCmd::Replace {
        items,
        start: 0,
        play: true,
    });

    assert!(
        wait_until(WAIT, || {
            let id = info.node_id();
            id != 0
                && info.is_streaming()
                && linked_target_nodes(&pw.pw_dump(), id).contains(&sink_a)
        }),
        "stream never linked to initial default sink A ({sink_a})"
    );
    let stream_node_id = info.node_id();

    // Switch default sink to B mid-play in the isolated graph.
    pw.wpctl(&["set-default", &sink_b.to_string()]);
    assert!(
        wait_until(WAIT, || {
            linked_target_nodes(&pw.pw_dump(), stream_node_id).contains(&sink_b)
        }),
        "stream did not move to sink B ({sink_b}) after wpctl set-default"
    );

    let frames_on_b = metrics.frames();
    assert!(
        wait_until(WAIT, || metrics.frames() > frames_on_b + 1024),
        "playback stalled after moving to sink B"
    );
    assert!(info.is_connected());

    // Switch back to sink A mid-play.
    pw.wpctl(&["set-default", &sink_a.to_string()]);
    assert!(
        wait_until(WAIT, || {
            linked_target_nodes(&pw.pw_dump(), stream_node_id).contains(&sink_a)
        }),
        "stream did not move back to sink A ({sink_a}) after wpctl set-default"
    );

    let frames_back_on_a = metrics.frames();
    assert!(
        wait_until(WAIT, || metrics.frames() > frames_back_on_a + 1024),
        "playback stalled after moving back to sink A"
    );

    handle.send(AudioCmd::Shutdown);
}

/// Waits for the first event matching `f`, keeping everything seen in `seen`.
fn next_event(
    rx: &crossbeam_channel::Receiver<AudioEvent>,
    seen: &mut Vec<AudioEvent>,
    f: impl Fn(&AudioEvent) -> bool,
) -> Option<AudioEvent> {
    let got = common::wait_event(rx, WAIT, &f);
    let hit = got.last().filter(|e| f(e)).cloned();
    seen.extend(got);
    hit
}

fn is_error(e: &AudioEvent) -> bool {
    matches!(e, AudioEvent::Error { .. })
}

fn is_paused(e: &AudioEvent) -> bool {
    matches!(e, AudioEvent::Status(s) if !s.playing)
}

/// Plays the Alpha album force-muted until the stream has consumed audio.
fn play_until_streaming(
    pw: &IsolatedPipeWire,
    app_name: &str,
) -> (
    phlow_audio::AudioHandle,
    crossbeam_channel::Receiver<AudioEvent>,
    Arc<phlow_audio::SinkMetrics>,
    Arc<phlow_audio::PipeWireStreamInfo>,
) {
    let sink = PipeWireSink::with_remote_and_linger(
        app_name,
        Some(&pw.socket_str()),
        Duration::from_millis(300),
    )
    .expect("create PipeWireSink");
    let metrics = sink.metrics();
    let info = sink.stream_info();
    let (handle, rx) = spawn(Box::new(sink), true);
    let items = alpha_items(handle.keys());
    handle.send(AudioCmd::Replace {
        items,
        start: 0,
        play: true,
    });
    assert!(
        wait_until(WAIT, || info.is_streaming() && info.node_id() != 0 && metrics.frames() > 4096),
        "stream never started; info={info:?}"
    );
    (handle, rx, metrics, info)
}

#[test]
fn daemon_death_mid_play_pauses_with_an_error_and_play_reconnects() {
    let mut pw = IsolatedPipeWire::start();
    let (handle, rx, metrics, info) = play_until_streaming(&pw, "phlow-test-daemon-death");
    let mut seen = Vec::new();

    pw.kill_daemons();
    let err = next_event(&rx, &mut seen, is_error);
    assert!(err.is_some(), "no error after the daemon died; events: {seen:?}");
    let paused = next_event(&rx, &mut seen, is_paused);
    let Some(AudioEvent::Status(s)) = paused else {
        panic!("engine still claims to play after the daemon died; events: {seen:?}");
    };
    assert!(s.position_ms > 0, "paused at {} ms, not where the audio stopped", s.position_ms);
    assert!(metrics.failures() >= 1);
    let pos = s.position_ms;

    // With no daemon, Play fails at once with an error and stays paused.
    handle.send(AudioCmd::Play);
    assert!(
        next_event(&rx, &mut seen, is_error).is_some(),
        "play without a daemon must report an error; events: {seen:?}"
    );
    assert!(next_event(&rx, &mut seen, is_paused).is_some(), "play without a daemon left it playing");

    // With the daemon back, Play reconnects and plays on from where it stopped.
    pw.restart_daemons();
    let frames = metrics.frames();
    handle.send(AudioCmd::Play);
    assert!(
        wait_until(WAIT, || info.is_streaming() && metrics.frames() > frames + 4096),
        "play did not reconnect to the restarted daemon; info={info:?}"
    );
    assert!(find_node_by_name(&pw.pw_dump(), "phlow-test-daemon-death").is_some());
    let s = next_event(&rx, &mut seen, |e| matches!(e, AudioEvent::Status(s) if s.playing))
        .expect("no playing status after reconnecting");
    let AudioEvent::Status(s) = s else { unreachable!() };
    // A seek lands on the decoder's granularity, a few ms either side.
    assert!(s.position_ms + 30 >= pos, "resumed at {} ms, well before {pos} ms", s.position_ms);

    handle.send(AudioCmd::Shutdown);
}

#[test]
fn destroying_the_node_mid_play_pauses_with_an_error_and_play_recovers() {
    let pw = IsolatedPipeWire::start();
    let app_name = "phlow-test-node-destroy";
    let (handle, rx, metrics, info) = play_until_streaming(&pw, app_name);
    let mut seen = Vec::new();
    let node = info.node_id();

    let out = IsolatedPipeWire::cmd(pw.dir.path(), "pw-cli")
        .args(["destroy", &node.to_string()])
        .output()
        .expect("run pw-cli");
    assert!(out.status.success(), "pw-cli destroy failed: {}", String::from_utf8_lossy(&out.stderr));

    assert!(
        next_event(&rx, &mut seen, is_error).is_some(),
        "no error after the node was destroyed; events: {seen:?}"
    );
    assert!(
        next_event(&rx, &mut seen, is_paused).is_some(),
        "engine still claims to play after its node was destroyed; events: {seen:?}"
    );

    let frames = metrics.frames();
    handle.send(AudioCmd::Play);
    assert!(
        wait_until(WAIT, || info.is_streaming() && metrics.frames() > frames + 4096),
        "play did not open a new stream; info={info:?}"
    );
    assert_eq!(info.stream_creations(), 2);
    assert_ne!(info.node_id(), node);

    handle.send(AudioCmd::Shutdown);
}

#[test]
fn dropping_the_sink_mid_stream_removes_the_node_within_a_second() {
    let pw = IsolatedPipeWire::start();
    let app_name = "phlow-test-drop";
    let mut sink = PipeWireSink::with_remote_and_linger(
        app_name,
        Some(&pw.socket_str()),
        Duration::from_secs(5),
    )
    .expect("create PipeWireSink");
    let info = sink.stream_info();
    let spec = StreamSpec {
        rate: 44_100,
        channels: 2,
    };
    // Zeros only: nothing audible even if the null sink were real.
    let (mut prod, cons) = rtrb::RingBuffer::<f32>::new(44_100 * 2);
    for _ in 0..(44_100 * 2 - 2) {
        let _ = prod.push(0.0);
    }
    let clock = Arc::new(StreamClock::new(1, spec));
    sink.start(spec, cons, Arc::clone(&clock)).expect("start");
    assert!(
        wait_until(WAIT, || info.is_streaming() && clock.snapshot().consumed > 1024),
        "never streamed"
    );
    assert!(find_node_by_name(&pw.pw_dump(), app_name).is_some());

    let t = Instant::now();
    drop(sink);
    let took = t.elapsed();
    assert!(took < Duration::from_secs(1), "drop took {took:?}");
    assert!(
        wait_until(Duration::from_secs(2), || find_node_by_name(&pw.pw_dump(), app_name).is_none()),
        "node still in pw-dump after the sink was dropped"
    );
}

#[test]
fn lazy_sink_retries_after_a_failed_first_start_with_the_same_metrics() {
    let mut pw = IsolatedPipeWire::start();
    pw.kill_daemons();
    let mut sink = PipeWireSink::lazy_with_remote_and_linger(
        "phlow-test-lazy-retry",
        Some(&pw.socket_str()),
        Duration::from_millis(300),
    );
    let (metrics, info) = (sink.metrics(), sink.stream_info());
    let spec = StreamSpec { rate: 44_100, channels: 2 };
    // Zeros only.
    let ring = || {
        let (mut prod, cons) = rtrb::RingBuffer::<f32>::new(44_100 * 2);
        while prod.push(0.0).is_ok() {}
        cons
    };
    sink.stop();
    assert!(sink.start(spec, ring(), Arc::new(StreamClock::new(1, spec))).is_err(), "no daemon to connect to");
    assert_eq!(info.stream_creations(), 0);

    pw.restart_daemons();
    let clock = Arc::new(StreamClock::new(2, spec));
    sink.start(spec, ring(), Arc::clone(&clock)).expect("second start connects");
    assert!(wait_until(WAIT, || info.is_streaming() && metrics.frames() > 1024), "never streamed; info={info:?}");
    assert!(Arc::ptr_eq(&metrics, &sink.metrics()));
    assert!(Arc::ptr_eq(&info, &sink.stream_info()));
}

#[test]
fn engine_on_a_lazy_sink_connects_only_on_play_and_reports_a_failed_connection() {
    let mut pw = IsolatedPipeWire::start();
    pw.kill_daemons();
    let sink = PipeWireSink::lazy_with_remote_and_linger(
        "phlow-test-lazy-engine",
        Some(&pw.socket_str()),
        Duration::from_millis(300),
    );
    let (metrics, info) = (sink.metrics(), sink.stream_info());
    let (handle, rx) = spawn(Box::new(sink), true);
    let items = alpha_items(handle.keys());
    // The launch state: the opening album cued, paused. Nothing connects, so nothing fails.
    handle.send(AudioCmd::Replace { items, start: 0, play: false });
    let launch = common::wait_event(&rx, Duration::from_millis(500), is_error);
    assert!(!launch.iter().any(is_error), "a paused cue reached PipeWire: {launch:?}");

    let mut seen = Vec::new();
    handle.send(AudioCmd::Play);
    assert!(next_event(&rx, &mut seen, is_error).is_some(), "no error for a failed connection; events: {seen:?}");
    assert!(next_event(&rx, &mut seen, is_paused).is_some(), "still claims to play; events: {seen:?}");

    pw.restart_daemons();
    handle.send(AudioCmd::Play);
    assert!(
        wait_until(WAIT, || info.is_streaming() && metrics.frames() > 4096),
        "the next Play did not retry; info={info:?}"
    );
    handle.send(AudioCmd::Shutdown);
}
