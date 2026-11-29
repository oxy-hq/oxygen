//! `POST .../semantic/metric-tree/projection` — history and a forward curve for
//! the scenario canvas's levers and everything downstream of them.
//!
//! The host half: resolve the scan, read `.monitor.yml` through the compile
//! boundary, build the executor from Oxy's connector pool, and run the query
//! and the fits off the async runtime. The pure half — the wire shapes,
//! validation, seasonality resolution, the per-view read and the fit — is
//! `oxy_metric_monitoring::metric_tree_projection`, re-exported below.

use axum::extract::Json;
use oxy_auth::extractor::AuthenticatedUserExtractor;

use oxy_app_core::preagg_cache_ctx::PreaggCacheCtx;
use oxy_metric_monitoring::metric_tree_projection_run::{
    ProjectionError, ProjectionRun, monitor_settings_lossy,
};
use oxy_server_authz::workspace_role::EffectiveWorkspaceRole;
use oxy_workspace_runtime::metric_tree_exec::{baseline_scope_core, load_layer_at, resolve_scan};
use oxy_workspace_runtime::request::workspace_context::WorkspaceManagerReadOnly;

// The projection itself (`run_projection`, its error and outcome) lives in
// `oxy-metric-monitoring` beside the pure half — wire shapes, validation,
// seasonality, the per-view read and the fit. The executor factory and the
// instance-scope rule it is handed come from `oxy_workspace_runtime::metric_tree_exec`.
// All re-exported so every `metric_tree_projection::` path holds.
pub use oxy_metric_monitoring::metric_tree_projection::{
    ForecastPoint, HistoryPoint, MAX_PROJECTION_HORIZON, MeasureProjection, ProjectionRefusal,
    ProjectionRequest, ProjectionResponse, parse_series,
};
pub use oxy_metric_monitoring::metric_tree_projection_run::{ProjectionOutcome, run_projection};
pub use oxy_workspace_runtime::metric_tree_exec::{MetricTreeError, ProjectionExec};

/// The projection's error in this surface's currency, which answers it
/// through `MetricTreeError`'s `IntoResponse`: an unknown lever or instance is
/// a 404, an out-of-range request a 400, a warehouse or runtime failure a 500.
/// Pinned by `projection_error_status_codes` below.
fn projection_error(err: ProjectionError) -> MetricTreeError {
    match err {
        ProjectionError::NotFound(m) => MetricTreeError::NotFound(m),
        ProjectionError::BadRequest(m) => MetricTreeError::BadRequest(m),
        ProjectionError::Op(m) => MetricTreeError::Op(m),
    }
}

/// `POST .../semantic/metric-tree/projection` — history and forward curve for
/// the levers and everything downstream of them.
pub async fn post_projection(
    WorkspaceManagerReadOnly(workspace_manager): WorkspaceManagerReadOnly,
    AuthenticatedUserExtractor(user): AuthenticatedUserExtractor,
    EffectiveWorkspaceRole(role): EffectiveWorkspaceRole,
    preagg_ctx: PreaggCacheCtx,
    Json(req): Json<ProjectionRequest>,
) -> Result<Json<ProjectionResponse>, MetricTreeError> {
    // The scan source owns a materialised tempdir; hold it until the
    // projection has finished every read of `scan_path`.
    let source = resolve_scan(&workspace_manager).await?;
    let layer = load_layer_at(&source.scan)?;
    // One read of `.monitor.yml`, compiled row first, for BOTH things the
    // projection takes from it: the file-level `timezone` the query buckets in
    // and the entries seasonality resolves against. Unconditional, because the
    // timezone is needed even when the request pins its own periods — and
    // because this route is FleetOk, so the answer must not depend on which
    // replica holds a working copy.
    let settings = monitor_settings_lossy(
        workspace_manager.workspace_id,
        workspace_manager.config_manager.monitor_config().await,
    );
    let exec = ProjectionExec {
        preagg_cache: preagg_ctx.cache.clone(),
        preagg_renewal_threshold_secs: preagg_ctx
            .renewal_threshold_secs_or(&workspace_manager.config_manager),
        workspace_manager,
        user_id: user.id,
        role,
    };
    let run = ProjectionRun {
        tree: oxy_semantic::build_metric_tree(&layer),
        layer,
        req,
        settings,
    };
    let outcome = run_projection(run, baseline_scope_core, exec.executor_factory())
        .await
        .map_err(projection_error)?;
    Ok(Json(outcome.response))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::StatusCode;
    use axum::response::IntoResponse;

    #[test]
    fn projection_error_status_codes() {
        let status = |e: ProjectionError| projection_error(e).into_response().status();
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
