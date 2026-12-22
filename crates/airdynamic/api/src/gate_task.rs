//! The replay gate's task, `airdynamic_gate` (plan 5, Call 65): queued by a publish for the
//! build it pointed staging at, it replays that build over the world's recent history and
//! records the verdict with [`crate::builds::record_gate`].
//!
//! [`GateExecutor`] runs it: [`crate::gate_replay::replay`], then the report through
//! `record_gate`, and the task is done, whether the gate passed or failed: a module's fault is
//! the build's verdict, not the task's failure. Only an outage fails the task, its text
//! starting [`RETRYABLE`], which [`gate_policy`] retries, as it retries an old worker's
//! refusal of a kind it does not know (`no_custom_executor`, during a rolling deploy).
//!
//! A gate that panics records a failed verdict ([`COULD_NOT_RUN`]) before it fails the task,
//! so its build never reads as pending for good. A gate whose build is gone records nothing:
//! there is no row. A gate whose retries all run out records nothing either: the task is not
//! told which attempt it is (`TaskAssignment` carries no attempt count), so the build stays
//! pending, and the promote refusal and `oxyc airdynamic builds` say to publish again.

use crate::gate_replay::{GatePorts, GateStop, replay};
use crate::score_task::RETRYABLE;
use crate::{HostModuleRunner, PostgresDefinitionStore, SemanticStageReader, SystemClock};
use agentic_core::airconductor::ExecutingTask;
use agentic_core::delegation::{
    BackoffStrategy, RetryPolicy, TaskAssignment, TaskOutcome, TaskPolicy, TaskSpec,
};
use agentic_core::run_queue::{NewRootRun, RunQueue, RunQueueError};
use agentic_core::task_executor::{TaskExecutor, no_custom_executor, until_cancelled};
use agentic_core::task_queue::{DedupeKey, Enqueued};
use futures::FutureExt;
use oxy_airdynamic::gate::{GateFailure, GateReport};
use oxy_surface_core::airdynamic_seam::WorldModuleHost;
use oxy_surface_core::decision_ports::WorkspaceSemantics;
use sea_orm::{DatabaseConnection, DatabaseTransaction};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

/// The gate's `TaskSpec::Custom` kind, and its run's `source_type`: a stored contract,
/// spelled once in the kernel so the pipeline's root-retry opt-in can name it.
pub const AIRDYNAMIC_GATE_SOURCE_TYPE: &str = agentic_core::task_kind::AIRDYNAMIC_GATE_SOURCE_TYPE;

/// One gate run: the build of `world` to replay.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatePayload {
    pub workspace_id: Uuid,
    pub world: String,
    pub build: Uuid,
}

/// Queues the gate of `p.build` as a root run, through the caller's transaction `txn` (the
/// publish's, beside its staging pointer), so the pointer and the gate land together or not
/// at all. Neither begins nor commits.
///
/// Keyed on (workspace, world, build): while one gate of the build is live, another joins it,
/// and the queue removes this call's run row through `txn`, so the caller commits either way.
pub async fn enqueue_gate(
    txn: &DatabaseTransaction,
    queue: &dyn RunQueue<DatabaseTransaction>,
    p: &GatePayload,
) -> Result<Enqueued, RunQueueError> {
    let run_id = Uuid::now_v7().to_string();
    let payload = serde_json::to_value(p).map_err(|e| RunQueueError {
        run_id: run_id.clone(),
        source: Box::new(e),
    })?;
    let spec = TaskSpec::Custom {
        kind: AIRDYNAMIC_GATE_SOURCE_TYPE.to_string(),
        payload,
    };
    let (ws, build) = (p.workspace_id.to_string(), p.build.to_string());
    let key = DedupeKey::for_spec(&spec, &[&ws, &p.world, &build]);
    let run = NewRootRun {
        run_id,
        workspace_id: p.workspace_id,
        name: format!("airdynamic gate · {}", p.world),
        source_type: AIRDYNAMIC_GATE_SOURCE_TYPE.to_string(),
        metadata: Some(serde_json::json!({
            "workspace_id": p.workspace_id,
            "world": p.world,
            "build": p.build,
        })),
        spec,
        policy: Some(gate_policy()),
    };
    queue.submit_root_once(txn, run, &key).await
}

/// S8's backoff (six retries, 30 s doubling to 600 s) of an outage ([`RETRYABLE`]) or an old
/// worker's refusal of the kind (`no_custom_executor`), and of nothing else.
pub fn gate_policy() -> TaskPolicy {
    TaskPolicy {
        retry: Some(RetryPolicy {
            max_retries: 6,
            backoff: BackoffStrategy::Exponential {
                initial_delay_ms: 30_000,
                max_delay_ms: 600_000,
            },
            retry_on: vec![
                RETRYABLE.to_string(),
                no_custom_executor(AIRDYNAMIC_GATE_SOURCE_TYPE),
            ],
        }),
        fallback_targets: Vec::new(),
    }
}

/// The production ports of a gate: Postgres for the build and the definition, the workspace's
/// semantic model in system mode, the module runner over `world_host` and the system clock.
/// With `None` a gate records no verdict and the queue retries it until its retries run out;
/// both production entry points hand a host in.
pub fn production_gate_ports(
    db: DatabaseConnection,
    semantics: Arc<dyn WorkspaceSemantics>,
    world_host: Option<Arc<dyn WorldModuleHost>>,
) -> GatePorts {
    GatePorts {
        definitions: Arc::new(PostgresDefinitionStore::new(db.clone())),
        semantic: Arc::new(SemanticStageReader::new(db.clone(), semantics)),
        module: HostModuleRunner::new(world_host),
        clock: Arc::new(SystemClock),
        db,
    }
}

/// Runs `airdynamic_gate` tasks over its ports.
pub struct GateExecutor {
    ports: GatePorts,
}

impl GateExecutor {
    pub fn new(ports: GatePorts) -> Self {
        Self { ports }
    }
}

fn payload_of(spec: &TaskSpec) -> Result<GatePayload, String> {
    match spec {
        TaskSpec::Custom { kind, payload } if kind == AIRDYNAMIC_GATE_SOURCE_TYPE => {
            serde_json::from_value(payload.clone())
                .map_err(|e| format!("airdynamic_gate payload: {e}"))
        }
        other => Err(format!("not an airdynamic_gate task: {other:?}")),
    }
}

/// How the verdict of a gate that could not judge its build starts.
pub const COULD_NOT_RUN: &str = "the gate could not run";

/// One attempt: the replay and its verdict recorded, logged under the workspace, world, build
/// and task run id.
async fn gate(ports: GatePorts, p: GatePayload, task_run: String) -> TaskOutcome {
    let run = std::panic::AssertUnwindSafe(replay(&ports, &p))
        .catch_unwind()
        .await;
    match run {
        Ok(Ok(report)) => recorded(&ports, &p, &task_run, report).await,
        Ok(Err(stop)) => stopped(&p, &task_run, stop),
        Err(_) => panicked(&ports, &p, &task_run).await,
    }
}

/// A replay that ended with no verdict: an outage the queue retries, or no build to judge.
fn stopped(p: &GatePayload, task_run: &str, stop: GateStop) -> TaskOutcome {
    let (ws, world, build) = (p.workspace_id, &p.world, p.build);
    match stop {
        GateStop::Retry(why) => {
            tracing::warn!(workspace = %ws, %world, %build, %task_run, error = %why, "airdynamic gate could not run");
            TaskOutcome::Failed(format!("{RETRYABLE}: {why}"))
        }
        GateStop::NoBuild => TaskOutcome::Failed(format!("no build {build} of world {world}")),
    }
}

/// A replay that panicked: a failed verdict, so the build does not read as pending, and a
/// failed task, which the queue does not retry.
async fn panicked(ports: &GatePorts, p: &GatePayload, task_run: &str) -> TaskOutcome {
    let (ws, world, build) = (p.workspace_id, &p.world, p.build);
    tracing::error!(workspace = %ws, %world, %build, %task_run, "airdynamic gate panicked");
    let why = format!("{COULD_NOT_RUN}: it stopped unexpectedly (the server log has why)");
    let report = GateReport::of(
        ports.clock.now_us(),
        [0, 0],
        0,
        vec![GateFailure::new("gate", why)],
    );
    if let Err(e) = crate::builds::record_gate(&ports.db, build, &report).await {
        tracing::warn!(workspace = %ws, %world, %build, %task_run, error = %e, "airdynamic gate could not record its verdict");
    }
    TaskOutcome::Failed("the gate panicked; the server log has why".into())
}

/// The verdict written on the build; the task is done whichever it is.
async fn recorded(
    ports: &GatePorts,
    p: &GatePayload,
    task_run: &str,
    report: GateReport,
) -> TaskOutcome {
    let (ws, world, build) = (p.workspace_id, &p.world, p.build);
    if let Err(e) = crate::builds::record_gate(&ports.db, build, &report).await {
        tracing::warn!(workspace = %ws, %world, %build, %task_run, error = %e, "airdynamic gate could not record its verdict");
        return TaskOutcome::Failed(format!(
            "{RETRYABLE}: record the gate: database unavailable"
        ));
    }
    let failures = report.failures.len();
    tracing::info!(workspace = %ws, %world, %build, %task_run, passed = report.passed, failures, "airdynamic gate recorded");
    TaskOutcome::Done {
        answer: match report.passed {
            true => format!("build {build} of {world} passed the gate"),
            false => format!("build {build} of {world} failed the gate ({failures} failures)"),
        },
        metadata: Some(serde_json::json!({
            "workspace_id": ws, "world": world, "build": build, "passed": report.passed,
        })),
    }
}

#[async_trait::async_trait]
impl TaskExecutor for GateExecutor {
    async fn execute(&self, a: TaskAssignment) -> Result<ExecutingTask, String> {
        let payload = payload_of(&a.spec)?;
        let (event_tx, events) = mpsc::channel(1);
        let (outcome_tx, outcomes) = mpsc::channel(1);
        let ports = self.ports.clone();
        let cancel = CancellationToken::new();
        let stop = cancel.clone();
        tokio::spawn(async move {
            // A gate dropped at a stop records nothing; the module call in flight is stopped
            // by its own watchdog at the time limit.
            let outcome = until_cancelled(&stop, gate(ports, payload, a.run_id)).await;
            let _ = outcome_tx.send(outcome).await;
            // Held until the outcome is sent, as the score task does.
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

#[cfg(test)]
mod tests {
    use super::*;

    fn retries(why: &str) -> bool {
        let state = oxy_airconductor::crud::RetryState {
            retry: gate_policy().retry,
            spent: 0,
        };
        state.next_delay(why).is_some()
    }

    /// During a rolling deploy (or after a rollback) an old worker claims the gate and fails it
    /// as a kind it has no executor for; the retry lands it on a worker that has one.
    #[test]
    fn gate_policy_retries_an_old_workers_refusal() {
        let retry = gate_policy().retry.expect("a retry policy");
        assert!(
            retry
                .retry_on
                .contains(&no_custom_executor(AIRDYNAMIC_GATE_SOURCE_TYPE)),
            "{:?}",
            retry.retry_on
        );
        assert!(retries(&no_custom_executor(AIRDYNAMIC_GATE_SOURCE_TYPE)));
        assert!(retries(&format!(
            "{RETRYABLE}: observe: unavailable: no isolate"
        )));
        assert!(!retries("no build 1 of world toy"));
        assert!(!retries(&no_custom_executor("airdynamic_score")));
        assert_eq!(retry.max_retries, 6);
    }

    #[test]
    fn the_kind_is_the_kernels() {
        assert_eq!(AIRDYNAMIC_GATE_SOURCE_TYPE, "airdynamic_gate");
    }
}
