//! The `airdynamic_score` task (design §11.2): one queued score run of one world, on the
//! durable task queue as a root `TaskSpec::Custom`.
//!
//! [`enqueue_score`] writes the task and its `agentic_runs` row (the queue drives only a root
//! with one) and nothing of Airdynamic's own: the run id the rows carry is minted by
//! `PostgresRunLedger::claim` when the task runs. [`ScoreExecutor`] runs the world once per
//! claim with [`run_world`]; it never retries in process, so every attempt is a new claim and
//! a new stamp, and the store's write time is the ledger's (no adapter reads a clock).
//!
//! **Retry is the queue's, by the failure text.** The task carries [`score_policy`], whose
//! `retry_on` matches [`RETRYABLE`]; a [`RunError::retryable`] failure starts with it, and any
//! other does not. The queue honours a root task's policy only for the kinds the pipeline
//! opts in (`agentic_pipeline::recovery`, `retries_failed_root`), which lists this one.
//!
//! **The lease outlives a failure.** A run that fails before advancing keeps its lease until
//! it expires ([`crate::LEASE_SECS`], no release call), so each retry before then fails `Busy`,
//! which is retryable; S8's backoff (30 s doubling to 600 s, six retries, 1 530 s in all)
//! outlasts the 900 s lease, so the last retries claim it.

use crate::{
    HostModuleRunner, LiveAirhouse, LiveAirhouseStore, PostgresDefinitionStore, PostgresEffectSink,
    PostgresModelRegistry, PostgresRunLedger, SemanticStageReader, SystemClock,
};
use agentic_core::airconductor::{ExecutingTask, TaskScope};
use agentic_core::delegation::{
    BackoffStrategy, RetryPolicy, TaskAssignment, TaskOutcome, TaskPolicy, TaskSpec,
};
use agentic_core::task_executor::{TaskExecutor, until_cancelled};
use agentic_core::task_queue::{DedupeKey, Enqueued, NewTask, TaskQueue};
use futures::FutureExt;
use oxy_airdynamic::ports::Ports;
use oxy_airdynamic::ports::control::ScoreJob;
use oxy_airdynamic::run::run_world;
use oxy_airdynamic::run_error::RunError;
use oxy_airdynamic_wire::codes::WorldKind;
use oxy_surface_core::airdynamic_seam::WorldModuleHost;
use oxy_surface_core::decision_ports::WorkspaceSemantics;
use sea_orm::{DatabaseConnection, DatabaseTransaction, TransactionTrait};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

/// The task's `Custom` kind and its run's `source_type`: a stored contract, spelled once in
/// the kernel so the pipeline's root-retry opt-in can name it.
pub const AIRDYNAMIC_SCORE_KIND: &str = agentic_core::task_kind::AIRDYNAMIC_SCORE_SOURCE_TYPE;

/// What a retryable failure's text starts with, and the policy's only `retry_on` pattern.
pub const RETRYABLE: &str = "airdynamic:retryable";

/// One score run's request, the task's payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScorePayload {
    pub workspace_id: Uuid,
    pub world: String,
    /// A rescore: the window's `from`, in grain steps.
    pub force_from: Option<i64>,
}

/// Plan ruling S8: six retries, 30 s doubling to 600 s, of a retryable failure only.
pub fn score_policy() -> TaskPolicy {
    TaskPolicy {
        retry: Some(RetryPolicy {
            max_retries: 6,
            backoff: BackoffStrategy::Exponential {
                initial_delay_ms: 30_000,
                max_delay_ms: 600_000,
            },
            retry_on: vec![RETRYABLE.to_string()],
        }),
        fallback_targets: Vec::new(),
    }
}

/// The task's failure text: `airdynamic:retryable: <error>` when the queue should retry it,
/// else the error alone.
pub fn failure_message(e: &RunError) -> String {
    match e.retryable() {
        true => format!("{RETRYABLE}: {e}"),
        false => e.to_string(),
    }
}

/// The production ports of a score run: the Postgres control plane, the workspace's Airhouse,
/// its semantic model in system mode, the host module runner over `world_host` (V8; `None`
/// refuses every module call) and the system clock.
pub fn production_ports(
    db: DatabaseConnection,
    semantics: Arc<dyn WorkspaceSemantics>,
    world_host: Option<Arc<dyn WorldModuleHost>>,
) -> Ports {
    Ports {
        store: Arc::new(LiveAirhouseStore::new(Arc::new(LiveAirhouse))),
        semantic: Arc::new(SemanticStageReader::new(db.clone(), semantics)),
        module: Arc::new(HostModuleRunner::new(world_host)),
        definitions: Arc::new(PostgresDefinitionStore::new(db.clone())),
        ledger: Arc::new(PostgresRunLedger::new(db.clone())),
        effects: Arc::new(PostgresEffectSink::new(db.clone())),
        registry: Arc::new(PostgresModelRegistry::new(db)),
        clock: Arc::new(SystemClock),
    }
}

/// Runs `airdynamic_score` tasks over `ports`.
pub struct ScoreExecutor {
    ports: Ports,
}

impl ScoreExecutor {
    pub fn new(ports: Ports) -> Self {
        Self { ports }
    }
}

fn payload_of(spec: &TaskSpec) -> Result<ScorePayload, String> {
    match spec {
        TaskSpec::Custom { kind, payload } if kind == AIRDYNAMIC_SCORE_KIND => {
            serde_json::from_value(payload.clone())
                .map_err(|e| format!("airdynamic_score payload: {e}"))
        }
        other => Err(format!("not an airdynamic_score task: {other:?}")),
    }
}

/// One attempt: the run, its outcome logged under the workspace, world and task run id
/// (`run_world` does not return the ledger's run id; the ledger's rows carry it).
async fn score(ports: Ports, p: ScorePayload, task_run: String) -> TaskOutcome {
    let job = ScoreJob {
        workspace_id: p.workspace_id,
        world: Arc::from(p.world.as_str()),
        world_kind: WorldKind::Real,
        force_from: p.force_from,
    };
    let (ws, world) = (p.workspace_id, &p.world);
    let run = std::panic::AssertUnwindSafe(run_world(&ports, &job))
        .catch_unwind()
        .await;
    match run {
        Ok(Ok(stamp)) => {
            tracing::info!(workspace = %ws, %world, %task_run, revision = %stamp.revision, "airdynamic score run committed");
            TaskOutcome::Done {
                answer: format!("scored world {world}"),
                metadata: Some(serde_json::json!({ "workspace_id": ws, "world": world })),
            }
        }
        Ok(Err(e)) => {
            let why = failure_message(&e);
            tracing::warn!(workspace = %ws, %world, %task_run, retryable = e.retryable(), error = %e, "airdynamic score run failed");
            TaskOutcome::Failed(why)
        }
        Err(_) => {
            tracing::error!(workspace = %ws, %world, %task_run, "airdynamic score run panicked");
            TaskOutcome::Failed("the score run panicked; the server log has why".into())
        }
    }
}

#[async_trait::async_trait]
impl TaskExecutor for ScoreExecutor {
    async fn execute(&self, a: TaskAssignment) -> Result<ExecutingTask, String> {
        let payload = payload_of(&a.spec)?;
        let (event_tx, events) = mpsc::channel(1);
        let (outcome_tx, outcomes) = mpsc::channel(1);
        let ports = self.ports.clone();
        let cancel = CancellationToken::new();
        let stop = cancel.clone();
        tokio::spawn(async move {
            // A run dropped at a stop is a run that failed where it was. Before its commit
            // nothing of it counts; after it, its rows stay and the next run appends nothing
            // new, as after a `record_checks` error (`oxy_airdynamic::run`). Its lease runs
            // out by itself (the module doc).
            let outcome = until_cancelled(&stop, score(ports, payload, a.run_id)).await;
            let _ = outcome_tx.send(outcome).await;
            // Held until the outcome is sent: the task emits no events, and a closed event
            // channel must not read as the task's end before its outcome.
            drop(event_tx);
        });
        Ok(ExecutingTask {
            events,
            outcomes,
            cancel,
            answers: None,
        })
    }
}

/// Queues one score run of `p.world` as a root task with [`score_policy`], beside its
/// `agentic_runs` row, in one transaction, and returns the task id (also the queue run's id).
/// No Airdynamic run row is written: the ledger mints the run id at claim.
///
/// Idempotent per request: the task holds the dedupe key (workspace, world, `force_from`), so
/// while one is queued or running, the same request (a cron fire on two replicas, a rescore
/// pressed twice) joins it, rolls back its own run row and returns the live task's id. A
/// different `force_from` queues its own task, and the lease runs the two one after the other.
pub async fn enqueue_score(
    db: &DatabaseConnection,
    queue: &dyn TaskQueue<DatabaseTransaction>,
    p: &ScorePayload,
) -> Result<String, String> {
    let task_id = Uuid::now_v7().to_string();
    let spec = TaskSpec::Custom {
        kind: AIRDYNAMIC_SCORE_KIND.to_string(),
        payload: serde_json::to_value(p).map_err(|e| format!("encode payload: {e}"))?,
    };
    let policy = score_policy();
    let txn = db.begin().await.map_err(|e| format!("begin: {e}"))?;
    agentic_runtime::crud::insert_run(
        &txn,
        &task_id,
        &format!("airdynamic score · {}", p.world),
        None,
        AIRDYNAMIC_SCORE_KIND,
        Some(serde_json::json!({ "workspace_id": p.workspace_id, "world": p.world })),
        p.workspace_id,
    )
    .await
    .map_err(|e| format!("register the score run: {e}"))?;
    let task = NewTask {
        task_id: &task_id,
        run_id: &task_id,
        parent_task_id: None,
        spec: &spec,
        policy: Some(&policy),
        scope: TaskScope::Global,
        available_at: None,
    };
    let from = p
        .force_from
        .map_or_else(|| "-".to_string(), |f| f.to_string());
    let ws = p.workspace_id.to_string();
    let key = DedupeKey::for_spec(&spec, &[&ws, &p.world, &from]);
    let queued = queue
        .enqueue_once(&txn, task, &key)
        .await
        .map_err(|e| format!("enqueue the score run: {}", e.source))?;
    match queued {
        Enqueued::Queued => {
            txn.commit().await.map_err(|e| format!("commit: {e}"))?;
            Ok(task_id)
        }
        // Dropping the transaction rolls back this call's run row.
        Enqueued::Joined { task_id, .. } => Ok(task_id),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxy_airdynamic::ports::PortError;
    use oxy_airdynamic::ports::control::{
        AdvanceOutcome, Claim, ClaimOutcome, RunLedger, StampOutcome,
    };
    use oxy_airdynamic::ports::store::RunRef;
    use oxy_airdynamic::rows::CheckSummary;
    use oxy_airlayer_compat::MetricTreeRunner;
    use std::sync::atomic::{AtomicBool, Ordering};
    use tokio::sync::Notify;

    #[test]
    fn retryable_errors_carry_the_prefix() {
        let busy = RunError::Busy { retry_after_us: 5 };
        assert_eq!(
            failure_message(&busy),
            "airdynamic:retryable: another run holds the lease; retry in 5us"
        );
        let down = RunError::Port(PortError::Unavailable("db".into()));
        assert!(failure_message(&down).starts_with(RETRYABLE));
        let no_build = RunError::NoBuild {
            world: Arc::from("w"),
        };
        assert!(!failure_message(&no_build).contains(RETRYABLE));
        let refused = RunError::Port(PortError::Refused("no Airhouse".into()));
        assert_eq!(failure_message(&refused), "refused: no Airhouse");
    }

    /// How long a wait in a paused-clock test may last, in the test's own time.
    const WAIT: std::time::Duration = std::time::Duration::from_secs(60);

    /// Sets its flag when the work holding it is dropped.
    struct Dropped(Arc<AtomicBool>);

    impl Drop for Dropped {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    /// A ledger whose claim never answers: it says it was reached, then waits for ever, as a
    /// statement that hangs does. A run reaches nothing past its claim.
    struct NeverClaims {
        reached: Arc<Notify>,
        dropped: Arc<AtomicBool>,
    }

    #[async_trait::async_trait]
    impl RunLedger for NeverClaims {
        async fn claim(&self, _: &ScoreJob) -> Result<ClaimOutcome, PortError> {
            let _dropped = Dropped(self.dropped.clone());
            self.reached.notify_one();
            std::future::pending().await
        }

        async fn advance(
            &self,
            _: &ScoreJob,
            _: &Claim,
            _: i64,
        ) -> Result<AdvanceOutcome, PortError> {
            unreachable!("the run never gets past its claim")
        }

        async fn stamp(&self, _: &ScoreJob, _: &Claim, _: i64) -> Result<StampOutcome, PortError> {
            unreachable!("the run never gets past its claim")
        }

        async fn record_checks(&self, _: &RunRef, _: &CheckSummary) -> Result<(), PortError> {
            unreachable!("the run never gets past its claim")
        }
    }

    struct NoSemantics;

    #[async_trait::async_trait]
    impl WorkspaceSemantics for NoSemantics {
        async fn system_runner(
            &self,
            _: &DatabaseConnection,
            _: Uuid,
        ) -> Result<Arc<dyn MetricTreeRunner>, String> {
            Err("the run never gets past its claim".into())
        }
    }

    /// The token the executor hands back is the one its run watches: firing it ends a run
    /// that would never end by itself, as `Cancelled`, and the run is gone, not left going
    /// with nobody reading it. The clock is paused, so the bound on each wait is exact: it
    /// runs out only when nothing is left that could end the wait.
    #[tokio::test(start_paused = true)]
    async fn cancelling_the_task_stops_the_run_and_reports_cancelled() {
        let reached = Arc::new(Notify::new());
        let dropped = Arc::new(AtomicBool::new(false));
        let executor = ScoreExecutor::new(Ports {
            ledger: Arc::new(NeverClaims {
                reached: reached.clone(),
                dropped: dropped.clone(),
            }),
            // Never queried: the run hangs at its claim, the first thing it does.
            ..production_ports(DatabaseConnection::default(), Arc::new(NoSemantics), None)
        });
        let payload = ScorePayload {
            workspace_id: Uuid::from_u128(1),
            world: "w".to_string(),
            force_from: None,
        };
        let assignment = TaskAssignment {
            task_id: "t".to_string(),
            parent_task_id: None,
            run_id: "r".to_string(),
            spec: TaskSpec::Custom {
                kind: AIRDYNAMIC_SCORE_KIND.to_string(),
                payload: serde_json::to_value(&payload).unwrap(),
            },
            policy: None,
            claim_epoch: agentic_core::NO_CLAIM,
        };
        let mut running = executor.execute(assignment).await.expect("the task starts");

        // The run is going, and only a stop will end it.
        tokio::time::timeout(WAIT, reached.notified())
            .await
            .expect("the run never claimed");
        assert!(!dropped.load(Ordering::SeqCst));
        running.cancel.cancel();

        let outcome = tokio::time::timeout(WAIT, running.outcomes.recv())
            .await
            .expect("the stop did not end the task");
        assert!(
            matches!(outcome, Some(TaskOutcome::Cancelled)),
            "{outcome:?}"
        );
        assert!(dropped.load(Ordering::SeqCst), "the run was not dropped");
    }

    #[test]
    fn the_policy_is_s8() {
        let retry = score_policy().retry.unwrap();
        assert_eq!(retry.max_retries, 6);
        assert_eq!(retry.retry_on, [RETRYABLE]);
        assert!(matches!(
            retry.backoff,
            BackoffStrategy::Exponential {
                initial_delay_ms: 30_000,
                max_delay_ms: 600_000
            }
        ));
    }
}
