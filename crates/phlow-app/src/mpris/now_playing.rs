//! What players on the bus are told about the song, worked out from the
//! engine's events. Plain data: the caller brings the clock and the library.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use mpris_server::{Metadata, PlaybackStatus as Playback, Time, TrackId as SongId};
use phlow_audio::{AudioCmd, AudioEvent, PlaybackStatus, QueueItem, QueueKey};
use phlow_library::{CoverKey, Snapshot, TrackId};
use phlow_ui::player::extrapolate;
use zbus::Variant;

use super::covers::ExportedCover;

/// How long a new song waits for its cover and its length before it is told without them.
pub const DETAILS_LIMIT: Duration = Duration::from_millis(300);

/// The state behind the player interface.
#[derive(Default)]
pub(super) struct NowPlaying {
    /// [`DETAILS_LIMIT`], or what a test says.
    details_limit: Duration,
    status: Option<PlaybackStatus>,
    metadata: Metadata,
    missing: Missing,
    queue: Arc<[QueueItem]>,
    /// What the library last said about the queued songs.
    known: HashMap<TrackId, Song>,
    can_go_next: bool,
    seeked: Option<u64>,
    told: Told,
}

/// The details a new song still waits for.
#[derive(Default)]
struct Missing {
    cover: Option<CoverKey>,
    length: bool,
    /// When the song is told all the same; `None` once it was.
    until: Option<Instant>,
}

/// What the bus was last told, or takes for granted.
struct Told {
    playback: Playback,
    metadata: Metadata,
    has_song: bool,
    can_go_next: bool,
    can_seek: bool,
    volume: f64,
}

impl Default for Told {
    fn default() -> Self {
        Told {
            playback: Playback::Stopped,
            metadata: Metadata::new(),
            has_song: false,
            can_go_next: false,
            can_seek: false,
            volume: 1.0,
        }
    }
}

/// What the bus has yet to be told.
#[derive(Default)]
pub(super) struct News {
    /// Changed properties of the player interface.
    pub changed: HashMap<&'static str, Variant<'static>>,
    /// The position the song jumped to.
    pub seeked: Option<Time>,
}

/// What the library says about a song.
#[derive(Clone)]
struct Song {
    title: Arc<str>,
    artist: Arc<str>,
    album: Arc<str>,
    album_artist: Arc<str>,
    track_no: Option<u32>,
    disc_no: Option<u32>,
    length_ms: u64,
    cover: Option<CoverKey>,
}

impl Song {
    fn of(snap: &Snapshot, track: TrackId) -> Option<Self> {
        let song = &snap.tracks[snap.track_by_id(track)? as usize];
        let album = &snap.albums[song.album as usize];
        Some(Self {
            title: song.title.clone(),
            artist: song.artist.clone(),
            album: album.title.clone(),
            album_artist: album.artist.clone(),
            track_no: song.track_no,
            disc_no: song.disc_no,
            length_ms: song.duration_ms,
            cover: album.cover,
        })
    }

    fn metadata(&self, id: SongId) -> Metadata {
        let number = |n: Option<u32>| n.and_then(|n| i32::try_from(n).ok());
        let mut meta = Metadata::new();
        meta.set_trackid(Some(id));
        meta.set_title(Some(text(&self.title)));
        meta.set_artist(Some([text(&self.artist)]));
        meta.set_album(Some(text(&self.album)));
        meta.set_album_artist(Some([text(&self.album_artist)]));
        meta.set_track_number(number(self.track_no));
        meta.set_disc_number(number(self.disc_no));
        meta.set_length((self.length_ms > 0).then(|| time(self.length_ms)));
        meta
    }
}

/// A song the library never had, called like its file.
fn unknown(id: SongId, path: Option<&Path>) -> Metadata {
    let name = path.and_then(Path::file_stem).map(|name| text(&name.to_string_lossy()));
    let mut meta = Metadata::new();
    meta.set_trackid(Some(id));
    meta.set_title(Some(name.unwrap_or_else(|| "Unknown song".into())));
    meta.set_artist(Some(["Unknown artist"]));
    meta
}

/// D-Bus strings cannot hold a NUL; any other character is fine.
fn text(s: &str) -> String {
    s.replace('\0', "")
}

fn time(ms: u64) -> Time {
    Time::from_millis(ms.min(i64::MAX as u64 / 1000) as i64)
}

fn song_id(key: QueueKey) -> SongId {
    SongId::try_from(format!("/org/phlow/track/{}", key.0)).expect("a number is a valid path element")
}

/// The occurrence that a status is about.
fn song_in(status: Option<&PlaybackStatus>) -> Option<(QueueKey, TrackId)> {
    status.and_then(|s| s.key.zip(s.track))
}

impl NowPlaying {
    pub fn new(details_limit: Duration) -> Self {
        Self { details_limit, ..Self::default() }
    }

    /// Forgets the song, without which no command is accepted.
    pub fn close(&mut self) {
        *self = Self::default();
    }

    // ----- what the engine says -------------------------------------------------------------

    /// Takes an engine event in. Returns the cover to export, if `covers` can be.
    pub fn hear(&mut self, event: AudioEvent, snap: &Snapshot, covers: bool, now: Instant) -> Option<CoverKey> {
        match event {
            AudioEvent::Status(status) => return self.hear_status(status, snap, covers, now),
            AudioEvent::Queue { items, cursor, .. } => {
                self.can_go_next = cursor.is_some_and(|c| c + 1 < items.len());
                if !Arc::ptr_eq(&items, &self.queue) {
                    let mut before = std::mem::take(&mut self.known);
                    let song = |track| Some((track, Song::of(snap, track).or_else(|| before.remove(&track))?));
                    self.known = items.iter().map(|i| i.track).filter_map(song).collect();
                    self.queue = items;
                }
            }
            // The song that is already current starts again, or after it was cued.
            AudioEvent::TrackStarted { key, .. } => {
                if let Some(s) = self.status.as_ref().filter(|s| s.key == Some(key)) {
                    self.seeked = Some(s.position_ms);
                }
            }
            AudioEvent::Seeked { key, position_ms, .. } => {
                if let Some(s) = self.status.as_mut().filter(|s| s.key == Some(key)) {
                    s.position_ms = position_ms;
                    s.at = now;
                    self.seeked = Some(position_ms);
                }
            }
            _ => {}
        }
        None
    }

    fn hear_status(
        &mut self,
        mut status: PlaybackStatus,
        snap: &Snapshot,
        covers: bool,
        now: Instant,
    ) -> Option<CoverKey> {
        let song = song_in(Some(&status));
        let mut wanted = None;
        if song != song_in(self.status.as_ref()) {
            self.seeked = None;
            self.missing = Missing::default();
            self.metadata = Metadata::new();
            if let Some((key, track)) = song {
                match Song::of(snap, track).or_else(|| self.known.get(&track).cloned()) {
                    Some(song) => {
                        self.metadata = song.metadata(song_id(key));
                        wanted = song.cover.filter(|_| covers);
                    }
                    None => {
                        let item = self.queue.iter().find(|i| i.key == key);
                        self.metadata = unknown(song_id(key), item.map(|i| &*i.path));
                    }
                }
                self.missing = Missing { cover: wanted, length: true, until: Some(now + self.details_limit) };
            }
        }
        if song.is_some() {
            // The engine's length wins; until it knows one, the library's does.
            if status.duration_ms > 0 {
                self.metadata.set_length(Some(time(status.duration_ms)));
                self.missing.length = false;
            } else if let Some(length) = self.metadata.length() {
                status.duration_ms = length.as_millis() as u64;
            }
        }
        self.status = Some(status);
        wanted
    }

    /// Takes the answer to a wanted cover in.
    pub fn cover_exported(&mut self, cover: ExportedCover) {
        if self.missing.cover == Some(cover.key) {
            self.missing.cover = None;
            if cover.url.is_some() {
                self.metadata.set_art_url(cover.url);
            }
        }
    }

    /// No wanted cover will be answered any more.
    pub fn no_more_covers(&mut self) {
        self.missing.cover = None;
    }

    // ----- what the bus is told -------------------------------------------------------------

    /// When a song has waited long enough for its details.
    pub fn overdue_at(&self) -> Option<Instant> {
        self.missing.until
    }

    /// What has changed since the last call.
    pub fn news(&mut self, now: Instant) -> News {
        fn changed<T: PartialEq + Clone + Into<Variant<'static>>>(
            news: &mut News,
            name: &'static str,
            told: &mut T,
            value: T,
        ) {
            if *told != value {
                *told = value.clone();
                news.changed.insert(name, value.into());
            }
        }
        let complete = self.missing.cover.is_none() && !self.missing.length;
        if complete || self.missing.until.is_some_and(|until| now >= until) {
            self.missing.until = None;
        }
        let mut news = News { seeked: self.seeked.take().map(time), ..News::default() };
        let (playback, has_song, can_go_next, can_seek, volume) =
            (self.playback(), self.has_song(), self.can_go_next(), self.can_seek(), self.volume());
        let told = &mut self.told;
        changed(&mut news, "PlaybackStatus", &mut told.playback, playback);
        if self.missing.until.is_none() {
            changed(&mut news, "Metadata", &mut told.metadata, self.metadata.clone());
        }
        changed(&mut news, "CanGoNext", &mut told.can_go_next, can_go_next);
        changed(&mut news, "CanSeek", &mut told.can_seek, can_seek);
        changed(&mut news, "Volume", &mut told.volume, volume);
        if told.has_song != has_song {
            told.has_song = has_song;
            news.changed.extend(["CanPlay", "CanPause", "CanGoPrevious"].map(|name| (name, has_song.into())));
        }
        news
    }

    // ----- what the bus asks ----------------------------------------------------------------

    pub fn playback(&self) -> Playback {
        match &self.status {
            Some(s) if self.has_song() => if s.playing { Playback::Playing } else { Playback::Paused },
            _ => Playback::Stopped,
        }
    }

    pub fn metadata(&self) -> &Metadata {
        &self.metadata
    }

    /// Whether there is a song to play, pause or go back in.
    pub fn has_song(&self) -> bool {
        self.song().is_some()
    }

    pub fn can_go_next(&self) -> bool {
        self.has_song() && self.can_go_next
    }

    pub fn can_seek(&self) -> bool {
        self.has_song() && self.length_ms() > 0
    }

    pub fn volume(&self) -> f64 {
        self.status.as_ref().map_or(1.0, |s| if s.muted { 0.0 } else { f64::from(s.volume) })
    }

    pub fn position(&self, now: Instant) -> Time {
        time(self.position_ms(now))
    }

    // ----- what the bus may do --------------------------------------------------------------

    /// `cmd`, if there is a song for it.
    pub fn with_song(&self, cmd: AudioCmd) -> Option<AudioCmd> {
        self.has_song().then_some(cmd)
    }

    /// Past the last song the engine would stop and rewind it, so nothing is asked of it then.
    pub fn next(&self) -> Option<AudioCmd> {
        self.can_go_next().then_some(AudioCmd::Next)
    }

    /// Moves by `offset`: not before the start, and past the end it is Next.
    pub fn seek_by(&self, offset: Time, now: Instant) -> Option<AudioCmd> {
        let (key, _) = self.song().filter(|_| self.can_seek())?;
        let ms = self.position_ms(now).saturating_add_signed(offset.as_millis());
        if ms > self.length_ms() { self.next() } else { Some(AudioCmd::SeekTo { key, ms, final_seek: true }) }
    }

    /// Moves to `position` in the song `id`, if it is the current one and that long.
    pub fn seek_to(&self, id: &SongId, position: Time) -> Option<AudioCmd> {
        let (key, _) = self.song().filter(|(key, _)| self.can_seek() && song_id(*key) == *id)?;
        let ms = u64::try_from(position.as_micros()).ok()? / 1000;
        (ms <= self.length_ms()).then_some(AudioCmd::SeekTo { key, ms, final_seek: true })
    }

    fn song(&self) -> Option<(QueueKey, TrackId)> {
        song_in(self.status.as_ref())
    }

    fn length_ms(&self) -> u64 {
        self.status.as_ref().map_or(0, |s| s.duration_ms)
    }

    fn position_ms(&self, now: Instant) -> u64 {
        self.status.as_ref().filter(|_| self.has_song()).map_or(0, |s| extrapolate(s, now))
    }
}
