//! `/api/admin/app-admins` — the **platform-grant control plane**.
//!
//! Reachable by anyone holding `Cap::ManagePlatformGrants` (the Global Owner, and
//! `global_admin` via its preset), then fenced **per row** by `admin::delegation`.
//!
//! This was owner-only for one release, and the reason it no longer is matters: the
//! original rationale — "a capability that could edit the grant table would let its
//! holder widen their own ceiling" — argues against an unbounded capability, which is
//! not the only kind available. `oxy_authz::may_delegate` bounds every write to a grant
//! strictly weaker than the writer's own, so a holder's own row is structurally
//! unreachable and the ceiling holds. What the owner keeps is the top tier: only they
//! can create, re-role or revoke a `global_admin`.
//!
//! **The capability gate alone is not the control.** It answers "may you administer
//! grants at all"; every handler below must additionally decide per row:
//! `delegation::actor_facts` once, then `delegation::refuse(may_delegate(..))` for each
//! grant the request reads or writes. A route added here without that fence re-opens the
//! escalation the owner-only guard existed to prevent — which is why
//! `app_scope_boundary` asserts it structurally rather than trusting review.
//!
//! A grant is `(role × scope)`:
//! * **role** — a `PlatformRole` preset, expanded to capabilities in `oxy-authz`.
//!   `global_admin` is the historical meaning of a row here; `app_operator` ships and
//!   develops custom apps and holds nothing else.
//! * **scope** — every org, or an explicit list. Scope narrows *tenant* reach; it does
//!   not hide console sections (see `platform_cap_guard`).
//!
//! Replaces the legacy `OXY_APP_ADMINS` env var, which can only ever seed
//! `global_admin` at unbounded scope.
//!
//! Out of `oxy-app`'s `api::admin::app_admins` in the admin split (2026-11-20).
//! A section on `SurfaceSeams::admin` ([`crate::admin_sections`]) behind
//! `PlatformGrants`: `oxy-app`'s `admin::router` applies the staff door, the
//! refusal while acting and that capability, as it did in-tree. Why the grant
//! table takes a capability rather than the owner-only guard is argued on
//! [`crate::admin_sections`].

use std::collections::HashMap;

use axum::Json;
use axum::Router;
use axum::extract::Path;
use axum::http::StatusCode;
use axum::routing::{delete, get};
use entity::prelude::AppAdmins;
use entity::{app_admin_scope_orgs, app_admins};
use oxy_authn::extractor::AuthenticatedUserExtractor;
use oxy_authz::PlatformRole;
use oxy_platform::db::establish_connection;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder, QuerySelect, TransactionTrait};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use oxy_surface_core::audit;

use crate::app_admin_write::{GrantRequest, write_grant};
use oxy_access::globals::invalidate_admin_cache;
use oxy_access::staff::delegation;
use oxy_access::staff::stored_grant::delegatable;

pub fn router() -> Router {
    Router::new()
        .route("/app-admins", get(list_app_admins).post(create_app_admin))
        .route("/app-admins/{id}", delete(delete_app_admin))
}

#[derive(Serialize)]
pub struct AppAdminResponse {
    pub id: Uuid,
    pub email: String,
    pub granted_by: Option<Uuid>,
    pub created_at: String,
    /// When the grant last changed. Equal to `created_at` for one that never has.
    pub updated_at: String,
    /// `PlatformRole::as_str` — `global_admin` or `app_operator`.
    pub role: String,
    /// `true` = every org. `false` = the orgs in `scope_org_ids`.
    pub scope_all: bool,
    /// Empty when `scope_all` is true. The list endpoint fills this for every row from
    /// one grouped query — not a query per row, and not left empty.
    pub scope_org_ids: Vec<Uuid>,
    /// The capabilities `role` expands to, so the console can render what a grant
    /// actually buys without duplicating the expansion in TypeScript. Derived, never
    /// stored — the model stays the only definition.
    pub capabilities: Vec<String>,
    /// **May the caller write this row?** Server-computed per row, so the console can
    /// disable what it cannot change instead of offering a control that 403s.
    ///
    /// Every grant is listed to every operator who may open this surface — knowing who
    /// holds staff standing is the point of the page, and a filtered list would let a
    /// bounded operator conclude a colleague does not exist. Authority to *see* and
    /// authority to *change* are different questions, and this is the second one.
    ///
    /// UX only. `create`/`delete` re-decide server-side; a client that ignores this
    /// gets a 403, not a write.
    pub can_manage: bool,
}

impl From<app_admins::Model> for AppAdminResponse {
    fn from(m: app_admins::Model) -> Self {
        let capabilities = PlatformRole::from_str(&m.role)
            .map(|r| r.caps().iter().map(|c| c.as_str().to_string()).collect())
            .unwrap_or_default();
        Self {
            id: m.id,
            email: m.email,
            granted_by: m.granted_by,
            created_at: m.created_at.to_rfc3339(),
            updated_at: m.updated_at.to_rfc3339(),
            role: m.role,
            scope_all: m.scope_all,
            scope_org_ids: Vec::new(),
            capabilities,
            // Fail-closed default. `From<Model>` has no caller to decide against, so
            // every construction site must set this deliberately — a forgotten one
            // renders a disabled control, never a permitted one.
            can_manage: false,
        }
    }
}

pub async fn list_app_admins(
    AuthenticatedUserExtractor(actor): AuthenticatedUserExtractor,
) -> Result<Json<Vec<AppAdminResponse>>, delegation::Refusal> {
    let db = establish_connection().await.map_err(|e| {
        tracing::error!("list_app_admins DB connect failed: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    let rows = AppAdmins::find()
        .order_by_asc(app_admins::Column::Email)
        .all(&db)
        .await
        .map_err(|e| {
            tracing::error!("list_app_admins query failed: {e}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;

    // Scope in ONE query for the whole page, grouped in memory. The console renders a
    // grant's reach inline, so an N+1 here would be a query per staff member on every
    // page load. Only bounded grants have rows, so this is usually empty.
    let mut scopes: HashMap<Uuid, Vec<Uuid>> = HashMap::new();
    if rows.iter().any(|r| !r.scope_all) {
        let bounded: Vec<Uuid> = rows.iter().filter(|r| !r.scope_all).map(|r| r.id).collect();
        for s in app_admin_scope_orgs::Entity::find()
            .filter(app_admin_scope_orgs::Column::AppAdminId.is_in(bounded))
            .all(&db)
            .await
            .map_err(|e| {
                tracing::error!("list_app_admins scope query failed: {e}");
                StatusCode::INTERNAL_SERVER_ERROR
            })?
        {
            scopes.entry(s.app_admin_id).or_default().push(s.org_id);
        }
    }

    // One grant read for the caller, then a pure decision per row. `may_delegate` does
    // no IO precisely so this cannot become a query per staff member.
    let facts = delegation::actor_facts(&db, &actor).await?;

    Ok(Json(
        rows.into_iter()
            .map(|m| {
                let id = m.id;
                let role = m.role.clone();
                let scope_all = m.scope_all;
                let scope_org_ids = scopes.remove(&id).unwrap_or_default();
                // Same helper the writes use, so a row can never render writable and
                // then 403 — or render locked to the owner, who can in fact write it.
                let can_manage = delegatable(&facts, &role, scope_all, &scope_org_ids).is_ok();
                let mut r: AppAdminResponse = m.into();
                r.scope_org_ids = scope_org_ids;
                r.can_manage = can_manage;
                r
            })
            .collect(),
    ))
}

#[derive(Deserialize)]
pub struct CreateAppAdminBody {
    pub email: String,
    /// Omitted = `global_admin`, which is what every row meant before roles existed.
    /// Defaulting to the *broad* role is the wrong direction for least privilege, but
    /// it is the right direction for compatibility: an existing client that posts only
    /// an email must keep creating the grant it always did.
    #[serde(default)]
    pub role: Option<String>,
    /// Omitted = unbounded. Supplying an empty list bounds the grant to nothing, which
    /// is a valid (if useless) grant and deliberately not an error — the alternative is
    /// silently promoting it to unbounded.
    #[serde(default)]
    pub scope_org_ids: Option<Vec<Uuid>>,
}

/// The role a create request names, `global_admin` when it names none.
///
/// Reject a role this build cannot expand, rather than storing a string the loader
/// will later drop. The write side and `PlatformRole::from_str` must agree, or a
/// typo becomes a grant that silently authorizes nothing.
/// The platform checker is a service's standing, configured as code, and never a
/// grant row a person holds (`PlatformRole::is_grantable`).
fn requested_role(role: Option<&str>) -> Result<PlatformRole, StatusCode> {
    match role {
        None => Ok(PlatformRole::GlobalAdmin),
        Some(r) => PlatformRole::from_str(r)
            .filter(|role| role.is_grantable())
            .ok_or(StatusCode::BAD_REQUEST),
    }
}

/// `POST /api/admin/app-admins` — grant (or re-grant) a platform role.
///
/// Thin transport: parse and validate the body, then [`write_grant`] — which holds the
/// delegation bound, the locked read of the row being overwritten, the upsert and its
/// in-transaction audit row (`app_admin_write`) — then serialize what was written.
pub async fn create_app_admin(
    actor: oxy_surface_core::audit::RequestActor,
    Json(body): Json<CreateAppAdminBody>,
) -> Result<Json<AppAdminResponse>, delegation::Refusal> {
    let email = body.email.trim().to_ascii_lowercase();
    if email.is_empty() || !email.contains('@') {
        return Err(StatusCode::BAD_REQUEST.into());
    }

    let db = establish_connection().await.map_err(|e| {
        tracing::error!("create_app_admin DB connect failed: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;

    let role = requested_role(body.role.as_deref())?;
    let request = GrantRequest {
        email,
        role,
        scope_org_ids: body.scope_org_ids,
    };
    let written = write_grant(&db, &actor, request).await?;

    // AFTER commit: invalidating earlier lets a concurrent read repopulate the cache
    // from the pre-commit snapshot and pin the stale grant for a full TTL.
    invalidate_admin_cache();
    let mut response: AppAdminResponse = written.model.into();
    // The response must describe what was just WRITTEN — `From<Model>` defaults
    // `scope_org_ids` to empty, which would render an unbounded-looking reach for a
    // grant that is in fact bounded. No branch on `scope_all` needed: it is exactly
    // `body.scope_org_ids.is_none()`, so this vector is already empty when it's true.
    response.scope_org_ids = written.scope_org_ids;
    // The write just cleared the bound, so this row is writable by definition. Leaving
    // the fail-closed default here would ship a payload contradicting the list the
    // mutation is about to invalidate.
    response.can_manage = true;
    Ok(Json(response))
}

/// Revoke a grant.
///
/// **The bound is checked against the row being deleted, not against anything the
/// caller supplies.** A revoke has no incoming `(role, scope)` to authorize — the only
/// values in play are the target's — so reading the row first is not an optimization,
/// it is the entire check. Without it `Cap::ManagePlatformGrants` would let one Global
/// Admin strip every peer, and the delegation bound would hold on create while leaking
/// on delete.
pub async fn delete_app_admin(
    actor: oxy_surface_core::audit::RequestActor,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, delegation::Refusal> {
    let db = establish_connection().await.map_err(|e| {
        tracing::error!("delete_app_admin DB connect failed: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;

    // The caller's own standing, read BEFORE the transaction opens.
    //
    // `actor_facts` goes to `&db`, so calling it while this request already holds a
    // connection and a locked row borrows a second one from the pool — and it is a
    // guaranteed cache miss, because `invalidate_admin_cache()` runs after every write to
    // this table. N concurrent revokes against an N-connection pool wedge each other
    // until the acquire timeout, each holding a lock nobody can clear.
    //
    // Nothing about the decision moves with it: this is the caller's standing, not the
    // target's, and it already tolerates TTL staleness by design. `create_app_admin`
    // loads it here for the same reason.
    let facts = delegation::actor_facts(&db, &actor).await?;

    // Transaction first, then read the target under `SELECT … FOR UPDATE`.
    //
    // Create closes this window and delete did not, which is the asymmetry that matters:
    // a concurrent promotion between an unlocked read and the delete turns an authorized
    // revoke of an `app_operator` into an unauthorized revoke of a `global_admin`. The
    // doc on this function calls reading the row "the entire check" — a check performed
    // against a row the delete does not hold is not the entire check.
    //
    // It also makes the audit `before` describe the row actually removed.
    let txn = db.begin().await.map_err(|e| {
        tracing::error!("delete_app_admin begin failed: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;

    let target = AppAdmins::find_by_id(id)
        .lock_exclusive()
        .one(&txn)
        .await
        .map_err(|e| {
            tracing::error!("delete_app_admin target read failed: {e}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?
        .ok_or(StatusCode::NOT_FOUND)?;

    let scope_org_ids: Vec<Uuid> = if target.scope_all {
        Vec::new()
    } else {
        app_admin_scope_orgs::Entity::find()
            .filter(app_admin_scope_orgs::Column::AppAdminId.eq(id))
            .all(&txn)
            .await
            .map_err(|e| {
                tracing::error!("delete_app_admin scope read failed: {e}");
                StatusCode::INTERNAL_SERVER_ERROR
            })?
            .into_iter()
            .map(|r| r.org_id)
            .collect()
    };

    delegation::refuse(
        delegatable(&facts, &target.role, target.scope_all, &scope_org_ids),
        actor.email.as_deref().unwrap_or(""),
    )?;

    let res = AppAdmins::delete_by_id(id).exec(&txn).await.map_err(|e| {
        tracing::error!("delete_app_admin failed: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    if res.rows_affected == 0 {
        // Unreachable now that the read above holds `FOR UPDATE` on this row for the
        // life of the transaction — kept as the defensive default. If it ever fires,
        // the lock was dropped and that is the thing to look at, not this branch.
        return Err(StatusCode::NOT_FOUND.into());
    }

    audit::record_in_txn(
        &txn,
        audit::AuditEntry::for_request(&actor, "platform.grant.revoked")
            .target("platform_grant", id.to_string(), target.email.clone())
            .change(
                serde_json::json!({
                    "role": target.role,
                    "scope_all": target.scope_all,
                    "scope_org_ids": scope_org_ids,
                }),
                serde_json::Value::Null,
            ),
    )
    .await
    .map_err(|e| {
        tracing::error!("delete_app_admin audit write failed: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;

    txn.commit().await.map_err(|e| {
        tracing::error!("delete_app_admin commit failed: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    invalidate_admin_cache();
    Ok(StatusCode::NO_CONTENT)
}
