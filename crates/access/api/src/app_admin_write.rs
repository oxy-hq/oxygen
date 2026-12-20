//! The platform-grant upsert behind `POST /api/admin/app-admins`, free of HTTP.
//!
//! [`crate::app_admins::create_app_admin`] parses the body and serializes the row;
//! [`write_grant`] decides and writes. The order here is the control: the caller's own
//! standing is loaded BEFORE the transaction opens, the incoming `(role, scope)` is
//! authorized next, and only then does the transaction lock and authorize the row it
//! would overwrite. `crates/tooling/guards/tests/integration/app_scope_boundary.rs` pins each of
//! those steps per function, so a step moved out of its function fails there.

use axum::http::StatusCode;
use chrono::{DateTime, Utc};
use entity::prelude::AppAdmins;
use entity::{app_admin_scope_orgs, app_admins};
use oxy_access::staff::delegation::{self, Refusal};
use oxy_access::staff::grant_expiry;
use oxy_access::staff::stored_grant::delegatable;
use oxy_authz::{PlatformRole, Scope, may_delegate, may_delegate_until};
use oxy_surface_core::audit::{self, RequestActor};
use sea_orm::{
    ActiveValue, ColumnTrait, DatabaseConnection, DatabaseTransaction, EntityTrait, QueryFilter,
    QuerySelect, TransactionTrait,
};
use uuid::Uuid;

/// What a write does to the grant's end date.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExpiryChange {
    /// The body said nothing: an upsert that re-roles a grant must not quietly end or
    /// extend it.
    Keep,
    /// End at this time, which the transport checked is in the future.
    Set(DateTime<Utc>),
    /// `expires_at: null`: the grant no longer ends.
    Clear,
}

impl ExpiryChange {
    /// The end date the grant holds once this applies to `current`.
    fn apply(self, current: Option<DateTime<Utc>>) -> Option<DateTime<Utc>> {
        match self {
            ExpiryChange::Keep => current,
            ExpiryChange::Set(at) => Some(at),
            ExpiryChange::Clear => None,
        }
    }
}

/// What the caller asked to grant, after the transport validated the email and role.
pub struct GrantRequest {
    /// Trimmed, lowercased, contains `@`.
    pub email: String,
    pub role: PlatformRole,
    /// `None` = every org (unbounded). `Some(vec![])` bounds the grant to nothing,
    /// which is valid and deliberately not promoted to unbounded.
    pub scope_org_ids: Option<Vec<Uuid>>,
    pub expiry: ExpiryChange,
}

/// The committed grant row, and the scope it was written with.
pub struct GrantWritten {
    pub model: app_admins::Model,
    /// Empty when the grant is unbounded.
    pub scope_org_ids: Vec<Uuid>,
    /// The end date the grant holds now.
    pub expires_at: Option<DateTime<Utc>>,
}

/// Why a grant write stopped.
pub enum GrantWriteError {
    /// Outside the delegation bound, or the actor's standing was unreadable.
    Refused(Refusal),
    /// A database or audit failure: what was being done, and the error text.
    Failed(&'static str, String),
    /// The upsert's read-back found no row, answered without a log line.
    Missing,
}

impl From<Refusal> for GrantWriteError {
    fn from(r: Refusal) -> Self {
        Self::Refused(r)
    }
}

impl From<GrantWriteError> for Refusal {
    fn from(e: GrantWriteError) -> Self {
        match e {
            GrantWriteError::Refused(r) => r,
            GrantWriteError::Failed(ctx, e) => {
                tracing::error!("create_app_admin {ctx}: {e}");
                StatusCode::INTERNAL_SERVER_ERROR.into()
            }
            GrantWriteError::Missing => StatusCode::INTERNAL_SERVER_ERROR.into(),
        }
    }
}

fn failed<E: std::fmt::Display>(ctx: &'static str) -> impl Fn(E) -> GrantWriteError {
    move |e| GrantWriteError::Failed(ctx, e.to_string())
}

/// The scope a grant held before this write replaced it, and the row itself.
struct Existing {
    row: app_admins::Model,
    /// Bound outside the row because the audit entry needs it too: recording a `before`
    /// of `{role, scope_all}` alone makes a re-scope illegible — Orgs([acme]) →
    /// Orgs([globex]) writes an identical before/after shape, and re-scoping is the most
    /// likely edit this console sees.
    scope_orgs: Vec<Uuid>,
    expires_at: Option<DateTime<Utc>>,
}

/// The `(role, scope)` pair a grant ends up with.
struct Written<'a> {
    email: &'a str,
    role: PlatformRole,
    scope_all: bool,
    scope_org_ids: &'a [Uuid],
    expires_at: Option<DateTime<Utc>>,
}

/// Authorize and write the grant, in one transaction. Returns after commit.
///
/// ## The delegation bound, both halves
///
/// This endpoint is an upsert, so it is two operations wearing one name: it issues a
/// grant, and — when the email already holds one — it destroys the grant that was
/// there. Each needs its own authorization, against a different pair of values.
///
/// Checking only the incoming values is the mistake worth naming: a Global Admin
/// POSTing `{email: <a peer global_admin>, role: "app_operator"}` writes something
/// admissible (app_operator is below them) on top of something that is not (a peer's
/// global_admin row). One check, and demoting every peer is a single request.
pub async fn write_grant(
    db: &DatabaseConnection,
    actor: &RequestActor,
    request: GrantRequest,
) -> Result<GrantWritten, GrantWriteError> {
    let GrantRequest {
        email,
        role,
        scope_org_ids,
        expiry,
    } = request;
    let scope_all = scope_org_ids.is_none();
    let scope_org_ids = scope_org_ids.unwrap_or_default();
    let scope = if scope_all {
        Scope::All
    } else {
        Scope::Orgs(scope_org_ids.clone())
    };
    let actor_email = actor.email.as_deref().unwrap_or("");

    let facts = delegation::actor_facts(db, actor)
        .await
        .map_err(Refusal::from)?;
    delegation::refuse(may_delegate(&facts, role, &scope), actor_email)?;
    // The actor's own end date, for the time half of the bound. Read here, before the
    // transaction, as the facts are: it borrows a pool connection.
    let actor_ends = delegation::actor_grant_end(db, actor)
        .await
        .map_err(Refusal::from)?;

    // **Upsert, not create-or-ignore.** This used to return the existing row untouched,
    // which made a grant permanently unchangeable: with no PATCH on the router, there
    // was no way to downgrade a Global Admin to App Operator or bound an unbounded
    // grant — and the call answered 200 with the OLD role, so the caller was told a
    // change landed that never did. Enforcement with no usable write path is the exact
    // failure this whole model exists to correct; a half-present one is worse, because
    // it lies.
    let txn = db.begin().await.map_err(failed("begin failed"))?;
    let existing = lock_and_authorize_existing(&txn, (&facts, actor_email), &email).await?;
    let expires_at = expiry.apply(existing.as_ref().and_then(|e| e.expires_at));
    // Decided on the end date the row will HOLD, so a kept date and a cleared one are
    // judged as what they leave behind: a grant that ends cannot write one that outlasts it.
    delegation::refuse(
        may_delegate_until(&facts, actor_ends, expires_at),
        actor_email,
    )?;
    let written = Written {
        email: &email,
        role,
        scope_all,
        scope_org_ids: &scope_org_ids,
        expires_at,
    };
    let model = store(&txn, actor, (&existing, &written)).await?;
    txn.commit().await.map_err(failed("commit failed"))?;
    Ok(GrantWritten {
        model,
        scope_org_ids,
        expires_at,
    })
}

/// The writes of one authorized upsert, inside the transaction that holds the row lock:
/// the row, its end date, its scope rows and the audit entry.
async fn store(
    txn: &DatabaseTransaction,
    actor: &RequestActor,
    (existing, written): (&Option<Existing>, &Written<'_>),
) -> Result<app_admins::Model, GrantWriteError> {
    let model = upsert_grant(txn, actor.id, written).await?;
    grant_expiry::set_expiry(txn, model.id, written.expires_at)
        .await
        .map_err(failed("expiry write failed"))?;
    replace_scope(txn, actor.id, model.id, written).await?;
    record_change(txn, actor, (existing, written), model.id).await?;
    Ok(model)
}

/// What is there now — the row this upsert would destroy, read INSIDE the transaction
/// and locked (`SELECT … FOR UPDATE`), so the authorization decision and the write that
/// acts on it see the same row.
///
/// Read on `&db` before the transaction opened, this was a decision made against a
/// snapshot the write did not hold: a concurrent promotion between the two turned an
/// authorized overwrite of an `app_operator` row into an unauthorized overwrite of a
/// `global_admin` one. Narrow — it requires racing another grant write on the same
/// address — but it is the whole check, so a narrow window is still the wrong shape.
///
/// What this does NOT close, stated rather than implied: an email with no row yet has
/// nothing to lock, so two concurrent creates still resolve by `ON CONFLICT` with only
/// the first one's authorization considered. And the actor's own standing comes from
/// the TTL-cached `platform_grant_checked`, so a demotion elsewhere lags by up to that
/// TTL — a wider window than this one, shared with every capability decision in the
/// console, and not this endpoint's to fix.
async fn lock_and_authorize_existing(
    txn: &DatabaseTransaction,
    (facts, actor_email): (&oxy_authz::PrincipalFacts, &str),
    email: &str,
) -> Result<Option<Existing>, GrantWriteError> {
    let row = AppAdmins::find()
        .filter(app_admins::Column::Email.eq(email))
        .lock_exclusive()
        .one(txn)
        .await
        .map_err(failed("existing-grant read failed"))?;
    let Some(row) = row else {
        return Ok(None);
    };
    let scope_orgs = if row.scope_all {
        Vec::new()
    } else {
        read_scope_orgs(txn, row.id).await?
    };
    delegation::refuse(
        delegatable(facts, &row.role, row.scope_all, &scope_orgs),
        actor_email,
    )?;
    let expires_at = grant_expiry::expiry_of(txn, row.id)
        .await
        .map_err(failed("existing-expiry read failed"))?;
    Ok(Some(Existing {
        row,
        scope_orgs,
        expires_at,
    }))
}

async fn read_scope_orgs(
    txn: &DatabaseTransaction,
    admin_id: Uuid,
) -> Result<Vec<Uuid>, GrantWriteError> {
    Ok(app_admin_scope_orgs::Entity::find()
        .filter(app_admin_scope_orgs::Column::AppAdminId.eq(admin_id))
        .all(txn)
        .await
        .map_err(failed("existing-scope read failed"))?
        .into_iter()
        .map(|r| r.org_id)
        .collect())
}

/// `ON CONFLICT (email) DO UPDATE` rather than read-then-branch: the check-then-write
/// shape let two concurrent POSTs for a new email both see "absent", both insert, and
/// one die on the unique index. Rare and owner-only, but the atomic form is no harder
/// to read and has no such window.
///
/// `granted_by` follows the most recent decision — the audit question an owner asks
/// is "who set it to THIS", not "who first granted anything" — and `updated_at`
/// records when, which `created_at` can no longer answer now that rows mutate.
///
/// Both timestamps come from the SAME instant. Leaving `created_at` NotSet lets it
/// fall to the column default `now()` — the DATABASE clock, evaluated when the
/// statement runs — while `updated_at` carries the app clock, read before the
/// statement was even sent. The two never match, so "never changed" (rendered as an
/// em-dash) became unreachable for every console-issued grant, and a brand-new one
/// typically showed Changed *earlier* than Added.
///
/// The other two write paths hid it: the migration backfills the two equal, and the
/// env bootstrap leaves both NotSet so they share one transaction timestamp. Only
/// this path — the one the column was added for — got it wrong, which is why
/// verifying the migration against a real database said nothing about it.
async fn upsert_grant(
    txn: &DatabaseTransaction,
    actor_id: Uuid,
    written: &Written<'_>,
) -> Result<app_admins::Model, GrantWriteError> {
    let now = chrono::Utc::now().fixed_offset();
    app_admins::Entity::insert(app_admins::ActiveModel {
        id: ActiveValue::Set(Uuid::new_v4()),
        email: ActiveValue::Set(written.email.to_string()),
        granted_by: ActiveValue::Set(Some(actor_id)),
        created_at: ActiveValue::Set(now),
        role: ActiveValue::Set(written.role.as_str().to_string()),
        scope_all: ActiveValue::Set(written.scope_all),
        updated_at: ActiveValue::Set(now),
    })
    .on_conflict(
        sea_orm::sea_query::OnConflict::column(app_admins::Column::Email)
            .update_columns([
                app_admins::Column::Role,
                app_admins::Column::ScopeAll,
                app_admins::Column::GrantedBy,
                app_admins::Column::UpdatedAt,
            ])
            .to_owned(),
    )
    .exec(txn)
    .await
    .map_err(failed("upsert failed"))?;

    // Re-read rather than trust the insert's returned id: on the conflict path the row
    // keeps its ORIGINAL id, and the scope rows are keyed by it.
    AppAdmins::find()
        .filter(app_admins::Column::Email.eq(written.email))
        .one(txn)
        .await
        .map_err(failed("read-back failed"))?
        .ok_or(GrantWriteError::Missing)
}

/// Scope is REPLACED, never merged: the request states the whole reach, so stale rows
/// from a previous bounding must go or a re-scoped grant keeps orgs the owner just
/// removed. Delete-then-insert in that order — the window between them reaches
/// fewer orgs, never more.
///
/// Scope rows go in AFTER the grant row (FK) and only when bounded. All inside the
/// transaction with the audit row: "the grant changed and nothing recorded it" is not a
/// safe partial state, and this is a write more than one person can make.
async fn replace_scope(
    txn: &DatabaseTransaction,
    actor_id: Uuid,
    admin_id: Uuid,
    written: &Written<'_>,
) -> Result<(), GrantWriteError> {
    app_admin_scope_orgs::Entity::delete_many()
        .filter(app_admin_scope_orgs::Column::AppAdminId.eq(admin_id))
        .exec(txn)
        .await
        .map_err(failed("scope clear failed"))?;

    if written.scope_all || written.scope_org_ids.is_empty() {
        return Ok(());
    }
    let rows: Vec<_> = written
        .scope_org_ids
        .iter()
        .map(|org_id| app_admin_scope_orgs::ActiveModel {
            id: ActiveValue::Set(Uuid::new_v4()),
            app_admin_id: ActiveValue::Set(admin_id),
            org_id: ActiveValue::Set(*org_id),
            created_at: ActiveValue::NotSet,
            created_by: ActiveValue::Set(Some(actor_id)),
        })
        .collect();
    app_admin_scope_orgs::Entity::insert_many(rows)
        .exec(txn)
        .await
        .map_err(failed("scope insert failed"))?;
    Ok(())
}

/// In the SAME transaction as the grant. A platform grant is the most consequential
/// write on this console — it is the authority to reach other tenants — and until
/// now it recorded nothing at all. That was survivable while only the Global Owner
/// could make it; with Global Admins delegating, "who made this person staff" needs
/// an answer that is not "check the logs".
///
/// `before`/`after` carry the full (role, scope) pair on both sides, so a re-scope
/// is legible as a change and not merely as "touched".
async fn record_change(
    txn: &DatabaseTransaction,
    actor: &RequestActor,
    (existing, written): (&Option<Existing>, &Written<'_>),
    admin_id: Uuid,
) -> Result<(), GrantWriteError> {
    let action = if existing.is_some() {
        "platform.grant.updated"
    } else {
        "platform.grant.created"
    };
    let before = match existing {
        Some(prev) => serde_json::json!({
            "role": prev.row.role,
            "scope_all": prev.row.scope_all,
            "scope_org_ids": prev.scope_orgs,
            "expires_at": prev.expires_at.map(|at| at.to_rfc3339()),
        }),
        None => serde_json::Value::Null,
    };
    let after = serde_json::json!({
        "role": written.role.as_str(),
        "scope_all": written.scope_all,
        "scope_org_ids": written.scope_org_ids,
        "expires_at": written.expires_at.map(|at| at.to_rfc3339()),
    });
    audit::record_in_txn(
        txn,
        audit::AuditEntry::for_request(actor, action)
            .target(
                "platform_grant",
                admin_id.to_string(),
                written.email.to_string(),
            )
            .change(before, after),
    )
    .await
    .map(|_| ())
    .map_err(failed("audit write failed"))
}
