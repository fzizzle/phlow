//! The two MPRIS interfaces on the session bus.
//!
//! Served with zbus itself: `mpris-server` gives its types, but its server
//! always asks for the bus name in a way that lets another Phlow take it.

use std::sync::Arc;
use std::time::Instant;

use crossbeam_channel::Sender;
use mpris_server::{LoopStatus, Metadata, PlaybackStatus as Playback, Time, TrackId as SongId};
use phlow_audio::{AudioCmd, AudioHandle};
use zbus::fdo::{Properties, RequestNameFlags};
use zbus::object_server::{Interface, SignalEmitter};

use super::now_playing::{News, NowPlaying};
use super::{BUS_NAME_SUFFIX, MprisError, State};
use crate::inhibit::{BUS_LIMIT, within};

const PATH: &str = "/org/mpris/MediaPlayer2";

/// The connection that serves the interfaces, under this run's name.
pub(super) struct Bus {
    connection: zbus::Connection,
    name: String,
}

impl Bus {
    pub fn connect(player: Player) -> Result<Self, MprisError> {
        within(BUS_LIMIT, Self::register(player)).ok_or(MprisError::Silent)?.map_err(MprisError::Bus)
    }

    async fn register(player: Player) -> zbus::Result<Self> {
        let connection =
            zbus::connection::Builder::session().serve_at(PATH, Root).serve_at(PATH, player).build().await?;
        // Not replacing, not replaceable and not waiting: the first Phlow keeps the
        // name for as long as it runs, and the next one uses the name MPRIS gives it.
        let flags = RequestNameFlags::DO_NOT_QUEUE;
        let mut name = format!("org.mpris.MediaPlayer2.{BUS_NAME_SUFFIX}");
        match connection.request_name_with_flags(name.as_str(), flags).await {
            Err(zbus::Error::NameTaken) => {
                name = format!("{name}.instance{}", std::process::id());
                connection.request_name_with_flags(name.as_str(), flags).await?;
            }
            reply => {
                reply?;
            }
        }
        Ok(Self { connection, name })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Lets the name go. What a bus that hangs still has to send is dropped with the socket.
    pub fn close(self) {
        let _ = within(BUS_LIMIT, self.connection.close());
    }

    /// Sends the signals for `news`. False when the bus is gone.
    pub fn tell(&self, news: News) -> bool {
        let emitter = SignalEmitter::new(&self.connection, PATH).expect("a valid path");
        (news.changed.is_empty()
            || sent(Properties::properties_changed(&emitter, Player::name(), news.changed, (&[]).into())))
            && news.seeked.is_none_or(|position| sent(Player::seeked(&emitter, position)))
    }
}

/// Whether the bus took a signal, or at least still runs.
fn sent(send: impl Future<Output = zbus::Result<()>>) -> bool {
    !matches!(within(BUS_LIMIT, send), None | Some(Err(zbus::Error::InputOutput(_))))
}

struct Root;

#[zbus::interface(name = "org.mpris.MediaPlayer2")]
impl Root {
    fn raise(&self) {}

    fn quit(&self) {}

    #[zbus(property)]
    fn can_quit(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn fullscreen(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn set_fullscreen(&self, _fullscreen: bool) {}

    #[zbus(property)]
    fn can_set_fullscreen(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn can_raise(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn has_track_list(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn identity(&self) -> &str {
        "Phlow"
    }

    #[zbus(property)]
    fn desktop_entry(&self) -> &str {
        "phlow"
    }

    #[zbus(property)]
    fn supported_uri_schemes(&self) -> Vec<String> {
        Vec::new()
    }

    #[zbus(property)]
    fn supported_mime_types(&self) -> Vec<String> {
        Vec::new()
    }
}

/// The player interface: reads the shared state and passes commands on.
pub(super) struct Player {
    pub audio: AudioHandle,
    pub commands: Sender<AudioCmd>,
    pub state: Arc<State>,
}

impl Player {
    /// Passes on the command that `pick` finds, if it finds one: to the UI, which
    /// is never waited for, and then to the engine, so that the UI has it before
    /// anything that comes of it. The state is held meanwhile, so that nothing is
    /// on its way any more once it has been closed.
    fn accept(&self, pick: impl FnOnce(&NowPlaying) -> Option<AudioCmd>) {
        let state = self.state.read();
        if let Some(cmd) = pick(&state) {
            let _ = self.commands.try_send(cmd.clone());
            self.audio.send(cmd);
        }
    }
}

#[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
impl Player {
    fn next(&self) {
        self.accept(NowPlaying::next);
    }

    fn previous(&self) {
        self.accept(|s| s.with_song(AudioCmd::Previous));
    }

    fn pause(&self) {
        self.accept(|s| s.with_song(AudioCmd::Pause));
    }

    fn play_pause(&self) {
        self.accept(|s| s.with_song(AudioCmd::Toggle));
    }

    fn stop(&self) {
        self.accept(|s| s.with_song(AudioCmd::Pause));
    }

    fn play(&self) {
        self.accept(|s| s.with_song(AudioCmd::Play));
    }

    fn seek(&self, offset: Time) {
        self.accept(|s| s.seek_by(offset, Instant::now()));
    }

    fn set_position(&self, track_id: SongId, position: Time) {
        self.accept(|s| s.seek_to(&track_id, position));
    }

    fn open_uri(&self, _uri: String) {}

    #[zbus(signal)]
    async fn seeked(emitter: &SignalEmitter<'_>, position: Time) -> zbus::Result<()>;

    #[zbus(property)]
    fn playback_status(&self) -> Playback {
        self.state.read().playback()
    }

    #[zbus(property)]
    fn loop_status(&self) -> LoopStatus {
        LoopStatus::None
    }

    #[zbus(property)]
    fn set_loop_status(&self, _loop_status: LoopStatus) {}

    #[zbus(property)]
    fn rate(&self) -> f64 {
        1.0
    }

    #[zbus(property)]
    fn set_rate(&self, _rate: f64) {}

    #[zbus(property)]
    fn shuffle(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn set_shuffle(&self, _shuffle: bool) {}

    #[zbus(property)]
    fn metadata(&self) -> Metadata {
        self.state.read().metadata().clone()
    }

    #[zbus(property)]
    fn volume(&self) -> f64 {
        self.state.read().volume()
    }

    /// The volume is the app's to set: its rail would not follow one set here.
    #[zbus(property)]
    fn set_volume(&self, _volume: f64) {}

    #[zbus(property(emits_changed_signal = "false"))]
    fn position(&self) -> Time {
        self.state.read().position(Instant::now())
    }

    #[zbus(property)]
    fn minimum_rate(&self) -> f64 {
        1.0
    }

    #[zbus(property)]
    fn maximum_rate(&self) -> f64 {
        1.0
    }

    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        self.state.read().can_go_next()
    }

    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        self.state.read().has_song()
    }

    #[zbus(property)]
    fn can_play(&self) -> bool {
        self.state.read().has_song()
    }

    #[zbus(property)]
    fn can_pause(&self) -> bool {
        self.state.read().has_song()
    }

    #[zbus(property)]
    fn can_seek(&self) -> bool {
        self.state.read().can_seek()
    }

    #[zbus(property(emits_changed_signal = "false"))]
    fn can_control(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use std::sync::RwLock;
    use std::time::Duration;

    use crossbeam_channel::unbounded;
    use phlow_audio::{AudioEvent, NullSink, PlaybackStatus, QueueItem, QueueKey};
    use phlow_library::{Snapshot, TrackId};

    use super::*;

    /// The connection of a bus that was given up can outlive the service, and deliver.
    #[test]
    fn nothing_is_accepted_once_the_service_is_over() {
        let (audio, _events) = phlow_audio::spawn(Box::new(NullSink::new()), true);
        let (commands, heard) = unbounded();
        let state = Arc::new(State(RwLock::new(NowPlaying::new(Duration::ZERO))));
        let player = Player { audio, commands, state: state.clone() };
        let press_all = || {
            player.next();
            player.previous();
            player.pause();
            player.play_pause();
            player.stop();
            player.play();
            player.seek(Time::from_millis(1_000));
            player.set_position(SongId::try_from("/org/phlow/track/1").unwrap(), Time::from_millis(2_000));
            heard.try_iter().count()
        };
        assert_eq!(press_all(), 0, "there is no song yet");
        let snap = Snapshot::from_parts(vec![], vec![], vec![], 0);
        let item = |key| QueueItem { key: QueueKey(key), track: TrackId(1), path: std::path::Path::new("/a.flac").into() };
        let says = [
            AudioEvent::Queue { items: [item(1), item(2)].into(), cursor: Some(0) },
            AudioEvent::Status(PlaybackStatus {
                key: Some(QueueKey(1)),
                track: Some(TrackId(1)),
                playing: true,
                position_ms: 0,
                at: Instant::now(),
                duration_ms: 60_000,
                end_ms: None,
                volume: 1.0,
                muted: false,
                delay: Duration::ZERO,
            }),
        ];
        for event in says {
            state.write().hear(event, &snap, false, Instant::now());
        }
        assert_eq!(press_all(), 8);
        state.write().close();
        assert_eq!(press_all(), 0);
    }
}
