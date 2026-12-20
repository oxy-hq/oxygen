//! `POST …/worlds/{world}/rescore?from=<step>`: queues one score run of the world, rescoring
//! from grain step `from` when given (plan F3). The answer is `202 { "task_id" }`, the
//! queue's task id; the run id shows later in `GET …/worlds` `last_run`, once the task has
//! claimed. Pressed again while that task is queued or running, it answers the same id.

use super::{AirdynamicState, errors};
use crate::score_task::{ScorePayload, enqueue_score};
use axum::Json;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use oxy_access::role_guards::AirdynamicRescorer;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Deserialize)]
pub struct RescoreQuery {
    /// The window's `from`, in grain steps.
    pub from: Option<i64>,
}

#[derive(Debug, Serialize)]
pub struct RescoreResponse {
    pub task_id: String,
}

/// Queues the run. A world the promoted revision does not hold is refused before anything is
/// queued (404), as is a workspace that has compiled nothing (503): a task for either would
/// only fail. `_guard` is the check: `Action::AirdynamicRescore`.
pub async fn post_rescore(
    State(state): State<AirdynamicState>,
    _guard: AirdynamicRescorer,
    Path((workspace_id, world)): Path<(Uuid, String)>,
    q: Result<Query<RescoreQuery>, QueryRejection>,
) -> Response {
    let Ok(Query(q)) = q else {
        return errors::bad_frame("`from` must be a grain step, an integer");
    };
    let db = match state.connect().await {
        Ok(db) => db,
        Err(res) => return res,
    };
    if let Err(e) = state.recorder(db.clone()).world(workspace_id, &world).await {
        return errors::run_error(e, &world);
    }
    let payload = ScorePayload {
        workspace_id,
        world,
        force_from: q.from,
    };
    match enqueue_score(&db, &*state.queue, &payload).await {
        Ok(task_id) => (StatusCode::ACCEPTED, Json(RescoreResponse { task_id })).into_response(),
        Err(why) => errors::internal(why),
    }
}
