//! The durable run queue as `oxy-server` wires it (`runtime_host::run_queue`):
//! the runtime's `DurableRunQueue` over the durable task queue, which it takes
//! as a required `TaskQueue` port (AC1 prep). `#[path]`-included by the test
//! binaries that queue a run through the real queue, so the queue adapter is
//! named here once, not at every call site. Test-only: it is never compiled
//! into a library.

#![allow(dead_code)]

use std::sync::{Arc, LazyLock};

use agentic_runtime::run_queue::DurableRunQueue;

/// One per test binary, so a borrow of it outlives any future that holds it.
/// A static, not a function, so a call site reads `&*RUN_QUEUE` where it read
/// the unit struct's path.
pub(crate) static RUN_QUEUE: LazyLock<DurableRunQueue> = LazyLock::new(|| {
    DurableRunQueue::new(Arc::new(
        agentic_runtime::orchestrator::task_queue::DurableTaskQueue,
    ))
});

/// [`RUN_QUEUE`] as the shared handle a state or a port bundle holds.
pub(crate) fn run_queue_arc() -> Arc<DurableRunQueue> {
    Arc::new(RUN_QUEUE.clone())
}
