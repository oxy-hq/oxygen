//! Comparisons (design §3): start one decision's sides together, and read them back with
//! the gap each held set of levers costs. Transport only; `crate::decision::comparison`
//! owns the logic, and each side is an ordinary run under the run routes' gates.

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
use crate::decision::comparison::{self, Side};
use crate::decision::reach::{SemanticEntityPlaces, scope_view};
use crate::decision::read;
use crate::decision::start::{StartRequest, Starter};
use crate::decision::{Mode, RequestBudgets, RunEnvironment};
use oxy_host_dispatch::gate_response::{err, err_with_code};
use oxy_server_authz::Caller;

/// `POST …/decisions/{name}/comparisons`.
#[derive(Debug, Deserialize)]
struct StartBody {
    /// The first is the reference (conventionally `{ name: "joint", hold: [] }`).
    sides: Vec<Side>,
    #[serde(default)]
    budgets: RequestBudgets,
    #[serde(default)]
    environment: RunEnvironment,
}

/// `POST /api/projects/{project_id}/decisions/{name}/comparisons`: queue every side →
/// `202 { comparison_id, runs: [{ side, run_id }] }`.
pub async fn start_decision_comparison(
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
        mode: Mode::Optimize,
        candidates: vec![],
        budgets: body.budgets,
        environment: body.environment,
        keep_detail: false,
        window: None,
        parameters: None,
        hold: vec![],
        comparison: None,
        series: None,
        starter: Starter::Caller(Caller::from_user(&ctx.user)),
    };
    match comparison::start(ports.apps.as_ref(), &ctx.db, base, &body.sides).await {
        Ok((id, runs)) => {
            let runs: Vec<_> = (runs.iter())
                .map(|(side, run_id)| json!({ "side": side, "run_id": run_id }))
                .collect();
            let body = json!({ "comparison_id": id, "runs": runs, "status": "queued" });
            (StatusCode::ACCEPTED, Json(body)).into_response()
        }
        Err(e) => start_error(&e),
    }
}

fn not_found() -> Response {
    err_with_code(
        StatusCode::NOT_FOUND,
        "decision comparison not found",
        "decision_comparison_not_found",
    )
}

/// `GET /api/projects/{project_id}/decisions/comparisons/{comparison_id}`: each side's run
/// as the poll route shows it (the caller's reach applied), and the `gaps`. A comparison
/// any side of which the caller may not see is not found.
pub async fn read_decision_comparison(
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
        error!(comparison = %id, error = %e, "decision comparison read failed");
        err(StatusCode::INTERNAL_SERVER_ERROR, "read failed")
    };
    let runs = match comparison::load(&ctx.db, project_id, id).await {
        Ok(runs) if !runs.is_empty() => runs,
        Ok(_) => return not_found(),
        Err(e) => return failed(e.to_string()),
    };
    let caller = Caller::from_user(&ctx.user);
    let places = SemanticEntityPlaces {
        db: ctx.db.clone(),
        ports: ports.clone(),
    };
    let mut sides = Vec::with_capacity(runs.len());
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
        sides.push((comparison::side_of(run).unwrap_or_default(), view));
    }
    let refs: Vec<(String, &read::RunView)> = sides.iter().map(|(n, v)| (n.clone(), v)).collect();
    let gaps = comparison::gaps(&refs);
    let sides: Vec<_> = (sides.into_iter())
        .map(|(side, run)| json!({ "side": side, "run": run }))
        .collect();
    Json(json!({ "comparison_id": id, "sides": sides, "gaps": gaps })).into_response()
}
