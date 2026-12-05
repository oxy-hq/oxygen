//! Backtest series: replay one decision over consecutive past windows, and read the windows
//! back pooled. Transport only; `crate::decision::backtest_series` owns the logic, and each
//! window is an ordinary `backtest` run under the run routes' gates.

use axum::Extension;
use axum::Json;
use axum::extract::Path;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use oxy_surface_core::decision_ports::DecisionPorts;
use serde::Deserialize;
use serde_json::json;
use tracing::error;
use uuid::Uuid;

use super::decision_run::start_error;
use crate::api::gates::{check_custom_app_gates, parse_versioned_body};
use crate::decision::backtest_series;
use crate::decision::reach::{SemanticEntityPlaces, scope_view};
use crate::decision::read;
use crate::decision::start::{StartRequest, Starter};
use crate::decision::{Mode, RequestBudgets, RunEnvironment};
use oxy_decision_wire::window::DecisionWindow;
use oxy_host_dispatch::gate_response::{err, err_with_code};
use oxy_server_authz::Caller;
use serde_json::{Map, Value};

/// `POST …/decisions/{name}/backtests`.
#[derive(Debug, Deserialize)]
struct StartBody {
    /// The span to replay, `[start, end)`.
    window: DecisionWindow,
    /// Each window's length: `168h`, `7d`, `1w`.
    every: String,
    /// Candidates replayed beside the then-live parameters in every window.
    #[serde(default)]
    candidates: Vec<Map<String, Value>>,
    /// The then-live parameters for every window; else `currentParameters` as of each.
    #[serde(default)]
    parameters: Option<Map<String, Value>>,
    #[serde(default)]
    budgets: RequestBudgets,
    #[serde(default)]
    environment: RunEnvironment,
}

/// `POST /api/projects/{project_id}/decisions/{name}/backtests`: queue a backtest per window
/// → `202 { series_id, runs: [{ window, run_id }] }`.
pub async fn start_decision_backtest_series(
    Extension(ports): Extension<DecisionPorts>,
    Path((project_id, name)): Path<(Uuid, String)>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let ctx = match check_custom_app_gates(&ports, &headers, project_id).await {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    let body: StartBody = match parse_versioned_body(&body) {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let base = StartRequest {
        workspace_id: project_id,
        org_id: ctx.org_id,
        decision_name: name,
        mode: Mode::Backtest,
        candidates: body.candidates,
        budgets: body.budgets,
        environment: body.environment,
        keep_detail: false,
        window: None,
        parameters: body.parameters,
        hold: vec![],
        comparison: None,
        series: None,
        starter: Starter::Caller(Caller::from_user(&ctx.user)),
    };
    match backtest_series::start(
        ports.apps.as_ref(),
        &ctx.db,
        base,
        &body.window,
        &body.every,
    )
    .await
    {
        Ok((id, runs)) => {
            let runs: Vec<_> = (runs.iter())
                .map(|(window, run_id)| json!({ "window": window, "run_id": run_id }))
                .collect();
            let body = json!({ "series_id": id, "runs": runs, "status": "queued" });
            (StatusCode::ACCEPTED, Json(body)).into_response()
        }
        Err(e) => start_error(&e),
    }
}

fn not_found() -> Response {
    err_with_code(
        StatusCode::NOT_FOUND,
        "decision backtest series not found",
        "decision_backtest_series_not_found",
    )
}

/// `GET /api/projects/{project_id}/decisions/backtests/{series_id}`: each window's run as
/// the poll route shows it (the caller's reach applied), and the windows `pooled`. A series
/// any window of which the caller may not see is not found.
pub async fn read_decision_backtest_series(
    Extension(ports): Extension<DecisionPorts>,
    Path((project_id, id)): Path<(Uuid, String)>,
    headers: HeaderMap,
) -> Response {
    let ctx = match check_custom_app_gates(&ports, &headers, project_id).await {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    let Ok(id) = Uuid::parse_str(&id) else {
        return not_found();
    };
    let failed = |e: String| {
        error!(series = %id, error = %e, "decision backtest series read failed");
        err(StatusCode::INTERNAL_SERVER_ERROR, "read failed")
    };
    let runs = match backtest_series::load(&ctx.db, project_id, id).await {
        Ok(runs) if !runs.is_empty() => runs,
        Ok(_) => return not_found(),
        Err(e) => return failed(e.to_string()),
    };
    let caller = Caller::from_user(&ctx.user);
    let places = SemanticEntityPlaces {
        db: ctx.db.clone(),
        ports: ports.clone(),
    };
    let mut windows = Vec::with_capacity(runs.len());
    for run in &runs {
        match read::may_see(ports.apps.as_ref(), &ctx.db, &caller, ctx.org_id, run).await {
            Ok(true) => {}
            Ok(false) => return not_found(),
            Err(e) => return failed(e.to_string()),
        }
        let mut view = match read::view(&ctx.db, run).await {
            Ok(v) => v,
            Err(e) => return failed(e.to_string()),
        };
        if let Err(e) = scope_view(&ctx.db, (ctx.org_id, &ctx.user), run, &mut view, &places).await
        {
            return failed(e);
        }
        windows.push((run.request.get("window").cloned(), view));
    }
    let views: Vec<&read::RunView> = windows.iter().map(|(_, v)| v).collect();
    let pooled = backtest_series::pool(&views);
    let windows: Vec<_> = (windows.into_iter())
        .map(|(window, run)| json!({ "window": window, "run": run }))
        .collect();
    Json(json!({ "series_id": id, "windows": windows, "pooled": pooled })).into_response()
}
