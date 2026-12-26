//! The work of painting a sheet, shared between a few threads. It can be called
//! off. What it makes has its full size from the start and never grows: on a Mac,
//! pictures that were collected bit by bit stayed in memory after they were freed.
//!
//! On Linux it matters as well who asks for the memory. glibc makes heaps for the
//! threads that are busy, and each keeps what is freed into it. A sheet that was
//! painted by any of GPUI's workers left its size behind in all of them in the end.
//! `phlow` holds glibc to two heaps and to mapping 4 MiB and more by itself
//! (`main.rs`), but other programs of this crate, such as its tests, do not. So the
//! largest pictures are [`apart`], and the others come from the one thread of a
//! [`Studio`], which can [`tidy`](Studio::tidy) up after itself.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Sender, channel};

/// Set once nobody waits for the picture any more.
pub(super) type Off = AtomicBool;

/// Bytes that `apart` asks glibc for at least. It maps a large block by itself and
/// gives it back when it is freed. Where nobody sets what it calls large, that follows
/// what is freed, up to these 32 MiB (mallopt(3), M_MMAP_THRESHOLD), and a smaller bed
/// goes to a heap from the second one on. `phlow` sets it to 4 MiB, so there only
/// smaller pictures would go to a heap. Only the part that is written to becomes memory.
const ROOM: usize = if cfg!(all(target_os = "linux", target_env = "gnu")) { 32 << 20 } else { 0 };

/// `len` empty values that leave nothing behind when they are dropped. For a few
/// large blocks, not for many small ones.
pub(super) fn apart<T: Copy + Default>(len: usize) -> Vec<T> {
    let mut all = vec![T::default(); len.max(ROOM / size_of::<T>())];
    all.truncate(len);
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    in_small_pages(&all);
    all
}

/// Where Linux gives out memory in pages of 2 MiB, the room that a picture leaves empty
/// after its end would be filled up with one.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn in_small_pages<T>(all: &Vec<T>) {
    // A whole number of pages on every processor.
    const PAGE: usize = 64 << 10;
    let start = all.as_ptr() as usize;
    let end = (start + all.capacity() * size_of::<T>()) / PAGE * PAGE;
    let from = start.next_multiple_of(PAGE);
    if from < end {
        // SAFETY: these pages are all inside of the block, and what is in them stays. It
        // is only a wish: where it is not granted, all is as it was.
        unsafe { libc::madvise(from as *mut libc::c_void, end - from, libc::MADV_NOHUGEPAGE) };
    }
}

/// How many threads paint. The window and the sound keep theirs.
pub(super) fn hands() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get() / 2).clamp(1, 3)
}

/// Has `work` fill in each row of `all`, `stride` long, where it stays. There is a
/// thread for each of `desks`, which has the next rows in order and its desk to keep
/// things on. None if it was called off. What no thread can be had for is done here.
pub(super) fn share<T: Send, D: Send>(
    all: &mut [T],
    stride: usize,
    desks: &mut [D],
    off: &Off,
    work: impl Fn(&mut D, usize, &mut [T]) + Sync,
) -> Option<()> {
    let (stride, work) = (stride.max(1), &work);
    let each = (all.len() / stride).div_ceil(desks.len().max(1)).max(1);
    let parts: Vec<_> = all.chunks_mut(each * stride).enumerate().zip(desks).map(|part| Mutex::new(Some(part))).collect();
    std::thread::scope(|s| {
        for part in &parts {
            let go = move || {
                let Some(((n, part), desk)) = part.lock().ok().and_then(|mut part| part.take()) else { return };
                for (i, row) in part.chunks_exact_mut(stride).enumerate() {
                    if off.load(Relaxed) {
                        return;
                    }
                    work(desk, n * each + i, row);
                }
            };
            if std::thread::Builder::new().spawn_scoped(s, go).is_err() {
                go();
            }
        }
    });
    (!off.load(Relaxed)).then_some(())
}

type Job = Box<dyn FnOnce() + Send>;

/// A thread that stays, for one sheet after the other. What is freed of its sheets is
/// there for the next ones. During a change there are up to three, so that is what its
/// heap comes to hold until it is told to `tidy` up.
#[derive(Clone)]
pub(super) struct Studio(Sender<Job>);

impl Studio {
    pub(super) fn new() -> Self {
        let (jobs, next) = channel::<Job>();
        // Without it, the work is done by whoever has it.
        let _ = std::thread::Builder::new().name("line-by-line".into()).spawn(move || next.iter().for_each(|job| job()));
        Self(jobs)
    }

    /// Does `work` there, and waits for it. None if it panicked: a picture less is no
    /// reason for the music to stop.
    pub(super) fn run<T: Send + 'static>(&self, work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
        let (done, result) = channel();
        let job = Box::new(move || {
            let _ = done.send(catch_unwind(AssertUnwindSafe(work)).ok());
        });
        if let Err(back) = self.0.send(job) {
            back.0();
        }
        result.recv().ok().flatten()
    }

    /// Gives back to the system what glibc keeps of sheets that are gone. It takes some
    /// milliseconds, so nobody waits for it.
    pub(super) fn tidy(&self) {
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        let _ = self.0.send(Box::new(|| {
            // SAFETY: it only touches memory that is free, under glibc's own locks.
            unsafe { libc::malloc_trim(0) };
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_row_is_filled_once_in_its_own_place_and_each_desk_goes_on_in_order() {
        for (rows, stride) in [(0, 8), (1, 4), (2, 12), (3, 4), (4, 20), (7, 28), (1990, 64)] {
            for hands in [1, 2, 3, 5] {
                let byte = |y: usize, x: usize| (y * 31 + x * 7 + 1) as u8;
                let mut all = vec![0u8; rows * stride];
                let mut desks = vec![Vec::new(); hands];
                let done = share(&mut all, stride, &mut desks, &Off::new(false), |desk, y, row| {
                    assert_eq!(row.len(), stride);
                    row.iter_mut().enumerate().for_each(|(x, b)| *b = b.wrapping_add(byte(y, x)));
                    desk.push(y);
                });
                assert!(done.is_some());
                assert_eq!(all, (0..rows * stride).map(|i| byte(i / stride, i % stride)).collect::<Vec<_>>());
                assert_eq!(desks.concat(), (0..rows).collect::<Vec<_>>());
            }
        }
    }

    #[test]
    fn work_that_is_called_off_ends_early_with_nothing() {
        let (off, done) = (Off::new(false), std::sync::atomic::AtomicUsize::new(0));
        let stop = |_: &mut (), _: usize, _: &mut [u8]| {
            done.fetch_add(1, Relaxed);
            off.store(true, Relaxed);
        };
        assert!(share(&mut [0; 9000], 1, &mut [(); 3], &off, stop).is_none());
        // Each thread may have been in the middle of one.
        assert!((1..=3).contains(&done.load(Relaxed)));
    }

    // On a Mac `ROOM` is nothing.
    #[allow(clippy::unnecessary_min_or_max)]
    #[test]
    fn what_is_apart_is_empty_and_never_grows() {
        for len in [0, 1, 5000, 9_000_000] {
            let all = apart::<u8>(len);
            assert!(all.len() == len && all.iter().all(|b| *b == 0));
            assert_eq!(all.capacity(), len.max(ROOM));
        }
        assert_eq!(apart::<[f32; 3]>(70), [[0.0; 3]; 70]);
    }

    #[test]
    fn a_studio_is_one_thread_that_ends_with_its_last_owner() {
        let studio = Studio::new();
        let here = || std::thread::current().id();
        let first = studio.run(here).unwrap();
        assert!(first != here() && studio.clone().run(here) == Some(first));
        // Something of its thread that says when it is gone.
        thread_local!(static HELD: std::cell::RefCell<Option<Sender<()>>> = const { std::cell::RefCell::new(None) });
        let (held, gone) = channel();
        studio.run(move || HELD.set(Some(held)));
        drop(studio);
        let end = gone.recv_timeout(std::time::Duration::from_secs(20));
        assert_eq!(end, Err(std::sync::mpsc::RecvTimeoutError::Disconnected));
    }

    #[test]
    fn work_is_done_without_the_thread_too() {
        let studio = Studio(channel().0);
        assert_eq!(studio.run(|| 7), Some(7));
    }

    #[test]
    fn work_that_panics_is_no_picture_and_the_next_one_is_painted() {
        let studio = Studio::new();
        let id = || std::thread::current().id();
        let first = studio.run(id);
        let bad = || share(&mut [0; 9], 1, &mut [(); 3], &Off::new(false), |_, i, _| assert!(i != 4, "on purpose"));
        assert!(studio.run(bad).is_none());
        assert!(first.is_some() && studio.run(id) == first, "it is still the same thread");
    }
}
