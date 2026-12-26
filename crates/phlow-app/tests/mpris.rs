#![cfg(target_os = "linux")]

use crate::common;

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use common::*;
use crossbeam_channel::{RecvTimeoutError, unbounded};
use futures::StreamExt;
use phlow_app::mpris::{MAX_EXPORTED_COVERS, MprisHandle, spawn_mpris, spawn_mpris_handle};
use phlow_audio::{AudioCmd, AudioHandle};
use phlow_library::{ArtStore, TrackId};
use phlow_ui::SharedSnapshot;
use zbus::OwnedVariant;

/// A song in milliseconds that no test here plays to its end, however busy the
/// machine is: [`isolated`] gives up before that.
const LONG: u64 = 70_000;

/// Starts the service, which nobody listens to, and waits until it is on the bus.
fn serve(audio: &AudioHandle, snap: SharedSnapshot, data: PathBuf) -> MprisHandle {
    let handle = spawn_mpris_handle(audio.clone(), snap, data, unbounded().0).expect("spawn mpris");
    assert_eq!(handle.bus_name(Duration::from_secs(5)).as_deref(), Some("org.mpris.MediaPlayer2.phlow"));
    handle
}

async fn next_with_timeout<S, T>(stream: &mut S, wait: Duration) -> Option<T>
where
    S: futures::Stream<Item = T> + Unpin,
{
    let (tx, rx) = futures::channel::oneshot::channel::<()>();
    std::thread::spawn(move || {
        std::thread::sleep(wait);
        let _ = tx.send(());
    });
    match futures::future::select(stream.next(), rx).await {
        futures::future::Either::Left((item, _)) => item,
        futures::future::Either::Right(_) => None,
    }
}

#[test]
fn mpris_publishes_metadata_status_and_extrapolated_position() {
    isolated("mpris_publishes_metadata_status_and_extrapolated_position", Some("rt"), || {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("track1.wav");
        write_silent_wav(&wav, LONG as u32);
        let art_dir = dir.path().join("data");
        std::fs::create_dir_all(&art_dir).unwrap();

        let snap = build_snapshot(vec![(
            TrackId(10),
            &wav,
            "Midnight Rain",
            "The Testers",
            "Silent Album",
            LONG,
            None,
        )]);
        let audio = spawn_real_time_audio();
        let handle = serve(&audio, snap, art_dir);

        futures::executor::block_on(async {
            let conn = zbus::Connection::session().await.unwrap();
            let root = root_proxy(&conn).await;
            assert_eq!(root.get_property::<String>("Identity").await.unwrap(), "Phlow");
            assert_eq!(root.get_property::<String>("DesktopEntry").await.unwrap(), "phlow");
            assert!(!root.get_property::<bool>("HasTrackList").await.unwrap());

            let player = player_proxy(&conn).await;
            assert_eq!(player.get_property::<String>("PlaybackStatus").await.unwrap(), "Stopped");
            assert_eq!(player.get_property::<i64>("Position").await.unwrap(), 0);

            // Subscribe to PropertiesChanged before starting playback to count Metadata signals.
            let props = props_proxy(&conn).await;
            let mut prop_stream = props.receive_signal("PropertiesChanged").await.unwrap();

            audio.send(AudioCmd::Replace {
                items: vec![queue_item(&audio, TrackId(10), &wav)],
                start: 0,
                play: true,
            });
            assert!(audio.sync(Duration::from_secs(3)));

            poll_until(Duration::from_secs(3), || async {
                let st: String = player.get_property("PlaybackStatus").await.ok()?;
                (st == "Playing").then_some(())
            })
            .await;

            let meta: HashMap<String, OwnedVariant> = player.get_property("Metadata").await.unwrap();
            assert_eq!(metadata_str(&meta, "xesam:title").as_deref(), Some("Midnight Rain"));
            assert_eq!(metadata_strs(&meta, "xesam:artist"), Some(vec!["The Testers".into()]));
            assert_eq!(metadata_str(&meta, "xesam:album").as_deref(), Some("Silent Album"));
            assert_eq!(metadata_i64(&meta, "mpris:length"), Some(LONG as i64 * 1000));
            assert!(meta.contains_key("mpris:trackid"));
            assert!(!meta.contains_key("mpris:artUrl"));
            assert!(!meta.contains_key("xesam:url"));

            // Position must advance on request while playing.
            let p1: i64 = player.get_property("Position").await.unwrap();
            std::thread::sleep(Duration::from_millis(180));
            let p2: i64 = player.get_property("Position").await.unwrap();
            assert!(p2 > p1, "expected playing position to advance: p1={p1}, p2={p2}");

            // Collect PropertiesChanged signals until both have come, then over another 250 ms of
            // steady playback (several 60 ms status ticks).
            let mut metadata_signals = 0usize;
            let mut saw_playing_signal = false;
            let mut deadline = Instant::now() + Duration::from_secs(5);
            let mut steady = false;
            while Instant::now() < deadline {
                if !steady && saw_playing_signal && metadata_signals > 0 {
                    steady = true;
                    deadline = Instant::now() + Duration::from_millis(250);
                }
                let remaining = deadline.saturating_duration_since(Instant::now());
                if let Some(msg) = next_with_timeout(&mut prop_stream, remaining).await
                    && let Ok((iface, changed, _inv)) =
                        msg.body().deserialize::<(String, HashMap<String, OwnedVariant>, Vec<String>)>()
                        && iface == "org.mpris.MediaPlayer2.Player" {
                            if changed.contains_key("Metadata") {
                                metadata_signals += 1;
                            }
                            if let Some(st) = changed
                                .get("PlaybackStatus")
                                .and_then(|v| String::try_from(v.try_clone().ok()?).ok())
                                && st == "Playing" {
                                    saw_playing_signal = true;
                                }
                        }
            }
            assert!(saw_playing_signal, "expected PlaybackStatus=Playing signal");
            assert_eq!(
                metadata_signals, 1,
                "Metadata must be emitted once on song change, not on every status tick"
            );

            // Pause: PlaybackStatus becomes Paused and Position stays constant while paused.
            audio.send(AudioCmd::Pause);
            assert!(audio.sync(Duration::from_secs(3)));
            poll_until(Duration::from_secs(3), || async {
                let st: String = player.get_property("PlaybackStatus").await.ok()?;
                (st == "Paused").then_some(())
            })
            .await;
            // It stands still once the song has faded out, which takes a few milliseconds.
            poll_until(Duration::from_secs(3), || async {
                let before: i64 = player.get_property("Position").await.ok()?;
                std::thread::sleep(Duration::from_millis(150));
                let after: i64 = player.get_property("Position").await.ok()?;
                (before == after).then_some(())
            })
            .await;
        });

        audio.send(AudioCmd::Shutdown);
        handle.stop();
    });
}

#[test]
fn mpris_commands_drive_audio_and_seeked_signal() {
    isolated("mpris_commands_drive_audio_and_seeked_signal", Some("rt"), || {
        let dir = tempfile::tempdir().unwrap();
        let wav1 = dir.path().join("a.wav");
        let wav2 = dir.path().join("b.wav");
        write_silent_wav(&wav1, LONG as u32);
        write_silent_wav(&wav2, LONG as u32);
        let art_dir = dir.path().join("data");
        std::fs::create_dir_all(&art_dir).unwrap();

        let snap = build_snapshot(vec![
            (TrackId(1), &wav1, "Song One", "Artist A", "Album A", LONG, None),
            (TrackId(2), &wav2, "Song Two", "Artist B", "Album B", LONG, None),
        ]);
        let audio = spawn_real_time_audio();
        let handle = serve(&audio, snap, art_dir);

        // Load queue paused so MPRIS Play starts it.
        audio.send(AudioCmd::Replace {
            items: vec![
                queue_item(&audio, TrackId(1), &wav1),
                queue_item(&audio, TrackId(2), &wav2),
            ],
            start: 0,
            play: false,
        });
        assert!(audio.sync(Duration::from_secs(3)));

        futures::executor::block_on(async {
            let conn = zbus::Connection::session().await.unwrap();
            let player = player_proxy(&conn).await;

            poll_until(Duration::from_secs(3), || async {
                let st: String = player.get_property("PlaybackStatus").await.ok()?;
                (st == "Paused").then_some(())
            })
            .await;
            assert!(player.get_property::<bool>("CanGoNext").await.unwrap());
            assert!(player.get_property::<bool>("CanSeek").await.unwrap());

            // Play -> Playing.
            player.call_method("Play", &()).await.unwrap();
            poll_until(Duration::from_secs(3), || async {
                let st: String = player.get_property("PlaybackStatus").await.ok()?;
                (st == "Playing").then_some(())
            })
            .await;

            // Pause -> Paused.
            player.call_method("Pause", &()).await.unwrap();
            poll_until(Duration::from_secs(3), || async {
                let st: String = player.get_property("PlaybackStatus").await.ok()?;
                (st == "Paused").then_some(())
            })
            .await;

            // PlayPause -> Playing.
            player.call_method("PlayPause", &()).await.unwrap();
            poll_until(Duration::from_secs(3), || async {
                let st: String = player.get_property("PlaybackStatus").await.ok()?;
                (st == "Playing").then_some(())
            })
            .await;

            // Subscribe to Seeked before calling Seek.
            let mut seeked_stream = player.receive_signal("Seeked").await.unwrap();
            let (before, asked) = (player.get_property::<i64>("Position").await.unwrap(), Instant::now());
            player.call_method("Seek", &(3_000_000i64,)).await.unwrap();
            // The first start of the cued song may still say 0.
            let mut seeked_us = 0i64;
            while seeked_us == 0 {
                let msg = next_with_timeout(&mut seeked_stream, Duration::from_secs(3))
                    .await
                    .expect("expected Seeked signal");
                seeked_us = msg.body().deserialize().unwrap();
            }
            // Three seconds on from where it was, or from where it got to meanwhile.
            let (from, to) = (before + 2_500_000, before + 3_500_000 + asked.elapsed().as_micros() as i64);
            assert!((from..=to).contains(&seeked_us), "from {before}us it went to {seeked_us}us");

            // A song that was cued says once more where it starts, in its own time.
            while next_with_timeout(&mut seeked_stream, Duration::from_millis(300)).await.is_some() {}

            // SetPosition with matching track id emits Seeked; wrong track id or negative is ignored.
            let meta: HashMap<String, OwnedVariant> = player.get_property("Metadata").await.unwrap();
            let track_id = zbus::OwnedObjectPath::try_from(
                meta.get("mpris:trackid").unwrap().try_clone().unwrap(),
            )
            .unwrap();
            let bogus_id = zbus::ObjectPath::try_from("/org/phlow/track/999999").unwrap();
            player.call_method("SetPosition", &(&bogus_id, 500_000i64)).await.unwrap();
            player.call_method("SetPosition", &(&track_id, -1_000i64)).await.unwrap();
            assert!(
                next_with_timeout(&mut seeked_stream, Duration::from_millis(120)).await.is_none(),
                "invalid SetPosition must not emit Seeked"
            );
            player.call_method("SetPosition", &(&track_id, 500_000i64)).await.unwrap();
            let set_pos_msg = next_with_timeout(&mut seeked_stream, Duration::from_secs(3))
                .await
                .expect("expected Seeked signal after valid SetPosition");
            let set_pos_us: i64 = set_pos_msg.body().deserialize().unwrap();
            assert!(
                set_pos_us <= 1_000_000,
                "unexpected SetPosition Seeked value: {set_pos_us}us"
            );

            // Next -> Song Two.
            player.call_method("Next", &()).await.unwrap();
            poll_until(Duration::from_secs(3), || async {
                let meta: HashMap<String, OwnedVariant> = player.get_property("Metadata").await.ok()?;
                (metadata_str(&meta, "xesam:title").as_deref() == Some("Song Two")).then_some(())
            })
            .await;
            assert!(!player.get_property::<bool>("CanGoNext").await.unwrap());

            // Previous -> Song One (since we are at start of Song Two).
            player.call_method("Previous", &()).await.unwrap();
            poll_until(Duration::from_secs(3), || async {
                let meta: HashMap<String, OwnedVariant> = player.get_property("Metadata").await.ok()?;
                (metadata_str(&meta, "xesam:title").as_deref() == Some("Song One")).then_some(())
            })
            .await;
        });

        audio.send(AudioCmd::Shutdown);
        handle.stop();
    });
}

#[test]
fn mpris_exports_cover_atomically_bounds_to_eight_and_preserves_other_files() {
    isolated(
        "mpris_exports_cover_atomically_bounds_to_eight_and_preserves_other_files",
        Some("rt dir #1"),
        || {
            let dir = tempfile::tempdir().unwrap();
            let data_dir = dir.path().join("data");
            let store = ArtStore::open(&data_dir).unwrap();

            // Place an unrelated file in $XDG_RUNTIME_DIR/phlow/art/ that must never be touched.
            let runtime_dir = runtime_dir();
            let export_dir = runtime_dir.join(format!("phlow/art/{}", std::process::id()));
            std::fs::create_dir_all(&export_dir).unwrap();
            let foreign = export_dir.join("unrelated-user-file.jpg");
            std::fs::write(&foreign, b"do not delete me").unwrap();

            let wav = dir.path().join("tone.wav");
            write_silent_wav(&wav, 4_000);

            let mut keys = Vec::new();
            let mut rows = Vec::new();
            for i in 0..10u8 {
                let png = make_cover_png([i * 25, 255 - i * 20, i * 10 + 30]);
                let key = store.ingest(&png).unwrap();
                keys.push(key);
                rows.push((
                    TrackId(i as i64 + 1),
                    wav.as_path(),
                    format!("Track {i}"),
                    "Art Artist",
                    format!("Art Album {i}"),
                    4_000u64,
                    Some(key),
                ));
            }
            // Add an 11th track with NO cover.
            rows.push((
                TrackId(99),
                wav.as_path(),
                "No Cover Song".into(),
                "Art Artist",
                "Blank Album".into(),
                4_000u64,
                None,
            ));

            let snap = build_snapshot(
                rows.iter()
                    .map(|(id, p, t, ar, al, d, c)| (*id, *p, t.as_str(), *ar, al.as_str(), *d, *c))
                    .collect(),
            );
            let audio = spawn_real_time_audio();
            let handle = serve(&audio, snap, data_dir);

            futures::executor::block_on(async {
                let conn = zbus::Connection::session().await.unwrap();
                let player = player_proxy(&conn).await;

                // Play each of the 10 covered tracks and confirm artUrl + valid JPEG on disk.
                for (i, key) in keys.iter().enumerate() {
                    audio.send(AudioCmd::Replace {
                        items: vec![queue_item(&audio, TrackId(i as i64 + 1), &wav)],
                        start: 0,
                        play: false,
                    });
                    assert!(audio.sync(Duration::from_secs(3)));

                    let expected_name = format!("{:032x}.jpg", key.0);
                    let art_url = poll_until(Duration::from_secs(5), || async {
                        let meta: HashMap<String, OwnedVariant> =
                            player.get_property("Metadata").await.ok()?;
                        let url = metadata_str(&meta, "mpris:artUrl")?;
                        url.ends_with(&expected_name).then_some(url)
                    })
                    .await;
                    assert!(art_url.starts_with("file://"), "artUrl must be file:// URL: {art_url}");
                    assert!(
                        art_url.contains("rt%20dir%20%231"),
                        "artUrl must percent-encode special path chars: {art_url}"
                    );
                    let file_path = export_dir.join(&expected_name);
                    let bytes = std::fs::read(&file_path).expect("exported cover exists");
                    let decoded = image::load_from_memory_with_format(&bytes, image::ImageFormat::Jpeg)
                        .expect("exported cover is valid JPEG");
                    assert_eq!(decoded.width(), 512);
                    assert_eq!(decoded.height(), 512);
                }

                // Switch to the track with no cover: mpris:artUrl must be absent.
                audio.send(AudioCmd::Replace {
                    items: vec![queue_item(&audio, TrackId(99), &wav)],
                    start: 0,
                    play: false,
                });
                assert!(audio.sync(Duration::from_secs(3)));
                poll_until(Duration::from_secs(3), || async {
                    let meta: HashMap<String, OwnedVariant> =
                        player.get_property("Metadata").await.ok()?;
                    (metadata_str(&meta, "xesam:title").as_deref() == Some("No Cover Song")
                        && !meta.contains_key("mpris:artUrl"))
                    .then_some(())
                })
                .await;
            });

            // Check bound of 8: oldest 2 evicted, newest 8 kept, no .tmp leftovers, foreign untouched.
            assert_eq!(MAX_EXPORTED_COVERS, 8);
            assert!(!export_dir.join(format!("{:032x}.jpg", keys[0].0)).exists());
            assert!(!export_dir.join(format!("{:032x}.jpg", keys[1].0)).exists());
            for key in &keys[2..] {
                assert!(
                    export_dir.join(format!("{:032x}.jpg", key.0)).exists(),
                    "recent cover {:032x} must remain",
                    key.0
                );
            }
            assert_eq!(std::fs::read(&foreign).unwrap(), b"do not delete me");
            let entries: Vec<_> = std::fs::read_dir(&export_dir)
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            assert!(!entries.iter().any(|n| n.ends_with(".tmp")), "no temp files left: {entries:?}");
            assert_eq!(entries.len(), 9, "expected 8 exported covers + 1 foreign file: {entries:?}");

            audio.send(AudioCmd::Shutdown);
            handle.stop();
        },
    );
}

#[test]
fn mpris_metadata_survives_odd_characters_and_never_leaks_song_path() {
    isolated(
        "mpris_metadata_survives_odd_characters_and_never_leaks_song_path",
        Some("rt"),
        || {
            let dir = tempfile::tempdir().unwrap();
            let secret_wav = dir.path().join("secret_dir/private_song_filename_12345.wav");
            write_silent_wav(&secret_wav, 3_000);
            let art_dir = dir.path().join("data");
            std::fs::create_dir_all(&art_dir).unwrap();

            let odd_title = "日本語 \"quotes\" 'ticks' #?% \0 🎵\nLine2";
            let odd_artist = "Björk & Sons \0 [Live]";
            let odd_album = "Café / 100% #1 \0";

            let snap = build_snapshot(vec![(
                TrackId(42),
                &secret_wav,
                odd_title,
                odd_artist,
                odd_album,
                3_000,
                None,
            )]);
            let audio = spawn_real_time_audio();
            let handle = serve(&audio, snap, art_dir);

            audio.send(AudioCmd::Replace {
                items: vec![queue_item(&audio, TrackId(42), &secret_wav)],
                start: 0,
                play: false,
            });
            assert!(audio.sync(Duration::from_secs(3)));

            futures::executor::block_on(async {
                let conn = zbus::Connection::session().await.unwrap();
                let player = player_proxy(&conn).await;
                let meta: HashMap<String, OwnedVariant> = poll_until(Duration::from_secs(3), || async {
                    let m: HashMap<String, OwnedVariant> = player.get_property("Metadata").await.ok()?;
                    m.contains_key("xesam:title").then_some(m)
                })
                .await;
                assert_eq!(
                    metadata_str(&meta, "xesam:title").as_deref(),
                    Some("日本語 \"quotes\" 'ticks' #?%  🎵\nLine2")
                );
                assert_eq!(
                    metadata_strs(&meta, "xesam:artist"),
                    Some(vec!["Björk & Sons  [Live]".into()])
                );
                assert_eq!(
                    metadata_str(&meta, "xesam:album").as_deref(),
                    Some("Café / 100% #1 ")
                );
                assert!(!meta.contains_key("xesam:url"));
                let debug_dump = format!("{meta:?}");
                assert!(
                    !debug_dump.contains("private_song_filename_12345")
                        && !debug_dump.contains("secret_dir"),
                    "song file path leaked into MPRIS metadata: {debug_dump}"
                );
            });

            audio.send(AudioCmd::Shutdown);
            handle.stop();
        },
    );
}

#[test]
fn mpris_missing_runtime_dir_runs_without_art_url() {
    isolated("mpris_missing_runtime_dir_runs_without_art_url", None, || {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path().join("data");
        let store = ArtStore::open(&data_dir).unwrap();
        let key = store.ingest(&make_cover_png([10, 120, 220])).unwrap();
        let wav = dir.path().join("song.wav");
        write_silent_wav(&wav, 3_000);

        let snap = build_snapshot(vec![(
            TrackId(7),
            &wav,
            "No Runtime Dir Song",
            "Artist",
            "Album",
            3_000,
            Some(key),
        )]);
        let audio = spawn_real_time_audio();
        let handle = serve(&audio, snap, data_dir);

        audio.send(AudioCmd::Replace {
            items: vec![queue_item(&audio, TrackId(7), &wav)],
            start: 0,
            play: false,
        });
        assert!(audio.sync(Duration::from_secs(3)));

        futures::executor::block_on(async {
            let conn = zbus::Connection::session().await.unwrap();
            let player = player_proxy(&conn).await;
            let meta: HashMap<String, OwnedVariant> = poll_until(Duration::from_secs(3), || async {
                let m: HashMap<String, OwnedVariant> = player.get_property("Metadata").await.ok()?;
                (metadata_str(&m, "xesam:title").as_deref() == Some("No Runtime Dir Song")).then_some(m)
            })
            .await;
            assert!(!meta.contains_key("mpris:artUrl"));
        });

        audio.send(AudioCmd::Shutdown);
        handle.stop();
    });
}

#[test]
fn spawn_mpris_detached_lifecycle_releases_name_on_shutdown() {
    isolated(
        "spawn_mpris_detached_lifecycle_releases_name_on_shutdown",
        Some("rt"),
        || {
            let dir = tempfile::tempdir().unwrap();
            let snap = phlow_ui::empty_shared_snapshot();
            let audio = spawn_real_time_audio();
            spawn_mpris(audio.clone(), snap, dir.path().to_path_buf(), unbounded().0).expect("spawn_mpris");
            eventually("the name is taken", || Remote::new("org.mpris.MediaPlayer2.phlow").owned("org.mpris.MediaPlayer2.phlow"));

            futures::executor::block_on(async {
                let conn = zbus::Connection::session().await.unwrap();
                let root = root_proxy(&conn).await;
                assert_eq!(root.get_property::<String>("Identity").await.unwrap(), "Phlow");

                let dbus = zbus::fdo::DBusProxy::new(&conn).await.unwrap();
                let name = zbus::names::BusName::try_from("org.mpris.MediaPlayer2.phlow").unwrap();
                assert!(dbus.name_has_owner(name.clone()).await.unwrap());

                // Shutting down the audio engine closes the subscription and exits the detached thread.
                audio.send(AudioCmd::Shutdown);
                poll_until(Duration::from_secs(3), || async {
                    (!dbus.name_has_owner(name.clone()).await.ok()?).then_some(())
                })
                .await;
            });
        },
    );
}

#[test]
fn mpris_missing_bus_is_logged_once_and_the_app_goes_on() {
    const NAME: &str = "mpris_missing_bus_is_logged_once_and_the_app_goes_on";
    if is_child() {
        let dir = tempfile::tempdir().unwrap();
        let audio = spawn_real_time_audio();
        let (tx, commands) = unbounded();
        let handle =
            spawn_mpris_handle(audio.clone(), phlow_ui::empty_shared_snapshot(), dir.path().to_path_buf(), tx)
                .expect("a missing bus does not fail the start");
        assert_eq!(handle.bus_name(Duration::from_secs(5)), None);
        // The window hears that no key will ever come.
        assert!(matches!(commands.recv_timeout(Duration::from_secs(5)), Err(RecvTimeoutError::Disconnected)));
        eventually("the service has given up", || !handle.is_running());
        audio.send(AudioCmd::Shutdown);
        return;
    }
    let runtime = tempfile::tempdir().expect("temp runtime dir");
    let out = child(without_bus(runtime.path()), NAME);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(stderr.lines().filter(|l| l.contains("MPRIS")).count(), 1, "one line expected, got:\n{stderr}");
}
