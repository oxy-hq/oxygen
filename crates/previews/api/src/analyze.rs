//! The Airway change check (phase 2 P1): when a previewed branch compiles, is
//! each `.airway.yml` it changed safe to merge onto the live tables?
//!
//! Airway's schema migration is additive only, so a renamed pipeline, a moved
//! destination, a changed write disposition or key, a renamed table or a
//! retyped column needs an explicit **Reset schema** after merge. The judgement
//! is Airway's (`schema_compat::classify`), asked through the airway driver
//! port, `AirwayRuns::check_change`; this module feeds it:
//!
//! 1. **What changed** ([`changes`]) — the staging revision's compiled
//!    `airway_pipelines` rows against the promoted revision's, by file path.
//! 2. **What each side advertises, and production's stored schema** — Airway's
//!    side of the port: every changed definition parsed and its source
//!    connector built offline with placeholder credentials, off the async
//!    threads, and the live pipeline's stored schema read.
//! 3. **What the live tables have** ([`live`]) — for an edited pipeline landing
//!    in the workspace's managed Airhouse, the live columns read through a
//!    `SystemPurpose::Preview` Reader, which the port asks this module for.
//!    That credential is minted only when such a pipeline changed.
//!
//! Nothing here fails a check for being unable to look: a definition that will
//! not parse, a connector that will not build and an Airhouse that cannot be
//! reached are each an `Unevaluated` warning on that pipeline. The run fails
//! only on a database error, and is retried.
//!
//! The check also lists the automations the branch changed ([`transforms`],
//! phase 2 P2): each pure-Airhouse transform is `auto` and gets a queued
//! `transform_build` run under the check ([`builds`]), which
//! `previews::compare` compares with live once it is done; everything else is
//! `manual`, with the reason.
//!
//! Durable queue work: [`ensure_enqueued`] (in `previews::queue`) seeds one
//! `workspace_preview_runs` row per revision (kind `analyze`) with its
//! `agentic_runs` row and a `TaskSpec::Custom { kind: "preview_analyze" }`, and
//! [`PreviewAnalyzeExecutor`] runs it on the worker fleet. The report is the
//! run's `TaskOutcome::Done` metadata — ids, names and verdicts, never rows —
//! which `previews::checks` serves.

mod builds;
mod changes;
mod live;
mod report;
#[cfg(test)]
mod requeue_tests;
#[cfg(test)]
pub(crate) mod tests;
#[cfg(test)]
mod transform_fixtures;
#[cfg(test)]
mod transform_tests;
mod transform_vars;
mod transforms;

use std::sync::Arc;

use agentic_core::airconductor::ExecutingTask;
use agentic_core::delegation::{TaskAssignment, TaskOutcome, TaskSpec};
use agentic_core::run_queue::RunQueue;
use agentic_core::task_executor::{TaskExecutor, until_cancelled};
use async_trait::async_trait;
use futures::future::FutureExt;
use sea_orm::{DatabaseConnection, DatabaseTransaction, DbErr, EntityTrait};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

pub use builds::queue_builds;
pub use changes::{Change, ChangedPipeline, changed_pipelines};
pub use live::{AirhouseLiveTables, LiveTables};
use oxy_previews::queue::analyze as enqueue;
pub(crate) use oxy_previews::queue::analyze::ensure_enqueued;
pub use report::{AnalyzeReport, FindingView, PipelineReport};
pub use transforms::{Build, TransformReport, classify, database_types, detect};

use agentic_runtime::airway::change_check::ChangeCheckRequest;
use agentic_runtime::drivers::AirwayRuns;
use live::ManagedLiveReads;

use crate::airhouse_ports::WorkspaceAirhouse;
use agentic_connector::preview_airhouse::PreviewAirhousePorts;

pub(crate) use oxy_previews::queue::analyze::PREVIEW_ANALYZE_KIND;

/// Check the staging revision `run` names against the workspace's promoted
/// revision, through Airway's change check (`airway`). `live` answers the
/// live-column reads.
pub async fn analyze(
    db: &DatabaseConnection,
    run: &entity::workspace_preview_runs::Model,
    airway: &dyn AirwayRuns,
    live: &dyn LiveTables,
) -> Result<AnalyzeReport, DbErr> {
    let promoted = oxy_compile::served_revision::promoted_revision(db, run.workspace_id).await?;
    let changed = changed_pipelines(db, run.revision_id, promoted).await?;
    let request = ChangeCheckRequest {
        workspace_id: run.workspace_id,
        changes: changed.iter().map(ChangedPipeline::definitions).collect(),
    };
    let reads = ManagedLiveReads::new(db, promoted, live);
    let checks = airway.check_change(request, &reads).await?;
    let pipelines = changed
        .iter()
        .zip(checks)
        .map(|(c, check)| PipelineReport::new(c, check))
        .collect();
    Ok(AnalyzeReport {
        revision_id: run.revision_id,
        promoted_revision_id: promoted,
        pipelines,
        transforms: changed_transforms(db, run.revision_id, promoted).await?,
    })
}

/// The automations the branch changed, classified against the staging
/// revision's databases — its compiled `databases` row, read directly as
/// [`live::managed_airhouse_databases`] reads the promoted one: a system task
/// checking one named revision has no manager to ask.
///
/// A ready revision always has that row (the compile writes it), so a missing
/// one is the platform's fault, not the branch's: the check fails and is
/// retried, rather than calling every database the branch names unknown.
pub(super) async fn changed_transforms(
    db: &DatabaseConnection,
    staging: uuid::Uuid,
    promoted: Option<uuid::Uuid>,
) -> Result<Vec<TransformReport>, DbErr> {
    let databases = entity::workspace_compiled_configs::Entity::find_by_id(staging)
        .one(db)
        .await?
        .map(|row| row.databases)
        .ok_or_else(|| {
            DbErr::Custom(format!(
                "staging revision {staging} has no compiled config; the check will retry"
            ))
        })?;
    detect(db, staging, promoted, &database_types(&databases)).await
}

/// Runs a `preview_analyze` task. Registered in
/// `drivers::recovery::build_custom_task_registry`. `airhouse` answers
/// whether this deployment can take a preview's writes: builds are queued
/// only where it can.
pub struct PreviewAnalyzeExecutor {
    pub db: DatabaseConnection,
    pub airhouse: Arc<dyn PreviewAirhousePorts>,
    /// The kernel `RunQueue` port (domain R7) a check's builds start through.
    pub run_queue: Arc<dyn RunQueue<DatabaseTransaction>>,
    /// The airway driver port: `AirwayRuns::check_change` judges each changed
    /// pipeline.
    pub airway: Arc<dyn AirwayRuns>,
}

impl PreviewAnalyzeExecutor {
    /// On the workspace's own Airhouse.
    pub fn airhouse(
        db: DatabaseConnection,
        run_queue: Arc<dyn RunQueue<DatabaseTransaction>>,
        contexts: Arc<dyn crate::ports::PreviewContexts>,
        airway: Arc<dyn AirwayRuns>,
    ) -> Self {
        Self {
            db,
            airhouse: WorkspaceAirhouse::shared(contexts),
            run_queue,
            airway,
        }
    }
}

#[async_trait]
impl TaskExecutor for PreviewAnalyzeExecutor {
    async fn execute(&self, assignment: TaskAssignment) -> Result<ExecutingTask, String> {
        let run_id = preview_run_id(&assignment.spec)?;
        let (event_tx, event_rx) = mpsc::channel(16);
        let (outcome_tx, outcome_rx) = mpsc::channel(4);
        let (db, airhouse) = (self.db.clone(), Arc::clone(&self.airhouse));
        let run_queue = Arc::clone(&self.run_queue);
        let airway = Arc::clone(&self.airway);
        let cancel = CancellationToken::new();
        let stop = cancel.clone();
        tokio::spawn(async move {
            let _ = event_tx
                .send((
                    "preview_analyze_started".into(),
                    serde_json::json!({ "preview_run_id": run_id }),
                ))
                .await;
            let checking = guarded(
                &db,
                run_queue.as_ref(),
                (airhouse.as_ref(), airway.as_ref()),
                &run_id,
            );
            // A check dropped at a stop is one that failed where it was: its
            // builds are queued in one transaction or not at all. Its row is
            // closed here, as `run_task` closes a failed one.
            let outcome = until_cancelled(&stop, checking).await;
            if matches!(outcome, TaskOutcome::Cancelled) {
                finish_after_error(&db, &run_id).await;
            }
            let _ = outcome_tx.send(outcome).await;
        });
        Ok(ExecutingTask {
            events: event_rx,
            outcomes: outcome_rx,
            cancel,
            answers: None,
        })
    }
}

fn preview_run_id(spec: &TaskSpec) -> Result<String, String> {
    let TaskSpec::Custom { kind, payload } = spec else {
        return Err(format!(
            "unexpected spec for PreviewAnalyzeExecutor: {spec:?}"
        ));
    };
    if kind != PREVIEW_ANALYZE_KIND {
        return Err(format!("unknown preview kind: {kind}"));
    }
    payload
        .get("preview_run_id")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .ok_or_else(|| "preview_analyze payload missing string preview_run_id".to_string())
}

/// [`run_task`], with a panic turned into its outcome: a panic still owes the
/// runtime a terminal outcome, or the run sits `running` forever.
async fn guarded(
    db: &DatabaseConnection,
    run_queue: &dyn RunQueue<DatabaseTransaction>,
    (airhouse, airway): (&dyn PreviewAirhousePorts, &dyn AirwayRuns),
    run_id: &str,
) -> TaskOutcome {
    let task = run_task(db, run_queue, airhouse, airway, run_id);
    match std::panic::AssertUnwindSafe(task).catch_unwind().await {
        Ok(outcome) => outcome,
        Err(_) => {
            finish_after_error(db, run_id).await;
            TaskOutcome::Failed("the Airway change check panicked".into())
        }
    }
}

async fn run_task(
    db: &DatabaseConnection,
    run_queue: &dyn RunQueue<DatabaseTransaction>,
    airhouse: &dyn PreviewAirhousePorts,
    airway: &dyn AirwayRuns,
    run_id: &str,
) -> TaskOutcome {
    let result = async {
        let run = entity::workspace_preview_runs::Entity::find_by_id(run_id.to_string())
            .one(db)
            .await?
            .filter(|r| r.kind == "analyze")
            .ok_or_else(|| DbErr::RecordNotFound(format!("no analyze preview run {run_id}")))?;
        enqueue::mark_running(db, run_id).await?;
        let live = AirhouseLiveTables::new(run.workspace_id);
        let mut report = analyze(db, &run, airway, &live).await?;
        queue_builds(db, run_queue, airhouse, &run, &mut report.transforms).await?;
        enqueue::mark_finished(db, run_id).await?;
        Ok::<_, DbErr>(report)
    }
    .await;
    match result {
        Ok(report) => TaskOutcome::Done {
            answer: report.answer(),
            metadata: serde_json::to_value(&report).ok(),
        },
        Err(e) => {
            tracing::warn!(%run_id, error = %e, "previews: Airway change check failed");
            finish_after_error(db, run_id).await;
            TaskOutcome::Failed(format!("Airway change check failed: {e}"))
        }
    }
}

/// A failed attempt still ends its row: `finished`, not `running` forever when
/// no retry follows. A retry marks it `running` again. Best-effort: the
/// database may be what failed.
async fn finish_after_error(db: &DatabaseConnection, run_id: &str) {
    if let Err(e) = enqueue::mark_finished(db, run_id).await {
        tracing::warn!(%run_id, error = %e, "previews: could not mark a failed check finished");
    }
}
