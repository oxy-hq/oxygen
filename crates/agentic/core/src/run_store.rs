//! The `RunStore` port (domain R7): how a domain reads where a run stands
//! without depending on the runtime that owns the run tables.
//!
//! A custom app's automation-run poll closes a row whose driver gave up on the
//! run. To tell, it reads the run's `agentic_runs.task_status` and its root
//! task's `agentic_task_queue.queue_status`. The promote checks read back how a
//! check function's run ended: its answer, and the invocation its events name.
//! Those tables are the runtime's (`agentic_runtime::crud::{get_run,
//! get_queue_entry, get_all_events}`), so a domain that called them directly
//! held a domain → infra edge. It now names this trait, and
//! `agentic_runtime::run_store::DurableRunStore` implements it.
//!
//! **The connection is the caller's**, as in [`crate::run_queue::RunQueue`]:
//! the trait is generic over `Db`, so this crate names no database library and
//! stays a leaf. The rows come back as the plain types below, never as the
//! runtime's entity models.

/// `agentic_runs.task_status` values after which a run does nothing more, as a
/// SQL list for a raw `IN` / `NOT IN`. A run in any other status (or none) may
/// still be working. The workspace-preview rows (`oxy-previews`, its
/// `TERMINAL_RUN_STATUSES`) and the custom-app preview settle
/// (`oxy-custom-apps`) read this one list. Moved down from
/// `agentic_runtime::state` (domain R7), which re-exports it.
pub const TERMINAL_TASK_STATUSES_SQL: &str = "('done','failed','cancelled','timed_out')";

/// What a run's `agentic_runs` row says about its driver.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunState {
    /// `task_status`: `None` before a driver has written one.
    pub task_status: Option<String>,
    /// `error_message`: the driver's own reason, when it gave one.
    pub error_message: Option<String>,
    /// `answer`: what the run answered, once it has.
    pub answer: Option<String>,
}

/// One `agentic_run_events` row of a run, as a domain reads it.
#[derive(Debug, Clone, PartialEq)]
pub struct RunEvent {
    /// `event_type`, e.g. `app_function_completed`.
    pub event_type: String,
    /// `payload`, the event's JSON body.
    pub payload: serde_json::Value,
}

/// Where a run's root task stands on `agentic_task_queue`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueState {
    /// `queue_status`: `queued`, `claimed`, or a terminal state.
    pub queue_status: String,
}

impl QueueState {
    /// Whether an attempt may still drive the run: the entry is held by a
    /// claim, or waiting for one (a reaped claim goes back to `queued`).
    pub fn is_held(&self) -> bool {
        matches!(self.queue_status.as_str(), "queued" | "claimed")
    }
}

/// Why a run could not be read. The adapter's own error (a `sea_orm::DbErr`
/// today) is the source.
#[derive(Debug, thiserror::Error)]
#[error("could not read run {run_id}: {source}")]
pub struct RunStoreError {
    pub run_id: String,
    #[source]
    pub source: Box<dyn std::error::Error + Send + Sync + 'static>,
}

/// Read a run's state, through the caller's connection `Db`.
///
/// Implemented once, in `agentic-runtime`, and handed to the domain as a
/// required value (it rides on `AgenticState`, which the pipeline builds).
#[async_trait::async_trait]
pub trait RunStore<Db: Sync>: Send + Sync {
    /// The run's row, or `None` when there is no run with that id.
    async fn run_state(&self, db: &Db, run_id: &str) -> Result<Option<RunState>, RunStoreError>;

    /// The run's root task (its id is the run id), or `None` when it has no
    /// queue entry.
    async fn queue_state(&self, db: &Db, run_id: &str)
    -> Result<Option<QueueState>, RunStoreError>;

    /// Every event the run wrote, oldest first (by `seq`); empty for a run
    /// that wrote none or does not exist.
    async fn events(&self, db: &Db, run_id: &str) -> Result<Vec<RunEvent>, RunStoreError>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Arc;

    /// A connection stand-in: the rows it holds.
    #[derive(Default)]
    struct FakeDb {
        runs: HashMap<String, RunState>,
        queue: HashMap<String, QueueState>,
        events: HashMap<String, Vec<RunEvent>>,
    }

    struct Reading;

    #[async_trait::async_trait]
    impl RunStore<FakeDb> for Reading {
        async fn run_state(
            &self,
            db: &FakeDb,
            run_id: &str,
        ) -> Result<Option<RunState>, RunStoreError> {
            if run_id.is_empty() {
                return Err(RunStoreError {
                    run_id: run_id.into(),
                    source: "no id".into(),
                });
            }
            Ok(db.runs.get(run_id).cloned())
        }

        async fn queue_state(
            &self,
            db: &FakeDb,
            run_id: &str,
        ) -> Result<Option<QueueState>, RunStoreError> {
            Ok(db.queue.get(run_id).cloned())
        }

        async fn events(&self, db: &FakeDb, run_id: &str) -> Result<Vec<RunEvent>, RunStoreError> {
            Ok(db.events.get(run_id).cloned().unwrap_or_default())
        }
    }

    /// The port is object-safe and a domain holds it as `Arc<dyn RunStore<Db>>`;
    /// the read goes through the caller's connection.
    #[tokio::test]
    async fn a_domain_reads_through_the_trait_object_on_its_connection() {
        let store: Arc<dyn RunStore<FakeDb>> = Arc::new(Reading);
        let mut db = FakeDb::default();
        db.runs.insert(
            "r1".into(),
            RunState {
                task_status: Some("failed".into()),
                error_message: Some("gave up".into()),
                answer: None,
            },
        );
        db.events.insert(
            "r1".into(),
            vec![RunEvent {
                event_type: "app_function_completed".into(),
                payload: serde_json::json!({ "invocation_id": "x" }),
            }],
        );
        let run = store.run_state(&db, "r1").await.unwrap().unwrap();
        assert_eq!(run.task_status.as_deref(), Some("failed"));
        assert!(store.run_state(&db, "r2").await.unwrap().is_none());
        assert!(store.queue_state(&db, "r1").await.unwrap().is_none());
        let events = store.events(&db, "r1").await.unwrap();
        assert_eq!(events[0].event_type, "app_function_completed");
        assert!(store.events(&db, "r2").await.unwrap().is_empty());
    }

    /// A refusal names the run and keeps the adapter's error as its source.
    #[tokio::test]
    async fn a_refusal_names_the_run_and_keeps_its_source() {
        let err = Reading.run_state(&FakeDb::default(), "").await.unwrap_err();
        assert_eq!(err.to_string(), "could not read run : no id");
        assert!(std::error::Error::source(&err).is_some());
    }

    /// Only a waiting or claimed entry holds the run.
    #[test]
    fn only_queued_and_claimed_hold_the_run() {
        for (status, held) in [
            ("queued", true),
            ("claimed", true),
            ("done", false),
            ("failed", false),
            ("cancelled", false),
        ] {
            let q = QueueState {
                queue_status: status.into(),
            };
            assert_eq!(q.is_held(), held, "{status}");
        }
    }
}
