//! Decision builds: `oxyc decision publish` and `oxyc decision promote`, and the list of a
//! decision's builds. Transport only; `crate::decision::builds` owns the checks.
//!
//! Served on the authenticated API tree ([`crate::routes`]), not the custom-app data plane:
//! publish and promote change the code production runs, and the data plane accepts the
//! session cookie an app bundle sends same-origin (review F11). A sandbox agent token is
//! refused, and every publish and promote writes an audit row.

use axum::Extension;
use axum::Json;
use axum::extract::Path;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use entity::workspaces;
use oxy_server_authz::Caller;
use oxy_surface_core::agent_refusal::RefuseSandboxAgent;
use oxy_surface_core::audit::{self, AuditEntry, RequestActor};
use oxy_surface_core::decision_ports::DecisionPorts;
use sea_orm::{DatabaseConnection, EntityTrait};
use serde_json::json;
use uuid::Uuid;

use super::decision_run::start_error;
use crate::api::gates::parse_versioned_body;
use crate::decision::builds::{self, Promote, PublishBuild, Publisher};
use crate::decision::start::StartError;

/// The database and the org `project_id` belongs to; the same not-found as a decision that
/// does not exist when the workspace is unknown.
async fn open(project_id: Uuid, name: &str) -> Result<(DatabaseConnection, Uuid), Response> {
    let db = oxy_platform::db::establish_connection()
        .await
        .map_err(|e| start_error(&StartError::Internal(format!("connecting: {e}"))))?;
    let org_id = workspaces::Entity::find_by_id(project_id)
        .one(&db)
        .await
        .map_err(|e| start_error(&StartError::Internal(format!("reading the workspace: {e}"))))?
        .and_then(|w| w.org_id)
        .ok_or_else(|| {
            start_error(&StartError::NotFound(format!(
                "decision `{name}` not found"
            )))
        })?;
    Ok((db, org_id))
}

fn publisher<'a>(
    apps: &'a dyn oxy_surface_core::decision_ports::DecisionApps,
    actor: &RequestActor,
    caller: &'a Caller,
    org_id: Uuid,
    project_id: Uuid,
) -> Publisher<'a> {
    Publisher {
        apps,
        caller,
        user_id: Some(actor.user.id),
        org_id,
        workspace_id: project_id,
    }
}

/// The audit row a publish or promote writes: who, which decision and build, where.
fn entry(
    actor: &RequestActor,
    action: &'static str,
    (org_id, project_id): (Uuid, Uuid),
    (name, build_id, environment): (&str, &str, &'static str),
) -> AuditEntry {
    AuditEntry::for_request(actor, action)
        .org(org_id)
        .workspace(project_id)
        .target("decision", name, name)
        .environment(environment)
        .metadata(json!({ "decision": name, "build": build_id, "environment": environment }))
}

/// `POST /api/projects/{project_id}/decisions/{name}/builds`
/// `{ module, file_sha256, commit_sha?, build_id? }` → `201 { build, environment, matches_compiled }`.
pub async fn publish_decision_build(
    Extension(ports): Extension<DecisionPorts>,
    _: RefuseSandboxAgent,
    actor: RequestActor,
    Path((project_id, name)): Path<(Uuid, String)>,
    body: axum::body::Bytes,
) -> Response {
    let body: PublishBuild = match parse_versioned_body(&body) {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let (db, org_id) = match open(project_id, &name).await {
        Ok(o) => o,
        Err(resp) => return resp,
    };
    let caller = Caller::from_user(&actor.user);
    let who = publisher(ports.apps.as_ref(), &actor, &caller, org_id, project_id);
    match builds::publish(&db, who, &name, body).await {
        Ok(p) => {
            let e = entry(
                &actor,
                "decision.build.published",
                (org_id, project_id),
                (&name, &p.build.build_id, p.environment),
            );
            audit::record_best_effort(&db, e).await;
            (StatusCode::CREATED, Json(p)).into_response()
        }
        Err(e) => start_error(&e),
    }
}

/// `POST /api/projects/{project_id}/decisions/{name}/promote` `{ build_id? }` →
/// `200 { build }`: production serves the named build, or staging's.
pub async fn promote_decision_build(
    Extension(ports): Extension<DecisionPorts>,
    _: RefuseSandboxAgent,
    actor: RequestActor,
    Path((project_id, name)): Path<(Uuid, String)>,
    body: axum::body::Bytes,
) -> Response {
    let body: Promote = match body.is_empty() {
        true => Promote::default(),
        false => match parse_versioned_body(&body) {
            Ok(b) => b,
            Err(resp) => return resp,
        },
    };
    let (db, org_id) = match open(project_id, &name).await {
        Ok(o) => o,
        Err(resp) => return resp,
    };
    let caller = Caller::from_user(&actor.user);
    let who = publisher(ports.apps.as_ref(), &actor, &caller, org_id, project_id);
    match builds::promote(&db, who, &name, body).await {
        Ok(b) => {
            let e = entry(
                &actor,
                "decision.build.promoted",
                (org_id, project_id),
                (&name, &b.build_id, "production"),
            );
            audit::record_best_effort(&db, e).await;
            (StatusCode::OK, Json(json!({ "build": b }))).into_response()
        }
        Err(e) => start_error(&e),
    }
}

/// `GET /api/projects/{project_id}/decisions/{name}/builds` →
/// `200 { production, staging, builds, compiled_file_sha256 }`.
pub async fn list_decision_builds(
    Extension(ports): Extension<DecisionPorts>,
    actor: RequestActor,
    Path((project_id, name)): Path<(Uuid, String)>,
) -> Response {
    let (db, org_id) = match open(project_id, &name).await {
        Ok(o) => o,
        Err(resp) => return resp,
    };
    let caller = Caller::from_user(&actor.user);
    match builds::list(
        &db,
        publisher(ports.apps.as_ref(), &actor, &caller, org_id, project_id),
        &name,
    )
    .await
    {
        Ok(l) => (StatusCode::OK, Json(l)).into_response(),
        Err(e) => start_error(&e),
    }
}
