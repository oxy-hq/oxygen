//! `PUT …/decisions/{name}/live-parameters`: an app's live values of the decision levers it
//! owns (design §3), kept by the platform so a decision shared by several apps reads every
//! app's levers. Transport only; `crate::decision::live` owns the checks.

use axum::Extension;
use axum::Json;
use axum::extract::Path;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use oxy_surface_core::decision_ports::DecisionPorts;
use serde_json::json;
use uuid::Uuid;

use super::decision_run::start_error;
use crate::api::gates::{check_custom_app_gates, parse_versioned_body};
use crate::decision::live::{self, LiveWrite};

/// `PUT /api/projects/{project_id}/decisions/{name}/live-parameters`
/// `{ app, values: [{ entity, parameter, value }] }` → `200 { written }`.
pub async fn put_decision_live_parameters(
    Extension(ports): Extension<DecisionPorts>,
    Path((project_id, name)): Path<(Uuid, String)>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let ctx = match check_custom_app_gates(&ports, &headers, project_id).await {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    let body: LiveWrite = match parse_versioned_body(&body) {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let runtime = ports.clone();
    let who = live::Writer {
        org_id: ctx.org_id,
        workspace_id: project_id,
        user: &ctx.user,
        ports: &runtime,
    };
    match live::put(&ctx.db, &who, &name, body).await {
        Ok(n) => (StatusCode::OK, Json(json!({ "written": n }))).into_response(),
        Err(e) => start_error(&e),
    }
}
