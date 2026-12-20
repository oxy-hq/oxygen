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

use chrono::{DateTime, SubsecRound, Utc};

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
use sea_orm::{
    ColumnTrait, ConnectionTrait, EntityTrait, QueryFilter, QueryOrder, QuerySelect,
    TransactionTrait,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use oxy_surface_core::audit;

use crate::app_admin_activity::{Activity, activity_by_email};
use crate::app_admin_write::{ExpiryChange, GrantRequest, write_grant};
use oxy_access::globals::invalidate_admin_cache;
use oxy_access::staff::delegation;
use oxy_access::staff::grant_expiry;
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
    /// When the grant stops counting, RFC 3339; `null` never ends. An ended grant gives
    /// no standing at all (`oxy_access::globals`) but stays listed, as evidence.
    pub expires_at: Option<String>,
    /// `expires_at` has passed. Derived from the clock at the time of the read.
    pub expired: bool,
    /// The grantee's last sign-in (`users.last_login_at`); `null` when no user row
    /// carries the address yet.
    pub last_login_at: Option<String>,
    /// The newest audit row whose actor is the grantee; `null` when there is none.
    pub last_action_at: Option<String>,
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
            expires_at: None,
            expired: false,
            last_login_at: None,
            last_action_at: None,
        }
    }
}

impl AppAdminResponse {
    fn with_expiry(mut self, expires_at: Option<DateTime<Utc>>, now: DateTime<Utc>) -> Self {
        self.expires_at = expires_at.map(|at| at.to_rfc3339());
        self.expired = grant_expiry::is_expired(expires_at, now);
        self
    }

    fn with_activity(mut self, activity: Option<&Activity>) -> Self {
        self.last_login_at = activity
            .and_then(|a| a.last_login_at)
            .map(|at| at.to_rfc3339());
        self.last_action_at = activity
            .and_then(|a| a.last_action_at)
            .map(|at| at.to_rfc3339());
        self
    }
}

/// Scope in ONE query for the whole page, grouped in memory. The console renders a
/// grant's reach inline, so an N+1 here would be a query per staff member on every
/// page load. Only bounded grants have rows, so this is usually empty.
async fn scopes_by_grant<C: ConnectionTrait>(
    db: &C,
    rows: &[app_admins::Model],
) -> Result<HashMap<Uuid, Vec<Uuid>>, StatusCode> {
    let bounded: Vec<Uuid> = rows.iter().filter(|r| !r.scope_all).map(|r| r.id).collect();
    let mut scopes: HashMap<Uuid, Vec<Uuid>> = HashMap::new();
    if bounded.is_empty() {
        return Ok(scopes);
    }
    let named = app_admin_scope_orgs::Entity::find()
        .filter(app_admin_scope_orgs::Column::AppAdminId.is_in(bounded))
        .all(db)
        .await
        .map_err(|e| {
            tracing::error!("list_app_admins scope query failed: {e}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;
    for s in named {
        scopes.entry(s.app_admin_id).or_default().push(s.org_id);
    }
    Ok(scopes)
}

/// The orgs one grant names; empty for a grant over all orgs.
async fn scope_orgs_of<C: ConnectionTrait>(
    db: &C,
    grant: &app_admins::Model,
) -> Result<Vec<Uuid>, StatusCode> {
    if grant.scope_all {
        return Ok(Vec::new());
    }
    let named = app_admin_scope_orgs::Entity::find()
        .filter(app_admin_scope_orgs::Column::AppAdminId.eq(grant.id))
        .all(db)
        .await
        .map_err(|e| {
            tracing::error!("delete_app_admin scope read failed: {e}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;
    Ok(named.into_iter().map(|r| r.org_id).collect())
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

    let mut scopes = scopes_by_grant(&db, &rows).await?;

    let internal = |what: &'static str| {
        move |e: sea_orm::DbErr| {
            tracing::error!("list_app_admins {what} failed: {e}");
            StatusCode::INTERNAL_SERVER_ERROR
        }
    };
    let ends = grant_expiry::all_expiries(&db)
        .await
        .map_err(internal("expiry query"))?;
    let emails: Vec<String> = rows.iter().map(|r| r.email.to_ascii_lowercase()).collect();
    let activity = activity_by_email(&db, &emails)
        .await
        .map_err(internal("activity query"))?;
    let now = Utc::now();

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
                let seen = activity.get(&m.email.to_ascii_lowercase());
                let mut r: AppAdminResponse = AppAdminResponse::from(m)
                    .with_expiry(ends.get(&id).copied(), now)
                    .with_activity(seen);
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
    /// When the grant ends, RFC 3339, and it must be in the future. Omitted keeps what
    /// the grant already has (nothing, for a new one); `null` clears it.
    #[serde(default, with = "::serde_with::rust::double_option")]
    pub expires_at: Option<Option<DateTime<Utc>>>,
}

/// What the body says about the end date. A time that is not in the future is a 400
/// with a stable code: a grant that is already over would be written and ignored.
fn requested_expiry(
    requested: Option<Option<DateTime<Utc>>>,
    now: DateTime<Utc>,
) -> Result<ExpiryChange, delegation::Refusal> {
    match requested {
        None => Ok(ExpiryChange::Keep),
        Some(None) => Ok(ExpiryChange::Clear),
        // Postgres keeps microseconds: store what the response will say.
        Some(Some(at)) if at > now => Ok(ExpiryChange::Set(at.trunc_subsecs(6))),
        Some(Some(_)) => Err(delegation::Refusal::coded(
            StatusCode::BAD_REQUEST,
            "expires_at_not_in_future",
            "The end date must be in the future.",
        )),
    }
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
    let expiry = requested_expiry(body.expires_at, Utc::now())?;
    let request = GrantRequest {
        email,
        role,
        scope_org_ids: body.scope_org_ids,
        expiry,
    };
    let written = write_grant(&db, &actor, request).await?;

    // AFTER commit: invalidating earlier lets a concurrent read repopulate the cache
    // from the pre-commit snapshot and pin the stale grant for a full TTL.
    invalidate_admin_cache();
    let mut response =
        AppAdminResponse::from(written.model).with_expiry(written.expires_at, Utc::now());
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

    let scope_org_ids = scope_orgs_of(&txn, &target).await?;

    delegation::refuse(
        delegatable(&facts, &target.role, target.scope_all, &scope_org_ids),
        actor.email.as_deref().unwrap_or(""),
    )?;
    let ended_at = grant_expiry::expiry_of(&txn, id).await.map_err(|e| {
        tracing::error!("delete_app_admin expiry read failed: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;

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
                    "expires_at": ended_at.map(|at| at.to_rfc3339()),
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
