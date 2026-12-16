//! The decision isolate's `ArrayBuffer` allocator, capped at the session's
//! heap budget.
//!
//! `CreateParams::heap_limits` bounds the JS heap only. An `ArrayBuffer`'s
//! backing store (every typed array's) is allocated outside it, through the
//! isolate's `ArrayBuffer::Allocator`, so `new Float64Array(64 << 20)` in a
//! loop would grow the process past any heap ceiling. This allocator
//! (`v8::new_rust_allocator`, v8 without the sandbox) counts the bytes it
//! has handed out and refuses — returns null — past the budget; V8 then throws
//! `RangeError: Array buffer allocation failed` into the module.
//!
//! The budget is separate from the JS heap's, at the same size, so a session's
//! worst case is twice its `heap_mb`. Backing stores the host creates from a
//! Rust `Vec` (the batch columns `op_decision_columns` hands over) do not pass
//! through here; their size is the engine's own batch.

use std::alloc::{Layout, alloc, alloc_zeroed, dealloc};
use std::ffi::c_void;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use deno_core::v8;

/// What V8's own default allocator guarantees (`calloc`), which a
/// `Float64Array` over the start of a buffer needs at least 8 of.
const ALIGN: usize = 16;

pub(super) struct BufferBudget {
    used: AtomicUsize,
    cap: usize,
}

impl BufferBudget {
    fn reserve(&self, n: usize) -> bool {
        self.used
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |used| {
                used.checked_add(n).filter(|total| *total <= self.cap)
            })
            .is_ok()
    }

    fn release(&self, n: usize) {
        self.used.fetch_sub(n, Ordering::SeqCst);
    }
}

/// An allocator for one isolate, refusing past `cap_bytes` live bytes.
pub(super) fn budgeted_allocator(cap_bytes: usize) -> v8::UniqueRef<v8::Allocator> {
    let budget = Arc::new(BufferBudget {
        used: AtomicUsize::new(0),
        cap: cap_bytes,
    });
    // SAFETY: the handle is an `Arc` leaked into V8, which passes it back to
    // every vtable entry and to `drop` exactly once when the isolate goes.
    unsafe { v8::new_rust_allocator(Arc::into_raw(budget), &VTABLE) }
}

static VTABLE: v8::RustAllocatorVtable<BufferBudget> = v8::RustAllocatorVtable {
    allocate,
    allocate_uninitialized,
    free,
    drop,
    // v8 158 added this hook (an override of V8's per-buffer size cap). `None`
    // keeps V8's own default, `ArrayBuffer::MAX_BYTE_LENGTH`, as on v8 150:
    // the budget above is the cap that matters, and a single buffer past it
    // is already refused by `reserve`.
    max_allocation_size: None,
};

/// A zero-length buffer needs a non-null pointer that is never dereferenced.
fn dangling() -> *mut c_void {
    ALIGN as *mut c_void
}

fn allocate_with(
    budget: &BufferBudget,
    n: usize,
    raw: unsafe fn(Layout) -> *mut u8,
) -> *mut c_void {
    if n == 0 {
        return dangling();
    }
    let Ok(layout) = Layout::from_size_align(n, ALIGN) else {
        return std::ptr::null_mut();
    };
    if !budget.reserve(n) {
        return std::ptr::null_mut();
    }
    // SAFETY: `layout` has a non-zero size.
    let ptr = unsafe { raw(layout) };
    if ptr.is_null() {
        budget.release(n);
    }
    ptr.cast()
}

unsafe extern "C" fn allocate(budget: &BufferBudget, n: usize) -> *mut c_void {
    allocate_with(budget, n, alloc_zeroed)
}

unsafe extern "C" fn allocate_uninitialized(budget: &BufferBudget, n: usize) -> *mut c_void {
    allocate_with(budget, n, alloc)
}

unsafe extern "C" fn free(budget: &BufferBudget, data: *mut c_void, n: usize) {
    if n == 0 || data.is_null() {
        return;
    }
    budget.release(n);
    // SAFETY: V8 frees with the length it allocated, so the layout matches
    // the one `allocate_with` used.
    unsafe { dealloc(data.cast(), Layout::from_size_align_unchecked(n, ALIGN)) };
}

unsafe extern "C" fn drop(budget: *const BufferBudget) {
    // SAFETY: the `Arc::into_raw` from `budgeted_allocator`, dropped once.
    unsafe { std::mem::drop(Arc::from_raw(budget)) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decision_buffer_budget_refuses_past_its_cap() {
        let budget = BufferBudget {
            used: AtomicUsize::new(0),
            cap: 64,
        };
        let a = allocate_with(&budget, 48, alloc_zeroed);
        assert!(!a.is_null());
        assert!(
            allocate_with(&budget, 32, alloc_zeroed).is_null(),
            "48 + 32 > 64"
        );
        unsafe { free(&budget, a, 48) };
        let b = allocate_with(&budget, 64, alloc_zeroed);
        assert!(!b.is_null(), "freed bytes are available again");
        unsafe { free(&budget, b, 64) };
        assert_eq!(budget.used.load(Ordering::SeqCst), 0);
    }
}
