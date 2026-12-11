//! The worker pool's poll backoff (moved out of `durable.rs` to keep it
//! under its recorded size).

use super::*;

use agentic_core::run_ledger::{
    LedgerChildRun, LedgerError, LedgerEvent, LedgerEventBatch, LedgerRun, LedgerSuspend,
    LedgerSuspension, RunLedger, Transition,
};
use serde_json::Value;

/// A ledger no case here reaches: none of them dead-letters, and the queue
/// names no ledger adapter (domain AC1e-0c), so the transport gets this.
struct UnreachedLedger;

const UNREACHED: &str = "no pool-backoff case ends a run";

#[async_trait::async_trait]
impl RunLedger<DatabaseConnection> for UnreachedLedger {
    async fn run(&self, _: &DatabaseConnection, _: &str) -> Result<Option<LedgerRun>, LedgerError> {
        unreachable!("{UNREACHED}")
    }
    async fn task_tree(
        &self,
        _: &DatabaseConnection,
        _: &str,
    ) -> Result<Vec<LedgerRun>, LedgerError> {
        unreachable!("{UNREACHED}")
    }
    async fn max_event_seq(&self, _: &DatabaseConnection, _: &str) -> Result<i64, LedgerError> {
        unreachable!("{UNREACHED}")
    }
    async fn suspension(
        &self,
        _: &DatabaseConnection,
        _: &str,
    ) -> Result<Option<LedgerSuspension>, LedgerError> {
        unreachable!("{UNREACHED}")
    }
    async fn append_event(
        &self,
        _: &DatabaseConnection,
        _: LedgerEvent<'_>,
    ) -> Result<(), LedgerError> {
        unreachable!("{UNREACHED}")
    }
    async fn append_event_batch(
        &self,
        _: &DatabaseConnection,
        _: LedgerEventBatch<'_>,
    ) -> Result<(), LedgerError> {
        unreachable!("{UNREACHED}")
    }
    async fn transition(
        &self,
        _: &DatabaseConnection,
        _: &str,
        _: Transition<'_>,
    ) -> Result<(), LedgerError> {
        unreachable!("{UNREACHED}")
    }
    async fn set_status(
        &self,
        _: &DatabaseConnection,
        _: &str,
        _: &str,
        _: Option<Value>,
    ) -> Result<(), LedgerError> {
        unreachable!("{UNREACHED}")
    }
    async fn set_status_merging_metadata(
        &self,
        _: &DatabaseConnection,
        _: &str,
        _: &str,
        _: Option<Value>,
    ) -> Result<(), LedgerError> {
        unreachable!("{UNREACHED}")
    }
    async fn mark_done(
        &self,
        _: &DatabaseConnection,
        _: &str,
        _: &str,
        _: Option<Value>,
    ) -> Result<(), LedgerError> {
        unreachable!("{UNREACHED}")
    }
    async fn mark_failed(
        &self,
        _: &DatabaseConnection,
        _: &str,
        _: &str,
    ) -> Result<(), LedgerError> {
        unreachable!("{UNREACHED}")
    }
    async fn suspend(
        &self,
        _: &DatabaseConnection,
        _: LedgerSuspend<'_>,
    ) -> Result<(), LedgerError> {
        unreachable!("{UNREACHED}")
    }
    async fn insert_child(
        &self,
        _: &DatabaseConnection,
        _: LedgerChildRun<'_>,
    ) -> Result<(), LedgerError> {
        unreachable!("{UNREACHED}")
    }
    async fn max_child_counter(&self, _: &DatabaseConnection, _: &str) -> Result<u64, LedgerError> {
        unreachable!("{UNREACHED}")
    }
    async fn owning_root(
        &self,
        _: &DatabaseConnection,
        _: &str,
    ) -> Result<Option<String>, LedgerError> {
        unreachable!("{UNREACHED}")
    }
    async fn fail_unheld_tree(
        &self,
        _: &DatabaseConnection,
        _: &str,
        _: &str,
    ) -> Result<bool, LedgerError> {
        unreachable!("{UNREACHED}")
    }
}

fn dead_letter() -> crud::DeadLetterPorts {
    crud::DeadLetterPorts::new(
        Arc::new(UnreachedLedger),
        agentic_core::run_observers::RunObservers::none(),
    )
}

#[test]
fn pool_acquire_failure_is_recognised() {
    // The shape prod actually logged, arriving as a wrapped conn error.
    let wrapped = sea_orm::DbErr::Custom(
        "Failed to acquire connection from pool: Connection pool timed out".to_string(),
    );
    assert!(is_pool_acquire_failure(&wrapped));
    // A query error must NOT get the long backoff — it is not starvation
    // and delaying it would slow the queue down for no reason.
    let query = sea_orm::DbErr::Custom("relation \"agentic_task_queue\" does not exist".into());
    assert!(!is_pool_acquire_failure(&query));
}

#[test]
fn backoff_grows_then_caps_at_30s() {
    let off: u64 = 42;
    assert_eq!(pool_starvation_backoff(1, off).as_millis() as u64, 1_042);
    assert_eq!(pool_starvation_backoff(2, off).as_millis() as u64, 2_042);
    assert_eq!(pool_starvation_backoff(5, off).as_millis() as u64, 16_042);
    // Ceiling holds, and holds for an absurd streak without overflowing.
    assert_eq!(pool_starvation_backoff(6, off).as_millis() as u64, 30_042);
    assert_eq!(
        pool_starvation_backoff(u32::MAX, off).as_millis() as u64,
        30_042
    );
}

#[test]
fn backoff_is_always_longer_than_a_fast_poll_interval() {
    // The whole point: a starved claimer must not re-enter the pool's FIFO
    // waiter queue on the ordinary poll cadence.
    for streak in 1..=8 {
        assert!(pool_starvation_backoff(streak, 0).as_millis() >= 1_000);
    }
}

#[tokio::test]
async fn retired_transport_returns_none_without_touching_the_db() {
    use agentic_core::transport::WorkerTransport;
    // A `Disconnected` handle errors on ANY query, so reaching `None` at all
    // proves the retirement check runs before the claim round-trip.
    let t =
        DurableTransport::new_scoped(DatabaseConnection::default(), "root".into(), &dead_letter());
    t.retire_worker_loop();
    assert!(
        t.recv_assignment().await.is_none(),
        "a retired transport must end its worker loop"
    );
}

#[tokio::test]
async fn retirement_is_the_only_exit() {
    use agentic_core::transport::WorkerTransport;
    // The regression this guards: before retirement existed `recv_assignment`
    // had no `None` path at all, so `Worker::run` never broke and every
    // finished run left a poller hitting the queue for the life of the
    // process. A live transport must still never exit on its own...
    let t =
        DurableTransport::new_scoped(DatabaseConnection::default(), "root".into(), &dead_letter());
    assert!(
        tokio::time::timeout(Duration::from_millis(200), t.recv_assignment())
            .await
            .is_err(),
        "recv_assignment must not return None while the transport is live"
    );
    // ...and must exit promptly once retired, even though the call above
    // left it parked mid-loop.
    t.retire_worker_loop();
    assert!(
        tokio::time::timeout(Duration::from_millis(500), t.recv_assignment())
            .await
            .expect("retirement must be observed promptly")
            .is_none()
    );
}

#[test]
fn co_located_transports_desynchronise() {
    // The regression this guards: an offset derived from `worker_id` would be
    // IDENTICAL for every transport in this process — `process_worker_id` is
    // process-stable — and would therefore desynchronise nothing, which is
    // the entire point of having an offset.
    let a = DurableTransport::with_config(
        DatabaseConnection::default(),
        Duration::from_secs(1),
        &dead_letter(),
    );
    let b = DurableTransport::with_config(
        DatabaseConnection::default(),
        Duration::from_secs(1),
        &dead_letter(),
    );
    assert_eq!(
        a.worker_id, b.worker_id,
        "worker_id is process-stable; that is exactly why it cannot carry the offset"
    );
    assert_ne!(
        a.backoff_offset_ms, b.backoff_offset_ms,
        "co-located transports must back off at different instants"
    );
    assert_ne!(
        pool_starvation_backoff(3, a.backoff_offset_ms),
        pool_starvation_backoff(3, b.backoff_offset_ms)
    );
    // …and both stay sub-second, so the backoff itself stays bounded.
    assert!(a.backoff_offset_ms < 1_000 && b.backoff_offset_ms < 1_000);
}
