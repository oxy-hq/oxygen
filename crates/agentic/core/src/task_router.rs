//! [`TaskRouter`], how a worker is woken when work may be waiting (domain AC1a).
//!
//! Moved here from `agentic_runtime::orchestrator::router`: the worker waits on
//! it and the queue implements it (`PostgresTaskRouter`, over LISTEN/NOTIFY), so
//! once the orchestrator splits into its queue and worker crates (AC1) the
//! trait is what the two share. agentic-runtime re-exports it at its old path.

use std::time::Duration;

use async_trait::async_trait;

/// Wakes workers when work is available.
///
/// The contract is intentionally loose: `wait_for_task` may return for
/// any reason (real notification, spurious wake, timeout). Callers must
/// still attempt a claim to find out whether work is actually
/// available — the router only promises that *if* something was
/// enqueued, *some* waiter will see a wake before the timeout.
#[async_trait]
pub trait TaskRouter: Send + Sync {
    /// Block until a task in one of the given classes is likely
    /// available, or `timeout` elapses.
    ///
    /// `classes` is currently advisory — the v1 Postgres impl uses a
    /// single channel and wakes every waiter regardless of class. The
    /// parameter is on the trait so per-class channels can be added
    /// without changing every caller. An empty slice means "any class."
    ///
    /// May return early on spurious wakes. After it returns, the caller
    /// should attempt one claim and, if that yields nothing,
    /// loop back to `wait_for_task`.
    async fn wait_for_task(&self, classes: &[String], timeout: Duration);

    /// [`Self::wait_for_task`] for a waiter that can only claim tasks under
    /// `root` (`task_id = root` or `<root>.…` — the rows whose `root_task_id`
    /// the scoped claim matches). `None` is an unscoped waiter: it wakes for any
    /// enqueue.
    ///
    /// A router that knows which task an enqueue was for may skip a scoped
    /// waiter's wake for another root's task. It must still wake it for any
    /// signal it cannot attribute — a payload it cannot parse, a reconnect,
    /// a lagged buffer: a dropped wake costs a poll interval, a spurious one
    /// costs one claim query. The default ignores `root`.
    async fn wait_for_task_under(&self, root: Option<&str>, timeout: Duration) {
        let _ = root;
        self.wait_for_task(&[], timeout).await;
    }

    /// Signal that a task was enqueued. Workers listening on `class`
    /// (or any class, if the impl doesn't partition) wake up.
    ///
    /// **Production code MUST NOT call this.** The
    /// `agentic_task_queue_notify_trigger` (see
    /// agentic-runtime's migration 11) fires
    /// `pg_notify('oxy_task_enqueued', '')` automatically on every
    /// `queue_status = 'queued'` row write, atomic with the issuing
    /// transaction's commit. Production wakes come from the trigger
    /// — calling this method on top would be redundant at best and
    /// at worst hides the bug of a new enqueue path that doesn't
    /// actually write the row (listeners wake, find no row, sit idle
    /// until the 10s backstop). The trigger is the design; this
    /// trait method is the test-side injection point.
    ///
    /// Kept on the trait so router unit tests can drive listeners in
    /// isolation without writing a real queue row.
    #[doc(hidden)]
    async fn notify_enqueued(&self, class: Option<&str>);

    /// Fire a health probe so every listener (on this instance and
    /// any peer instance) can confirm the LISTEN/NOTIFY pipeline is
    /// end-to-end functional.
    ///
    /// Distinct from the keepalive ping in the Postgres impl: that
    /// proves the *connection* is alive for queries; this proves
    /// *notification delivery* is alive. A connection can stay up
    /// while LISTEN silently stops draining; the probe is what
    /// catches that.
    ///
    /// Background task fires this on a slow tick (default 60s). The
    /// default impl is a no-op so `NoopTaskRouter` callers don't
    /// pay for an unimplementable feature.
    async fn emit_health_probe(&self) {
        // No-op for routers without a NOTIFY pipeline.
    }
}
