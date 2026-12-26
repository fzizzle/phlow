//! What a scene works out from a whole song before it can show it, on a thread of its own.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::thread;

use crate::{Feed, Song};

/// Songs that are kept: the playing one and the next.
const KEPT: usize = 2;

/// The last argument: what is kept now, so that a scene can use parts of it again.
type Work<K, T> = fn(&Arc<Song>, &K, &[Arc<T>]) -> T;

/// At most two songs prepared, one worker, and the newest request that waits for it.
pub(crate) struct Prepares<K, T> {
    work: Work<K, T>,
    state: Arc<Mutex<State<K, T>>>,
}

struct State<K, T> {
    /// The oldest first.
    done: Vec<Done<K, T>>,
    /// The worker is busy with this one.
    doing: Option<Request<K>>,
    waiting: Option<Request<K>>,
}

struct Done<K, T> {
    request: Request<K>,
    /// `None`: the work panicked. It is not tried again.
    made: Option<Arc<T>>,
}

#[derive(Clone)]
struct Request<K> {
    song: Arc<Song>,
    key: K,
}

impl<K: PartialEq> Request<K> {
    fn is(&self, song: &Arc<Song>, key: &K) -> bool {
        Arc::ptr_eq(&self.song, song) && self.key == *key
    }
}

impl<K: Clone + PartialEq + Send + 'static, T: Send + Sync + 'static> Prepares<K, T> {
    pub fn new(work: Work<K, T>) -> Self {
        let state = State {
            done: Vec::new(),
            doing: None,
            waiting: None,
        };
        Self {
            work,
            state: Arc::new(Mutex::new(state)),
        }
    }

    /// Does it here and now: for the build thread.
    pub fn now(&mut self, song: &Arc<Song>, key: &K) -> Arc<T> {
        if let Some(Some(made)) = lock(&self.state).find(song, key) {
            return made;
        }
        let kept = lock(&self.state).kept();
        let made = Arc::new((self.work)(song, key, &kept));
        let request = Request {
            song: song.clone(),
            key: key.clone(),
        };
        lock(&self.state).keep(request, Some(made.clone()), None);
        made
    }

    /// The worker is busy with this song.
    #[cfg(test)]
    pub fn making(&self, song: &Arc<Song>) -> bool {
        let state = lock(&self.state);
        state
            .doing
            .as_ref()
            .is_some_and(|doing| Arc::ptr_eq(&doing.song, song))
    }

    /// `None`: it is being made, and the feed is stirred when it is done.
    pub fn get(&mut self, feed: &Arc<Feed>, song: &Arc<Song>, key: &K) -> Option<Arc<T>> {
        let mut state = lock(&self.state);
        if let Some(made) = state.find(song, key) {
            return made;
        }
        if state
            .doing
            .as_ref()
            .is_some_and(|doing| doing.is(song, key))
        {
            return None;
        }
        let request = Request {
            song: song.clone(),
            key: key.clone(),
        };
        if feed.held() {
            drop(state);
            return run(self.work, &self.state, request, Some(feed));
        }
        // The playing song goes before the next one.
        let inputs = feed.get();
        let first = |song: &Arc<Song>| Arc::ptr_eq(song, &inputs.song);
        if first(song)
            || !state
                .waiting
                .as_ref()
                .is_some_and(|other| first(&other.song))
        {
            state.waiting = Some(request);
        }
        if state.doing.is_none() {
            state.doing = state.waiting.take();
            let (work, shared, feed) = (self.work, self.state.clone(), Arc::downgrade(feed));
            let worker = thread::Builder::new()
                .name("phlow scene songs".into())
                .spawn(move || serve(work, &shared, &feed));
            if worker.is_err() {
                state.doing = None;
            }
        }
        None
    }
}

/// The worker: until nothing waits, or nobody is there any more.
fn serve<K: Clone + PartialEq, T>(work: Work<K, T>, state: &Mutex<State<K, T>>, feed: &Weak<Feed>) {
    loop {
        let doing = lock(state).doing.clone();
        let Some(request) = doing else {
            return;
        };
        let kept = lock(state).kept();
        let made = make(work, &request, &kept);
        drop(kept);
        let Some(feed) = feed.upgrade() else {
            return;
        };
        // Whoever leaves `doing` empty ends here: from then on another worker may be started.
        let more = {
            let mut state = lock(state);
            state.keep(request, made, Some(&feed));
            state.doing = state.waiting.take();
            state.doing.is_some()
        };
        feed.stir();
        if !more {
            return;
        }
    }
}

fn run<K: PartialEq, T>(
    work: Work<K, T>,
    state: &Mutex<State<K, T>>,
    request: Request<K>,
    feed: Option<&Feed>,
) -> Option<Arc<T>> {
    let kept = lock(state).kept();
    let made = make(work, &request, &kept);
    lock(state).keep(request, made.clone(), feed);
    made
}

fn make<K, T>(work: Work<K, T>, request: &Request<K>, kept: &[Arc<T>]) -> Option<Arc<T>> {
    catch_unwind(AssertUnwindSafe(|| work(&request.song, &request.key, kept)))
        .ok()
        .map(Arc::new)
}

impl<K: PartialEq, T> State<K, T> {
    /// The outer `None`: it was not asked for yet.
    fn find(&self, song: &Arc<Song>, key: &K) -> Option<Option<Arc<T>>> {
        let done = self.done.iter().find(|done| done.request.is(song, key))?;
        Some(done.made.clone())
    }

    fn kept(&self) -> Vec<Arc<T>> {
        self.done
            .iter()
            .filter_map(|done| done.made.clone())
            .collect()
    }

    /// Keeps it, and lets the least useful of the others go if they are too many now.
    fn keep(&mut self, request: Request<K>, made: Option<Arc<T>>, feed: Option<&Feed>) {
        if self.done.len() >= KEPT {
            let inputs = feed.map(Feed::get);
            let use_of = |done: &Done<K, T>| {
                let song = &done.request.song;
                let is = |other: &Arc<Song>| Arc::ptr_eq(song, other);
                match &inputs {
                    // The same song with another key.
                    _ if is(&request.song) => 1,
                    Some(inputs) if is(&inputs.song) => 3,
                    Some(inputs) if inputs.next.as_ref().is_some_and(is) => 2,
                    _ => 0,
                }
            };
            // The first of equals, which is the oldest.
            if let Some(i) = (0..self.done.len()).min_by_key(|&i| use_of(&self.done[i])) {
                self.done.remove(i);
            }
        }
        self.done.push(Done { request, made });
    }
}

/// The work never runs under this lock, so a panic leaves nothing half done.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::{inputs, song};
    use crate::{Beat, Cover, Inputs};
    use std::collections::HashSet;
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    use std::sync::{Condvar, OnceLock};
    use std::thread::ThreadId;
    use std::time::{Duration, Instant};

    /// The key of these tests: the work stands at it until it is open, and is written down.
    #[derive(Clone)]
    struct Gate(Arc<Inner>);

    #[derive(Default)]
    struct Inner {
        open: Mutex<bool>,
        news: Condvar,
        threads: Mutex<HashSet<ThreadId>>,
        asked: Mutex<Vec<u64>>,
    }

    impl PartialEq for Gate {
        fn eq(&self, other: &Self) -> bool {
            Arc::ptr_eq(&self.0, &other.0)
        }
    }

    impl Gate {
        fn new(open: bool) -> Self {
            Self(Arc::new(Inner {
                open: Mutex::new(open),
                ..Default::default()
            }))
        }

        fn open(&self) {
            *self.0.open.lock().unwrap() = true;
            self.0.news.notify_all();
        }

        fn asked(&self) -> Vec<u64> {
            self.0.asked.lock().unwrap().clone()
        }
    }

    fn work(song: &Arc<Song>, gate: &Gate, _: &[Arc<u64>]) -> u64 {
        gate.0
            .threads
            .lock()
            .unwrap()
            .insert(thread::current().id());
        gate.0.asked.lock().unwrap().push(song.key);
        let open = gate.0.open.lock().unwrap();
        drop(gate.0.news.wait_while(open, |open| !*open).unwrap());
        assert!(song.key != 13, "this song cannot be prepared");
        song.key
    }

    fn a_song(key: u64) -> Arc<Song> {
        song(key, Cover::plain([90, 60, 30]), None, 60.0)
    }

    fn feed(song: &Arc<Song>) -> (Arc<Feed>, Arc<AtomicUsize>) {
        let woken = Arc::new(AtomicUsize::new(0));
        let count = woken.clone();
        let wake = move || {
            count.fetch_add(1, SeqCst);
        };
        let inputs = inputs(song.clone(), [960.0, 600.0]);
        (Feed::new(inputs, Arc::new(wake)), woken)
    }

    fn play(feed: &Feed, song: &Arc<Song>, next: Option<&Arc<Song>>) {
        feed.set(Inputs {
            song: song.clone(),
            next: next.cloned(),
            ..(*feed.get()).clone()
        });
    }

    /// Waits up to 2 s.
    fn soon(what: &str, mut is: impl FnMut() -> bool) {
        let start = Instant::now();
        while !is() {
            assert!(start.elapsed() < Duration::from_secs(2), "not yet: {what}");
            thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn ten_songs_and_one_worker() {
        let gate = Gate::new(false);
        let songs: Vec<_> = (1..=10).map(a_song).collect();
        let (feed, _) = feed(&songs[0]);
        let mut prepares = Prepares::new(work);
        for (i, song) in songs.iter().enumerate() {
            play(&feed, song, songs.get(i + 1));
            assert!(prepares.get(&feed, song, &gate).is_none());
            // The next one never pushes the playing one out.
            if let Some(next) = songs.get(i + 1) {
                assert!(prepares.get(&feed, next, &gate).is_none());
            }
            soon("the first is begun", || !gate.asked().is_empty());
        }
        gate.open();
        let last = &songs[9];
        soon("the last song", || {
            prepares.get(&feed, last, &gate) == Some(Arc::new(10))
        });
        assert_eq!(gate.asked(), [1, 10]);
        assert_eq!(gate.0.threads.lock().unwrap().len(), 1);
        assert_eq!(lock(&prepares.state).done.len(), 2);
    }

    #[test]
    fn a_song_asked_for_at_the_last_moment_is_made_once() {
        let (first, second) = (Gate::new(false), Gate::new(false));
        let (one, two) = (a_song(1), a_song(2));
        let prepares = Arc::new(Mutex::new(Prepares::new(work)));
        let at = Arc::new(OnceLock::<Weak<Feed>>::new());
        // The wake comes when the worker has nothing more to do and has not ended yet.
        let wake = {
            let (prepares, at) = (prepares.clone(), at.clone());
            let (two, second) = (two.clone(), second.clone());
            move || {
                let feed = at.get().unwrap().upgrade().unwrap();
                let made = prepares.lock().unwrap().get(&feed, &two, &second);
                assert!(made.is_none());
            }
        };
        let feed = Feed::new(inputs(one.clone(), [960.0, 600.0]), Arc::new(wake));
        at.set(Arc::downgrade(&feed)).unwrap();
        let get = |song, gate| prepares.lock().unwrap().get(&feed, song, gate);
        let tick = Beat::new(&feed).next(&feed, true).unwrap();
        assert!(get(&one, &first).is_none());
        feed.rest(&tick);
        first.open();
        soon("the second is begun", || !second.asked().is_empty());
        // Another worker would come to the same gate.
        thread::sleep(Duration::from_millis(50));
        assert_eq!(second.asked(), [2]);
        second.open();
        soon("the second song", || {
            get(&two, &second) == Some(Arc::new(2))
        });
    }

    #[test]
    fn the_worker_ends_when_nobody_is_left() {
        let gate = Gate::new(false);
        let (one, two) = (a_song(1), a_song(2));
        let (feed, _) = feed(&one);
        let mut prepares = Prepares::new(work);
        prepares.get(&feed, &one, &gate);
        prepares.get(&feed, &two, &gate);
        soon("the first is begun", || gate.asked() == [1]);
        let gone = Arc::downgrade(&feed);
        drop((feed, prepares));
        assert!(gone.upgrade().is_none(), "the worker keeps the feed");
        gate.open();
        soon("the worker's end", || Arc::strong_count(&gate.0) == 1);
        assert_eq!(gate.asked(), [1]);
    }

    #[test]
    fn it_keeps_what_plays_and_what_comes() {
        let gate = Gate::new(true);
        let songs: Vec<_> = (0..5).map(a_song).collect();
        let (feed, _) = feed(&songs[0]);
        feed.hold(Instant::now());
        let mut prepares = Prepares::new(work);
        let keys = |prepares: &Prepares<Gate, u64>| {
            let state = lock(&prepares.state);
            let mut keys: Vec<u64> = state.done.iter().map(|d| d.request.song.key).collect();
            keys.sort();
            keys
        };
        // On a held feed it is there at once. The same song is not made twice.
        for i in 0..4 {
            play(&feed, &songs[i], Some(&songs[i + 1]));
            for song in [&songs[i], &songs[i + 1], &songs[i]] {
                assert_eq!(prepares.get(&feed, song, &gate), Some(Arc::new(song.key)));
            }
            assert_eq!(keys(&prepares), [i as u64, i as u64 + 1]);
        }
        assert_eq!(gate.asked(), [0, 1, 2, 3, 4]);
        // Another key of the playing song takes the place of its old one.
        let other = Gate::new(true);
        prepares.get(&feed, &songs[3], &other);
        assert_eq!(keys(&prepares), [3, 4]);
        assert!(prepares.get(&feed, &songs[4], &gate).is_some());
        assert_eq!(gate.asked().len(), 5);
        // A song that neither plays nor comes takes the place of the next one, not of the playing.
        prepares.get(&feed, &songs[0], &gate);
        assert_eq!(keys(&prepares), [0, 3]);
        assert_eq!(*prepares.now(&songs[0], &gate), 0);
        assert_eq!(gate.asked().len(), 6);
    }

    #[test]
    fn an_answer_wakes_a_resting_feed() {
        let gate = Gate::new(false);
        let one = a_song(1);
        let (feed, woken) = feed(&one);
        let mut prepares = Prepares::new(work);
        let mut beat = Beat::new(&feed);
        let tick = beat.next(&feed, true).unwrap();
        assert!(prepares.get(&feed, &one, &gate).is_none());
        feed.rest(&tick);
        assert!(!feed.busy());
        gate.open();
        soon("the feed is woken", || woken.load(SeqCst) == 1);
        assert!(feed.busy());
        assert_eq!(prepares.get(&feed, &one, &gate), Some(Arc::new(1)));
    }

    #[test]
    fn a_panic_leaves_the_rest_working() {
        let gate = Gate::new(true);
        let (bad, good) = (a_song(13), a_song(14));
        let (feed, woken) = feed(&bad);
        let mut prepares = Prepares::new(work);
        assert!(prepares.get(&feed, &bad, &gate).is_none());
        soon("the bad song is over", || {
            lock(&prepares.state).doing.is_none()
        });
        assert!(prepares.get(&feed, &bad, &gate).is_none());
        play(&feed, &good, None);
        soon("the good song", || {
            prepares.get(&feed, &good, &gate) == Some(Arc::new(14))
        });
        assert_eq!(gate.asked(), [13, 14]);
        assert_eq!(woken.load(SeqCst), 0);
    }
}
