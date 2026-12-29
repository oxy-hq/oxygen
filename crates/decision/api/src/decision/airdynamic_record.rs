//! Decision runs as an Airdynamic producer (plan 4, Call 64): an `evaluate` or `optimize`
//! run of a spec with `record_forecasts: true` records its baseline candidate's
//! `outputs.*` as `airdynamic_record` tasks, which Airdynamic's executor routes into every
//! world declaring the producer `decision_<name>`.
//!
//! - [`records`] and [`reads_rows`]: such a run keeps its detail rows, so the existing
//!   caps apply to it. A backtest never records: it is hindsight.
//! - [`recording`] keeps the baseline's output rows on the run's outcome, and [`record`]
//!   turns them into [`commands`] (built in the decision core, `oxy-decision`) once the run's
//!   `done` write commits, then queues each in a transaction of its own (A6). A record never
//!   fails the run: a failed submit is logged.
//! - [`issued_at`]: a step `k` lands `k` steps after the world's period holding the instant
//!   the run's inputs were read (`decision_runs.issued_at`).

use agentic_core::delegation::{BackoffStrategy, RetryPolicy, TaskPolicy, TaskSpec};
use agentic_core::run_queue::{NewRootRun, RunQueue};
use agentic_core::task_queue::{DedupeKey, Enqueued};
use chrono::{DateTime, Utc};
use entity::decision_runs;
use oxy_airdynamic_wire::command::{
    AIRDYNAMIC_RECORD_KIND, RECORD_BACKOFF_INITIAL_MS, RECORD_BACKOFF_MAX_MS, RECORD_MAX_RETRIES,
    RECORD_RETRYABLE, RecordCommand, record_digest,
};
use oxy_decision::airdynamic_record::{OUTPUT_PREFIX, RunFacts, commands};
use oxy_decision::{DecisionSpec, DetailRow};
use sea_orm::{DatabaseConnection, DatabaseTransaction, DbErr, TransactionTrait};
use serde_json::Value;
use uuid::Uuid;

use super::payload::{DecisionRunPayload, Mode, RunEnvironment};
use super::pin::{CURRENT_PARAMETERS, INITIAL_STATE};

/// What the record run is called in the Orchestrator Dashboard.
const RUN_NAME: &str = "Airdynamic record";

/// Whether a run of `spec` in `mode` against `environment` records its forecasts:
/// `record_forecasts: true`, an `evaluate` or `optimize` run, and the production build.
/// A staging run records nothing: a staging host routes every side effect somewhere safe,
/// and a forecast recorded into Airdynamic is a side effect production scores.
pub fn records(spec: &DecisionSpec, mode: Mode, environment: RunEnvironment) -> bool {
    spec.record_forecasts
        && matches!(mode, Mode::Evaluate | Mode::Optimize)
        && environment == RunEnvironment::Production
}

/// Whether the run holds its raw detail, so its caps count it: its rows are read
/// ([`reads_rows`]), or a backtest's report reads the raw detail.
pub fn keep_detail(p: &DecisionRunPayload, spec: &DecisionSpec, backtest: bool) -> bool {
    backtest || reads_rows(p, spec)
}

/// Whether anything reads the run's detail rows: asked for, or a run that records.
pub fn reads_rows(p: &DecisionRunPayload, spec: &DecisionSpec) -> bool {
    p.keep_detail || records(spec, p.mode, p.environment)
}

/// When a run's inputs were read: the newest loader `read_at` among `inputs_as_of`, else
/// `claimed`, the run's claim time (R10).
pub fn issued_at(inputs_as_of: &Value, claimed: DateTime<Utc>) -> DateTime<Utc> {
    [INITIAL_STATE, CURRENT_PARAMETERS]
        .iter()
        .filter_map(|k| inputs_as_of.get(*k)?.as_str())
        .filter_map(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|t| t.to_utc())
        .max()
        .unwrap_or(claimed)
}

/// What a recording run carries from its engine to its terminal write: its spec, the
/// member its entities are, and its baseline's output rows.
#[derive(Debug, Clone)]
pub struct Recording {
    /// The run's workspace, for the log lines of a run whose row cannot be read back.
    pub workspace_id: Uuid,
    pub spec: DecisionSpec,
    /// `entities.key` qualified against the topic's view (`EntityLister::key_member`): the
    /// `dims` key of every row, as a world's `grain.entity` names it.
    pub entity_member: String,
    pub rows: Vec<DetailRow>,
}

/// The run's [`Recording`] when it [`records`]: candidate 0's `outputs.*` rows of `detail`
/// (none when the engine left none), named by `entity_member`.
pub fn recording(
    spec: &DecisionSpec,
    p: &DecisionRunPayload,
    detail: Option<&Vec<DetailRow>>,
    entity_member: String,
) -> Option<Recording> {
    if !records(spec, p.mode, p.environment) {
        return None;
    }
    let rows = (detail.into_iter().flatten())
        .filter(|r| r.candidate == 0 && r.field.starts_with(OUTPUT_PREFIX))
        .cloned()
        .collect();
    Some(Recording {
        workspace_id: p.workspace_id,
        spec: spec.clone(),
        entity_member,
        rows,
    })
}

/// `row`'s [`RunFacts`]. A row with no `issued_at` (pinned by an earlier deploy) takes it
/// from its `inputs_as_of`, else its claim time.
fn run_facts(row: &decision_runs::Model) -> RunFacts {
    let claimed = row.started_at.unwrap_or(row.queued_at).to_utc();
    let issued = (row.issued_at.map(|t| t.to_utc()))
        .unwrap_or_else(|| issued_at(&row.inputs_as_of, claimed));
    RunFacts {
        workspace_id: row.workspace_id,
        decision_name: row.decision_name.clone(),
        issued_at_us: issued.timestamp_micros(),
        spec_hash: row.spec_hash.clone(),
        module_hash: row.module_hash.clone(),
        current_parameters_hash: row.current_parameters_hash.clone(),
    }
}

/// Record `recording` for `run_id`, closed `done`: read the run's facts off its row, build
/// the commands and queue each. Never fails the run.
pub async fn record(
    db: &DatabaseConnection,
    queue: &dyn RunQueue<DatabaseTransaction>,
    run_id: Uuid,
    recording: Recording,
) {
    let row = match super::store::get_run(db, run_id).await {
        Ok(Some(row)) => row,
        Ok(None) => {
            tracing::warn!(
                workspace_id = %recording.workspace_id,
                %run_id,
                "airdynamic record: the run is gone; nothing recorded"
            );
            return;
        }
        Err(e) => {
            tracing::warn!(
                workspace_id = %recording.workspace_id,
                %run_id,
                error = %e,
                "airdynamic record: reading the run failed; nothing recorded"
            );
            return;
        }
    };
    let facts = run_facts(&row);
    let member = &recording.entity_member;
    for cmd in commands(&facts, &recording.spec, member, &recording.rows) {
        match submit(db, queue, run_id, cmd).await {
            Ok(Enqueued::Queued) => {}
            Ok(Enqueued::Joined { task_id, .. }) => tracing::debug!(
                %run_id,
                %task_id,
                "airdynamic record: the same command is already queued"
            ),
            Err(e) => tracing::warn!(
                workspace_id = %facts.workspace_id,
                %run_id,
                error = %e,
                "airdynamic record: could not queue a decision run's command; the run stands"
            ),
        }
    }
}

/// A record command's retry policy (A2), from the wire's constants.
///
/// A copy of `oxy_metric_monitoring::airdynamic_record::record_policy`
/// (`crates/metric-monitoring/core/src/airdynamic_record.rs`): `TaskPolicy` is
/// agentic-core's, which the wire crate (kernel vocabulary) cannot name, and this crate
/// cannot name monitoring.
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

/// One command's run and task in their own transaction (A6): committed when queued, rolled
/// back when joined or refused. The twin of monitoring's `submit` (see [`record_policy`]).
async fn submit(
    db: &DatabaseConnection,
    queue: &dyn RunQueue<DatabaseTransaction>,
    run_id: Uuid,
    cmd: RecordCommand,
) -> Result<Enqueued, DbErr> {
    let workspace_id = cmd.workspace_id;
    let digest = record_digest(&cmd);
    let spec = TaskSpec::Custom {
        kind: AIRDYNAMIC_RECORD_KIND.to_string(),
        payload: serde_json::to_value(&cmd).map_err(|e| DbErr::Custom(e.to_string()))?,
    };
    let key = DedupeKey::for_spec(&spec, &[&workspace_id.to_string(), &digest]);
    let run = NewRootRun {
        run_id: Uuid::new_v4().to_string(),
        workspace_id,
        name: RUN_NAME.to_string(),
        source_type: AIRDYNAMIC_RECORD_KIND.to_string(),
        metadata: Some(serde_json::json!({ "trigger": "decision_run", "run_id": run_id })),
        spec,
        policy: Some(record_policy()),
    };
    let txn = db.begin().await?;
    match queue.submit_root_once(&txn, run, &key).await {
        Ok(Enqueued::Queued) => {
            txn.commit().await?;
            Ok(Enqueued::Queued)
        }
        Ok(joined) => {
            txn.rollback().await?;
            Ok(joined)
        }
        Err(e) => {
            let _ = txn.rollback().await;
            Err(DbErr::Custom(e.to_string()))
        }
    }
}

#[cfg(test)]
mod tests;
