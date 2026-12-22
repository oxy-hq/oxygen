//! The `RunQueue` port (domain R2): how a domain queues a run of its own
//! without depending on the runtime that drains the queue.
//!
//! A queued case (`internal-docs/crate-tiers.md`, "A domain queues through the
//! kernel") is one `agentic_runs` row plus
//! its root `agentic_task_queue` row, written together. Those tables are the
//! runtime's (`agentic_runtime::crud::{insert_run, enqueue_task}`), so a domain
//! that called them directly held a domain → infra edge. It now names this
//! trait, and `agentic_runtime::run_queue::DurableRunQueue` implements it.
//!
//! **The transaction is the caller's.** The trait is generic over `Tx`, the
//! handle both writes join, so this crate names no database library and stays
//! a leaf. The domain picks `Tx` (a `sea_orm::DatabaseTransaction` today),
//! opens it, and commits it, so the run and its task land atomically, beside
//! any rows of the domain's own in the same transaction.

use crate::delegation::{TaskPolicy, TaskSpec};
use crate::task_queue::{DedupeKey, Enqueued};
use uuid::Uuid;

/// A run a domain asks the runtime to execute: its `agentic_runs` row and its
/// one root task.
///
/// The root task's id is the run id, it has no parent, and it is on the
/// **global** queue (no in-process coordinator owns it; the global-run driver
/// claims it). That is what every domain-queued run is today; a run an HTTP
/// request drives itself is not queued through this port.
#[derive(Debug, Clone)]
pub struct NewRootRun {
    /// The run id, which is also the root task's id.
    pub run_id: String,
    /// The workspace the run belongs to.
    pub workspace_id: Uuid,
    /// What the run is called in the Orchestrator Dashboard (the row's
    /// `question` column).
    pub name: String,
    /// The run's `source_type`: which renderer and which retention rules apply.
    pub source_type: String,
    /// The run's `metadata` JSON (e.g. `trigger`).
    pub metadata: Option<serde_json::Value>,
    /// What the root task executes.
    pub spec: TaskSpec,
    /// The root task's retry policy; `None` means a failure is terminal.
    pub policy: Option<TaskPolicy>,
}

/// A root task put back on the queue for a run whose row already exists: a
/// re-run of a check that ended failed or cancelled (domain R7). Same task id
/// as the run id, no parent, the global queue, as [`NewRootRun`].
#[derive(Debug, Clone)]
pub struct RequeuedRoot {
    /// The run id, which is also the root task's id.
    pub run_id: String,
    /// What the root task executes.
    pub spec: TaskSpec,
    /// The root task's retry policy; `None` means a failure is terminal.
    pub policy: Option<TaskPolicy>,
}

/// Why a run could not be queued. The adapter's own error (a `sea_orm::DbErr`
/// today) is the source, so a caller that cares can downcast it.
#[derive(Debug, thiserror::Error)]
#[error("could not queue run {run_id}: {source}")]
pub struct RunQueueError {
    pub run_id: String,
    #[source]
    pub source: Box<dyn std::error::Error + Send + Sync + 'static>,
}

/// Queue a domain's run, inside the caller's transaction `Tx`.
///
/// Implemented once, in `agentic-runtime`, and handed to the domain by the
/// composition root as a required value. Implement it for a transaction type
/// only, never for a bare connection: the two writes must share one.
#[async_trait::async_trait]
pub trait RunQueue<Tx: Sync>: Send + Sync {
    /// Write the run row, then its root task (the queue row references the
    /// run), both through `tx`. Nothing is visible until the caller commits.
    async fn submit_root(&self, tx: &Tx, run: NewRootRun) -> Result<(), RunQueueError>;

    /// [`submit_root`](Self::submit_root) at most once per `key` while its task
    /// is live (`queued` or `claimed`): if a live task already holds the key,
    /// nothing is queued, the run row this call wrote is removed through `tx`,
    /// and the answer is [`Enqueued::Joined`] with the live task's ids. The key
    /// stops holding once that task ends, so a later submit queues again.
    /// A key built for another spec kind than `run.spec`'s is refused. On
    /// `Err` the caller should roll back `tx`. No
    /// default: one that ignored the key would run the work twice.
    async fn submit_root_once(
        &self,
        tx: &Tx,
        run: NewRootRun,
        key: &DedupeKey,
    ) -> Result<Enqueued, RunQueueError>;

    /// Queue the root task again for a run whose row already exists, through
    /// `tx`. The task upserts by id, so a stale terminal task is replaced.
    async fn resubmit_root(&self, tx: &Tx, root: RequeuedRoot) -> Result<(), RunQueueError>;

    /// Stop every queued (not yet claimed) task of `run_id` from being
    /// claimed, through `tx`. A claimed task is left to finish. Returns how
    /// many were cancelled.
    async fn cancel_queued(&self, tx: &Tx, run_id: &str) -> Result<u64, RunQueueError>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// A transaction stand-in: what was written through it.
    #[derive(Default)]
    struct FakeTx(Mutex<Vec<String>>);

    struct Recording;

    #[async_trait::async_trait]
    impl RunQueue<FakeTx> for Recording {
        async fn submit_root(&self, tx: &FakeTx, run: NewRootRun) -> Result<(), RunQueueError> {
            if run.source_type.is_empty() {
                return Err(RunQueueError {
                    run_id: run.run_id,
                    source: "no source type".into(),
                });
            }
            tx.0.lock().unwrap().push(run.run_id);
            Ok(())
        }

        async fn submit_root_once(
            &self,
            tx: &FakeTx,
            run: NewRootRun,
            _key: &DedupeKey,
        ) -> Result<Enqueued, RunQueueError> {
            self.submit_root(tx, run).await?;
            Ok(Enqueued::Queued)
        }

        async fn resubmit_root(
            &self,
            tx: &FakeTx,
            root: RequeuedRoot,
        ) -> Result<(), RunQueueError> {
            tx.0.lock().unwrap().push(format!("again:{}", root.run_id));
            Ok(())
        }

        async fn cancel_queued(&self, tx: &FakeTx, run_id: &str) -> Result<u64, RunQueueError> {
            tx.0.lock().unwrap().push(format!("cancel:{run_id}"));
            Ok(1)
        }
    }

    fn run(source_type: &str) -> NewRootRun {
        NewRootRun {
            run_id: "r1".into(),
            workspace_id: Uuid::nil(),
            name: "n".into(),
            source_type: source_type.into(),
            metadata: None,
            spec: TaskSpec::Custom {
                kind: "k".into(),
                payload: serde_json::Value::Null,
            },
            policy: None,
        }
    }

    /// The port is object-safe and a domain holds it as `Arc<dyn RunQueue<Tx>>`;
    /// the write goes through the caller's transaction.
    #[tokio::test]
    async fn a_domain_queues_through_the_trait_object_in_its_transaction() {
        let queue: Arc<dyn RunQueue<FakeTx>> = Arc::new(Recording);
        let tx = FakeTx::default();
        queue.submit_root(&tx, run("kind")).await.unwrap();
        assert_eq!(*tx.0.lock().unwrap(), vec!["r1".to_string()]);
    }

    /// The keyed submit goes through the caller's transaction and answers
    /// `Queued`.
    #[tokio::test]
    async fn a_keyed_submit_goes_through_the_callers_transaction() {
        let queue: Arc<dyn RunQueue<FakeTx>> = Arc::new(Recording);
        let tx = FakeTx::default();
        let r = run("kind");
        let key = DedupeKey::for_spec(&r.spec, &["a"]);
        let out = queue.submit_root_once(&tx, r, &key).await.unwrap();
        assert_eq!(out, Enqueued::Queued);
        assert_eq!(*tx.0.lock().unwrap(), vec!["r1".to_string()]);
    }

    /// The re-queue and the cancel go through the caller's transaction too.
    #[tokio::test]
    async fn a_requeue_and_a_cancel_go_through_the_callers_transaction() {
        let queue: Arc<dyn RunQueue<FakeTx>> = Arc::new(Recording);
        let tx = FakeTx::default();
        queue
            .resubmit_root(
                &tx,
                RequeuedRoot {
                    run_id: "r1".into(),
                    spec: run("kind").spec,
                    policy: None,
                },
            )
            .await
            .unwrap();
        assert_eq!(queue.cancel_queued(&tx, "r2").await.unwrap(), 1);
        assert_eq!(
            *tx.0.lock().unwrap(),
            vec!["again:r1".to_string(), "cancel:r2".to_string()]
        );
    }

    /// A refusal names the run and keeps the adapter's error as its source.
    #[tokio::test]
    async fn a_refusal_names_the_run_and_keeps_its_source() {
        let tx = FakeTx::default();
        let err = Recording.submit_root(&tx, run("")).await.unwrap_err();
        assert_eq!(err.run_id, "r1");
        assert_eq!(err.to_string(), "could not queue run r1: no source type");
        assert!(std::error::Error::source(&err).is_some());
        assert!(tx.0.lock().unwrap().is_empty());
    }
}
