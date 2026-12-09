//! Decision runs for custom-app bundles: start, poll, cancel, and read a run's detail; and
//! the workspace's runs listed, for the IDE's Decisions page.
//!
//! Transport only. Each handler runs the custom-app gate first, then asks
//! `crate::decision::{start, read}`, which own the logic: the run is queued on the task
//! queue (never driven here), and the caller must be able to open the app the decision's
//! `app:` names. A decision that does not exist and one whose app is out of reach answer
//! the same 404, so a caller cannot probe which decisions exist.

use axum::Extension;
use axum::Json;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Path, Query};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use entity::decision_runs;
use oxy_surface_core::decision_ports::DecisionPorts;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use tracing::error;
use uuid::Uuid;

use crate::api::gates::{CustomAppContext, check_custom_app_gates, parse_versioned_body};
use crate::decision::detail_airhouse::AirhouseDetailSink;
use crate::decision::list::{ListError, ListQuery, list_runs};
use crate::decision::reach::{SemanticEntityPlaces, coverage, entity_scope, scope_view};
use crate::decision::read::{self, Cancel, DetailQuery};
use crate::decision::search_trace::{self, TraceError};
use crate::decision::start::{StartError, StartRequest, Starter, start_run};
use crate::decision::{Mode, RequestBudgets, RunEnvironment};
use oxy_access::Caller;
use oxy_decision_wire::window::DecisionWindow;
use oxy_host_dispatch::gate_response::{err, err_with_code};

/// `POST …/decisions/{name}/runs`.
#[derive(Debug, Deserialize)]
struct StartBody {
    mode: Mode,
    #[serde(default)]
    candidates: Vec<Map<String, Value>>,
    #[serde(default)]
    budgets: RequestBudgets,
    #[serde(default)]
    environment: RunEnvironment,
    #[serde(default)]
    detail: bool,
    /// `backtest`'s past window.
    #[serde(default)]
    window: Option<DecisionWindow>,
    /// `backtest`'s then-live parameters.
    #[serde(default)]
    parameters: Option<Map<String, Value>>,
    /// `optimize`'s parameters held at their live values.
    #[serde(default)]
    hold: Vec<String>,
}

pub(crate) fn start_error(e: &StartError) -> Response {
    let (status, code) = match e {
        StartError::BadRequest(_) => (StatusCode::BAD_REQUEST, "decision_run_invalid"),
        StartError::NotFound(_) => (StatusCode::NOT_FOUND, "decision_not_found"),
        StartError::TooMany(_) => (StatusCode::TOO_MANY_REQUESTS, "decision_runs_in_flight"),
        StartError::NotCompiled(_) => (StatusCode::SERVICE_UNAVAILABLE, "decision_needs_compile"),
        StartError::Internal(_) => (StatusCode::INTERNAL_SERVER_ERROR, "decision_run_failed"),
    };
    err_with_code(status, e.to_string(), code)
}

fn run_not_found() -> Response {
    err_with_code(
        StatusCode::NOT_FOUND,
        "decision run not found",
        "decision_run_not_found",
    )
}

/// `POST /api/projects/{project_id}/decisions/{name}/runs`: queue a run → `202 { run_id }`.
pub async fn start_decision_run(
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
    let req = StartRequest {
        workspace_id: project_id,
        org_id: ctx.org_id,
        decision_name: name,
        mode: body.mode,
        candidates: body.candidates,
        budgets: body.budgets,
        environment: body.environment,
        keep_detail: body.detail,
        window: body.window,
        parameters: body.parameters,
        hold: body.hold,
        comparison: None,
        series: None,
        starter: Starter::Caller(Caller::from_user(&ctx.user)),
    };
    match start_run(ports.apps.as_ref(), &ctx.db, req).await {
        Ok(run_id) => (
            StatusCode::ACCEPTED,
            Json(json!({ "run_id": run_id, "status": "queued" })),
        )
            .into_response(),
        Err(e) => start_error(&e),
    }
}

/// `GET /api/projects/{project_id}/decisions/runs?status=&decision=&limit=&offset=`: the
/// workspace's runs the caller may see, newest first, with the per-status counts, the
/// in-flight count against the cap and the compiled decisions.
pub async fn list_decision_runs(
    Extension(ports): Extension<DecisionPorts>,
    Path(project_id): Path<Uuid>,
    headers: HeaderMap,
    // Parsed after the gate, so an unauthenticated caller learns nothing from a 400.
    q: Result<Query<ListQuery>, QueryRejection>,
) -> Response {
    let ctx = match check_custom_app_gates(&ports, &headers, project_id).await {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    let Ok(Query(q)) = q else {
        return err_with_code(
            StatusCode::BAD_REQUEST,
            "invalid runs query",
            "decision_runs_invalid_query",
        );
    };
    let places = SemanticEntityPlaces {
        db: ctx.db.clone(),
        ports: ports.clone(),
    };
    match list_runs(&ctx.db, &ctx.user, (ctx.org_id, project_id), q, &places).await {
        Ok(list) => Json(list).into_response(),
        Err(ListError::BadRequest(why)) => {
            err_with_code(StatusCode::BAD_REQUEST, why, "decision_runs_invalid_query")
        }
        Err(ListError::Internal(why)) => {
            error!(%project_id, error = %why, "decision runs list failed");
            err(StatusCode::INTERNAL_SERVER_ERROR, "list failed")
        }
    }
}

/// The gate, then the run of this workspace the caller may see; any miss is a response.
async fn gated_run(
    ports: &DecisionPorts,
    headers: &HeaderMap,
    project_id: Uuid,
    run_id: &str,
) -> Result<(CustomAppContext, decision_runs::Model), Response> {
    let ctx = check_custom_app_gates(ports, headers, project_id).await?;
    let Ok(run_id) = Uuid::parse_str(run_id) else {
        return Err(err_with_code(
            StatusCode::BAD_REQUEST,
            "invalid run_id",
            "decision_run_invalid_id",
        ));
    };
    let failed = |e: sea_orm::DbErr| {
        error!(%run_id, error = %e, "decision run lookup failed");
        err(StatusCode::INTERNAL_SERVER_ERROR, "lookup failed")
    };
    let run = read::load_run(&ctx.db, project_id, run_id)
        .await
        .map_err(failed)?
        .ok_or_else(run_not_found)?;
    let caller = Caller::from_user(&ctx.user);
    if !read::may_see(ports.apps.as_ref(), &ctx.db, &caller, ctx.org_id, &run)
        .await
        .map_err(failed)?
    {
        return Err(run_not_found());
    }
    Ok((ctx, run))
}

/// `GET /api/projects/{project_id}/decisions/runs/{run_id}`: the run (with its inputs'
/// as-of times and notes), its candidates and sensitivity.
pub async fn poll_decision_run(
    Extension(ports): Extension<DecisionPorts>,
    Path((project_id, run_id)): Path<(Uuid, String)>,
    headers: HeaderMap,
) -> Response {
    let (ctx, run) = match gated_run(&ports, &headers, project_id, &run_id).await {
        Ok(found) => found,
        Err(resp) => return resp,
    };
    let mut view = match read::view(&ctx.db, &run).await {
        Ok(view) => view,
        Err(e) => {
            error!(run_id = %run.run_id, error = %e, "decision run read failed");
            return err(StatusCode::INTERNAL_SERVER_ERROR, "read failed");
        }
    };
    let places = SemanticEntityPlaces {
        db: ctx.db.clone(),
        ports: ports.clone(),
    };
    match scope_view(&ctx.db, (ctx.org_id, &ctx.user), &run, &mut view, &places).await {
        Ok(()) => Json(view).into_response(),
        Err(why) => {
            error!(run_id = %run.run_id, error = %why, "decision run reach scope failed");
            err(StatusCode::SERVICE_UNAVAILABLE, "read failed")
        }
    }
}

/// `POST /api/projects/{project_id}/decisions/runs/{run_id}/cancel`: close the run and stop
/// its worker; a run already closed answers 409.
pub async fn cancel_decision_run(
    Extension(ports): Extension<DecisionPorts>,
    Path((project_id, run_id)): Path<(Uuid, String)>,
    headers: HeaderMap,
) -> Response {
    let (ctx, run) = match gated_run(&ports, &headers, project_id, &run_id).await {
        Ok(found) => found,
        Err(resp) => return resp,
    };
    match read::cancel(&ctx.db, &run).await {
        Ok(Cancel::Cancelled) => {
            Json(json!({ "run_id": run.run_id, "status": "cancelled" })).into_response()
        }
        Ok(Cancel::AlreadyClosed(status)) => err_with_code(
            StatusCode::CONFLICT,
            format!("decision run is already {status}"),
            "decision_run_closed",
        ),
        Err(e) => {
            error!(run_id = %run.run_id, error = %e, "decision cancel failed");
            err(StatusCode::INTERNAL_SERVER_ERROR, "cancel failed")
        }
    }
}

/// `GET /api/projects/{project_id}/decisions/runs/{run_id}/detail?candidate=&entity=&field=&limit=`:
/// per-entity per-step detail from the workspace's Airhouse, at most `limit` (≤ 10 000) rows,
/// of the entities inside the caller's location reach.
pub async fn read_decision_detail(
    Extension(ports): Extension<DecisionPorts>,
    Path((project_id, run_id)): Path<(Uuid, String)>,
    headers: HeaderMap,
    // Parsed after the gate, so an unauthenticated caller learns nothing from a 400.
    q: Result<Query<DetailQuery>, QueryRejection>,
) -> Response {
    let (ctx, run) = match gated_run(&ports, &headers, project_id, &run_id).await {
        Ok(found) => found,
        Err(resp) => return resp,
    };
    let Ok(Query(q)) = q else {
        return err_with_code(
            StatusCode::BAD_REQUEST,
            "invalid detail query",
            "decision_detail_invalid_query",
        );
    };
    // Only the entities inside the caller's location reach (review I6).
    let places = SemanticEntityPlaces {
        db: ctx.db.clone(),
        ports: ports.clone(),
    };
    let scope = match entity_scope(&ctx.db, ctx.org_id, &ctx.user, &run, &places).await {
        Ok(scope) => scope,
        Err(why) => return detail_failed(run.run_id, &why),
    };
    // A caller the run reaches past gets the baseline's detail only (rulings R35, B15).
    let coverage = coverage(&run, &scope, &places).await;
    let sink = AirhouseDetailSink::production();
    match read::read_detail(&sink, &run, q, &scope, coverage).await {
        Ok(view) => Json(view).into_response(),
        Err(why) => detail_failed(run.run_id, &why),
    }
}

/// `GET /api/projects/{project_id}/decisions/runs/{run_id}/search`: how an `optimize`
/// reached its pick, rebuilt from its saved scores. Withheld, with the poll's note, from a
/// caller the run reaches past: the rounds rank candidates over every entity (B15).
pub async fn trace_decision_search(
    Extension(ports): Extension<DecisionPorts>,
    Path((project_id, run_id)): Path<(Uuid, String)>,
    headers: HeaderMap,
) -> Response {
    let (ctx, run) = match gated_run(&ports, &headers, project_id, &run_id).await {
        Ok(found) => found,
        Err(resp) => return resp,
    };
    let places = SemanticEntityPlaces {
        db: ctx.db.clone(),
        ports: ports.clone(),
    };
    let conflict = |e: TraceError, code: &'static str| {
        err_with_code(StatusCode::CONFLICT, e.to_string(), code)
    };
    match search_trace::traced(&ctx.db, ctx.org_id, &ctx.user, &run, &places).await {
        Ok(view) => Json(view).into_response(),
        Err(e @ TraceError::NotOptimize) => conflict(e, "decision_search_not_optimize"),
        Err(e @ TraceError::NotReady) => conflict(e, "decision_search_not_ready"),
        Err(e @ TraceError::SpecChanged) => conflict(e, "decision_search_spec_changed"),
        Err(e @ TraceError::PerEntity) => conflict(e, "decision_search_per_entity"),
        Err(e @ TraceError::Pruned) => conflict(e, "decision_search_pruned"),
        Err(TraceError::Internal(why)) => {
            error!(run_id = %run.run_id, error = %why, "decision search trace failed");
            err(StatusCode::INTERNAL_SERVER_ERROR, "trace failed")
        }
    }
}

/// A detail read that failed for a reason other than "no Airhouse". `why` is the sink's
/// raw text (Airhouse and SQL errors): logged, never sent to the app.
fn detail_failed(run_id: Uuid, why: &str) -> Response {
    error!(%run_id, error = %why, "decision detail read failed");
    err_with_code(
        StatusCode::SERVICE_UNAVAILABLE,
        "detail read failed",
        "decision_detail_unavailable",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn decision_detail_failure_says_nothing_of_the_sink() {
        let why = "detail read: [42P01] relation oxy_decision.secret_table at 10.0.0.7:5445";
        let resp = detail_failed(Uuid::nil(), why);
        assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["code"], "decision_detail_unavailable", "{body}");
        let text = body.to_string();
        for leak in ["42P01", "secret_table", "10.0.0.7", "relation"] {
            assert!(
                !text.contains(leak),
                "the client sees sink text `{leak}`: {text}"
            );
        }
    }
}
