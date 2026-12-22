//! Test-only: count this thread's heap allocations, so a test can pin what a step costs
//! without timing it (DE-20). It is the unit-test binary's global allocator, and counts only
//! inside [`counted`].

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

/// Allocations made while counting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Allocs {
    pub all: u64,
    /// Those of at least the size [`counted`] was given.
    pub large: u64,
}

thread_local! {
    /// The size that counts as large; `None` when not counting.
    static LARGE: Cell<Option<usize>> = const { Cell::new(None) };
    static SEEN: Cell<Allocs> = const { Cell::new(Allocs { all: 0, large: 0 }) };
}

/// Run `f`, counting its allocations; one of at least `large` bytes is also counted as large.
pub(crate) fn counted<R>(large: usize, f: impl FnOnce() -> R) -> (R, Allocs) {
    SEEN.set(Allocs::default());
    LARGE.set(Some(large));
    let out = f();
    LARGE.set(None);
    (out, SEEN.get())
}

/// Run `f` without counting (a test module's own allocations inside [`counted`]).
pub(crate) fn uncounted<R>(f: impl FnOnce() -> R) -> R {
    let was = LARGE.replace(None);
    let out = f();
    LARGE.set(was);
    out
}

struct Counting;

fn note(size: usize) {
    if let Some(large) = LARGE.get() {
        let seen = SEEN.get();
        SEEN.set(Allocs {
            all: seen.all + 1,
            large: seen.large + u64::from(size >= large),
        });
    }
}

// SAFETY: every call is passed to `System` unchanged; `note` touches only const-initialized
// thread-locals without destructors, so it never allocates.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        note(layout.size());
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        note(layout.size());
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        note(new_size);
        unsafe { System.realloc(ptr, layout, new_size) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;
