//! The song that a scene shows: it changes when its cover is there, so that the sleeve, the words
//! and the picture change together.

use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{Context, RenderImage, SharedString, Task};
use phlow_library::{CoverKey, LibraryCmd, VariantSize};
use phlow_scenes::{Cover, Song};

use crate::art::{from_render, to_render};
use crate::glass::pad_edges;
use crate::root::player::Song as Named;
use crate::root::{PhlowRoot, wake_at};

/// A new song waits so long for its cover at most.
const LATEST: Duration = Duration::from_millis(400);
/// From here on a small copy of the cover will do, so that it is read by [`LATEST`].
const SMALL: Duration = Duration::from_millis(300);

/// A song as the scene, the sleeve and the words show it.
pub(super) struct Shown {
    pub song: Arc<Song>,
    pub cover: Option<CoverKey>,
    pub tone: [u8; 3],
    pub title: SharedString,
    pub artist: SharedString,
    pub album: SharedString,
    /// Its cover was not read yet: the one in `song` stands in for it.
    stands_in: bool,
    /// The whole cover, where its square leaves something out.
    pub whole: Option<Arc<RenderImage>>,
}

/// A copy of a cover for the scenes.
pub(super) struct Kept {
    key: CoverKey,
    /// It was read from the largest there is.
    large: bool,
    cover: Arc<Cover>,
    /// It was read from the whole cover, which is this for the sleeve.
    pub whole: Option<Arc<RenderImage>>,
}

/// What is known of a cover in its own shape.
enum Whole {
    /// The library was asked for it.
    Asked,
    /// Its square is all there is.
    Square,
    /// It is here, and may be being read.
    Here(Arc<image::RgbaImage>),
    Read,
}

#[derive(Default)]
pub(super) struct Songs {
    /// Those of the song that plays and of the next one.
    pub covers: Vec<Kept>,
    reading: Option<(CoverKey, Task<()>)>,
    /// Of the same songs.
    wholes: Vec<(CoverKey, Whole)>,
    /// Those that the library was asked for last and has not answered, in that order.
    pub sent: Vec<CoverKey>,
    pub shown: Option<Rc<Shown>>,
    pub next: Option<Arc<Song>>,
    next_tone: [u8; 3],
    /// The picture may be made. The first song shows before its cover is read, and the picture
    /// waits for that, so that it is not made twice.
    pub begun: bool,
    /// The song that plays, its cover, and since when it has both.
    came: Option<(u64, Option<CoverKey>, Instant)>,
    timer: Option<Task<()>>,
}

impl Songs {
    fn whole(&self, key: CoverKey) -> Option<&Whole> {
        self.wholes.iter().find(|(of, _)| *of == key).map(|(_, whole)| whole)
    }

    fn sleeve(&self, key: Option<CoverKey>) -> Option<Arc<RenderImage>> {
        self.covers.iter().find(|copy| Some(copy.key) == key)?.whole.clone()
    }

    fn cover(&self, key: CoverKey) -> Option<Arc<Cover>> {
        self.covers.iter().find(|copy| copy.key == key).map(|copy| copy.cover.clone())
    }

    /// What stands in for a cover that is not there. Songs of the same tone share it: to a scene
    /// a new one is another record.
    fn plain(&self, tone: [u8; 3]) -> Arc<Cover> {
        let shown = self.shown.iter().map(|s| (&s.song, s.tone));
        let mut songs = shown.chain(self.next.iter().map(|song| (song, self.next_tone)));
        let old = songs.find(|(song, of)| *of == tone && song.cover.missing).map(|(song, _)| song.cover.clone());
        old.unwrap_or_else(|| Arc::new(Cover::plain(tone)))
    }

    /// The song that is there already, if nothing about it is new.
    fn same(&self, song: Song) -> Arc<Song> {
        let same = |old: &&Arc<Song>| {
            old.key == song.key
                && (&old.record, &old.seed, old.length, old.place) == (&song.record, &song.seed, song.length, song.place)
                && Arc::ptr_eq(&old.cover, &song.cover)
                && match (&old.rows, &song.rows) {
                    (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                    (a, b) => a.is_none() && b.is_none(),
                }
        };
        let old = self.shown.iter().map(|s| &s.song).chain(&self.next).find(same).cloned();
        old.unwrap_or_else(|| Arc::new(song))
    }
}

impl Shown {
    fn of(song: Arc<Song>, named: Named, stands_in: bool, whole: Option<Arc<RenderImage>>) -> Self {
        let Named { cover, tone, title, artist, album, .. } = named;
        Self { song, cover, tone, title, artist, album, stands_in, whole }
    }
}

/// The outermost pixels of a sprite are there twice.
fn edge(w: u32, h: u32) -> u32 {
    u32::from(w > 2 && h > 2)
}

/// For a cover that is on screen and not read yet: its shape, and one colour.
fn stand_in(held: &RenderImage, tone: [u8; 3]) -> Cover {
    let size = held.size(0);
    let [w, h] = [size.width, size.height].map(|side| side.0.max(1) as u32);
    let edge = 2 * edge(w, h);
    Cover { ratio: (w - edge) as f32 / (h - edge) as f32, missing: false, ..Cover::plain(tone) }
}

impl PhlowRoot {
    /// The song to show, and the one after it as soon as its cover is read.
    pub(super) fn scene_songs(&mut self, now: Instant, cx: &mut Context<Self>) -> Option<(Rc<Shown>, Option<Arc<Song>>)> {
        let picture = self.scene_now()?.picture;
        let key = self.player.key()?.0;
        let song = self.player.song()?.clone();
        let (items, cursor) = self.player.queue();
        // The queue says that it went on before the player does.
        let here = cursor.filter(|at| items.get(*at).is_some_and(|item| item.key.0 == key));
        let here = here.or_else(|| items.iter().position(|item| item.key.0 == key));
        let next = here.and_then(|at| items.get(at + 1)).map(|item| (item.key.0, self.queued_song(item)));

        let came = match self.scene.songs.came {
            Some((of, cover, came)) if (of, cover) == (key, song.cover) => came,
            _ => {
                self.scene.songs.came = Some((key, song.cover, now));
                now
            }
        };
        let waited = now.saturating_duration_since(came);
        let known = |cover: Option<CoverKey>| cover.filter(|key| !self.covers.is_missing(*key));
        let (cover, after) = (known(song.cover), next.as_ref().and_then(|(_, song)| known(song.cover)));

        let songs = &mut self.scene.songs;
        let gone: Vec<_> = songs.covers.extract_if(.., |copy| ![cover, after].contains(&Some(copy.key))).collect();
        songs.reading.take_if(|(key, _)| ![cover, after].contains(&Some(*key)));
        for whole in gone.into_iter().filter_map(|copy| copy.whole) {
            self.drop_whole(whole);
        }
        self.ask_whole([cover, after]);
        self.read_cover(cover, waited >= SMALL, picture, song.tone, cx);
        if self.scene.songs.reading.is_none() {
            let tone = next.as_ref().map_or(song.tone, |(_, song)| song.tone);
            self.read_cover(after, false, picture, tone, cx);
        }

        let songs = &self.scene.songs;
        let read = cover.and_then(|key| songs.cover(key));
        let waits = cover.is_some() && read.is_none();
        if waits && waited < LATEST {
            let at = came + if waited < SMALL { SMALL } else { LATEST };
            self.scene.songs.timer = Some(wake_at(at, cx));
            // The old song stays. The first one shows at once, by whatever there is of its cover.
            let held = song.cover.and_then(|key| self.covers.source(key));
            let old = self.scene.songs.shown.clone();
            let shown = match old {
                Some(old) if self.scene.songs.begun || !old.song.cover.missing || held.is_none() => old,
                _ => {
                    let cover = held.map_or_else(|| Cover::plain(song.tone), |held| stand_in(&held, song.tone));
                    let first = Arc::new(self.scene_song(key, &song, Arc::new(cover)));
                    Rc::new(Shown::of(first, song, true, None))
                }
            };
            self.scene.songs.shown = Some(shown.clone());
            return Some((shown, self.scene.songs.next.clone()));
        }
        let stands_in = waits;
        let read = read.unwrap_or_else(|| {
            // What stood in for it before goes on doing so.
            let before = songs.shown.as_ref().filter(|s| s.stands_in && s.song.key == key && s.cover == song.cover);
            let held = || song.cover.and_then(|key| self.covers.source(key));
            match before {
                Some(before) => before.song.cover.clone(),
                None => held().map_or_else(|| songs.plain(song.tone), |held| Arc::new(stand_in(&held, song.tone))),
            }
        });
        let playing = songs.same(self.scene_song(key, &song, read));
        let next_tone = next.as_ref().map_or(song.tone, |(_, song)| song.tone);
        let next = next.and_then(|(key, song)| {
            let read = match after {
                Some(cover) => songs.cover(cover)?,
                None => songs.plain(song.tone),
            };
            Some(songs.same(self.scene_song(key, &song, read)))
        });
        let words = |s: &Shown| (s.title.clone(), s.artist.clone(), s.album.clone());
        let shown = match &songs.shown {
            Some(old) if old.stands_in == stands_in && Arc::ptr_eq(&old.song, &playing) && words(old) == (song.title.clone(), song.artist.clone(), song.album.clone()) => {
                old.clone()
            }
            _ => {
                let whole = songs.sleeve(cover);
                Rc::new(Shown::of(playing, song, stands_in, whole))
            }
        };
        let songs = &mut self.scene.songs;
        (songs.shown, songs.timer, songs.begun) = (Some(shown.clone()), None, true);
        (songs.next, songs.next_tone) = (next.clone(), next_tone);
        Some((shown, next))
    }

    /// What a scene has to know of a song. Its length is the library's as long as that has one, so
    /// that the song is the same before it plays and after.
    fn scene_song(&self, key: u64, song: &Named, cover: Arc<Cover>) -> Song {
        let record = format!("{}\n{}", song.artist, song.album);
        let album = song.album_id.and_then(|id| self.snap.album_by_id(id)).map(|a| &self.snap.albums[a as usize].tracks);
        let nth = album.and_then(|songs| songs.iter().position(|t| self.snap.tracks[*t as usize].id == song.track));
        let playing = self.player.key().is_some_and(|playing| playing.0 == key);
        let length = match song.duration_ms {
            0 if playing => self.player.duration(),
            ms => ms,
        };
        Song {
            key,
            seed: format!("{record}\n{}", song.title).into(),
            record: record.into(),
            cover,
            rows: self.song_rows(song.track),
            length: length as f64 / 1000.0,
            place: (nth.unwrap_or(0), album.map_or(1, Vec::len).max(1)),
        }
    }

    /// Has a cover read that is wanted, unless it is read or being read. `small`: any size will do.
    /// A scene that draws the cover itself has it read once more when there is a larger one.
    fn read_cover(&mut self, wanted: Option<CoverKey>, small: bool, picture: bool, tone: [u8; 3], cx: &mut Context<Self>) {
        let songs = &self.scene.songs;
        let Some(key) = wanted else { return };
        let large = self.covers.has(key, VariantSize::S512);
        let read = songs.covers.iter().find(|copy| copy.key == key);
        if songs.reading.as_ref().is_some_and(|(k, _)| *k == key) {
            return;
        }
        match songs.whole(key) {
            Some(Whole::Here(_)) => return self.read_whole(key, picture, tone, cx),
            // It comes soon, and is read in place of the square.
            Some(Whole::Asked) if !small => return,
            Some(Whole::Read) => return,
            _ => {}
        }
        let done = read.is_some_and(|copy| copy.large || !picture || !large);
        if done || !small && !large {
            return;
        }
        let Some(source) = self.covers.source(key) else { return };
        let work = cx.background_executor().spawn(async move {
            let image = from_render(&source)?;
            let (w, h) = image.dimensions();
            let edge = edge(w, h);
            let image = image::imageops::crop_imm(&image, edge, edge, w - 2 * edge, h - 2 * edge).to_image();
            Cover::read(image.as_raw(), [image.width(), image.height()], picture)
        });
        self.keep_read(key, large, async move { (work.await.unwrap_or_else(|| Cover::plain(tone)), None) }, false, cx);
    }

    /// The same from the whole cover, and its picture for the sleeve.
    fn read_whole(&mut self, key: CoverKey, picture: bool, tone: [u8; 3], cx: &mut Context<Self>) {
        let Some(Whole::Here(image)) = self.scene.songs.whole(key) else { return };
        let image = image.clone();
        let work = cx.background_executor().spawn(async move {
            let read = Cover::read(image.as_raw(), [image.width(), image.height()], picture);
            let whole = read.is_some().then(|| to_render(pad_edges(&image)));
            (read.unwrap_or_else(|| Cover::plain(tone)), whole)
        });
        self.keep_read(key, true, work, true, cx);
    }

    /// Keeps what was read of a cover, unless another is wanted by then.
    fn keep_read(
        &mut self,
        key: CoverKey,
        large: bool,
        work: impl Future<Output = (Cover, Option<Arc<RenderImage>>)> + 'static,
        from_whole: bool,
        cx: &mut Context<Self>,
    ) {
        let task = cx.spawn(async move |this, cx| {
            let (read, whole) = work.await;
            let _ = this.update(cx, |this, cx| {
                let songs = &mut this.scene.songs;
                if let Some((_, done)) = songs.reading.take_if(|(k, _)| *k == key) {
                    // This is that task.
                    done.detach();
                    songs.covers.retain(|copy| copy.key != key);
                    if let Some((_, state)) = songs.wholes.iter_mut().find(|(k, _)| from_whole && *k == key) {
                        *state = Whole::Read;
                    }
                    let bytes = whole.as_ref().and_then(|whole| whole.as_bytes(0)).map_or(0, <[u8]>::len);
                    songs.covers.push(Kept { key, large, cover: Arc::new(read), whole });
                    this.first_paints += bytes;
                    cx.notify();
                }
            });
        });
        self.scene.songs.reading = Some((key, task));
    }

    /// Asks the library for the covers of the two songs in their own shape, each once.
    fn ask_whole(&mut self, wanted: [Option<CoverKey>; 2]) {
        let songs = &mut self.scene.songs;
        songs.wholes.retain(|(key, _)| wanted.contains(&Some(*key)));
        for key in wanted.into_iter().flatten() {
            if songs.whole(key).is_none() {
                songs.wholes.push((key, Whole::Asked));
            }
        }
        // That of the song that plays goes before.
        let waits = |key: &CoverKey| matches!(songs.whole(*key), Some(Whole::Asked));
        let mut asks: Vec<CoverKey> = wanted.into_iter().flatten().filter(waits).collect();
        asks.dedup();
        if asks != songs.sent {
            songs.sent = asks.clone();
            self.library.send(LibraryCmd::LoadWhole(asks));
        }
    }

    /// What the library says of a whole cover: `None` if its square is all there is.
    pub(in crate::root) fn whole_arrived(&mut self, key: CoverKey, image: Option<Arc<image::RgbaImage>>, cx: &mut Context<Self>) {
        let asked = self.scene.songs.wholes.iter_mut().find(|(of, whole)| *of == key && matches!(whole, Whole::Asked));
        if let Some((_, whole)) = asked {
            *whole = image.map_or(Whole::Square, Whole::Here);
            self.scene.songs.sent.retain(|of| *of != key);
            cx.notify();
        }
    }

    /// Whether a scene shows this cover in its own shape, or is about to as far as is known.
    pub(in crate::root) fn scene_has_whole(&self, key: CoverKey) -> bool {
        matches!(self.scene.songs.whole(key), Some(Whole::Asked | Whole::Here(_) | Whole::Read))
    }

    /// The picture of a whole cover goes with the last that holds it.
    pub(super) fn drop_whole(&mut self, image: Arc<RenderImage>) {
        let kept = self.scene.songs.covers.iter().filter_map(|copy| copy.whole.as_ref());
        let shown = self.scene.sleeves.iter().filter_map(|sleeve| sleeve.whole.as_ref());
        if !kept.chain(shown).chain(&self.graveyard).any(|other| Arc::ptr_eq(other, &image)) {
            self.graveyard.push(image);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn songs_without_a_cover_share_one_of_the_same_tone() {
        let of = |tone, missing| {
            let cover = Arc::new(Cover { missing, ..Cover::plain(tone) });
            let text: Arc<str> = "x".into();
            Arc::new(Song { key: 1, seed: text.clone(), record: text, cover, rows: None, length: 1.0, place: (0, 1) })
        };
        let (red, blue) = ([180, 40, 40], [40, 60, 180]);
        let mut songs = Songs { next: Some(of(red, true)), next_tone: red, ..Songs::default() };
        assert!(Arc::ptr_eq(&songs.plain(red), &songs.next.as_ref().unwrap().cover));
        assert_eq!(songs.plain(blue).grid, Cover::plain(blue).grid);
        // One that is there has the same tone, and is no stand-in for another.
        songs.next = Some(of(red, false));
        assert!(songs.plain(red).missing);
    }
}
