//! `POST /admin/secrets/copy` — copy a workspace secret to another workspace by
//! name, **by reference**: the server opens the source's value and seals it for the
//! destination inside one transaction, and no client ever holds it.
//!
//! The by-hand path this replaces was two assume-role sessions (which cannot be
//! live at once), `GET …/secrets/{id}/value` in one org and `POST …/secrets` in the
//! other, with the plaintext in a terminal in between. It is a staff-console route
//! (`PlatformOrgs`, behind the staff door and the refusal while acting), a section
//! the surface hands the console through the admin seam ([`admin_sections`]).
//!
//! ## Who may copy
//!
//! Exactly who could do it by hand, and no one else: a caller who may reveal the
//! secret in the source workspace **and** create one in the destination.
//!
//! * **Staff only.** [`oxy_authz::Action::SecretCopy`] is asked of each workspace:
//!   a grant holding `ManageOrgSettings` over that workspace's org, scope consulted,
//!   which is the staff term of `may_act_as`, the door an assume-role session opens
//!   through. An org owner or admin with no platform standing is refused even when
//!   they administer both workspaces (v1); so are a partner, an App Operator, an
//!   org service account, a sandbox agent token and a configured service token.
//! * **Not a way to read what you could not reveal.** The same workspace is asked
//!   [`oxy_authz::Action::WorkspaceManage`], the ring behind the reveal route's
//!   `WorkspaceAdmin` guard. A staffer who is a plain member of an org is a member
//!   there (the assume session synthesises nothing over a real membership), so they
//!   reveal nothing and copy nothing from it.
//! * **Out of scope answers 404**, as a scope boundary does elsewhere in the
//!   console; a caller in scope the model then refuses gets 403.
//!
//! The value is never an output: not in a response, an error, a log line or an
//! audit row (`SecretManagerService::copy_secret_to` returns the destination row's
//! identity and nothing else).

use axum::Router;
use axum::extract::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use entity::prelude::Workspaces;
use oxy_access::assume::{ActingAs, may_act_as};
use oxy_access::staff::admin_scope::AdminScope;
use oxy_access::{Caller, enforce_for};
use oxy_authz::{Action, Resource};
use oxy_platform::db::establish_connection;
use oxy_platform::secrets::copy::{CopiedSecret, CopyError};
use oxy_platform::secrets::secret_manager::{SecretManagerService, SecretWrite};
use oxy_surface_core::audit::{self, AuditEntry, RequestActor};
use oxy_surface_core::seams::{AdminSection, SectionReach};
use sea_orm::{DatabaseConnection, EntityTrait, TransactionTrait};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::secrets::is_auth_env_var;

/// The staff-console section: one route, behind `PlatformOrgs`, whose per-org
/// reach the handler enforces itself (both ids are in the body, which the console's
/// path fence cannot see).
pub fn admin_sections() -> Vec<AdminSection> {
    vec![AdminSection {
        capability: Action::PlatformOrgs,
        reach: SectionReach::PerOrg,
        routes: admin_routes(),
        decls: vec![],
    }]
}

/// The section's routes, relative to `/admin`. Its own function so the route
/// catalog can seed it.
pub fn admin_routes() -> Router {
    Router::new().route("/secrets/copy", post(copy_secret))
}

#[derive(Debug, Deserialize)]
pub struct CopySecretRequest {
    pub from_workspace_id: Uuid,
    pub to_workspace_id: Uuid,
    pub name: String,
    pub reason: String,
    #[serde(default)]
    pub overwrite: bool,
}

/// What a copy did: the destination secret's identity and whether it was created
/// or replaced. No value, by type.
#[derive(Debug, Serialize)]
pub struct CopySecretResponse {
    pub id: Uuid,
    pub name: String,
    pub workspace_id: Uuid,
    /// `created` or `replaced`.
    pub outcome: &'static str,
}

fn refusal(status: StatusCode, error: impl Into<String>) -> Response {
    (status, Json(json!({ "error": error.into() }))).into_response()
}

fn internal() -> Response {
    refusal(StatusCode::INTERNAL_SERVER_ERROR, "Failed to copy secret")
}

/// `POST /admin/secrets/copy`.
pub async fn copy_secret(
    actor: RequestActor,
    scope: AdminScope,
    Json(request): Json<CopySecretRequest>,
) -> Response {
    let reason = request.reason.trim();
    if reason.is_empty() {
        return refusal(StatusCode::BAD_REQUEST, "A reason is required");
    }
    if request.from_workspace_id == request.to_workspace_id {
        return refusal(
            StatusCode::BAD_REQUEST,
            "The source and destination workspaces must differ",
        );
    }
    if request.name.contains('/') {
        return refusal(
            StatusCode::UNPROCESSABLE_ENTITY,
            "App-scoped secrets (names containing '/') cannot be copied",
        );
    }
    // The destination refuses a reserved name on every write path; this one too.
    if is_auth_env_var(&request.name) {
        return refusal(
            StatusCode::UNPROCESSABLE_ENTITY,
            format!("'{}' is a reserved environment variable name", request.name),
        );
    }
    let Ok(db) = establish_connection().await else {
        return internal();
    };
    let caller = Caller::of(&actor.user, actor.credential.as_ref());
    // A credential that is not a person's staff session never copies: an org's
    // service account and a configured service (`oxysvc_`) hold no person's authority.
    if caller.is_service_account() || caller.service_standing().is_some() {
        return refusal(StatusCode::FORBIDDEN, "Forbidden");
    }
    let (from_org, to_org) = match (
        reach(&db, &scope, &caller, request.from_workspace_id).await,
        reach(&db, &scope, &caller, request.to_workspace_id).await,
    ) {
        (Ok(from), Ok(to)) => (from, to),
        (Err(status), _) | (_, Err(status)) => return refusal(status, status_text(status)),
    };
    perform(&db, &actor, &request, reason, (from_org, to_org)).await
}

fn status_text(status: StatusCode) -> &'static str {
    match status {
        StatusCode::NOT_FOUND => "Not found",
        StatusCode::FORBIDDEN => "Forbidden",
        _ => "Failed to copy secret",
    }
}

/// The org of `workspace_id`, once the caller's grant reaches it (404 otherwise,
/// the same answer a missing workspace gets) and the model allows both halves of a
/// by-hand reveal-and-create there (403 otherwise).
async fn reach(
    db: &DatabaseConnection,
    scope: &AdminScope,
    caller: &Caller,
    workspace_id: Uuid,
) -> Result<Uuid, StatusCode> {
    let workspace = Workspaces::find_by_id(workspace_id)
        .one(db)
        .await
        .map_err(|e| {
            tracing::error!(target: "authz", error = %e, "workspace unreadable on secret copy");
            StatusCode::INTERNAL_SERVER_ERROR
        })?
        .ok_or(StatusCode::NOT_FOUND)?;
    scope.require_opt(workspace.org_id)?;
    // A workspace with no org is platform-level: no tenant resource to ask the ring of.
    let org_id = workspace.org_id.ok_or(StatusCode::NOT_FOUND)?;
    // The shipped door: the staff term of the assume-role gate.
    let may_assume = matches!(may_act_as(db, caller, org_id).await, Some(ActingAs::Staff));
    let resource = Resource::workspace(workspace_id, org_id);
    let staff = enforce_for(
        db,
        caller,
        "secret_copy.staff_reach",
        Action::SecretCopy,
        resource.clone(),
        may_assume,
    )
    .await;
    // …and the ring behind the reveal route's guard, so a copy is never a read the
    // caller could not make by hand. By hand, that guard runs inside an assume
    // session; there is none here (the console refuses while acting), so the shipped
    // half this can pass is the door to that session, and the model states what the
    // session would then allow: a caller with no membership is the synthetic owner, a
    // real plain member stays a member. A refusal under this label for a staffer who
    // is a plain member of the org is therefore the intended narrowing, not drift.
    let reveal = enforce_for(
        db,
        caller,
        "secret_copy.reveal_half",
        Action::WorkspaceManage,
        resource,
        may_assume,
    )
    .await;
    if staff && reveal {
        Ok(org_id)
    } else {
        Err(StatusCode::FORBIDDEN)
    }
}

/// The copy and both audit rows, in one transaction.
async fn perform(
    db: &DatabaseConnection,
    actor: &RequestActor,
    request: &CopySecretRequest,
    reason: &str,
    (from_org, to_org): (Uuid, Uuid),
) -> Response {
    let source = SecretManagerService::new(request.from_workspace_id);
    let destination = SecretManagerService::new(request.to_workspace_id);
    let Ok(txn) = db.begin().await else {
        return internal();
    };
    let copied = match source
        .copy_secret_to(
            &txn,
            &destination,
            &request.name,
            request.overwrite,
            actor.user.id,
        )
        .await
    {
        Ok(copied) => copied,
        Err(CopyError::SourceNotFound) => {
            return refusal(
                StatusCode::NOT_FOUND,
                format!(
                    "Secret '{}' not found in the source workspace",
                    request.name
                ),
            );
        }
        Err(CopyError::DestinationExists) => {
            return refusal(
                StatusCode::CONFLICT,
                format!(
                    "Secret '{}' already exists in the destination workspace; pass overwrite to replace it",
                    request.name
                ),
            );
        }
        Err(CopyError::InvalidName(why)) => {
            return refusal(StatusCode::UNPROCESSABLE_ENTITY, why);
        }
        Err(CopyError::Store(e)) => {
            tracing::error!("secret copy failed: {e}");
            return internal();
        }
    };
    let what = Recorded {
        request,
        reason,
        orgs: (from_org, to_org),
        copied: &copied,
    };
    if let Err(e) = record_both(&txn, actor, what).await {
        tracing::error!("secret copy audit failed: {e}");
        return internal();
    }
    if let Err(e) = txn.commit().await {
        tracing::error!("secret copy commit failed: {e}");
        return internal();
    }
    tracing::warn!(
        actor = %actor.user.label(),
        from_workspace_id = %request.from_workspace_id,
        to_workspace_id = %request.to_workspace_id,
        name = %request.name,
        "admin: secret copied between workspaces"
    );
    let outcome = match copied.write {
        SecretWrite::Created => "created",
        SecretWrite::Updated => "replaced",
    };
    Json(CopySecretResponse {
        id: copied.id,
        name: copied.name,
        workspace_id: copied.workspace_id,
        outcome,
    })
    .into_response()
}

/// What the two audit rows of one copy describe.
struct Recorded<'a> {
    request: &'a CopySecretRequest,
    reason: &'a str,
    /// The orgs of the source and the destination workspace, in that order.
    orgs: (Uuid, Uuid),
    copied: &'a CopiedSecret,
}

/// One audit row on each workspace's org chain, written in org-id order so two
/// copies in opposite directions never take the chains' locks the other way round.
async fn record_both(
    txn: &sea_orm::DatabaseTransaction,
    actor: &RequestActor,
    what: Recorded<'_>,
) -> Result<(), sea_orm::DbErr> {
    let Recorded {
        request,
        reason,
        orgs: (from_org, to_org),
        copied,
    } = what;
    let result = match copied.write {
        SecretWrite::Created => "created",
        SecretWrite::Updated => "replaced",
    };
    let mut rows = [
        ("source", from_org, request.from_workspace_id),
        ("destination", to_org, request.to_workspace_id),
    ];
    rows.sort_by_key(|(_, org, _)| *org);
    for (side, org, workspace) in rows {
        let entry = AuditEntry::for_request(actor, "admin.secret.copied")
            .org(org)
            .workspace(workspace)
            .target("secret", copied.id.to_string(), request.name.clone())
            .reason(reason)
            .metadata(json!({
                "side": side,
                "from_workspace_id": request.from_workspace_id,
                "to_workspace_id": request.to_workspace_id,
                "secret_name": request.name,
                "result": result,
            }));
        audit::record_in_txn(txn, entry).await?;
    }
    Ok(())
}
