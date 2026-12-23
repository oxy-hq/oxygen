//! The forecast history backfill's trigger (Call 66): name one recording monitor and queue
//! its refit at past origins as one `metric_monitor_backfill` task, run on a worker by
//! [`crate::monitor_backfill`]. The handler answers `202` with the task id and does no
//! warehouse work itself.
//!
//! The same guard as `/scan` (a signed-in member of the workspace). Fleet-safe: the file is
//! read from the compile boundary, as `/preview` reads it, and the rest is a queue row.

use agentic_runtime::agentic_state::AgenticState;
use axum::extract::{Extension, Json, State};
use axum::http::StatusCode;
use chrono::Utc;
use oxy_authn::extractor::AuthenticatedUserExtractor;
use oxy_metric_monitoring as monitoring;
use oxy_metric_monitoring::backfill::{
    BackfillError, BackfillPayload, BackfillRequest, enqueue_backfill, select,
};
use oxy_metric_monitoring::notify::DeliveryQueue;
use oxy_workspace_request::WorkspaceRoleExtractor;
use oxy_workspace_request::workspace_manager::WorkspaceManagerReadOnly;
use sea_orm::{DatabaseConnection, TransactionTrait};
use serde::Serialize;
use std::sync::Arc;
use uuid::Uuid;

use super::error::AnomalyError;

/// The queued backfill: its task id (its run id too), to follow in the Orchestrator
/// Dashboard. A backfill of the same monitor and shape still live answers its own id.
#[derive(Debug, Serialize)]
pub struct BackfillAccepted {
    pub task_id: String,
}

/// `POST /workspaces/{workspace_id}/semantic/anomalies/backfill-forecasts`.
pub async fn backfill_forecasts(
    WorkspaceManagerReadOnly(workspace_manager): WorkspaceManagerReadOnly,
    AuthenticatedUserExtractor(_user): AuthenticatedUserExtractor,
    WorkspaceRoleExtractor(_role): WorkspaceRoleExtractor,
    Extension(state): Extension<Arc<AgenticState>>,
    State(run_queue): State<Arc<DeliveryQueue>>,
    Json(request): Json<BackfillRequest>,
) -> Result<(StatusCode, Json<BackfillAccepted>), AnomalyError> {
    // bca: suppress(nargs) -- an axum handler: each extractor is a parameter
    let definition = workspace_manager
        .monitor_config()
        .await
        .map_err(|e| match e.retryable() {
            true => AnomalyError::Unavailable(e.to_string()),
            false => AnomalyError::BadRequest(e.to_string()),
        })?
        .ok_or(AnomalyError::NoSuchMonitor)?;
    let config = monitoring::from_definition(definition)
        .map_err(|e| AnomalyError::BadRequest(e.to_string()))?;
    let workspace_id = workspace_manager.workspace_id();
    let task_id = start_backfill(
        &state.db,
        run_queue.as_ref(),
        workspace_id,
        &config,
        request,
    )
    .await?;
    Ok((StatusCode::ACCEPTED, Json(BackfillAccepted { task_id })))
}

/// Check `request` against `config` and queue its backfill, frozen at this instant; the
/// task id. A monitor that is not there answers 404; one that does not record, an
/// ambiguous name or a request past its caps, 400.
pub async fn start_backfill(
    db: &DatabaseConnection,
    queue: &DeliveryQueue,
    workspace_id: Uuid,
    config: &monitoring::MonitorConfig,
    request: BackfillRequest,
) -> Result<String, AnomalyError> {
    request.check().map_err(refused)?;
    let monitor = select(config, &request.monitor).map_err(refused)?.clone();
    let payload = BackfillPayload {
        workspace_id,
        request,
        monitor,
        now: Utc::now(),
    };
    let txn = db.begin().await?;
    let task_id = enqueue_backfill(&txn, queue, &payload)
        .await
        .map_err(|e| AnomalyError::Internal(format!("queueing the backfill: {e}")))?;
    txn.commit().await?;
    Ok(task_id)
}

fn refused(e: BackfillError) -> AnomalyError {
    match e {
        BackfillError::NoSuchMonitor(_) => AnomalyError::NoSuchMonitor,
        other => AnomalyError::BadRequest(other.to_string()),
    }
}
