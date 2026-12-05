//! The grant-partnership flow itself, free of HTTP: every check, in the order a caller
//! meets them, then one transaction.
//!
//! [`super::grant::grant_partnership`] parses the body, calls [`grant_partnership`] and
//! serializes the detail. The checks keep their order — the org must exist (404) and
//! not already be someone's client (409) before the sensitive-ceiling check (403),
//! which runs before the client (400/404/409) and first-admin (400) checks — so a
//! refusal never depends on a later read.

use entity::filters::UserQueryFilterExt;
use entity::prelude::{OrgMembers, Organizations, PartnerGrants, PartnerOrgs, Users};
use entity::{org_members, organizations, partner_orgs, partner_role_bindings};
use oxy_surface_core::audit::{self, AuditEntry, RequestActor};
use sea_orm::{
    ActiveModelTrait, ActiveValue, ColumnTrait, DatabaseConnection, DatabaseTransaction,
    EntityTrait, QueryFilter, TransactionTrait,
};
use uuid::Uuid;

use super::grant::GrantBody;
use super::{CapabilitiesInput, ceiling_model, grant_model, require_owner_for_sensitive_caps};

/// Why a grant stopped. The handler maps each to its status.
#[derive(Debug)]
pub(super) enum GrantError {
    BadRequest,
    Forbidden,
    NotFound,
    Conflict,
    /// A database or audit failure: what was being done, and the error text.
    Failed(&'static str, String),
}

fn failed<E: std::fmt::Display>(ctx: &'static str) -> impl Fn(E) -> GrantError {
    move |e| GrantError::Failed(ctx, e.to_string())
}

/// The first partner admin, resolved before the transaction opens.
struct AdminMember {
    member_id: Uuid,
    email: Option<String>,
}

/// Grant the partnership: grant row + ceiling, the optional first client, the optional
/// first partner admin, in ONE transaction. Idempotent for an existing partner.
pub(super) async fn grant_partnership(
    db: &DatabaseConnection,
    actor: &RequestActor,
    body: &GrantBody,
) -> Result<(), GrantError> {
    let partner_org = load_grantable_org(db, body.partner_org_id).await?;
    let caps = body
        .capabilities
        .clone()
        .unwrap_or_else(CapabilitiesInput::sane_default);
    require_owner_for_sensitive_caps(actor, caps.manage_billing, caps.manage_secrets)
        .map_err(|_| GrantError::Forbidden)?;
    check_first_client(db, body).await?;
    let admin_member = resolve_admin_member(db, body).await?;

    let txn = db.begin().await.map_err(failed("begin grant"))?;
    write_grant(&txn, actor, &partner_org, &caps).await?;
    attach_first_client(&txn, actor, body).await?;
    bind_first_operator(&txn, actor, body.partner_org_id, admin_member).await?;
    txn.commit().await.map_err(failed("commit grant"))
}

/// The org that is to become a partner: it must exist, and must not already be
/// SOMEONE ELSE'S client. Sub-partners are disallowed (cycle risk, no demand — design
/// §7).
async fn load_grantable_org(
    db: &DatabaseConnection,
    org_id: Uuid,
) -> Result<organizations::Model, GrantError> {
    let partner_org = Organizations::find_by_id(org_id)
        .one(db)
        .await
        .map_err(failed("load partner org"))?
        .ok_or(GrantError::NotFound)?;
    let is_client = PartnerOrgs::find()
        .filter(partner_orgs::Column::ManagedOrgId.eq(org_id))
        .one(db)
        .await
        .map_err(failed("sub-partner check"))?
        .is_some();
    if is_client {
        return Err(GrantError::Conflict);
    }
    Ok(partner_org)
}

/// A client already managed by a DIFFERENT partner is a conflict
/// (`partner_orgs.managed_org_id` is UNIQUE). Check before opening the txn.
async fn check_first_client(db: &DatabaseConnection, body: &GrantBody) -> Result<(), GrantError> {
    let Some(client_id) = body.first_client_org_id else {
        return Ok(());
    };
    if client_id == body.partner_org_id {
        return Err(GrantError::BadRequest);
    }
    let managed = PartnerOrgs::find()
        .filter(partner_orgs::Column::ManagedOrgId.eq(client_id))
        .one(db)
        .await
        .map_err(failed("attach check"))?
        .is_some();
    if managed {
        return Err(GrantError::Conflict);
    }
    let exists = Organizations::find_by_id(client_id)
        .one(db)
        .await
        .map_err(failed("load client org"))?
        .is_some();
    if !exists {
        return Err(GrantError::NotFound);
    }
    Ok(())
}

/// The first partner admin must already belong to the partner org. We do NOT
/// resurrect the email-keyed shadow membership the old `partner_members`
/// table used — a partner's people are org members, full stop.
async fn resolve_admin_member(
    db: &DatabaseConnection,
    body: &GrantBody,
) -> Result<Option<AdminMember>, GrantError> {
    let Some(email) = body
        .partner_admin_email
        .as_deref()
        .map(str::trim)
        .filter(|e| !e.is_empty())
    else {
        return Ok(None);
    };
    let user = Users::find()
        .filter_by_email(email)
        .one(db)
        .await
        .map_err(failed("load admin user"))?
        .ok_or(GrantError::BadRequest)?;
    let member = OrgMembers::find()
        .filter(org_members::Column::OrgId.eq(body.partner_org_id))
        .filter(org_members::Column::UserId.eq(user.id))
        .one(db)
        .await
        .map_err(failed("load admin membership"))?
        // Not a member of the partner org: invite them there first.
        .ok_or(GrantError::BadRequest)?;
    Ok(Some(AdminMember {
        member_id: member.id,
        email: user.email,
    }))
}

/// 1. The grant + its ceiling. Idempotent: re-granting an existing partner
///    just re-affirms it rather than 500ing on a PK collision.
async fn write_grant(
    txn: &DatabaseTransaction,
    actor: &RequestActor,
    partner_org: &organizations::Model,
    caps: &CapabilitiesInput,
) -> Result<(), GrantError> {
    let org_id = partner_org.id;
    let already = PartnerGrants::find_by_id(org_id)
        .one(txn)
        .await
        .map_err(failed("load grant"))?;
    if already.is_some() {
        return Ok(());
    }
    grant_model(org_id, actor.id)
        .insert(txn)
        .await
        .map_err(failed("insert grant"))?;
    ceiling_model(org_id, caps)
        .insert(txn)
        .await
        .map_err(failed("insert ceiling"))?;

    audit::record_in_txn(
        txn,
        AuditEntry::for_request(actor, "partner.granted")
            .partner(org_id)
            .org(org_id)
            .target("organization", org_id.to_string(), partner_org.name.clone())
            .metadata(serde_json::json!({ "capabilities": caps })),
    )
    .await
    .map_err(failed("audit partner.granted"))?;
    Ok(())
}

/// 2. First client.
async fn attach_first_client(
    txn: &DatabaseTransaction,
    actor: &RequestActor,
    body: &GrantBody,
) -> Result<(), GrantError> {
    let Some(client_id) = body.first_client_org_id else {
        return Ok(());
    };
    partner_orgs::ActiveModel {
        id: ActiveValue::Set(Uuid::new_v4()),
        partner_org_id: ActiveValue::Set(body.partner_org_id),
        managed_org_id: ActiveValue::Set(client_id),
        created_by: ActiveValue::Set(Some(actor.id)),
        created_at: ActiveValue::NotSet,
    }
    .insert(txn)
    .await
    .map_err(|_| GrantError::Conflict)?;

    audit::record_in_txn(
        txn,
        AuditEntry::for_request(actor, "partner.org.attached")
            .partner(body.partner_org_id)
            .org(client_id)
            .target("organization", client_id.to_string(), String::new()),
    )
    .await
    .map(|_| ())
    .map_err(failed("audit partner.org.attached"))
}

/// 3. The first operator — so the partnership isn't stranded with no one able to
///    reach its console. The partner org's owner/admin grants access to everyone
///    else, within the ceiling.
async fn bind_first_operator(
    txn: &DatabaseTransaction,
    actor: &RequestActor,
    partner_org_id: Uuid,
    admin: Option<AdminMember>,
) -> Result<(), GrantError> {
    let Some(AdminMember { member_id, email }) = admin else {
        return Ok(());
    };
    let bound = entity::prelude::PartnerRoleBindings::find()
        .filter(partner_role_bindings::Column::OrgMemberId.eq(member_id))
        .one(txn)
        .await
        .map_err(failed("binding check"))?
        .is_some();
    if bound {
        return Ok(());
    }
    partner_role_bindings::ActiveModel {
        id: ActiveValue::Set(Uuid::new_v4()),
        org_member_id: ActiveValue::Set(member_id),
        created_at: ActiveValue::NotSet,
    }
    .insert(txn)
    .await
    .map_err(failed("insert access row"))?;

    audit::record_in_txn(
        txn,
        AuditEntry::for_request(actor, "partner.access.granted")
            .partner(partner_org_id)
            .org(partner_org_id)
            .target(
                "partner_member",
                member_id.to_string(),
                email.unwrap_or_default(),
            )
            .metadata(serde_json::json!({ "via_global_override": true })),
    )
    .await
    .map(|_| ())
    .map_err(failed("audit partner.access.granted"))
}
