//! `/api/projects/{project_id}/semantic/metric-tree/projection` — the
//! scenario canvas's time axis, for customer-app bundles.
//!
//! Sibling of [`super::metric_tree`], which carries every other metric-tree op
//! on this surface; separated only because that file is already at its size
//! budget. Same posture as the ops there: enter through the customer-app gate,
//! load the layer from the compile boundary, cache on the request body.
//!
//! The analysis itself is NOT reimplemented here — validation, seasonality
//! resolution, the bucketed query and the fit are
//! `run_projection` (`oxy_metric_monitoring::metric_tree_projection_run`),
//! shared verbatim with the IDE handler, so a curve an SDK bundle draws is the
//! curve the Metric Tree canvas draws. Its executor factory and instance-scope
//! rule come from `oxy_workspace_runtime::metric_tree_exec`.
//!
//! **FleetOk**, like `baseline` and the rest of this data plane — pinned by
//! `public_route_roles` in this crate. The
//! scan resolves through the compile boundary first and the working copy
//! second, and warehouse execution needs only config + secrets, so any
//! replica answers it (the same argument `router/workspace.rs` makes for the
//! IDE twin). That is also why nothing below may read the working copy
//! directly: the one thing that did — the bucketing timezone — now comes
//! from the compiled `.monitor.yml` (`monitor_settings_lossy`).

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use entity::workspace_members::WorkspaceRole;
use uuid::Uuid;

use oxy_app_core::AppState;

use crate::custom_apps_gates::enter_semantic_boundary;
use oxy_metric_monitoring::metric_tree_projection::ProjectionRequest;
use oxy_metric_monitoring::metric_tree_projection_run::{
    ProjectionError, ProjectionOutcome, ProjectionRun, monitor_settings_lossy, run_projection,
};
use oxy_workspace_runtime::custom_apps_gates::parse_versioned_body;
use oxy_workspace_runtime::metric_tree_exec::{ProjectionExec, baseline_scope_core};
use oxy_workspace_runtime::monitor_timezone::monitor_timezone_of;
use oxy_workspace_runtime::semantic_boundary::{
    cache_lookup, cache_store, err_with_code, load_layer, wants_refresh,
};

/// Map the shared projection core's error onto this surface's coded envelope.
///
/// The workspace twin answers through `MetricTreeError`'s own `IntoResponse`;
/// bundles read `{ message, code }`, so the variants are re-stated here rather
/// than borrowed. `NotFound` keeps the same code `baseline` uses for an
/// unknown lever — it is the same typo with the same fix, and an SDK switching
/// on the code should not have to learn a second spelling of it. Pinned by
/// `projection_error_codes` below.
fn projection_error(err: ProjectionError) -> Response {
    match err {
        ProjectionError::NotFound(m) => {
            err_with_code(StatusCode::NOT_FOUND, m, "measure_not_found")
        }
        ProjectionError::BadRequest(m) => {
            err_with_code(StatusCode::BAD_REQUEST, m, "projection_bad_request")
        }
        // Carries the timeout's "shorten the period or coarsen the grain"
        // advice, which is the caller's to act on — this surface passes its
        // op-failure text through for the same reason `explain` does.
        ProjectionError::Op(e) => {
            tracing::error!("metric-tree projection failed: {e}");
            err_with_code(StatusCode::INTERNAL_SERVER_ERROR, e, "projection_failed")
        }
    }
}

/// `POST .../metric-tree/projection` — bucketed history plus the forward
/// curve, for the levers and everything downstream of them.
///
/// The third leg of scenario forecasting, after `baseline` (levels) and
/// `predict` (pure propagation): this is the only one that draws time. It
/// returns the BASELINE curve only — composing the scenario's second curve is
/// arithmetic over this and a `predict` result, and belongs on the client so
/// a lever edit doesn't cost a warehouse query per keystroke.
pub async fn post_projection(
    State(app_state): State<AppState>,
    Path(project_id): Path<Uuid>,
    uri: Uri,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    // Gate before cache read so a cached hit can't bypass authorization.
    let boundary = match enter_semantic_boundary(&headers, project_id, &app_state).await {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let key = String::from_utf8_lossy(&body).into_owned();
    if let Some(hit) = cache_lookup(&boundary, "mt-projection", &key, wants_refresh(uri.query())) {
        return hit;
    }
    let req: ProjectionRequest = match parse_versioned_body(&body) {
        Ok(r) => r,
        Err(resp) => return resp,
    };
    let layer = match load_layer(boundary.scan.clone()).await {
        Ok(l) => l,
        Err(resp) => return resp,
    };
    // The executor needs config + secrets, never the disk; downgrading here
    // says so rather than handing over a working copy it must not use.
    let workspace_manager = boundary
        .proj_ctx
        .workspace_manager()
        .clone()
        .into_read_only();
    let compiled = workspace_manager.config_manager.monitor_config().await;
    // The runner's lenient timezone reader, so the projection buckets in the
    // zone explain and scan do (depth E9b).
    let timezone = monitor_timezone_of(&compiled);
    let settings = monitor_settings_lossy(workspace_manager.workspace_id, compiled, timezone);
    let exec = ProjectionExec {
        workspace_manager,
        user_id: boundary.user_id,
        // Customer-app requests carry no workspace role of their own to read
        // through; Viewer matches `runner_for`'s read-only posture here.
        role: WorkspaceRole::Viewer,
        // No pre-aggregation cache on this surface: the refresh-key cache is
        // attached by the workspace middleware, which bundles never pass
        // through. Rollups are still consulted, just without the shared
        // freshness memo.
        preagg_cache: None,
        preagg_renewal_threshold_secs: 120,
        pool_ceiling: oxy_app_core::config::BootConfig::current()
            .airhouse_pool
            .ceiling(),
    };
    let run = ProjectionRun {
        tree: oxy_semantic::build_metric_tree(&layer),
        layer,
        req,
        settings,
    };
    match run_projection(run, baseline_scope_core, exec.executor_factory()).await {
        // A warehouse that was down when this ran is not a fact about the
        // workspace, and caching it would make `?refresh` the only way back —
        // same rule `baseline` follows. The refusals still ship.
        Ok(ProjectionOutcome {
            response,
            query_failed: true,
        }) => {
            tracing::warn!(
                project_id = %boundary.project_id(),
                "metric-tree projection query partially failed; responding without caching"
            );
            axum::Json(response).into_response()
        }
        Ok(ProjectionOutcome { response, .. }) => {
            cache_store(&boundary, "mt-projection", &key, &response)
        }
        Err(e) => projection_error(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projection_error_codes() {
        let status = |e: ProjectionError| projection_error(e).status();
        assert_eq!(
            status(ProjectionError::NotFound("m".into())),
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            status(ProjectionError::BadRequest("b".into())),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            status(ProjectionError::Op("o".into())),
            StatusCode::INTERNAL_SERVER_ERROR
        );
    }
}
