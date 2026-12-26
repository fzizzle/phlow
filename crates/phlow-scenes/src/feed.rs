//! What the app tells a scene. Lengths are logical pixels from the top left.

use std::sync::{
    Arc, Mutex, MutexGuard, PoisonError,
    atomic::{AtomicU64, Ordering::SeqCst},
};
use std::time::{Duration, Instant};

use phlow_audio::SongRows;

use crate::{Clock, Cover};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

pub struct Song {
    /// This place in the queue.
    pub key: u64,
    /// Artist and album: the seed of what belongs to the record.
    pub record: Arc<str>,
    /// The same and the title: the seed of the song.
    pub seed: Arc<str>,
    pub cover: Arc<Cover>,
    /// `None`: not measured yet, or it cannot be.
    pub rows: Option<Arc<SongRows>>,
    pub length: f64,
    /// The nth of so many on its record, from 0.
    pub place: (usize, usize),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    pub size: [f32; 2],
    pub scale: f32,
    pub sleeve: Rect,
    /// The ink of the lines that show or are coming; empty while there are none.
    pub words: Rect,
    /// The top of the playbar.
    pub bar: f32,
    /// The bar is up or coming; the scene eases by itself.
    pub awake: bool,
    pub still: bool,
    pub flat: bool,
    pub covered: bool,
    /// How much of the sleeve is in its place: 1, and less while it comes or goes. Then what is
    /// behind it is seen.
    pub there: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Touch {
    pub at: [f32; 2],
    pub when: Instant,
}

#[derive(Clone)]
pub struct Inputs {
    pub song: Arc<Song>,
    pub next: Option<Arc<Song>>,
    pub clock: Clock,
    pub layout: Layout,
    /// The last move on the scene.
    pub hand: Option<Touch>,
    /// The last press on the scene.
    pub press: Option<Touch>,
    /// From the host's pace.
    pub every: Duration,
    pub quality: f32,
}

/// Songs are compared by their `Arc`, the rest by value.
impl PartialEq for Inputs {
    fn eq(&self, other: &Self) -> bool {
        let Self {
            song,
            next,
            clock,
            layout,
            hand,
            press,
            every,
            quality,
        } = self;
        let same_next = match (next, &other.next) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        };
        Arc::ptr_eq(song, &other.song)
            && same_next
            && *clock == other.clock
            && *layout == other.layout
            && *hand == other.hand
            && *press == other.press
            && *every == other.every
            && *quality == other.quality
    }
}

/// The app's latest word to a scene, and whether anything moves.
pub struct Feed {
    inputs: Mutex<Arc<Inputs>>,
    /// Counts the news.
    stirs: AtomicU64,
    /// The count at which nothing moved any more.
    rested: AtomicU64,
    wake: Arc<dyn Fn() + Send + Sync>,
    held: Mutex<Option<Instant>>,
}

impl Feed {
    /// Busy. `wake` is called when a resting feed is stirred, from any thread: it may only send a
    /// message.
    pub fn new(inputs: Inputs, wake: Arc<dyn Fn() + Send + Sync>) -> Arc<Self> {
        Arc::new(Self {
            inputs: Mutex::new(Arc::new(inputs)),
            stirs: AtomicU64::new(1),
            rested: AtomicU64::new(0),
            wake,
            held: Mutex::new(None),
        })
    }

    /// Stores and stirs only if they differ, and says whether they did. It is the host's own, so
    /// it does not call `wake`.
    pub fn set(&self, inputs: Inputs) -> bool {
        {
            let mut kept = lock(&self.inputs);
            if **kept == inputs {
                return false;
            }
            *kept = Arc::new(inputs);
        }
        self.stirs.fetch_add(1, SeqCst);
        true
    }

    pub fn get(&self) -> Arc<Inputs> {
        lock(&self.inputs).clone()
    }

    /// There is news that is not in the inputs.
    pub fn stir(&self) {
        let before = self.stirs.fetch_add(1, SeqCst);
        if before == self.rested.load(SeqCst) {
            (self.wake)();
        }
    }

    pub fn busy(&self) -> bool {
        self.stirs.load(SeqCst) != self.rested.load(SeqCst)
    }

    /// Nothing moves after this tick. News that came since then keeps it busy.
    pub fn rest(&self, tick: &Tick) {
        self.rested.store(tick.stirs, SeqCst);
    }

    pub fn now(&self) -> Instant {
        lock(&self.held).unwrap_or_else(Instant::now)
    }

    /// For tests: the time stands here from now on.
    pub fn hold(&self, now: Instant) {
        *lock(&self.held) = Some(now);
    }

    /// The time is a test's: a scene then does a worker's work on the spot.
    pub fn held(&self) -> bool {
        lock(&self.held).is_some()
    }
}

/// A panic elsewhere leaves nothing half done in what these locks guard.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One picture. `at` is the heard second, `dt` is since the last picture.
pub struct Tick {
    pub inputs: Arc<Inputs>,
    pub stirs: u64,
    /// There was news since the last picture, in the inputs or by a stir.
    pub changed: bool,
    pub now: Instant,
    pub dt: f32,
    pub at: f64,
}

/// The last tick, from which the next one follows.
pub struct Beat {
    last: Option<Last>,
}

struct Last {
    now: Instant,
    stirs: u64,
    key: u64,
    at: f64,
}

/// A step back in the same song up to so many seconds is a correction, as when the delay of the
/// output (at most 1 s) becomes known. A seek back can be as short: 1 s by a key, and less in a
/// drag. Then the picture waits until the song is there again, which nobody will notice.
const CORRECTION: f64 = 1.1;

impl Beat {
    /// Stirs the feed: a new picture has everything to do.
    pub fn new(feed: &Feed) -> Self {
        feed.stir();
        Self { last: None }
    }

    /// `None`: there is nothing to draw now, and the scene answers `Ok(false)`.
    pub fn next(&mut self, feed: &Feed, fresh: bool) -> Option<Tick> {
        // The count goes first: a change after it is then never taken for one that was seen.
        let stirs = feed.stirs.load(SeqCst);
        let busy = stirs != feed.rested.load(SeqCst);
        let inputs = feed.get();
        let now = feed.now();
        let gap = self
            .last
            .as_ref()
            .map(|last| now.saturating_duration_since(last.now));
        let early = gap.is_some_and(|gap| gap < inputs.every.mul_f32(0.75));
        if !fresh && (inputs.layout.covered || !busy || early) {
            return None;
        }
        let dt = match gap {
            Some(gap) if gap <= Duration::from_millis(250) => gap.as_secs_f32().min(0.1),
            _ => 1.0 / 60.0,
        };
        let song = &inputs.song;
        let mut at = inputs.clock.heard(now).max(0.0);
        // A song of unknown length has none to be held to.
        if song.length > 0.0 {
            at = at.min(song.length);
        }
        if let Some(last) = &self.last
            && last.key == song.key
            && (0.0..=CORRECTION).contains(&(last.at - at))
        {
            at = last.at;
        }
        let changed = self.last.as_ref().is_none_or(|last| last.stirs != stirs);
        self.last = Some(Last {
            now,
            stirs,
            key: song.key,
            at,
        });
        Some(Tick {
            inputs,
            stirs,
            changed,
            now,
            dt,
            at,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    fn song(key: u64) -> Arc<Song> {
        let cover = Arc::new(Cover {
            ratio: 1.0,
            grid: Vec::new(),
            picture: None,
            missing: true,
        });
        Arc::new(Song {
            key,
            record: "record".into(),
            seed: "seed".into(),
            cover,
            rows: None,
            length: 60.0,
            place: (0, 1),
        })
    }

    fn inputs(position: f64, at: Instant) -> Inputs {
        Inputs {
            song: song(1),
            next: None,
            clock: Clock {
                position,
                at,
                playing: true,
            },
            layout: Layout {
                size: [960.0, 600.0],
                scale: 1.0,
                sleeve: Rect::default(),
                words: Rect::default(),
                bar: 520.0,
                awake: false,
                still: false,
                flat: false,
                covered: false,
                there: 1.0,
            },
            hand: None,
            press: None,
            every: Duration::ZERO,
            quality: 1.0,
        }
    }

    /// A feed and how often it woke its host.
    fn feed(inputs: Inputs) -> (Arc<Feed>, Arc<AtomicUsize>) {
        let woken = Arc::new(AtomicUsize::new(0));
        let count = woken.clone();
        let wake = move || {
            count.fetch_add(1, SeqCst);
        };
        (Feed::new(inputs, Arc::new(wake)), woken)
    }

    fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    #[test]
    fn time_waits_and_does_not_step_back() {
        let start = Instant::now();
        let first = inputs(5.0, start);
        let (feed, _) = feed(first.clone());
        let mut beat = Beat::new(&feed);
        let mut at = |after: u64| {
            feed.hold(start + ms(after));
            beat.next(&feed, false).unwrap().at
        };
        let clock = |position: f64, after: u64, playing: bool| Inputs {
            clock: Clock {
                position,
                at: start + ms(after),
                playing,
            },
            ..first.clone()
        };
        let close = |a: f64, b: f64| assert!((a - b).abs() < 1e-6, "{a} is not {b}");
        close(at(0), 5.0);
        feed.set(clock(4.94, 0, true));
        close(at(20), 5.0);
        close(at(60), 5.0);
        close(at(70), 5.01);
        feed.set(clock(2.0, 100, true));
        close(at(100), 2.0);
        // A delay of 600 ms becomes known, then the song is paused in the wait and goes on.
        feed.set(clock(5.0, 200, true));
        close(at(200), 5.0);
        feed.set(clock(4.4, 200, true));
        close(at(500), 5.0);
        feed.set(clock(4.7, 500, false));
        close(at(900), 5.0);
        feed.set(clock(4.7, 900, true));
        close(at(1100), 5.0);
        close(at(1250), 5.05);
        feed.set(Inputs {
            song: song(2),
            ..clock(4.9, 1300, true)
        });
        close(at(1300), 4.9);
        feed.set(clock(59.9, 1400, true));
        close(at(1700), 60.0);
    }

    #[test]
    fn the_same_inputs_are_not_news() {
        let first = inputs(0.0, Instant::now());
        let (feed, _) = feed(first.clone());
        let kept = feed.get();
        let stirs = feed.stirs.load(SeqCst);
        assert!(!feed.set(first.clone()));
        assert!(Arc::ptr_eq(&kept, &feed.get()));
        assert_eq!(feed.stirs.load(SeqCst), stirs);
        // An equal song that is not the same one is another.
        assert!(feed.set(Inputs {
            song: song(1),
            ..first.clone()
        }));
        assert!(feed.set(Inputs {
            next: Some(song(2)),
            ..first
        }));
        assert_eq!(feed.stirs.load(SeqCst), stirs + 2);
    }

    #[test]
    fn a_change_in_between_keeps_it_awake() {
        let start = Instant::now();
        let first = inputs(0.0, start);
        let (feed, woken) = feed(first.clone());
        let mut beat = Beat::new(&feed);
        assert!(feed.busy());

        let tick = beat.next(&feed, false).unwrap();
        let press = Some(Touch {
            at: [10.0, 10.0],
            when: start,
        });
        assert!(feed.set(Inputs {
            press,
            ..first.clone()
        }));
        feed.rest(&tick);
        assert!(feed.busy());

        let tick = beat.next(&feed, false).unwrap();
        assert!(tick.changed);
        std::thread::scope(|scope| {
            scope.spawn(|| feed.stir());
        });
        feed.rest(&tick);
        assert!(feed.busy());
        assert_eq!(woken.load(SeqCst), 0);

        let tick = beat.next(&feed, false).unwrap();
        feed.rest(&tick);
        assert!(!feed.busy());
        feed.stir();
        feed.stir();
        assert!(feed.busy());
        assert_eq!(woken.load(SeqCst), 1);

        let tick = beat.next(&feed, false).unwrap();
        feed.rest(&tick);
        assert!(feed.set(first));
        assert!(feed.busy());
        assert_eq!(woken.load(SeqCst), 1);
    }

    #[test]
    fn extra_frames_bring_no_picture() {
        let start = Instant::now();
        let first = Inputs {
            every: Duration::from_micros(12_500),
            ..inputs(0.0, start)
        };
        let (feed, _) = feed(first.clone());
        feed.hold(start);
        let mut beat = Beat::new(&feed);
        let tick = beat.next(&feed, false).unwrap();
        assert!(tick.changed);
        assert_eq!(tick.dt, 1.0 / 60.0);
        feed.hold(start + ms(3));
        assert!(beat.next(&feed, false).is_none());
        feed.hold(start + ms(12));
        let tick = beat.next(&feed, false).unwrap();
        assert!(!tick.changed);
        assert!((tick.dt - 0.012).abs() < 1e-6);
        feed.hold(start + ms(212));
        let tick = beat.next(&feed, false).unwrap();
        assert_eq!(tick.dt, 0.1);

        feed.rest(&tick);
        feed.hold(start + ms(1000));
        assert!(beat.next(&feed, false).is_none());
        let covered = Layout {
            covered: true,
            ..first.layout
        };
        feed.set(Inputs {
            layout: covered,
            ..first
        });
        assert!(beat.next(&feed, false).is_none());
        let tick = beat.next(&feed, true).unwrap();
        assert_eq!(tick.dt, 1.0 / 60.0);
    }
}
