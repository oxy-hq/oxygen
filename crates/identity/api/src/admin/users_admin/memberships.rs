//! Org membership writes (`add_to_org`, `update_role`, `remove_from_org`) and invitation revoke.

use std::str::FromStr;

use axum::Json;
use axum::extract::Path;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use chrono::Utc;
use entity::org_members::OrgRole;
use entity::{org_invitations, org_members, organizations, users};
use oxy_authn::extractor::AuthenticatedUserExtractor;
use oxy_platform::db::establish_connection;
use sea_orm::{
    ActiveModelTrait, ActiveValue, ColumnTrait, EntityTrait, QueryFilter, Set, TransactionTrait,
};
use uuid::Uuid;

use super::dto::{AddToOrgBody, UpdateRoleBody};
use super::membership_ops::{MemberError, change_role, member_added_entry, remove_membership};
use super::page_lookups::service_accounts_in;
use super::support::{error_body, internal, internal_resp};
use crate::admin::user_scope;
use oxy_access::staff::admin_scope::AdminScope;
use oxy_surface_core::audit;

/// `POST /admin/users/{id}/org-memberships` — put someone in an org, at a role.
///
/// **Audited.** This grants a person standing inside a tenant they were not part of,
/// which is among the most consequential writes staff can make — and until now it wrote
/// nothing to `audit_events`, so there was no record of who was added where or by whom.
/// The partner tier has logged the equivalent action since it shipped; the staff path
/// simply never did, and a nicer UI on top would have made an unrecorded privileged
/// write easier to reach.
///
/// The audit row goes in the SAME transaction as the membership, so a change that
/// cannot be recorded does not happen. Best-effort logging would leave exactly the gap
/// this closes, just narrower.
pub async fn add_to_org(
    actor: oxy_surface_core::audit::RequestActor,
    scope: AdminScope,
    axum::Extension(caches): crate::Caches,
    Path(user_id): Path<Uuid>,
    Json(body): Json<AddToOrgBody>,
) -> Result<StatusCode, Response> {
    let role = OrgRole::from_str(body.role.as_str())
        .map_err(|_| StatusCode::BAD_REQUEST.into_response())?;
    let db = establish_connection().await.map_err(internal_resp)?;

    let target = users::Entity::find_by_id(user_id)
        .one(&db)
        .await
        .map_err(internal_resp)?
        .ok_or_else(|| StatusCode::NOT_FOUND.into_response())?;
    let org = organizations::Entity::find_by_id(body.org_id)
        .one(&db)
        .await
        .map_err(internal_resp)?
        .ok_or_else(|| StatusCode::NOT_FOUND.into_response())?;

    // **Scope, on both ends.** The org: without this a global_admin scoped to one tenant
    // could POST {org_id: <any>, role: "owner"} and hold permanent Owner in a tenant its
    // grant never covered. The person: without that, a grant could add a user in no org
    // to one of its own and so make them its to suspend.
    //
    // 404, matching every other out-of-scope answer in this change: an operator with no
    // reach into an org must not learn it exists by being told "forbidden".
    scope
        .require(body.org_id)
        .map_err(IntoResponse::into_response)?;
    user_scope::deny_addition_out_of_scope(&db, &actor, &target)
        .await
        .map_err(IntoResponse::into_response)?;
    refuse_service_account(&db, user_id).await?;

    let created = insert_membership(&db, &actor, &target, &org, role).await?;
    // A role that can make the caller an app admin changed: drop the no-role memo.
    caches.access_changed();
    Ok(created)
}

/// A service account's standing is its `service_accounts` row. It is never an org
/// member (`oxy_authn::token::service_account`): membership is what seats, member lists,
/// app audiences and teams count. So no caller may add one. A bounded grant never gets
/// this far, since such an account is in no org it reaches.
pub(super) async fn refuse_service_account(
    db: &sea_orm::DatabaseConnection,
    user_id: Uuid,
) -> Result<(), Response> {
    if service_accounts_in(db, &[user_id])
        .await
        .map_err(internal_resp)?
        .is_empty()
    {
        return Ok(());
    }
    Err(error_body(
        StatusCode::UNPROCESSABLE_ENTITY,
        "service_account",
        Some(
            "A service account is never an org member: its standing in its org is set \
             on the account itself."
                .to_string(),
        ),
    ))
}

/// The membership row and its `member.added` audit row, in one transaction.
/// The caller clears the custom-app access cache once it returns.
pub(super) async fn insert_membership(
    db: &sea_orm::DatabaseConnection,
    actor: &oxy_surface_core::audit::RequestActor,
    target: &users::Model,
    org: &organizations::Model,
    role: OrgRole,
) -> Result<StatusCode, Response> {
    let tx = db.begin().await.map_err(internal_resp)?;

    // Existence check inside the transaction: outside it, two concurrent adds both see
    // "absent" and the second dies on the unique index with a 500 instead of a 409.
    let existing = org_members::Entity::find()
        .filter(org_members::Column::OrgId.eq(org.id))
        .filter(org_members::Column::UserId.eq(target.id))
        .one(&tx)
        .await
        .map_err(internal_resp)?;
    if existing.is_some() {
        return Err(StatusCode::CONFLICT.into_response());
    }

    let entry = member_added_entry(actor, target, org, &role);
    let now = Utc::now().fixed_offset();
    let model = org_members::ActiveModel {
        id: ActiveValue::Set(Uuid::new_v4()),
        org_id: Set(org.id),
        user_id: Set(target.id),
        role: Set(role),
        created_at: Set(now),
        updated_at: Set(now),
    };
    model.insert(&tx).await.map_err(internal_resp)?;

    audit::record_in_txn(&tx, entry)
        .await
        .map_err(internal_resp)?;

    tx.commit().await.map_err(internal_resp)?;
    Ok(StatusCode::CREATED)
}

pub async fn update_role(
    actor: oxy_surface_core::audit::RequestActor,
    scope: AdminScope,
    axum::Extension(caches): crate::Caches,
    Path((user_id, org_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<UpdateRoleBody>,
) -> Result<StatusCode, Response> {
    let role = OrgRole::from_str(body.role.as_str())
        .map_err(|_| StatusCode::BAD_REQUEST.into_response())?;
    let db = establish_connection().await.map_err(internal_resp)?;
    // Same fence as `add_to_org` — changing or revoking standing inside a tenant is as
    // scoped an act as granting it.
    scope.require(org_id).map_err(IntoResponse::into_response)?;
    let new_role = role.as_str().to_string();
    change_role(&db, &actor, (user_id, org_id), role)
        .await
        .map_err(Response::from)?;
    // A role that can make the caller an app admin changed: drop the no-role memo.
    caches.access_changed();
    tracing::info!(
        admin_email = %actor.label(),
        target_id = %user_id,
        org_id = %org_id,
        new_role = %new_role,
        action = "update_role",
        "admin tenant action"
    );
    Ok(StatusCode::NO_CONTENT)
}

pub async fn remove_from_org(
    actor: oxy_surface_core::audit::RequestActor,
    scope: AdminScope,
    Path((user_id, org_id)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode, Response> {
    let db = establish_connection().await.map_err(internal_resp)?;
    // Same fence as `add_to_org` — revoking standing inside a tenant is as scoped an act
    // as granting it.
    scope.require(org_id).map_err(IntoResponse::into_response)?;
    remove_membership(&db, &actor, (user_id, org_id))
        .await
        .map_err(Response::from)?;
    tracing::info!(
        admin_email = %actor.label(),
        target_id = %user_id,
        org_id = %org_id,
        action = "remove_from_org",
        "admin tenant action"
    );
    Ok(StatusCode::NO_CONTENT)
}

impl From<MemberError> for Response {
    fn from(e: MemberError) -> Self {
        match e {
            MemberError::Internal => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
            MemberError::NotFound => StatusCode::NOT_FOUND.into_response(),
            MemberError::LastOwner(message) => {
                error_body(StatusCode::CONFLICT, "last_owner", Some(message))
            }
        }
    }
}

/// DELETE /admin/users/{user_id}/invitations/{invitation_id}
///
/// Admin-scoped on purpose. Staff do not pass `OrgAdmin` on the tenant's own
/// `/orgs/{id}/invitations/{id}` route without a live assume session, so the
/// operator console needs its own door — the same reason `add_to_org` and
/// `remove_from_org` exist here rather than reusing the org routes.
pub async fn revoke_user_invitation(
    AuthenticatedUserExtractor(actor): AuthenticatedUserExtractor,
    scope: AdminScope,
    Path((user_id, invitation_id)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode, StatusCode> {
    let db = establish_connection().await.map_err(internal)?;

    let user = users::Entity::find_by_id(user_id)
        .one(&db)
        .await
        .map_err(internal)?
        .ok_or(StatusCode::NOT_FOUND)?;

    let invitation = org_invitations::Entity::find_by_id(invitation_id)
        .one(&db)
        .await
        .map_err(internal)?
        .ok_or(StatusCode::NOT_FOUND)?;

    // **Scope.** An invitation belongs to the org that issued it, and the path names
    // only the invitee — so without this a grant bounded to one tenant could revoke
    // another tenant's pending invitation by id. 404, like a missing one.
    scope.require(invitation.org_id)?;

    // The path names a user, so refuse to act on an invitation belonging to a
    // different address — a mistyped id must 404, not revoke someone else's.
    // `user.email`, never a label: this is an ownership check, and a label
    // falls back to the non-unique `name`. A user with no address owns no
    // invitations, so they cannot revoke one.
    let Some(user_email) = user.email.as_deref() else {
        return Err(StatusCode::NOT_FOUND);
    };
    if !invitation.email.eq_ignore_ascii_case(user_email.trim()) {
        return Err(StatusCode::NOT_FOUND);
    }

    let org_id = invitation.org_id;
    let target_email = invitation.email.clone();
    let active: org_invitations::ActiveModel = invitation.into();
    active.delete(&db).await.map_err(internal)?;

    tracing::info!(
        admin_email = %actor.label(),
        target_id = %user_id,
        target_email = %target_email,
        org_id = %org_id,
        action = "revoke_invitation",
        "admin tenant action"
    );
    Ok(StatusCode::NO_CONTENT)
}
