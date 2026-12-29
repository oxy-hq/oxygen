//! The `pipeline_control` executor (`internal-docs/2026-12-24-airconductor-pipelines-design.md`
//! §8.1, §5.7, phase 2d): a reset or a rewind of an app pipeline, in the
//! pipeline's concurrency group, so no page of it is in flight.
//!
//! In order, each step safe to run again:
//!
//! 1. Read the request (`agentic_runtime::pipeline_control_store`). A row
//!    that is no longer live was finished by an earlier attempt: done.
//! 2. Resolve the pipeline from the build the environment serves. A build
//!    that no longer runs it fails the request.
//! 3. Plan (`agentic_airway::pages::control::plan`) from the declared
//!    resources and the state rows.
//! 4. Raise each touched resource's fence in Airhouse, clearing the stage
//!    owner; a reset also deletes the pipeline's ledger rows. The fence table
//!    is never dropped.
//! 5. A reset drops its tables, in their own Airhouse transaction **after**
//!    the raise. This is where the reset's `DROP` goes (§8.1, "open for phase
//!    2d"): DDL committing beside DML can crash DuckLake (phase 2a), and the
//!    raised fence already refuses every page of the old epoch, so nothing
//!    lands between the two. A page that started its schema migration before
//!    the raise can recreate an empty table after the drop; its load is
//!    refused by the fence, and the next run builds that table anyway
//!    (§11.11).
//! 6. One Postgres transaction: every touched row at the epoch the raise
//!    returned (`apply_in`), every live run of the pipeline superseded, and
//!    the request ended `succeeded` with the tables it dropped.
//!
//! A crash between 4 and 6 leaves the fence ahead of Postgres. Pages are then
//! refused in Airhouse until the task's retry finishes, which is safe (§5.7).
//! A retry plans again from the unchanged rows, and the raise never lowers a
//! fence, so it writes the same epochs.
//!
//! The task reports only a code: no cursor, no row (§10).

use std::sync::Arc;

use agentic_airway::pages::control::{ApplyError, ControlAction, apply_in, plan, read_rows};
use agentic_airway::pages::fence::{AirhouseFence, PipelineFence};
use agentic_airway::pages::key::PipelineRef;
use agentic_core::airconductor::ExecutingTask;
use agentic_core::delegation::{TaskAssignment, TaskOutcome, TaskSpec};
use agentic_core::pipeline_task::{
    PIPELINE_CONTROL_KIND, PIPELINE_RETRY_MARKER, PipelineControlAction, PipelineControlTask,
};
use agentic_core::task_executor::TaskExecutor;
use agentic_runtime::pipeline_control_store::{self as control, ControlRequest};
use async_trait::async_trait;
use oxy_api_custom_apps_functions::pipeline_source::{
    ResolveError, ResolvedPipeline, resolve_pipeline,
};
use sea_orm::{DatabaseConnection, TransactionTrait};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::pipeline_page::{LoaderDsn, dataset_for};

/// The `pipeline_control` executor.
pub(crate) struct PipelineControlExecutor {
    pub(crate) db: DatabaseConnection,
}

/// The control task's payload, or why it cannot be run.
pub(crate) fn read_control_task(spec: &TaskSpec) -> Result<PipelineControlTask, String> {
    match spec {
        TaskSpec::Custom { kind, payload } if kind == PIPELINE_CONTROL_KIND => {
            serde_json::from_value(payload.clone())
                .map_err(|e| format!("{PIPELINE_CONTROL_KIND}: the payload does not parse: {e}"))
        }
        TaskSpec::Custom { kind, .. } => Err(format!(
            "{PIPELINE_CONTROL_KIND}: the task is a `{kind}` task"
        )),
        _ => Err(format!(
            "{PIPELINE_CONTROL_KIND}: the task is not a custom task"
        )),
    }
}

#[async_trait]
impl TaskExecutor for PipelineControlExecutor {
    async fn execute(&self, assignment: TaskAssignment) -> Result<ExecutingTask, String> {
        let task = read_control_task(&assignment.spec)?;
        let (event_tx, event_rx) = mpsc::channel(4);
        let (outcome_tx, outcome_rx) = mpsc::channel(2);
        let db = self.db.clone();
        let span = tracing::info_span!(
            "pipeline_control",
            otel.name = "pipeline control",
            app_id = %task.app_id,
            pipeline = %task.pipeline,
            request_id = %task.request_id,
        );
        tokio::spawn(tracing::Instrument::instrument(
            async move {
                let outcome = match run_control(&db, &task).await {
                    Ok(code) => TaskOutcome::Done {
                        answer: code.to_string(),
                        metadata: None,
                    },
                    Err(failure) => TaskOutcome::Failed(failure.text()),
                };
                let event = match &outcome {
                    TaskOutcome::Done { answer, .. } => {
                        serde_json::json!({ "status": "done", "end": answer })
                    }
                    TaskOutcome::Failed(why) => {
                        serde_json::json!({ "status": "failed", "error": why })
                    }
                    _ => serde_json::json!({ "status": "other" }),
                };
                let _ = event_tx
                    .send(("pipeline_control_finished".to_string(), event))
                    .await;
                let _ = outcome_tx.send(outcome).await;
            },
            span,
        ));
        Ok(ExecutingTask {
            events: event_rx,
            outcomes: outcome_rx,
            cancel: CancellationToken::new(),
            answers: None,
        })
    }
}

/// Why a control task failed: `retry` failures carry the page policy's marker,
/// which the task's retry policy retries.
#[derive(Debug)]
pub(crate) struct ControlFailure {
    pub(crate) code: &'static str,
    pub(crate) message: String,
    pub(crate) retry: bool,
}

impl ControlFailure {
    fn retry(code: &'static str, message: impl std::fmt::Display) -> Self {
        Self {
            code,
            message: cap(&message.to_string()),
            retry: true,
        }
    }

    fn refuse(code: &'static str, message: impl std::fmt::Display) -> Self {
        Self {
            code,
            message: cap(&message.to_string()),
            retry: false,
        }
    }

    pub(crate) fn text(&self) -> String {
        if self.retry {
            format!("{PIPELINE_RETRY_MARKER} {}: {}", self.code, self.message)
        } else {
            format!("{}: {}", self.code, self.message)
        }
    }
}

/// A destination's message can quote a value: kept to 300 characters, as
/// the run record keeps it.
fn cap(s: &str) -> String {
    s.chars().take(300).collect()
}

/// Run one control task (module docs). `Ok` is the code the task ends with.
pub(crate) async fn run_control(
    db: &DatabaseConnection,
    task: &PipelineControlTask,
) -> Result<&'static str, ControlFailure> {
    let request = control::read_control(db, task.request_id)
        .await
        .map_err(|e| ControlFailure::retry("control_read", e))?
        .ok_or_else(|| ControlFailure::refuse("control_missing", "no such control request"))?;
    if !request.run.is_live() {
        return Ok("already_done");
    }
    let resolved = match resolve_pipeline(db, task.app_id, &task.env, &task.pipeline).await {
        Ok(r) => r,
        Err(ResolveError::Gone(why)) => {
            let failure = ControlFailure::refuse("pipeline_not_in_build", why);
            let _ =
                control::fail_control(db, task.request_id, failure.code, &failure.message).await;
            return Err(failure);
        }
        Err(ResolveError::Transient(why)) => {
            return Err(ControlFailure::retry("pipeline_lookup", why));
        }
    };
    let fence = fence_for(&resolved)?;
    let result = carry_out(db, &request, &resolved, fence.as_ref(), task.action).await;
    if let Err(failure) = &result
        && !failure.retry
    {
        let _ = control::fail_control(db, task.request_id, failure.code, &failure.message).await;
    }
    result
}

fn fence_for(resolved: &ResolvedPipeline) -> Result<Arc<dyn PipelineFence>, ControlFailure> {
    let dataset = dataset_for(&resolved.app_slug, &resolved.environment)
        .map_err(|e| ControlFailure::refuse("no_dataset", e))?;
    let provider = Arc::new(LoaderDsn {
        workspace_id: resolved.workspace_id,
        app_slug: resolved.app_slug.clone(),
        schema: dataset.clone(),
    });
    Ok(Arc::new(AirhouseFence::new(&dataset, provider)))
}

/// Steps 3 to 6 over the fence port, so a test drives them with a fake.
pub(crate) async fn carry_out(
    db: &DatabaseConnection,
    request: &ControlRequest,
    resolved: &ResolvedPipeline,
    fence: &dyn PipelineFence,
    action: PipelineControlAction,
) -> Result<&'static str, ControlFailure> {
    let run = &request.run;
    let action = control_action(request, action)?;
    let _ = control::start_control(db, run.id).await;
    let pipeline = PipelineRef::new(run.app_id, &run.environment, &run.pipeline);
    let declared: Vec<String> = resolved.spec.resources.keys().cloned().collect();
    let rows = read_rows(db, resolved.workspace_id, &pipeline)
        .await
        .map_err(|e| ControlFailure::retry("state_read", e))?;
    let plan = plan(&action, &declared, &rows)
        .map_err(|e| ControlFailure::refuse("unknown_resource", e))?;
    let epochs = fence
        .raise(&run.pipeline, &plan.raises, plan.clear_ledger)
        .await
        .map_err(|e| ControlFailure::retry("fence_raise", e))?;
    if !plan.drop_tables.is_empty() {
        fence
            .drop_tables(&plan.drop_tables)
            .await
            .map_err(|e| ControlFailure::retry("drop_tables", e))?;
    }
    let written = Written {
        workspace_id: resolved.workspace_id,
        pipeline: &pipeline,
        action: &action,
        epochs: &epochs,
        dropped: &plan.drop_tables,
    };
    write_state(db, request, written).await
}

/// The request's action, which must be the task's.
fn control_action(
    request: &ControlRequest,
    action: PipelineControlAction,
) -> Result<ControlAction, ControlFailure> {
    match (action, request.run.kind.as_str()) {
        (PipelineControlAction::Reset, "reset") => Ok(ControlAction::Reset),
        (PipelineControlAction::Rewind, "rewind") => Ok(ControlAction::Rewind {
            resources: request.resources.clone(),
            cursor: request.cursor.clone(),
        }),
        (_, kind) => Err(ControlFailure::refuse(
            "control_kind_mismatch",
            format!("the task's action does not match the {kind} request"),
        )),
    }
}

/// What step 6 writes, after the fence and the drop.
struct Written<'a> {
    workspace_id: uuid::Uuid,
    pipeline: &'a PipelineRef,
    action: &'a ControlAction,
    epochs: &'a std::collections::BTreeMap<String, i64>,
    dropped: &'a [String],
}

/// Step 6, one Postgres transaction: the state rows at the epochs the raise
/// returned, then the request row ends and supersedes the live runs.
async fn write_state(
    db: &DatabaseConnection,
    request: &ControlRequest,
    w: Written<'_>,
) -> Result<&'static str, ControlFailure> {
    let txn = db
        .begin()
        .await
        .map_err(|e| ControlFailure::retry("state_write", e))?;
    match apply_in(&txn, w.workspace_id, w.pipeline, w.action, w.epochs).await {
        Ok(()) => {}
        Err(ApplyError::Moved(r)) => {
            return Err(ControlFailure::retry(
                "state_moved",
                format!("the state row of {r} changed while the rewind ran"),
            ));
        }
        Err(ApplyError::Db(e)) => return Err(ControlFailure::retry("state_write", e)),
    }
    let finished = control::finish_control_in(&txn, request, w.dropped)
        .await
        .map_err(|e| ControlFailure::retry("state_write", e))?;
    if finished.is_none() {
        let _ = txn.rollback().await;
        return Ok("already_done");
    }
    txn.commit()
        .await
        .map_err(|e| ControlFailure::retry("state_write", e))?;
    Ok(match request.run.kind.as_str() {
        "reset" => "reset",
        _ => "rewound",
    })
}

#[cfg(test)]
#[path = "pipeline_control_tests.rs"]
mod tests;
