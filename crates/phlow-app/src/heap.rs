//! Where large blocks come from on a Mac.
//!
//! macOS keeps the room of freed covers in the process, 30 to 60 MB after some scrolling, and
//! `malloc_zone_pressure_relief` gives none of it back. A block with a mapping of its own is gone
//! as soon as it is freed. `keep_little` in `main.rs` does the same on Linux.

use std::alloc::{GlobalAlloc, Layout, System};
use std::ptr::null_mut;

/// From this size on a block is mapped by itself. The faces and sides of covers are larger.
const LARGE: usize = 128 * 1024;
/// A page on Apple Silicon, and a multiple of one on Intel.
const PAGE: usize = 16 * 1024;

pub struct Heap;

#[global_allocator]
static HEAP: Heap = Heap;

/// Decides for `alloc` and `dealloc` alike, so it may look at nothing but the layout.
fn maps(layout: Layout) -> bool {
    layout.size() >= LARGE && layout.align() <= PAGE
}

// SAFETY: every block goes back to where its layout says that it came from. A mapping is private,
// zeroed, writable, at least as long as asked for and aligned to a page.
unsafe impl GlobalAlloc for Heap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if !maps(layout) {
            return unsafe { System.alloc(layout) };
        }
        let Some(length) = layout.size().checked_next_multiple_of(PAGE) else { return null_mut() };
        let (access, kind) = (libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANON);
        let at = unsafe { libc::mmap(null_mut(), length, access, kind, -1, 0) };
        if at == libc::MAP_FAILED { null_mut() } else { at.cast() }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if maps(layout) { unsafe { self.alloc(layout) } } else { unsafe { System.alloc_zeroed(layout) } }
    }

    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        if maps(layout) {
            unsafe { libc::munmap(at.cast(), layout.size().next_multiple_of(PAGE)) };
        } else {
            unsafe { System.dealloc(at, layout) };
        }
    }

    unsafe fn realloc(&self, at: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // SAFETY: the caller promises that `size` fits a layout.
        let new = unsafe { Layout::from_size_align_unchecked(size, layout.align()) };
        if !maps(layout) && !maps(new) {
            return unsafe { System.realloc(at, layout, size) };
        }
        let to = unsafe { self.alloc(new) };
        if !to.is_null() {
            unsafe {
                to.copy_from_nonoverlapping(at, layout.size().min(size));
                self.dealloc(at, layout);
            }
        }
        to
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_keep_their_bytes_across_the_limit() {
        let mut bytes: Vec<u8> = Vec::new();
        for n in 0..4 * LARGE {
            bytes.push(n as u8);
        }
        bytes.truncate(LARGE / 2);
        bytes.shrink_to_fit();
        assert!(bytes.iter().enumerate().all(|(n, byte)| *byte == n as u8));
        bytes.resize(LARGE + 1, 7);
        assert_eq!((bytes[LARGE / 2 - 1], bytes[LARGE]), ((LARGE / 2 - 1) as u8, 7));
    }

    #[test]
    fn large_blocks_are_zeroed_and_aligned() {
        for size in [LARGE - 1, LARGE, LARGE + 1, 226 * 226 * 4, 1 << 20] {
            let zeroed = vec![0_u8; size];
            assert!(zeroed.iter().all(|byte| *byte == 0));
            assert_eq!(maps(Layout::array::<u8>(size).unwrap()), size >= LARGE);
        }
        let wide = Layout::from_size_align(LARGE, 2 * PAGE).unwrap();
        assert!(!maps(wide), "a mapping promises no more than a page");
    }

    #[test]
    fn a_large_block_leaves_when_it_is_freed() {
        let layout = Layout::from_size_align(64 * PAGE, 8).unwrap();
        unsafe {
            let at = HEAP.alloc(layout);
            at.write_bytes(1, layout.size());
            HEAP.dealloc(at, layout);
            // `msync` fails for memory that is not mapped.
            assert_eq!(libc::msync(at.cast(), layout.size(), libc::MS_ASYNC), -1);
        }
    }
}
