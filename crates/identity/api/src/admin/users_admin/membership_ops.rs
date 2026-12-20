//! The org-membership writes behind `update_role` and `remove_from_org`: the
//! transaction, the last-owner rule and the audit row. No HTTP types here; the
//! handlers in `memberships` map [`MemberError`] to a response.

use chrono::Utc;
use entity::org_members::OrgRole;
use entity::{org_members, users};
use oxy_surface_core::audit::{self, AuditEntry, RequestActor};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseConnection, EntityTrait,
    PaginatorTrait, QueryFilter, Set, TransactionTrait,
};
use serde_json::json;
use uuid::Uuid;

use super::detail::lookup_org_slug;

/// Why a membership write did not happen.
pub(super) enum MemberError {
    /// A database failure, already logged.
    Internal,
    NotFound,
    /// The write would leave the org with no Owner; carries the message.
    LastOwner(String),
}

impl From<sea_orm::DbErr> for MemberError {
    fn from(e: sea_orm::DbErr) -> Self {
        tracing::error!("users_admin internal error: {e}");
        Self::Internal
    }
}

/// `(user_id, org_id)` of the membership a write targets.
pub(super) type Membership = (Uuid, Uuid);

async fn find_membership<C: ConnectionTrait>(
    db: &C,
    (user_id, org_id): Membership,
) -> Result<org_members::Model, MemberError> {
    org_members::Entity::find()
        .filter(org_members::Column::OrgId.eq(org_id))
        .filter(org_members::Column::UserId.eq(user_id))
        .one(db)
        .await?
        .ok_or(MemberError::NotFound)
}

/// Resolved for the audit row's human label — an audit entry keyed only by uuid
/// makes the log unreadable at exactly the moment someone needs to read it.
async fn target_email<C: ConnectionTrait>(db: &C, user_id: Uuid) -> Result<String, MemberError> {
    Ok(users::Entity::find_by_id(user_id)
        .one(db)
        .await?
        .map(|u| u.email)
        .unwrap_or_default()
        .unwrap_or_default())
}

/// Last-owner guard: refuse to strip the org of its only Owner (`verb` is
/// "demote" or "remove"). The count sits inside the caller's transaction, so it
/// never races a concurrent demote/remove.
async fn ensure_not_last_owner<C: ConnectionTrait>(
    db: &C,
    org_id: Uuid,
    verb: &str,
) -> Result<(), MemberError> {
    let owner_count = org_members::Entity::find()
        .filter(org_members::Column::OrgId.eq(org_id))
        .filter(org_members::Column::Role.eq(OrgRole::Owner))
        .count(db)
        .await?;
    if owner_count > 1 {
        return Ok(());
    }
    let slug = lookup_org_slug(db, org_id).await.unwrap_or_default();
    Err(MemberError::LastOwner(format!(
        "Cannot {verb} the last remaining owner of org '{slug}'. \
         Promote another member to Owner first."
    )))
}

/// Set the membership's role, with its `member.role.updated` audit row, in one
/// transaction. Audited in the same transaction — see `add_to_org`: a role
/// change that cannot be recorded must not commit. The caller clears the
/// custom-app access cache once it returns.
pub(super) async fn change_role(
    db: &DatabaseConnection,
    actor: &RequestActor,
    ids: Membership,
    role: OrgRole,
) -> Result<(), MemberError> {
    let (user_id, org_id) = ids;
    let tx = db.begin().await?;
    let membership = find_membership(&tx, ids).await?;
    let email = target_email(&tx, user_id).await?;

    let demoting = matches!(membership.role, OrgRole::Owner) && !matches!(role, OrgRole::Owner);
    if demoting {
        ensure_not_last_owner(&tx, org_id, "demote").await?;
    }

    let old_role = membership.role.as_str().to_string();
    let new_role = role.as_str().to_string();
    let mut active: org_members::ActiveModel = membership.into();
    active.role = Set(role);
    active.updated_at = Set(Utc::now().fixed_offset());
    active.update(&tx).await?;

    let entry = AuditEntry::for_request(actor, "member.role.updated")
        .org(org_id)
        .target("user", user_id.to_string(), email)
        .change(json!({ "role": old_role }), json!({ "role": new_role }))
        .metadata(json!({ "surface": "admin" }));
    audit::record_in_txn(&tx, entry).await?;

    tx.commit().await?;
    Ok(())
}

/// Delete the membership, with its `member.removed` audit row, in one transaction.
pub(super) async fn remove_membership(
    db: &DatabaseConnection,
    actor: &RequestActor,
    ids: Membership,
) -> Result<(), MemberError> {
    let (user_id, org_id) = ids;
    let tx = db.begin().await?;

    // Look the target up first so we know if removing them strips the last
    // owner. owner_count + delete inside the same tx keeps the guard
    // consistent with the write.
    let membership = find_membership(&tx, ids).await?;
    let email = target_email(&tx, user_id).await?;
    if matches!(membership.role, OrgRole::Owner) {
        ensure_not_last_owner(&tx, org_id, "remove").await?;
    }

    let removed_role = membership.role.as_str().to_string();
    let res = org_members::Entity::delete_many()
        .filter(org_members::Column::OrgId.eq(org_id))
        .filter(org_members::Column::UserId.eq(user_id))
        .exec(&tx)
        .await?;
    if res.rows_affected == 0 {
        // Race: someone else already removed the row between our SELECT and
        // DELETE. Treat as 404 for the caller.
        return Err(MemberError::NotFound);
    }
    // Their team rows and app grants in this org end with the membership.
    oxy_tenancy::removal::end_grants_on_removal(&tx, org_id, user_id).await?;
    let entry = AuditEntry::for_request(actor, "member.removed")
        .org(org_id)
        .target("user", user_id.to_string(), email)
        // `after: null` — they hold nothing here now. Recording the role they LOST
        // is the part that matters: "removed" without it can't answer whether an
        // owner or a viewer was taken out.
        .change(json!({ "role": removed_role }), serde_json::Value::Null)
        .metadata(json!({ "surface": "admin" }));
    audit::record_in_txn(&tx, entry).await?;

    tx.commit().await?;
    Ok(())
}

/// The `member.added` audit entry: `before: null` reads as "held nothing here" —
/// the fact that makes the row meaningful, since it distinguishes a grant from a
/// role change.
pub(super) fn member_added_entry(
    actor: &RequestActor,
    target: &users::Model,
    org: &entity::organizations::Model,
    role: &OrgRole,
) -> AuditEntry {
    AuditEntry::for_request(actor, "member.added")
        .org(org.id)
        .target("user", target.id.to_string(), target.label().to_string())
        .change(serde_json::Value::Null, json!({ "role": role.as_str() }))
        .metadata(json!({ "org_slug": org.slug, "surface": "admin" }))
}
