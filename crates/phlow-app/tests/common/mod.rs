//! What the bus tests share: throwaway buses, silent songs and proxies.
#![allow(dead_code)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::Receiver;
use futures::StreamExt;
use phlow_audio::{
    AudioCmd, AudioError, AudioHandle, NullSink, QueueItem, Renderer, Sink, SinkMetrics, StreamClock, StreamSpec, Timing,
};
use phlow_library::{
    AlbumId, ArtistId, AudioFormat, CoverKey, RawAlbum, RawArtist, RawTrack, Snapshot, TrackId,
};
use phlow_ui::SharedSnapshot;
use zbus::{OwnedVariant, Proxy};

/// A test that hangs is stopped after this long, with everything it started.
const HANG_LIMIT: &str = "60";

const BUS_CONFIG: &str = r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:tmpdir=/tmp</listen>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
"#;

/// Names the note that [`child`] leaves for the process it starts.
const NOTE: &str = "PHLOW_TEST_CHILD";
/// An address with nothing behind it. Without one there is a usual place to look.
const NO_BUS: &str = "unix:path=/nonexistent/phlow-test";

fn session_bus() -> String {
    std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap_or_default()
}

/// Whether this process is the child that [`isolated`] or [`child`] started. Only a note that a
/// launcher wrote for this binary, and still keeps, says so: a variable that came from somewhere
/// else must not lead a test to the bus of the desktop.
pub fn is_child() -> bool {
    let Some(note) = std::env::var_os(NOTE).and_then(|path| std::fs::read_to_string(path).ok()) else {
        return false;
    };
    let (binary, launchers_bus) = note.split_once('\n').unwrap_or_default();
    if std::env::current_exe().is_ok_and(|exe| exe.as_os_str() != binary) {
        return false;
    }
    let bus = session_bus();
    assert!(bus.is_empty() || bus != launchers_bus, "the child is on the bus of its launcher");
    true
}

/// Runs `body` in a child process with a session bus and a runtime folder of its own.
/// `runtime` names the folder; without it the child has no runtime folder.
pub fn isolated(test: &str, runtime: Option<&str>, body: impl FnOnce()) {
    if is_child() {
        return body();
    }
    let tmp = tempfile::tempdir().expect("temp dir");
    let config = tmp.path().join("dbus-session.conf");
    std::fs::write(&config, BUS_CONFIG).expect("write dbus config");
    let mut launcher = Command::new("timeout");
    launcher.args(["-k", "2", HANG_LIMIT, "dbus-run-session", "--config-file"]).arg(&config).arg("--");
    match runtime {
        Some(name) => {
            let dir = tmp.path().join(name);
            std::fs::create_dir_all(&dir).expect("create runtime dir");
            launcher.env("XDG_RUNTIME_DIR", dir);
        }
        None => {
            launcher.env_remove("XDG_RUNTIME_DIR");
        }
    }
    child(launcher, test);
}

/// The name this program knows `test` by, with its module in front. The test harness names a
/// test's thread after it.
pub fn full_name(test: &str) -> String {
    let thread = std::thread::current();
    let name = thread.name().expect("a named test thread");
    assert!(name == test || name.ends_with(&format!("::{test}")), "called from {name}, not from {test}");
    name.to_owned()
}

/// Runs the one test `test` of this binary through `launcher`, and insists that it ran.
pub fn child(mut launcher: Command, test: &str) -> Output {
    let binary = std::env::current_exe().expect("test binary path");
    let note = tempfile::NamedTempFile::new().expect("a note for the child");
    std::fs::write(note.path(), format!("{}\n{}", binary.display(), session_bus())).expect("write the note");
    let out = launcher
        .arg(&binary)
        .args(["--exact", &full_name(test), "--nocapture"])
        .env(NOTE, note.path())
        .env("DBUS_SYSTEM_BUS_ADDRESS", NO_BUS)
        .output()
        .expect("run the child test");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success() && stdout.contains("1 passed"),
        "child test {test} failed ({}):\nstdout:\n{stdout}\nstderr:\n{stderr}",
        out.status,
    );
    out
}

/// A launcher without any session bus.
pub fn without_bus(runtime: &Path) -> Command {
    let mut launcher = Command::new("timeout");
    launcher
        .args(["-k", "2", HANG_LIMIT])
        .env("XDG_RUNTIME_DIR", runtime)
        .env_remove("DBUS_SESSION_BUS_ADDRESS");
    launcher
}

pub fn runtime_dir() -> PathBuf {
    PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").expect("runtime dir"))
}

/// Writes a valid silent PCM WAV file of `duration_ms` at 44100 Hz stereo 16-bit.
pub fn write_silent_wav(path: &Path, duration_ms: u32) {
    let sample_rate: u32 = 44_100;
    let channels: u16 = 2;
    let bits_per_sample: u16 = 16;
    let frames = (sample_rate as u64 * duration_ms as u64 / 1000) as u32;
    let data_bytes = frames * channels as u32 * (bits_per_sample as u32 / 8);
    let mut buf = Vec::with_capacity(44 + data_bytes as usize);
    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    buf.extend_from_slice(b"WAVE");
    buf.extend_from_slice(b"fmt ");
    buf.extend_from_slice(&16u32.to_le_bytes());
    buf.extend_from_slice(&1u16.to_le_bytes()); // PCM
    buf.extend_from_slice(&channels.to_le_bytes());
    buf.extend_from_slice(&sample_rate.to_le_bytes());
    let byte_rate = sample_rate * channels as u32 * (bits_per_sample as u32 / 8);
    buf.extend_from_slice(&byte_rate.to_le_bytes());
    let block_align = channels * (bits_per_sample / 8);
    buf.extend_from_slice(&block_align.to_le_bytes());
    buf.extend_from_slice(&bits_per_sample.to_le_bytes());
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&data_bytes.to_le_bytes());
    buf.resize(44 + data_bytes as usize, 0);
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p).unwrap();
    }
    std::fs::write(path, buf).unwrap();
}

/// Encodes a solid-colour 600x600 PNG in memory so `ArtStore::ingest` produces a 512px variant.
pub fn make_cover_png(rgb: [u8; 3]) -> Vec<u8> {
    let img = image::RgbImage::from_pixel(600, 600, image::Rgb(rgb));
    let mut out = Vec::new();
    let mut cursor = std::io::Cursor::new(&mut out);
    image::DynamicImage::ImageRgb8(img)
        .write_to(&mut cursor, image::ImageFormat::Png)
        .unwrap();
    out
}

/// Id, path, title, artist, album, duration and cover.
type Song<'a> = (TrackId, &'a Path, &'a str, &'a str, &'a str, u64, Option<CoverKey>);

pub fn build_snapshot(tracks: Vec<Song<'_>>) -> SharedSnapshot {
    let mut raw_artists = Vec::new();
    let mut raw_albums = Vec::new();
    let mut raw_tracks = Vec::new();
    for (i, (id, path, title, artist, album, dur, cover)) in tracks.into_iter().enumerate() {
        let aid = ArtistId(i as i64 + 1);
        let alid = AlbumId(i as i64 + 1);
        raw_artists.push(RawArtist {
            id: aid,
            name: Arc::from(artist),
            sort_name: Arc::from(artist),
        });
        raw_albums.push(RawAlbum {
            id: alid,
            title: Arc::from(album),
            artist: aid,
            year: Some(2024),
            cover,
            palette: None,
        });
        raw_tracks.push(RawTrack {
            id,
            path: Arc::from(path),
            title: Arc::from(title),
            artist: Arc::from(artist),
            album: alid,
            track_no: Some(i as u32 + 1),
            disc_no: Some(1),
            year: Some(2024),
            original_year: Some(2024),
            genre: None,
            duration_ms: dur,
            format: AudioFormat::Wav,
        });
    }
    let snap = Snapshot::from_parts(raw_tracks, raw_albums, raw_artists, 1);
    Arc::new(RwLock::new(Arc::new(snap)))
}

/// An engine whose songs are over as soon as they are decoded.
pub fn spawn_null_audio() -> AudioHandle {
    spawn_audio(NullSink::new())
}

/// An engine whose songs take as long as they do for somebody who listens.
pub fn spawn_real_time_audio() -> AudioHandle {
    spawn_audio(RealTimeSink::default())
}

fn spawn_audio(sink: impl Sink + 'static) -> AudioHandle {
    let timing = Timing {
        pause_hold: Duration::from_secs(30),
        status_every: Duration::from_millis(60),
    };
    let (handle, _events) = phlow_audio::spawn_with(Box::new(sink), true, timing);
    handle
}

/// Takes the sound at the speed of a device, and nothing more. On a busy machine
/// it falls behind, and never catches up.
#[derive(Default)]
struct RealTimeSink {
    metrics: Arc<SinkMetrics>,
    run: Option<(Arc<AtomicBool>, JoinHandle<()>)>,
}

impl Sink for RealTimeSink {
    fn start(&mut self, spec: StreamSpec, consumer: rtrb::Consumer<f32>, clock: Arc<StreamClock>) -> Result<(), AudioError> {
        const FRAMES: u32 = 512;
        self.stop();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let mut renderer = Renderer::new(consumer, clock, self.metrics.clone());
        let mut block = vec![0.0; FRAMES as usize * usize::from(spec.channels)];
        let lasts = Duration::from_secs(1) * FRAMES / spec.rate;
        let thread = std::thread::spawn(move || {
            while !stopped.load(Ordering::Acquire) {
                renderer.render(&mut block, Instant::now());
                std::thread::sleep(lasts);
            }
        });
        self.run = Some((stop, thread));
        Ok(())
    }

    fn stop(&mut self) {
        if let Some((stop, thread)) = self.run.take() {
            stop.store(true, Ordering::Release);
            let _ = thread.join();
        }
    }

    fn metrics(&self) -> Arc<SinkMetrics> {
        self.metrics.clone()
    }
}

impl Drop for RealTimeSink {
    fn drop(&mut self) {
        self.stop();
    }
}

pub async fn player_proxy(conn: &zbus::Connection) -> Proxy<'_> {
    zbus::proxy::Builder::new(conn)
        .destination("org.mpris.MediaPlayer2.phlow")
        .path("/org/mpris/MediaPlayer2")
        .interface("org.mpris.MediaPlayer2.Player")
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await
        .expect("player proxy")
}

pub async fn root_proxy(conn: &zbus::Connection) -> Proxy<'_> {
    Proxy::new(
        conn,
        "org.mpris.MediaPlayer2.phlow",
        "/org/mpris/MediaPlayer2",
        "org.mpris.MediaPlayer2",
    )
    .await
    .expect("root proxy")
}

pub async fn props_proxy(conn: &zbus::Connection) -> Proxy<'_> {
    Proxy::new(
        conn,
        "org.mpris.MediaPlayer2.phlow",
        "/org/mpris/MediaPlayer2",
        "org.freedesktop.DBus.Properties",
    )
    .await
    .expect("properties proxy")
}

pub async fn poll_until<T, F, Fut>(timeout: Duration, mut f: F) -> T
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Option<T>>,
{
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(v) = f().await {
            return v;
        }
        assert!(Instant::now() < deadline, "timed out waiting for condition");
        std::thread::sleep(Duration::from_millis(20));
    }
}

pub fn queue_item(audio: &AudioHandle, id: TrackId, path: &Path) -> QueueItem {
    QueueItem { key: audio.keys().next(), track: id, path: Arc::from(path) }
}

pub fn metadata_str(meta: &HashMap<String, OwnedVariant>, key: &str) -> Option<String> {
    meta.get(key).and_then(|v| String::try_from(v.try_clone().ok()?).ok())
}

pub fn metadata_strs(meta: &HashMap<String, OwnedVariant>, key: &str) -> Option<Vec<String>> {
    meta.get(key).and_then(|v| Vec::<String>::try_from(v.try_clone().ok()?).ok())
}

pub fn metadata_i64(meta: &HashMap<String, OwnedVariant>, key: &str) -> Option<i64> {
    meta.get(key).and_then(|v| i64::try_from(v.try_clone().ok()?).ok())
}

/// Every signal of the player interface from now on: its name and, for `PropertiesChanged`,
/// the changed properties. A `Seeked` position is under `"Seeked"`.
pub struct Signals(pub Receiver<(String, HashMap<String, OwnedVariant>)>);

pub fn signals() -> Signals {
    let (tx, rx) = crossbeam_channel::unbounded();
    let (ready_tx, ready_rx) = crossbeam_channel::bounded(1);
    std::thread::spawn(move || {
        futures::executor::block_on(async {
            let conn = zbus::Connection::session().await.unwrap();
            let rule = zbus::MatchRule::builder()
                .msg_type(zbus::message::Type::Signal)
                .path("/org/mpris/MediaPlayer2")
                .build()
                .unwrap();
            let mut stream = zbus::MessageStream::for_match_rule(rule, &conn, None).await.unwrap();
            let _ = ready_tx.send(());
            while let Some(Ok(msg)) = stream.next().await {
                let member = msg.header().member().expect("signal name").to_string();
                let changed = if member == "Seeked" {
                    let us: i64 = msg.body().deserialize().unwrap();
                    HashMap::from([("Seeked".to_owned(), OwnedVariant::from(us))])
                } else {
                    let (_, changed, _) = msg
                        .body()
                        .deserialize::<(String, HashMap<String, OwnedVariant>, Vec<String>)>()
                        .unwrap();
                    changed
                };
                if tx.send((member, changed)).is_err() {
                    break;
                }
            }
        });
    });
    ready_rx.recv_timeout(Duration::from_secs(5)).expect("listening for signals");
    Signals(rx)
}

impl Signals {
    /// What arrives until nothing has for `quiet`.
    pub fn settle(&self, quiet: Duration) -> Vec<(String, HashMap<String, OwnedVariant>)> {
        let mut all = Vec::new();
        while let Ok(s) = self.0.recv_timeout(quiet) {
            all.push(s);
        }
        all
    }

    /// The same, from the first such signal on, however long a busy machine takes for it.
    pub fn songs_once_told(&self, quiet: Duration) -> Vec<(String, Option<String>)> {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let (_, changed) = self.0.recv_timeout(left).expect("no song was told");
            if let Some(song) = changed.get("Metadata").map(song_of) {
                return std::iter::once(song).chain(self.songs(quiet)).collect();
            }
        }
    }

    /// Title and cover of each metadata signal until nothing has arrived for `quiet`.
    pub fn songs(&self, quiet: Duration) -> Vec<(String, Option<String>)> {
        self.settle(quiet).iter().filter_map(|(_, c)| c.get("Metadata").map(song_of)).collect()
    }

    /// The `Seeked` positions, in milliseconds, until nothing has arrived for `quiet`.
    pub fn seeks(&self, quiet: Duration) -> Vec<i64> {
        self.settle(quiet).iter().filter_map(|(_, c)| place_of(c)).collect()
    }

    /// The same, from the first such signal on, however long a busy machine takes for it.
    pub fn seeks_once_told(&self, quiet: Duration) -> Vec<i64> {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let (_, changed) = self.0.recv_timeout(left).expect("no place was told");
            if let Some(ms) = place_of(&changed) {
                return std::iter::once(ms).chain(self.seeks(quiet)).collect();
            }
        }
    }
}

fn place_of(changed: &HashMap<String, OwnedVariant>) -> Option<i64> {
    i64::try_from(changed.get("Seeked")?.try_clone().ok()?).ok().map(|us| us / 1000)
}

fn song_of(value: &OwnedVariant) -> (String, Option<String>) {
    let meta = HashMap::<String, OwnedVariant>::try_from(value.try_clone().unwrap()).unwrap();
    (metadata_str(&meta, "xesam:title").unwrap_or_default(), metadata_str(&meta, "mpris:artUrl"))
}

/// A player proxy used without async code.
pub struct Remote {
    conn: zbus::Connection,
    name: String,
}

impl Remote {
    pub fn new(name: &str) -> Self {
        let conn = futures::executor::block_on(zbus::Connection::session()).unwrap();
        Self { conn, name: name.to_owned() }
    }

    fn proxy(&self) -> Proxy<'_> {
        futures::executor::block_on(
            zbus::proxy::Builder::new(&self.conn)
                .destination(self.name.as_str())
                .path("/org/mpris/MediaPlayer2")
                .interface("org.mpris.MediaPlayer2.Player")
                .cache_properties(zbus::proxy::CacheProperties::No)
                .build(),
        )
        .expect("player proxy")
    }

    pub fn call(&self, method: &str) {
        futures::executor::block_on(self.proxy().call_method(method, &())).unwrap();
    }

    /// Asks for `method` and does not wait until it is done.
    pub fn ask(&self, method: &str) {
        let call = zbus::Message::method_call("/org/mpris/MediaPlayer2", method)
            .destination(self.name.as_str())
            .interface("org.mpris.MediaPlayer2.Player")
            .build(&())
            .unwrap();
        futures::executor::block_on(self.conn.send(&call)).unwrap();
    }

    pub fn seek_ms(&self, ms: i64) {
        futures::executor::block_on(self.proxy().call_method("Seek", &(ms * 1000,))).unwrap();
    }

    pub fn set_position_ms(&self, track: &zbus::ObjectPath<'_>, ms: i64) {
        futures::executor::block_on(self.proxy().call_method("SetPosition", &(track, ms * 1000))).unwrap();
    }

    pub fn get<T>(&self, property: &str) -> T
    where
        T: zbus::export::serde::de::DeserializeOwned + zbus::Type,
    {
        futures::executor::block_on(self.proxy().get_property(property)).unwrap()
    }

    pub fn set_volume(&self, v: f64) {
        futures::executor::block_on(self.proxy().set_property("Volume", v)).unwrap();
    }

    pub fn metadata(&self) -> HashMap<String, OwnedVariant> {
        self.get("Metadata")
    }

    pub fn title(&self) -> Option<String> {
        metadata_str(&self.metadata(), "xesam:title")
    }

    pub fn art_url(&self) -> Option<String> {
        metadata_str(&self.metadata(), "mpris:artUrl")
    }

    pub fn track_id(&self) -> zbus::OwnedObjectPath {
        self.metadata()["mpris:trackid"].try_clone().unwrap().try_into().unwrap()
    }

    /// Whether anyone owns `name`.
    pub fn owned(&self, name: &str) -> bool {
        futures::executor::block_on(async {
            let bus = zbus::fdo::DBusProxy::new(&self.conn).await.unwrap();
            bus.name_has_owner(name.try_into().unwrap()).await.unwrap()
        })
    }
}

/// Waits for `what` to hold.
pub fn eventually(what: &str, mut holds: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !holds() {
        assert!(Instant::now() < deadline, "timed out waiting until {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Queues `songs` and cues or plays the one at `start`.
pub fn queue(audio: &AudioHandle, songs: &[(TrackId, &Path)], start: usize, play: bool) -> Vec<QueueItem> {
    let items: Vec<_> = songs.iter().map(|(id, path)| queue_item(audio, *id, path)).collect();
    audio.send(AudioCmd::Replace { items: items.clone(), start, play });
    assert!(audio.sync(Duration::from_secs(3)));
    items
}

/// A stopped process, which goes on when this is dropped.
pub struct Stopped(String);

impl Stopped {
    /// The daemon of the bus this process is on, which must be one of [`isolated`].
    pub fn bus() -> Self {
        assert!(is_child(), "not the bus of the desktop");
        let pid = futures::executor::block_on(async {
            let conn = zbus::Connection::session().await.unwrap();
            let bus = zbus::fdo::DBusProxy::new(&conn).await.unwrap();
            bus.get_connection_unix_process_id("org.freedesktop.DBus".try_into().unwrap()).await.unwrap()
        });
        let pid = pid.to_string();
        assert!(Command::new("kill").args(["-STOP", &pid]).status().unwrap().success());
        Stopped(pid)
    }
}

impl Drop for Stopped {
    fn drop(&mut self) {
        let _ = Command::new("kill").args(["-CONT", &self.0]).status();
    }
}
