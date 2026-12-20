//! The role-changing writes that used to leave no audit row, and the
//! app-access write that recorded only the app's name.
//!
//! Each case drives the real handler against a per-test database and reads
//! `audit_events`, because what matters is that the row commits with the
//! change, which a read of the source cannot show.
//!
//! Run with:
//! `cargo nextest run -p oxy-api-tenancy --test integration -E 'test(access_audit)'`

use std::sync::Arc;

use axum::Json;
use axum::extract::Path;
use axum::http::StatusCode;
use entity::org_invitations::{self, InviteStatus};
use entity::org_members::OrgRole;
use entity::{audit_events, org_members};
use oxy_access::org_rows;
use oxy_access::role_guards::OrgAdmin;
use oxy_access::staff::admin_scope::AdminScope;
use oxy_api_tenancy::admin::orgs::transfer_ownership;
use oxy_api_tenancy::org_teams::app_access::set_app_access;
use oxy_api_tenancy::organizations::accept_invitation;
use oxy_authz::org_context::OrgContext;
use oxy_custom_apps_contracts::caches::AppCacheInvalidation;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder, Set,
};
use serde_json::json;
use uuid::Uuid;

use crate::access_fixture::{
    actor_of, grant_user, join, seed_app, seed_org, seed_team, seed_user, seed_workspace,
};
use crate::common::test_db;

struct NoCaches;

impl AppCacheInvalidation for NoCaches {
    fn access_changed(&self) {}
    fn app_changed(&self, _app_id: Uuid) {}
    fn org_changed(&self, _org_slug: &str) {}
    fn all_apps_changed(&self) {}
}

fn caches() -> axum::Extension<Arc<dyn AppCacheInvalidation>> {
    axum::Extension(Arc::new(NoCaches))
}

async fn events(db: &DatabaseConnection, org_id: Uuid, action: &str) -> Vec<audit_events::Model> {
    audit_events::Entity::find()
        .filter(audit_events::Column::OrgId.eq(org_id))
        .filter(audit_events::Column::Action.eq(action))
        .order_by_asc(audit_events::Column::CreatedAt)
        .all(db)
        .await
        .expect("load audit events")
}

#[tokio::test]
async fn an_ownership_transfer_records_who_held_it_and_who_holds_it() {
    let db = test_db().await;
    let org = seed_org(&db).await;
    let old_owner = seed_user(&db, "old-owner").await;
    let heir = seed_user(&db, "heir").await;
    join(&db, org.id, old_owner.id, OrgRole::Owner).await;
    join(&db, org.id, heir.id, OrgRole::Member).await;
    let staff = seed_user(&db, "staff").await;

    let status = transfer_ownership(
        actor_of(&staff),
        AdminScope::unbounded(),
        caches(),
        Path(org.id),
        Json(oxy_api_tenancy::admin::orgs::TransferOwnershipBody {
            new_owner_user_id: heir.id,
        }),
    )
    .await
    .expect("transfer");
    assert_eq!(status, StatusCode::NO_CONTENT);

    let rows = events(&db, org.id, "org.ownership.transferred").await;
    assert_eq!(rows.len(), 1, "exactly one row: {rows:?}");
    let row = &rows[0];
    assert_eq!(row.actor_email, staff.email.clone().unwrap());
    assert_eq!(
        row.metadata["previous_owner_user_ids"],
        json!([old_owner.id])
    );
    assert_eq!(row.metadata["new_owner_user_id"], json!(heir.id));
}

#[tokio::test]
async fn accepting_an_invitation_records_the_join_with_its_inviter() {
    let db = test_db().await;
    let org = seed_org(&db).await;
    let inviter = seed_user(&db, "inviter").await;
    join(&db, org.id, inviter.id, OrgRole::Admin).await;
    let joiner = seed_user(&db, "joiner").await;
    let now = chrono::Utc::now().fixed_offset();
    let invitation = org_invitations::ActiveModel {
        id: Set(Uuid::new_v4()),
        org_id: Set(org.id),
        email: Set(joiner.email.clone().unwrap()),
        role: Set(OrgRole::Member),
        invited_by: Set(inviter.id),
        token: Set(Uuid::new_v4().to_string()),
        status: Set(InviteStatus::Pending),
        expires_at: Set(now + chrono::Duration::days(1)),
        created_at: Set(now),
    }
    .insert(&db)
    .await
    .expect("seed invitation");

    let _ = accept_invitation(actor_of(&joiner), caches(), Path(invitation.token.clone()))
        .await
        .expect("accept");

    let rows = events(&db, org.id, "org.member.added").await;
    assert_eq!(rows.len(), 1, "exactly one row: {rows:?}");
    let row = &rows[0];
    assert_eq!(row.actor_email, joiner.email.clone().unwrap());
    assert_eq!(
        row.target_id.as_deref(),
        Some(joiner.id.to_string().as_str())
    );
    assert_eq!(row.after, Some(json!({ "role": "member" })));
    assert_eq!(row.metadata["invitation_id"], json!(invitation.id));
    assert_eq!(row.metadata["invited_by"], json!(inviter.id));
    let member = org_members::Entity::find()
        .filter(org_members::Column::OrgId.eq(org.id))
        .filter(org_members::Column::UserId.eq(joiner.id))
        .one(&db)
        .await
        .expect("read member");
    assert!(
        member.is_some(),
        "the row and the membership commit together"
    );
}

/// Org-wide to restricted with one team grant: both sides are on the one row,
/// as ids and roles.
#[tokio::test]
async fn an_access_change_records_visibility_and_grants_before_and_after() {
    let db = test_db().await;
    let org = seed_org(&db).await;
    let ws = seed_workspace(&db, org.id).await;
    let owner = seed_user(&db, "owner").await;
    let owner_membership = join(&db, org.id, owner.id, OrgRole::Owner).await;
    let teammate = seed_user(&db, "teammate").await;
    join(&db, org.id, teammate.id, OrgRole::Member).await;
    let team = seed_team(&db, org.id, "Finance").await;
    let app = seed_app(&db, org.id, ws, "org").await;
    grant_user(&db, app.id, teammate.id, "member").await;

    let ctx = OrgContext {
        org: org_rows::org_row(org.clone()),
        membership: org_rows::membership(owner_membership),
        is_global_override: false,
    };
    let req = oxy_tenancy::org_teams::dto::SetAppAccessRequest {
        visibility: "members".into(),
        grants: vec![oxy_tenancy::org_teams::dto::GranteeRef::Team {
            id: team,
            role: "member".into(),
        }],
    };
    let _ = set_app_access(
        OrgAdmin(ctx),
        caches(),
        actor_of(&owner),
        Path((org.id, app.id)),
        Json(req),
    )
    .await
    .expect("set access");

    let rows = events(&db, org.id, "app.access_changed").await;
    assert_eq!(rows.len(), 1, "exactly one row: {rows:?}");
    assert_eq!(
        rows[0].before,
        Some(json!({
            "visibility": "org",
            "grants": [{ "kind": "user", "id": teammate.id, "role": "member" }],
        }))
    );
    assert_eq!(
        rows[0].after,
        Some(json!({
            "visibility": "members",
            "grants": [{ "kind": "team", "id": team, "role": "member" }],
        }))
    );
}
