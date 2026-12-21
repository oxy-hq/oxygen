//! The `airdynamic_record` task: one queued [`RecordCommand`] from one of Oxygen's own
//! producers (an anomaly monitor, a decision run), recorded into every world compiled at the
//! workspace's promoted revision.
//!
//! The command names a producer and its rows by series; [`route_command`] maps them onto each
//! world's targets, entities and steps, and the rows reach Airhouse through the one writer,
//! [`record_predictions`], as source `oxygen` under `{ app_id: nil, environment: "oxygen" }`.
//! This module never writes `predictions` itself.
//!
//! **A skip is an outcome, not a failure.** A row no world takes (no declaring producer, a
//! grain mismatch, a series the world filters) and a row the writer rejects are counted in the
//! [`RecordReport`], which is the task's outcome. Only a [`RunError`] fails the task, and the
//! failure text is the score task's ([`failure_message`]): the policy retries what it marks
//! `airdynamic:retryable`, the same S8 delays.
//!
//! There is no enqueuer here: producers queue the command under [`AIRDYNAMIC_RECORD_KIND`]
//! with [`record_policy`]. A producer that wants the queue to collapse a live duplicate passes
//! `oxy_airdynamic_wire::command::record_digest` as a part of its `DedupeKey`; the queue's
//! dedupe is live-only, and the writer's idempotency makes a repeat after that harmless.

use crate::record::{call_from, target};
use crate::score_task::failure_message;
use crate::{
    LiveAirhouse, LiveAirhouseStore, PostgresModelRegistry, PostgresRunLedger, SystemClock,
};
use agentic_core::airconductor::ExecutingTask;
use agentic_core::delegation::{
    BackoffStrategy, RetryPolicy, TaskAssignment, TaskOutcome, TaskPolicy, TaskSpec,
};
use agentic_core::task_executor::TaskExecutor;
use futures::FutureExt;
use oxy_airdynamic::ports::control::DefinitionStore;
use oxy_airdynamic::ports::{PortError, RecordPorts};
use oxy_airdynamic::prediction::route::route_command;
use oxy_airdynamic::prediction::{MAX_RECORD_ROWS, record_predictions};
use oxy_airdynamic::rows::ProducerRows;
use oxy_airdynamic::run_error::RunError;
use oxy_airdynamic_wire::codes::PredictionSource;
use oxy_airdynamic_wire::command::{
    RECORD_BACKOFF_INITIAL_MS, RECORD_BACKOFF_MAX_MS, RECORD_MAX_RETRIES, RECORD_RETRYABLE,
    RecordCommand,
};
use sea_orm::DatabaseConnection;
use serde::Serialize;
use std::collections::BTreeMap;
use std::sync::Arc;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// The task's `Custom` kind and its run's `source_type`, spelled once in the kernel so the
/// pipeline's root-retry opt-in can name it. The wire crate spells it too (it cannot name
/// `agentic-core`); a test holds the two equal.
pub const AIRDYNAMIC_RECORD_KIND: &str = agentic_core::task_kind::AIRDYNAMIC_RECORD_SOURCE_TYPE;

/// The environment every record command is written under.
const ENVIRONMENT: &str = "oxygen";

/// The skip reason of a command no world is compiled to take.
const NO_WORLD: &str = "no_world";

/// The retry policy of a record command, from the wire's contract: the score task's S8.
pub fn record_policy() -> TaskPolicy {
    TaskPolicy {
        retry: Some(RetryPolicy {
            max_retries: RECORD_MAX_RETRIES,
            backoff: BackoffStrategy::Exponential {
                initial_delay_ms: RECORD_BACKOFF_INITIAL_MS,
                max_delay_ms: RECORD_BACKOFF_MAX_MS,
            },
            retry_on: vec![RECORD_RETRYABLE.to_string()],
        }),
        fallback_targets: Vec::new(),
    }
}

/// What one command did, the task's outcome. `skipped` counts command rows a world did not
/// take, by reason, summed over worlds; `worlds` counts the worlds that took at least one row.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct RecordReport {
    pub worlds: u32,
    pub accepted: u32,
    pub rejected: u32,
    pub skipped: BTreeMap<&'static str, u32>,
}

/// The writer's ports for a record command: Airhouse, the ledger, the model registry and the
/// system clock.
pub fn production_record_ports(db: DatabaseConnection) -> RecordPorts {
    RecordPorts {
        store: Arc::new(LiveAirhouseStore::new(Arc::new(LiveAirhouse))),
        ledger: Arc::new(PostgresRunLedger::new(db.clone())),
        registry: Arc::new(PostgresModelRegistry::new(db)),
        clock: Arc::new(SystemClock),
    }
}

/// Records `cmd` into every world at the promoted revision, in world-name order, in writer
/// calls of at most [`MAX_RECORD_ROWS`]. No promoted revision, or no world, is `Ok` with
/// every row skipped as `no_world`. A world the revision holds but this binary cannot compile
/// does not block the others: they are written first, then the call fails retryable naming it.
/// `clock_us` is the attempt's clock reading, for the log; the writer stamps its own.
pub async fn record_command(
    ports: &RecordPorts,
    defs: &dyn DefinitionStore,
    cmd: &RecordCommand,
    clock_us: i64,
) -> Result<RecordReport, RunError> {
    let promoted = defs.promoted_worlds(cmd.workspace_id).await?;
    let worlds = &promoted.worlds;
    let mut report = RecordReport::default();
    if worlds.is_empty() && promoted.not_compiled.is_empty() {
        report.skipped.insert(NO_WORLD, cmd.rows.len() as u32);
    }
    for world in worlds {
        let routed = route_command(&world.def, cmd);
        for (_, why) in &routed.skipped {
            *report.skipped.entry(why.as_str()).or_default() += 1;
        }
        if routed.rows.is_empty() {
            continue;
        }
        report.worlds += 1;
        let at = target(cmd.workspace_id, &world.def.name, ENVIRONMENT);
        let call = call_from(&at, world, PredictionSource::Oxygen);
        for part in split(routed.rows) {
            let out = record_predictions(ports, &call, part).await?;
            report.accepted += out.accepted;
            report.rejected += out.rejected.len() as u32;
        }
    }
    if !promoted.not_compiled.is_empty() {
        // After the writes: a retry appends nothing to the compiled worlds (the writer is
        // idempotent per command) and reaches these once a recompile fixes them.
        let names = promoted.not_compiled.join(", ");
        return Err(PortError::Unavailable(format!(
            "worlds not compiled for this binary: {names}; recorded into the others: {report:?}"
        ))
        .into());
    }
    tracing::debug!(
        workspace = %cmd.workspace_id, producer = %cmd.producer, clock_us,
        worlds = report.worlds, accepted = report.accepted, rejected = report.rejected,
        "airdynamic record command routed"
    );
    Ok(report)
}

/// `rows` as runs of at most [`MAX_RECORD_ROWS`], in order. Routed rows carry no features.
fn split(rows: ProducerRows) -> Vec<ProducerRows> {
    split_at(rows, MAX_RECORD_ROWS)
}

fn split_at(rows: ProducerRows, max: usize) -> Vec<ProducerRows> {
    debug_assert!(
        rows.features.is_empty() && rows.feature_available_at.is_empty(),
        "routed rows carry no features, and a split would drop them"
    );
    let n = rows.len();
    if n <= max {
        return vec![rows];
    }
    let width = rows.levels.len();
    (0..n)
        .step_by(max)
        .map(|from| {
            let to = (from + max).min(n);
            ProducerRows {
                producer: rows.producer.clone(),
                target: rows.target[from..to].to_vec(),
                entity: rows.entity[from..to].to_vec(),
                t: rows.t[from..to].to_vec(),
                issued_at: rows.issued_at[from..to].to_vec(),
                model_version: rows.model_version[from..to].to_vec(),
                config_hash: rows.config_hash[from..to].to_vec(),
                levels: rows.levels.clone(),
                q: rows.q[from * width..to * width].to_vec(),
                point: rows.point[from..to].to_vec(),
                prob: rows.prob[from..to].to_vec(),
                epistemic_sd: rows.epistemic_sd[from..to].to_vec(),
                features: BTreeMap::new(),
                feature_available_at: BTreeMap::new(),
            }
        })
        .collect()
}

/// Runs `airdynamic_record` tasks over `ports` and `defs`.
pub struct RecordExecutor {
    ports: RecordPorts,
    defs: Arc<dyn DefinitionStore>,
}

impl RecordExecutor {
    pub fn new(ports: RecordPorts, defs: Arc<dyn DefinitionStore>) -> Self {
        Self { ports, defs }
    }
}

fn payload_of(spec: &TaskSpec) -> Result<RecordCommand, String> {
    match spec {
        TaskSpec::Custom { kind, payload } if kind == AIRDYNAMIC_RECORD_KIND => {
            serde_json::from_value(payload.clone())
                .map_err(|e| format!("airdynamic_record payload: {e}"))
        }
        other => Err(format!("not an airdynamic_record task: {other:?}")),
    }
}

/// One attempt: the command recorded, its report the outcome.
async fn record(
    ports: RecordPorts,
    defs: Arc<dyn DefinitionStore>,
    cmd: RecordCommand,
    task_run: String,
) -> TaskOutcome {
    let clock_us = ports.clock.now_us();
    let run = std::panic::AssertUnwindSafe(record_command(&ports, &*defs, &cmd, clock_us))
        .catch_unwind()
        .await;
    let (ws, producer) = (cmd.workspace_id, &cmd.producer);
    match run {
        Ok(Ok(report)) => {
            tracing::info!(workspace = %ws, %producer, %task_run, ?report, "airdynamic record committed");
            TaskOutcome::Done {
                answer: format!(
                    "recorded {} rows into {} worlds",
                    report.accepted, report.worlds
                ),
                metadata: serde_json::to_value(&report).ok(),
            }
        }
        Ok(Err(e)) => {
            tracing::warn!(workspace = %ws, %producer, %task_run, retryable = e.retryable(), error = %e, "airdynamic record failed");
            TaskOutcome::Failed(failure_message(&e))
        }
        Err(_) => {
            tracing::error!(workspace = %ws, %producer, %task_run, "airdynamic record panicked");
            TaskOutcome::Failed("the record command panicked; the server log has why".into())
        }
    }
}

#[async_trait::async_trait]
impl TaskExecutor for RecordExecutor {
    async fn execute(&self, a: TaskAssignment) -> Result<ExecutingTask, String> {
        let cmd = payload_of(&a.spec)?;
        let (event_tx, events) = mpsc::channel(1);
        let (outcome_tx, outcomes) = mpsc::channel(1);
        let (ports, defs) = (self.ports.clone(), self.defs.clone());
        tokio::spawn(async move {
            let outcome = record(ports, defs, cmd, a.run_id).await;
            let _ = outcome_tx.send(outcome).await;
            // Held until the outcome is sent: a closed event channel must not read as the
            // task's end before its outcome.
            drop(event_tx);
        });
        Ok(ExecutingTask {
            events,
            outcomes,
            cancel: CancellationToken::new(),
            answers: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::score_task::{RETRYABLE, score_policy};
    use oxy_airdynamic::batch::TargetId;
    use oxy_airdynamic::ports::PortError;
    use oxy_airdynamic_wire::command::AIRDYNAMIC_RECORD_KIND as WIRE_KIND;

    fn synthetic(n: usize, width: usize) -> ProducerRows {
        let f = |i: usize| i as f64;
        ProducerRows {
            producer: Arc::from("p"),
            target: (0..n)
                .map(|i| TargetId(Arc::from(format!("t{i}"))))
                .collect(),
            entity: (0..n).map(|i| Arc::from(format!("e{i}"))).collect(),
            t: (0..n as i64).collect(),
            issued_at: (0..n as i64).map(|i| i * 10).collect(),
            model_version: vec![Arc::from("m"); n],
            config_hash: vec![Arc::from("c"); n],
            levels: (1..=width)
                .map(|i| i as f64 / (width as f64 + 1.0))
                .collect(),
            q: (0..n * width).map(f).collect(),
            point: (0..n).map(|i| Some(f(i))).collect(),
            prob: vec![None; n],
            epistemic_sd: vec![None; n],
            features: BTreeMap::new(),
            feature_available_at: BTreeMap::new(),
        }
    }

    #[test]
    fn split_chunks_concatenate_back_to_the_input() {
        let (n, width, max) = (11, 3, 4);
        let whole = synthetic(n, width);
        let parts = split_at(synthetic(n, width), max);
        assert_eq!(
            parts.iter().map(ProducerRows::len).collect::<Vec<_>>(),
            [4, 4, 3]
        );
        let cat = |f: &dyn Fn(&ProducerRows) -> Vec<String>| -> Vec<String> {
            parts.iter().flat_map(f).collect()
        };
        let ids = |r: &ProducerRows| r.target.iter().map(|t| t.0.to_string()).collect();
        let ents = |r: &ProducerRows| r.entity.iter().map(|e| e.to_string()).collect();
        assert_eq!(cat(&ids), ids(&whole));
        assert_eq!(cat(&ents), ents(&whole));
        let q: Vec<f64> = parts.iter().flat_map(|p| p.q.clone()).collect();
        assert_eq!(q, whole.q);
        assert!(parts.iter().all(|p| p.q.len() == p.len() * width));
        assert!(parts.iter().all(|p| p.levels == whole.levels));
        let t: Vec<i64> = parts.iter().flat_map(|p| p.t.clone()).collect();
        assert_eq!(t, whole.t);
        let point: Vec<Option<f64>> = parts.iter().flat_map(|p| p.point.clone()).collect();
        assert_eq!(point, whole.point);
    }

    #[test]
    fn a_short_run_is_not_split() {
        assert_eq!(split_at(synthetic(4, 2), 4).len(), 1);
    }

    #[test]
    fn the_record_kind_is_the_retried_source_type() {
        assert_eq!(
            WIRE_KIND,
            agentic_core::task_kind::AIRDYNAMIC_RECORD_SOURCE_TYPE
        );
        assert_eq!(AIRDYNAMIC_RECORD_KIND, WIRE_KIND);
        assert_eq!(RECORD_RETRYABLE, RETRYABLE);
        // `TaskPolicy` has no `PartialEq`: its stored form is the comparison.
        let stored = |p: &TaskPolicy| serde_json::to_value(p).unwrap();
        assert_eq!(stored(&record_policy()), stored(&score_policy()));
    }

    #[test]
    fn a_retryable_failure_is_marked_retryable() {
        let retry_on = record_policy().retry.expect("a policy").retry_on;
        assert_eq!(retry_on, [RECORD_RETRYABLE]);
        let down = RunError::Port(PortError::Unavailable("db".into()));
        assert!(down.retryable());
        let why = failure_message(&down);
        assert!(
            retry_on.iter().all(|p| why.starts_with(p.as_str())),
            "{why}"
        );
        let refused = RunError::Port(PortError::Refused("no Airhouse".into()));
        assert!(!refused.retryable());
        assert!(!failure_message(&refused).starts_with(RECORD_RETRYABLE));
    }
}
