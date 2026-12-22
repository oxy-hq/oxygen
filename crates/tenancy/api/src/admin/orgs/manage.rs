//! Rename, delete and ownership transfer of one org.

use super::dto::{AdminOrgMeta, OrgPartnerRef, RenameOrgBody, TransferOwnershipBody};
use super::list::{lookup_owner_email, lookup_partners_for_orgs, partner_grant_ids};
use super::support::internal;
use crate::organizations::is_reserved_slug;
use axum::Json;
use axum::extract::Path;
use axum::http::StatusCode;
use chrono::Utc;
use entity::org_members::OrgRole;
use entity::{org_members, organizations, workspaces};
use oxy_authn::extractor::AuthenticatedUserExtractor;
use oxy_custom_apps_contracts::caches::AppCacheInvalidation;
use oxy_platform::db::establish_connection;
use oxy_surface_core::audit::{self, AuditEntry, RequestActor};
use sea_orm::{
    ActiveModelTrait, ActiveValue, ColumnTrait, EntityTrait, PaginatorTrait, QueryFilter,
    QuerySelect, Set, TransactionTrait,
};
use uuid::Uuid;

use oxy_access::staff::admin_scope::AdminScope;

pub async fn rename_org(
    AuthenticatedUserExtractor(actor): AuthenticatedUserExtractor,
    scope: AdminScope,
    axum::Extension(caches): crate::Caches,
    Path(org_id): Path<Uuid>,
    Json(body): Json<RenameOrgBody>,
) -> Result<Json<AdminOrgMeta>, StatusCode> {
    let (trimmed_name, trimmed_slug) = rename_fields(&body)?;

    let db = establish_connection().await.map_err(internal)?;
    // Scope: a bounded grant must not reach this org. See `AdminScope`.
    scope.require(org_id)?;
    let org = organizations::Entity::find_by_id(org_id)
        .one(&db)
        .await
        .map_err(internal)?
        .ok_or(StatusCode::NOT_FOUND)?;

    let previous_slug = org.slug.clone();
    let updated = rename_row(&db, org, trimmed_name, trimmed_slug).await?;

    // The custom-app serve path caches `(org_slug, app_slug) -> rows`, so an
    // org slug is a cache KEY as well as a cached value. Without this the old
    // slug keeps resolving for up to the TTL, and — worse — the cached org
    // model carries the stale slug into `AppRuntimeConfig`, so the serve-time
    // base-path rewrite is computed against a prefix that no longer exists.
    // Same reason `update_app` invalidates on an app-slug change. Keyed on the
    // slug the entries were cached under, which is the one being left behind.
    caches.org_changed(&previous_slug);

    let (member_count, workspace_count, owner_email) = org_standing(&db, updated.id).await?;

    tracing::info!(
        admin_email = %actor.label(),
        target_id = %updated.id,
        action = "rename_org",
        "admin tenant action"
    );

    let (partner, is_partner) = partner_standing(&db, updated.id).await?;

    Ok(Json(AdminOrgMeta {
        id: updated.id,
        name: updated.name,
        slug: updated.slug,
        created_at: updated.created_at.to_rfc3339(),
        member_count,
        workspace_count,
        owner_email,
        partner,
        is_partner,
    }))
}

/// The trimmed name and slug to write. A blank one answers 400; a slug no org
/// may take answers 422, as on the org admin's own rename.
fn rename_fields(body: &RenameOrgBody) -> Result<(Option<String>, Option<String>), StatusCode> {
    let name = body.name.as_ref().map(|s| s.trim().to_string());
    let slug = body.slug.as_ref().map(|s| s.trim().to_string());
    if name.as_deref().is_some_and(str::is_empty) || slug.as_deref().is_some_and(str::is_empty) {
        return Err(StatusCode::BAD_REQUEST);
    }
    // Lowercased for the check only: a DNS name matches in any case.
    if slug
        .as_deref()
        .is_some_and(|s| is_reserved_slug(&s.to_ascii_lowercase()))
    {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }
    Ok((name, slug))
}

/// Apply the trimmed name and slug (whichever were sent) to the org row. A
/// failed write answers 409: the unique slug is what usually fails it.
async fn rename_row(
    db: &sea_orm::DatabaseConnection,
    org: organizations::Model,
    name: Option<String>,
    slug: Option<String>,
) -> Result<organizations::Model, StatusCode> {
    let mut active: organizations::ActiveModel = org.into();
    if let Some(name) = name {
        active.name = Set(name);
    }
    if let Some(slug) = slug {
        active.slug = Set(slug);
    }
    active.updated_at = Set(Utc::now().fixed_offset());
    active.update(db).await.map_err(|e| {
        tracing::error!("rename_org failed: {e}");
        StatusCode::CONFLICT
    })
}

/// `(member count, workspace count, owner email)` of one org.
async fn org_standing(
    db: &sea_orm::DatabaseConnection,
    org_id: Uuid,
) -> Result<(i64, i64, Option<String>), StatusCode> {
    let member_count = org_members::Entity::find()
        .filter(org_members::Column::OrgId.eq(org_id))
        .count(db)
        .await
        .map_err(internal)? as i64;
    let workspace_count = workspaces::Entity::find()
        .filter(workspaces::Column::OrgId.eq(org_id))
        .count(db)
        .await
        .map_err(internal)? as i64;
    let owner_email = lookup_owner_email(db, org_id).await;
    Ok((member_count, workspace_count, owner_email))
}

/// The partner that manages the org, if any, and whether the org is itself one.
async fn partner_standing(
    db: &sea_orm::DatabaseConnection,
    org_id: Uuid,
) -> Result<(Option<OrgPartnerRef>, bool), StatusCode> {
    let partner = lookup_partners_for_orgs(db, &[org_id])
        .await
        .map_err(internal)?
        .remove(&org_id);
    let is_partner = partner_grant_ids(db).await?.contains(&org_id);
    Ok((partner, is_partner))
}

pub async fn delete_org(
    AuthenticatedUserExtractor(actor): AuthenticatedUserExtractor,
    scope: AdminScope,
    axum::Extension(caches): crate::Caches,
    Path(org_id): Path<Uuid>,
) -> Result<StatusCode, StatusCode> {
    let db = establish_connection().await.map_err(internal)?;
    // Scope: a bounded grant must not reach this org. See `AdminScope`.
    scope.require(org_id)?;
    // The OLTP staging branch — a copy of the org's data — before the cascade
    // takes the row that names it. ONLY the branch: tearing down production
    // OLTP from here is not in this change (the delete below can still 409 on
    // an FK and leave the org alive). A no-op for an org without a branch.
    crate::organizations::delete_org_oltp_branches(&db, org_id).await;
    // The cascade below takes the org's workspaces and the rows naming their
    // airhouse tenants, so read the tenants first and record them for removal
    // in the delete's own transaction.
    let workspace_ids: Vec<Uuid> = workspaces::Entity::find()
        .filter(workspaces::Column::OrgId.eq(org_id))
        .select_only()
        .column(workspaces::Column::Id)
        .into_tuple()
        .all(&db)
        .await
        .map_err(internal)?;
    let tenants = airhouse::workspace_delete::tenants_of(&db, &workspace_ids).await;
    let txn = db.begin().await.map_err(internal)?;
    let res = organizations::Entity::delete_by_id(org_id)
        .exec(&txn)
        .await
        .map_err(map_destructive_db_err)?;
    if res.rows_affected == 0 {
        return Err(StatusCode::NOT_FOUND);
    }
    airhouse::workspace_delete::record(&txn, &tenants)
        .await
        .map_err(internal)?;
    txn.commit().await.map_err(map_destructive_db_err)?;
    // Cascaded apps outlive their rows in the resolution cache — see the same
    // call in the tenant-facing `organizations::delete_org`.
    caches.all_apps_changed();
    tracing::info!(
        admin_email = %actor.label(),
        target_id = %org_id,
        action = "delete_org",
        "admin tenant action"
    );
    Ok(StatusCode::NO_CONTENT)
}

pub async fn transfer_ownership(
    actor: RequestActor,
    scope: AdminScope,
    axum::Extension(caches): crate::Caches,
    Path(org_id): Path<Uuid>,
    Json(body): Json<TransferOwnershipBody>,
) -> Result<StatusCode, StatusCode> {
    let db = establish_connection().await.map_err(internal)?;
    // Scope: a bounded grant must not reach this org. See `AdminScope`.
    scope.require(org_id)?;
    organizations::Entity::find_by_id(org_id)
        .one(&db)
        .await
        .map_err(internal)?
        .ok_or(StatusCode::NOT_FOUND)?;

    promote_owner(&db, &actor, (org_id, body.new_owner_user_id), &*caches).await?;
    tracing::info!(
        admin_email = %actor.label(),
        target_id = %org_id,
        new_owner_user_id = %body.new_owner_user_id,
        action = "transfer_ownership",
        "admin tenant action"
    );
    Ok(StatusCode::NO_CONTENT)
}

/// Make `new_owner` the org's one Owner, in one transaction with its
/// `org.ownership.transferred` audit row: a transfer that cannot be recorded
/// must not commit.
async fn promote_owner(
    db: &sea_orm::DatabaseConnection,
    actor: &RequestActor,
    (org_id, new_owner): (Uuid, Uuid),
    caches: &dyn AppCacheInvalidation,
) -> Result<(), StatusCode> {
    let tx = db.begin().await.map_err(internal)?;
    let now = Utc::now().fixed_offset();
    let previous_owners = demote_other_owners(&tx, (org_id, new_owner), now).await?;
    seat_owner(&tx, (org_id, new_owner), now).await?;
    let label = entity::users::Entity::find_by_id(new_owner)
        .one(&tx)
        .await
        .map_err(internal)?
        .map(|u| u.label().to_string())
        .unwrap_or_default();
    let entry = AuditEntry::for_request(actor, "org.ownership.transferred")
        .org(org_id)
        .target("user", new_owner.to_string(), label)
        .change(
            serde_json::json!({ "owner_user_ids": previous_owners }),
            serde_json::json!({ "owner_user_ids": [new_owner] }),
        )
        .metadata(serde_json::json!({
            "surface": "admin",
            "previous_owner_user_ids": previous_owners,
            "new_owner_user_id": new_owner,
        }));
    audit::record_in_txn(&tx, entry).await.map_err(internal)?;
    tx.commit().await.map_err(internal)?;
    // A role that can make the caller an app admin changed: drop the no-role memo.
    caches.access_changed();
    Ok(())
}

/// Demote every existing Owner of this org (other than the new owner) to
/// Admin first. Doing this inside the same tx as the promotion
/// guarantees we never leave the org with two owners or with zero owners
/// — even if the new owner already happens to be the current owner.
async fn demote_other_owners(
    tx: &sea_orm::DatabaseTransaction,
    (org_id, new_owner): (Uuid, Uuid),
    now: chrono::DateTime<chrono::FixedOffset>,
) -> Result<Vec<Uuid>, StatusCode> {
    let existing_owners = org_members::Entity::find()
        .filter(org_members::Column::OrgId.eq(org_id))
        .filter(org_members::Column::Role.eq(OrgRole::Owner))
        .filter(org_members::Column::UserId.ne(new_owner))
        .all(tx)
        .await
        .map_err(internal)?;
    let mut demoted = Vec::with_capacity(existing_owners.len());
    for prev in existing_owners {
        demoted.push(prev.user_id);
        let mut active: org_members::ActiveModel = prev.into();
        active.role = Set(OrgRole::Admin);
        active.updated_at = Set(now);
        active.update(tx).await.map_err(internal)?;
    }
    Ok(demoted)
}

/// Promote the new owner's membership to Owner, or insert one.
async fn seat_owner(
    tx: &sea_orm::DatabaseTransaction,
    (org_id, new_owner): (Uuid, Uuid),
    now: chrono::DateTime<chrono::FixedOffset>,
) -> Result<(), StatusCode> {
    let membership = org_members::Entity::find()
        .filter(org_members::Column::OrgId.eq(org_id))
        .filter(org_members::Column::UserId.eq(new_owner))
        .one(tx)
        .await
        .map_err(internal)?;
    let Some(existing) = membership else {
        let active = org_members::ActiveModel {
            id: ActiveValue::Set(Uuid::new_v4()),
            org_id: Set(org_id),
            user_id: Set(new_owner),
            role: Set(OrgRole::Owner),
            created_at: Set(now),
            updated_at: Set(now),
        };
        active.insert(tx).await.map_err(|e| {
            tracing::error!("transfer_ownership insert failed: {e}");
            StatusCode::BAD_REQUEST
        })?;
        return Ok(());
    };
    let mut active: org_members::ActiveModel = existing.into();
    active.role = Set(OrgRole::Owner);
    active.updated_at = Set(now);
    active.update(tx).await.map_err(internal)?;
    Ok(())
}

/// Map a DbErr from a destructive admin operation (DELETE / UPDATE) to a
/// StatusCode. Only foreign-key violations yield 409 — they indicate that
/// other rows still reference this one and the operator must clean those up
/// first. Every other error (connection failures, internal SQL bugs, type
/// errors) is mapped to 500 via `internal` so we don't lie about the cause.
pub(super) fn map_destructive_db_err(e: sea_orm::DbErr) -> StatusCode {
    use sea_orm::SqlErr;
    match e.sql_err() {
        Some(SqlErr::ForeignKeyConstraintViolation(msg)) => {
            tracing::warn!("destructive admin op blocked by FK constraint: {msg}");
            StatusCode::CONFLICT
        }
        _ => internal(e),
    }
}

/// Pure helper that captures the role-transition logic for
/// `transfer_ownership`. Given the current membership rows and the new owner
/// user id, return the (user_id, role) tuples that should exist after the
/// transfer. Extracted so the policy is testable without spinning up
/// Postgres — the actual transaction in `transfer_ownership` mirrors this
/// shape.
pub(super) fn plan_owner_transfer(
    current: &[(Uuid, OrgRole)],
    new_owner_user_id: Uuid,
) -> Vec<(Uuid, OrgRole)> {
    let mut out: Vec<(Uuid, OrgRole)> = Vec::with_capacity(current.len() + 1);
    let mut new_owner_seen = false;
    for (user_id, role) in current {
        if *user_id == new_owner_user_id {
            new_owner_seen = true;
            out.push((*user_id, OrgRole::Owner));
        } else if *role == OrgRole::Owner {
            // Previous owner — demote so we never end up with two owners.
            out.push((*user_id, OrgRole::Admin));
        } else {
            out.push((*user_id, role.clone()));
        }
    }
    if !new_owner_seen {
        out.push((new_owner_user_id, OrgRole::Owner));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The staff org delete removes the OLTP staging branch and nothing of
    /// production. A full teardown here runs under `PlatformOrgs` rather than
    /// the OLTP capability, writes no audit row, and precedes a row delete that
    /// can still 409 — leaving a live org whose database is gone. The
    /// provisioner half (`delete_branches` keeps the tenant) is pinned in
    /// `crates/composition/workspace-runtime/tests/integration/oltp_branches_teardown.rs`.
    #[test]
    fn staff_org_delete_removes_only_the_staging_branch() {
        let src = include_str!("manage.rs");
        let body = src
            .split_once("pub async fn delete_org(")
            .expect("delete_org is here")
            .1
            .split("\n}\n")
            .next()
            .unwrap_or_default();
        assert!(
            body.contains("delete_org_oltp_branches(&db, org_id)"),
            "the staging branch must go with the org"
        );
        assert!(
            !body.contains("deprovision"),
            "production OLTP teardown is not this path's (not in this change)"
        );
    }

    #[test]
    fn rename_body_rejects_only_whitespace() {
        let body = RenameOrgBody {
            name: Some("   ".to_string()),
            slug: None,
        };
        let trimmed = body.name.as_ref().map(|s| s.trim().to_string());
        assert!(trimmed.as_deref().is_some_and(str::is_empty));
    }

    #[test]
    fn rename_refuses_a_reserved_slug() {
        let slug_of = |slug: &str| {
            let body = RenameOrgBody {
                name: None,
                slug: Some(slug.to_string()),
            };
            rename_fields(&body).map(|(_, slug)| slug)
        };
        assert_eq!(slug_of("in"), Err(StatusCode::UNPROCESSABLE_ENTITY));
        assert_eq!(slug_of(" In "), Err(StatusCode::UNPROCESSABLE_ENTITY));
        assert_eq!(slug_of(" inn "), Ok(Some("inn".to_string())));
    }

    fn role_of(plan: &[(Uuid, OrgRole)], uid: Uuid) -> Option<OrgRole> {
        plan.iter().find(|(u, _)| *u == uid).map(|(_, r)| r.clone())
    }

    #[test]
    fn transfer_demotes_previous_owner_and_promotes_new_member() {
        let old_owner = Uuid::new_v4();
        let new_owner = Uuid::new_v4();
        let bystander = Uuid::new_v4();
        let before = vec![
            (old_owner, OrgRole::Owner),
            (new_owner, OrgRole::Admin),
            (bystander, OrgRole::Member),
        ];

        let after = plan_owner_transfer(&before, new_owner);

        assert_eq!(
            role_of(&after, old_owner),
            Some(OrgRole::Admin),
            "previous owner must be demoted to Admin"
        );
        assert_eq!(
            role_of(&after, new_owner),
            Some(OrgRole::Owner),
            "new owner must be promoted to Owner"
        );
        assert_eq!(
            role_of(&after, bystander),
            Some(OrgRole::Member),
            "bystander roles must be untouched"
        );
        let owner_count = after
            .iter()
            .filter(|(_, r)| matches!(r, OrgRole::Owner))
            .count();
        assert_eq!(
            owner_count, 1,
            "exactly one owner must remain after transfer"
        );
    }

    #[test]
    fn transfer_inserts_new_owner_when_not_already_member() {
        let old_owner = Uuid::new_v4();
        let new_owner = Uuid::new_v4();
        let before = vec![(old_owner, OrgRole::Owner)];

        let after = plan_owner_transfer(&before, new_owner);

        assert_eq!(role_of(&after, old_owner), Some(OrgRole::Admin));
        assert_eq!(role_of(&after, new_owner), Some(OrgRole::Owner));
        let owner_count = after
            .iter()
            .filter(|(_, r)| matches!(r, OrgRole::Owner))
            .count();
        assert_eq!(owner_count, 1);
    }

    #[test]
    fn transfer_demotes_multiple_legacy_owners() {
        let owner_a = Uuid::new_v4();
        let owner_b = Uuid::new_v4();
        let new_owner = Uuid::new_v4();
        let before = vec![
            (owner_a, OrgRole::Owner),
            (owner_b, OrgRole::Owner),
            (new_owner, OrgRole::Member),
        ];

        let after = plan_owner_transfer(&before, new_owner);

        assert_eq!(role_of(&after, owner_a), Some(OrgRole::Admin));
        assert_eq!(role_of(&after, owner_b), Some(OrgRole::Admin));
        assert_eq!(role_of(&after, new_owner), Some(OrgRole::Owner));
        let owner_count = after
            .iter()
            .filter(|(_, r)| matches!(r, OrgRole::Owner))
            .count();
        assert_eq!(owner_count, 1, "all legacy owners must be demoted");
    }

    #[test]
    fn transfer_idempotent_when_already_owner() {
        let owner = Uuid::new_v4();
        let before = vec![(owner, OrgRole::Owner)];

        let after = plan_owner_transfer(&before, owner);

        assert_eq!(role_of(&after, owner), Some(OrgRole::Owner));
        let owner_count = after
            .iter()
            .filter(|(_, r)| matches!(r, OrgRole::Owner))
            .count();
        assert_eq!(owner_count, 1);
    }
}
