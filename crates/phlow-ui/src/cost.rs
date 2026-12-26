//! What a frame spends its time on, for the poses that measure frames. Nothing
//! is counted until [`start`], and then only on the thread that called it.

use std::cell::Cell;
use std::time::{Duration, Instant};

/// Time since the last [`take`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Cost {
    /// Shaping lines of our own, and painting them: a letter that is new to the
    /// atlas is drawn then. Text that GPUI sets itself is not in it.
    pub text: Duration,
    /// Painting images, of which the new ones are copied for the atlas. Their
    /// way to the graphics card comes after the frame's own work.
    pub images: Duration,
}

thread_local! {
    static COST: Cell<Option<Cost>> = const { Cell::new(None) };
}

/// Counts from now on.
pub fn start() {
    COST.set(Some(Cost::default()));
}

/// What was spent since the last call.
pub fn take() -> Cost {
    let spent = COST.get();
    if spent.is_some() {
        start();
    }
    spent.unwrap_or_default()
}

fn timed<R>(work: impl FnOnce() -> R, share: impl Fn(&mut Cost) -> &mut Duration) -> R {
    if COST.get().is_none() {
        return work();
    }
    let since = Instant::now();
    let done = work();
    if let Some(mut cost) = COST.get() {
        *share(&mut cost) += since.elapsed();
        COST.set(Some(cost));
    }
    done
}

pub(crate) fn text<R>(work: impl FnOnce() -> R) -> R {
    timed(work, |cost| &mut cost.text)
}

pub(crate) fn image<R>(work: impl FnOnce() -> R) -> R {
    timed(work, |cost| &mut cost.images)
}

/// How long this thread has run on a processor. Beside the time on the clock it
/// tells work from waiting. Zero where the system does not say.
pub fn thread_time() -> Duration {
    #[cfg(any(target_os = "macos", all(target_os = "linux", target_pointer_width = "64")))]
    {
        let mut time = libc::timespec { tv_sec: 0, tv_nsec: 0 };
        // SAFETY: libc writes a single native timespec to this valid pointer.
        if unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut time) } == 0 {
            return Duration::new(time.tv_sec as u64, time.tv_nsec as u32);
        }
    }
    Duration::ZERO
}
