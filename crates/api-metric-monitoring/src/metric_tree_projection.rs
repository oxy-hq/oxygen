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

use contracts_authz::workspace_role::EffectiveWorkspaceRole;
use oxy::adapters::workspace::extract::ScanInputs;
use oxy_app_core::preagg_cache_ctx::PreaggCacheCtx;
use oxy_config::monitor_timezone::monitor_timezone_of;
use oxy_metric_monitoring::metric_tree_projection_run::{
    ProjectionError, ProjectionRun, monitor_settings_lossy,
};
use oxy_workspace_request::WithState;
use oxy_workspace_runtime::metric_tree_exec::{baseline_scope_core, load_layer_at, resolve_scan};
type WithLocalDuckDb<E> = WithState<E, &'static dyn agentic_connector::LocalDuckDb>;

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
    WithState(ScanInputs(workspace_manager, compile), local_duckdb): WithLocalDuckDb<ScanInputs>,
    AuthenticatedUserExtractor(user): AuthenticatedUserExtractor,
    EffectiveWorkspaceRole(role): EffectiveWorkspaceRole,
    preagg_ctx: PreaggCacheCtx,
    Json(req): Json<ProjectionRequest>,
) -> Result<Json<ProjectionResponse>, MetricTreeError> {
    // The scan source owns a materialised tempdir; hold it until the
    // projection has finished every read of `scan_path`.
    let source = resolve_scan(&workspace_manager, &compile).await?;
    let layer = load_layer_at(&source.scan)?;
    // One read of `.monitor.yml`, compiled row first, for BOTH things the
    // projection takes from it: the file-level `timezone` the query buckets in
    // and the entries seasonality resolves against. Unconditional, because the
    // timezone is needed even when the request pins its own periods — and
    // because this route is FleetOk, so the answer must not depend on which
    // replica holds a working copy.
    let compiled = workspace_manager.config_manager.monitor_config().await;
    // The runner's lenient timezone reader, so the projection buckets in the
    // zone explain and scan do (depth E9b).
    let timezone = monitor_timezone_of(&compiled);
    let settings = monitor_settings_lossy(workspace_manager.workspace_id, compiled, timezone);
    let exec = ProjectionExec {
        preagg_cache: preagg_ctx.cache.clone(),
        preagg_renewal_threshold_secs: preagg_ctx
            .renewal_threshold_secs_or(&workspace_manager.config_manager),
        workspace_manager: std::sync::Arc::new(workspace_manager),
        user_id: user.id,
        role,
        ports: crate::runtime_pool::projection_ports(local_duckdb),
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

    /// The runner and the projection read one timezone (depth E9b).
    ///
    /// The runner buckets with `monitor_timezone_of`; the projection's settings
    /// take their timezone from the same reader. Wherever the strict parse
    /// (`parse_monitor_settings`) succeeds on a real zone, the reader must
    /// equal its `timezone`. Each case states what both return; 4b and 5 are
    /// the two places they differ on purpose.
    #[test]
    fn the_runner_and_the_projection_read_one_timezone() {
        use oxy_metric_monitoring::metric_tree_projection::parse_monitor_settings;
        use serde_json::json;

        let ws = uuid::Uuid::nil();
        let settings_tz = |compiled: Result<Option<serde_json::Value>, String>| {
            let tz = monitor_timezone_of(&compiled);
            monitor_settings_lossy(ws, compiled, tz).timezone
        };

        // 1. A valid file declaring a zone: both return the zone.
        let valid = json!({ "timezone": "America/Los_Angeles", "monitors": [] });
        let strict = parse_monitor_settings(valid.clone()).expect("valid file parses");
        assert_eq!(strict.timezone.as_deref(), Some("America/Los_Angeles"));
        assert_eq!(
            monitor_timezone_of::<String>(&Ok(Some(valid.clone()))),
            strict.timezone
        );
        assert_eq!(settings_tz(Ok(Some(valid))), strict.timezone);

        // 2. A valid file declaring no zone: both return None (UTC).
        let no_zone = json!({ "monitors": [] });
        let strict = parse_monitor_settings(no_zone.clone()).expect("valid file parses");
        assert_eq!(strict.timezone, None);
        assert_eq!(
            monitor_timezone_of::<String>(&Ok(Some(no_zone.clone()))),
            None
        );
        assert_eq!(settings_tz(Ok(Some(no_zone))), None);

        // 3. No config row (no `.monitor.yml`): both return None (UTC).
        assert_eq!(monitor_timezone_of::<String>(&Ok(None)), None);
        assert_eq!(settings_tz(Ok(None)), None);

        // 4. A `timezone` that is not a string: the strict parse refuses the
        //    file, and both return None (UTC).
        let bad_zone = json!({ "timezone": ["not", "a", "string"] });
        assert!(parse_monitor_settings(bad_zone.clone()).is_err());
        assert_eq!(
            monitor_timezone_of::<String>(&Ok(Some(bad_zone.clone()))),
            None
        );
        assert_eq!(settings_tz(Ok(Some(bad_zone))), None);

        // 4b. A string that is not an IANA zone: the strict parse passes it
        //     through (only the scan's loader checks names), so the projection
        //     used to send it to the warehouse and fail. The reader refuses it
        //     the way the scan's loader does, and both return None (UTC).
        let unknown = json!({ "timezone": "America/LosAngeles" });
        assert_eq!(
            parse_monitor_settings(unknown.clone())
                .expect("the strict parse does not check names")
                .timezone
                .as_deref(),
            Some("America/LosAngeles")
        );
        assert_eq!(
            monitor_timezone_of::<String>(&Ok(Some(unknown.clone()))),
            None
        );
        assert_eq!(settings_tz(Ok(Some(unknown))), None);

        // 5. The broken file, pinned on purpose: a valid zone plus an unknown
        //    key. The strict parse refuses it (`MonitorConfig` denies unknown
        //    fields), so the projection used to fall back to UTC. It no longer
        //    does: both the runner and the projection return the declared zone.
        //    The scan path still reports the file as an error.
        let broken = json!({ "timezone": "Europe/Amsterdam", "not_a_key": 1 });
        assert!(parse_monitor_settings(broken.clone()).is_err());
        assert_eq!(
            monitor_timezone_of::<String>(&Ok(Some(broken.clone()))).as_deref(),
            Some("Europe/Amsterdam")
        );
        assert_eq!(
            settings_tz(Ok(Some(broken))).as_deref(),
            Some("Europe/Amsterdam")
        );
    }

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
