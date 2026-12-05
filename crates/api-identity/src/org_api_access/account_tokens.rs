//! A service account's tokens: mint, extend, regenerate, revoke, activity —
//! the checks, the write and its lifecycle audit row in one transaction.
//!
//! A service-account token is **always grant-bound**, inside the account's own
//! org, at no more than the account's role (the body rules are
//! `oxy_authn::token::account_access`; this adds the one check that needs the
//! database — a named workspace belongs to the org). Its events are written to
//! that one org's chain.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Utc};
use entity::prelude::Workspaces;
use entity::{api_tokens, service_accounts, workspaces};
use oxy_authn::ExtendTo;
use oxy_authn::token::StoredKind;
use oxy_authn::token::account_access::{AccountRole, CreateAccountTokenBody};
use oxy_authn::token::credential::source;
use oxy_authn::token::personal::{self, GrantSpec};
use oxy_authn::token::service_account::{self, NewAccountToken};
use oxy_surface_core::audit::{RequestActor, TxnAuditSink};
use sea_orm::{
    ColumnTrait, ConnectionTrait, DatabaseConnection, EntityTrait, QueryFilter, TransactionTrait,
};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::token_activity::{ActivityResponse, last_used_at, token_activity};
use crate::user_tokens::access_audit::Access;
use crate::user_tokens::audit::{self as token_audit, Event};
use crate::user_tokens::dto::TokenDto;
use crate::user_tokens::error::TokenError;
use crate::user_tokens::{policy_cap, view};

/// A token and the secret that is shown exactly once.
pub(crate) struct Minted {
    pub token: TokenDto,
    pub secret: String,
}

/// One token of this account, or 404 — any other token reads the same as none.
async fn find<C: ConnectionTrait>(
    db: &C,
    account: &service_accounts::Model,
    token_id: Uuid,
) -> Result<api_tokens::Model, TokenError> {
    service_account::find_token(db, account.user_id, token_id)
        .await?
        .ok_or(TokenError::NotFound)
}

fn invalidate(token_id: Uuid) {
    oxy_authn::token::cache::invalidate_token(token_id);
}

/// The wire form of the account's tokens: owned by the account, by name.
async fn dtos<C: ConnectionTrait>(
    db: &C,
    account: &service_accounts::Model,
    rows: &[api_tokens::Model],
) -> Result<Vec<TokenDto>, TokenError> {
    let owners = HashMap::from([(account.user_id, account.name.clone())]);
    view::tokens(db, rows, &owners).await
}

async fn dto<C: ConnectionTrait>(
    db: &C,
    account: &service_accounts::Model,
    row: &api_tokens::Model,
) -> Result<TokenDto, TokenError> {
    let mut out = dtos(db, account, std::slice::from_ref(row)).await?;
    out.pop()
        .ok_or_else(|| TokenError::Internal("a token row mapped to nothing".into()))
}

/// What every event of an account's token says about the account.
fn account_detail(account: &service_accounts::Model) -> Value {
    json!({
        "service_account_id": account.user_id,
        "service_account": account.name,
    })
}

fn with(mut detail: Value, extra: Value) -> Value {
    if let (Value::Object(detail), Value::Object(extra)) = (&mut detail, extra) {
        detail.extend(extra);
    }
    detail
}

/// One lifecycle event of an account's token, in the account's org.
async fn record<C: ConnectionTrait>(
    txn: &C,
    actor: &RequestActor,
    account: &service_accounts::Model,
    action: &'static str,
    token: &api_tokens::Model,
    extra: Value,
    change: Option<(Value, Value)>,
) -> Result<(), TokenError> {
    Event {
        action,
        token,
        orgs: vec![account.org_id],
        detail: with(account_detail(account), extra),
        change,
    }
    .record(&TxnAuditSink::request(txn, actor))
    .await?;
    Ok(())
}

/// The `token.revoked` row of a token that went with its account.
pub(super) async fn record_revoked<C: ConnectionTrait>(
    txn: &C,
    actor: &RequestActor,
    account: &service_accounts::Model,
    token: &api_tokens::Model,
) -> Result<(), TokenError> {
    let reason = json!({ "reason": service_account::REVOKED_WITH_ACCOUNT });
    record(
        txn,
        actor,
        account,
        token_audit::REVOKED,
        token,
        reason,
        None,
    )
    .await
}

/// Every workspace a grant names is one of this org's. Anything else is 404,
/// so naming an id is not a way to learn whether a workspace exists.
pub(super) async fn check_workspaces(
    db: &DatabaseConnection,
    org_id: Uuid,
    grants: &[GrantSpec],
) -> Result<(), TokenError> {
    let wanted: HashSet<Uuid> = grants.iter().filter_map(|g| g.workspace_id).collect();
    if wanted.is_empty() {
        return Ok(());
    }
    let found = Workspaces::find()
        .filter(workspaces::Column::Id.is_in(wanted.iter().copied()))
        .filter(workspaces::Column::OrgId.eq(org_id))
        .all(db)
        .await?;
    if found.len() == wanted.len() {
        Ok(())
    } else {
        Err(TokenError::NotFound)
    }
}

pub(super) async fn list(
    db: &DatabaseConnection,
    account: &service_accounts::Model,
) -> Result<Vec<TokenDto>, TokenError> {
    let rows = service_account::tokens(db, account.user_id).await?;
    dtos(db, account, &rows).await
}

/// A token a create body asks for, checked against an account of `role` in
/// `org_id`: what [`mint`] writes. Every check that can refuse the token is
/// here, so a caller that must create the account first — `oxyc tokens create
/// --org-service-account` — can run them all before writing anything.
pub(crate) struct Planned {
    /// The org and role it was checked for: [`mint`] refuses an account of any other.
    org_id: Uuid,
    role: AccountRole,
    name: String,
    grants: Vec<GrantSpec>,
    expires_at: Option<DateTime<Utc>>,
}

impl Planned {
    pub(crate) fn expires_at(&self) -> Option<DateTime<Utc>> {
        self.expires_at
    }
}

/// Check `body` for an account of `role` in `org_id`: its shape, its grants
/// against the role, every workspace a grant names, and the org's lifetime cap.
pub(crate) async fn plan(
    db: &DatabaseConnection,
    org_id: Uuid,
    role: AccountRole,
    body: &CreateAccountTokenBody,
) -> Result<Planned, TokenError> {
    let name = body.name()?;
    let grants = body.grants(org_id, role)?;
    let expires_at = body.expires_at(Utc::now())?;
    check_workspaces(db, org_id, &grants).await?;
    let shape = policy_cap::new_token(StoredKind::ServiceAccount, false);
    policy_cap::check(db, &shape, &[org_id], expires_at).await?;
    Ok(Planned {
        org_id,
        role,
        name,
        grants,
        expires_at,
    })
}

pub(super) async fn create(
    db: &DatabaseConnection,
    actor: &RequestActor,
    account: &service_accounts::Model,
    body: CreateAccountTokenBody,
) -> Result<Minted, TokenError> {
    let role = service_account::role_of(account)
        .ok_or_else(|| TokenError::Internal("service account has an unknown org_role".into()))?;
    let planned = plan(db, account.org_id, role, &body).await?;
    mint(db, actor, account, planned, source::UI, Map::new()).await
}

/// Mint what [`plan`] checked, as `actor`, with its `token.created` row in the
/// same transaction. `source` says where it was asked for, and `extra` adds to
/// the row's detail.
pub(crate) async fn mint(
    db: &DatabaseConnection,
    actor: &RequestActor,
    account: &service_accounts::Model,
    planned: Planned,
    source: &'static str,
    extra: Map<String, Value>,
) -> Result<Minted, TokenError> {
    // The grants were checked against this org and role; another account's would differ.
    if planned.org_id != account.org_id || service_account::role_of(account) != Some(planned.role) {
        return Err(TokenError::Internal(
            "a token was planned for another org or role than its account's".into(),
        ));
    }
    // An app's account acts only through its approved actions, in-process. A
    // token minted for it would be a stored key with the account's admin
    // standing: the thing app access exists to remove. Checked here, which every
    // mint passes through (the settings page's `create` and `oxyc tokens create
    // --org-service-account`'s approval alike).
    if oxy_authn::token::app_access::app_of_account(db, account.user_id)
        .await?
        .is_some()
    {
        return Err(TokenError::AppAccountFixed);
    }
    let txn = db.begin().await?;
    let new = NewAccountToken {
        name: planned.name,
        grants: planned.grants,
        expires_at: planned.expires_at,
        created_by: actor.id,
        source,
    };
    let minted = service_account::mint(&txn, account, new).await?;
    let stored = personal::grants_for(&txn, &[minted.row.id]).await?;
    // One row, in the account's org: its grants there, which are all it has.
    let mut detail = Access::of(&minted.row, &stored).in_org(Some(account.org_id));
    detail["expires_at"] = token_audit::rfc3339(minted.row.expires_at);
    record(
        &txn,
        actor,
        account,
        token_audit::CREATED,
        &minted.row,
        with(detail, Value::Object(extra)),
        None,
    )
    .await?;
    txn.commit().await?;
    Ok(Minted {
        token: dto(db, account, &minted.row).await?,
        secret: minted.secret,
    })
}

/// Push out the expiry. Revives an expired token; never a revoked one.
pub(super) async fn extend(
    db: &DatabaseConnection,
    actor: &RequestActor,
    account: &service_accounts::Model,
    token_id: Uuid,
    target: ExtendTo,
) -> Result<TokenDto, TokenError> {
    let row = find(db, account, token_id).await?;
    if row.revoked_at.is_some() {
        return Err(TokenError::Revoked);
    }
    let previous = row.expires_at;
    let at = target
        .resolve(previous.map(Into::into), Utc::now())
        .map_err(TokenError::Invalid)?;
    policy_cap::check_row(db, &row, at).await?;
    let txn = db.begin().await?;
    let updated = personal::set_expiry(&txn, row, at).await?;
    let (old, new) = (
        token_audit::rfc3339(previous),
        token_audit::rfc3339(updated.expires_at),
    );
    let detail = json!({ "old_expires_at": old, "new_expires_at": new });
    let change = Some((json!({ "expires_at": old }), json!({ "expires_at": new })));
    record(
        &txn,
        actor,
        account,
        token_audit::EXTENDED,
        &updated,
        detail,
        change,
    )
    .await?;
    txn.commit().await?;
    invalidate(updated.id);
    dto(db, account, &updated).await
}

/// A new `oxy_sat_` secret for the same token: same id, grants and expiry.
pub(super) async fn regenerate(
    db: &DatabaseConnection,
    actor: &RequestActor,
    account: &service_accounts::Model,
    token_id: Uuid,
) -> Result<Minted, TokenError> {
    let row = find(db, account, token_id).await?;
    if row.revoked_at.is_some() {
        return Err(TokenError::Revoked);
    }
    policy_cap::check_row(db, &row, row.expires_at.map(Into::into)).await?;
    let txn = db.begin().await?;
    let minted = personal::regenerate(&txn, row).await?;
    record(
        &txn,
        actor,
        account,
        token_audit::REGENERATED,
        &minted.row,
        json!({}),
        None,
    )
    .await?;
    txn.commit().await?;
    invalidate(minted.row.id);
    Ok(Minted {
        token: dto(db, account, &minted.row).await?,
        secret: minted.secret,
    })
}

/// Revoke. Idempotent: an already-revoked token records nothing.
pub(super) async fn revoke(
    db: &DatabaseConnection,
    actor: &RequestActor,
    account: &service_accounts::Model,
    token_id: Uuid,
) -> Result<(), TokenError> {
    let row = find(db, account, token_id).await?;
    let txn = db.begin().await?;
    if let Some(token) = personal::revoke(&txn, row, actor.id, "org_admin").await? {
        let reason = json!({ "reason": "org_admin" });
        record(
            &txn,
            actor,
            account,
            token_audit::REVOKED,
            &token,
            reason,
            None,
        )
        .await?;
    }
    txn.commit().await?;
    invalidate(token_id);
    Ok(())
}

/// The token's whole Activity: everything a service account does is in its org.
pub(super) async fn activity(
    db: &DatabaseConnection,
    account: &service_accounts::Model,
    token_id: Uuid,
    limit: u64,
) -> Result<ActivityResponse, TokenError> {
    let row = find(db, account, token_id).await?;
    let fallback = row.last_used_at.map(|at| last_used_at(at.into()));
    Ok(token_activity(db, row.id, fallback, limit).await?)
}
