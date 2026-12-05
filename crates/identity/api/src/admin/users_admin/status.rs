//! `PATCH /admin/users/{id}/status`: platform-wide status, audited in the same transaction.

use axum::Json;
use axum::extract::Path;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use entity::users;
use entity::users::UserStatus;
use oxy_platform::db::establish_connection;
use sea_orm::{ActiveModelTrait, EntityTrait, QuerySelect, Set, TransactionTrait};
use uuid::Uuid;

use serde_json::json;

use super::dto::SetStatusBody;
use super::support::internal_resp;
use crate::admin::user_scope;
use oxy_surface_core::audit;

/// `PATCH /admin/users/{id}/status` — suspend (`deleted`) or reactivate a person.
///
/// Status is platform-wide: `deleted` refuses them on every protected route and at every
/// login, in every org they belong to. So a bounded grant needs **every** one of those
/// orgs in reach (404 otherwise, as for a missing user), root is never locked out, and a
/// staff target is behind their grant's delegation bound — the fence that stops a Global
/// Admin demoting a peer, which this route used to walk around (`user_scope`).
///
/// **Audited** in the same transaction as the change, like the membership writes below.
pub async fn set_user_status(
    actor: oxy_surface_core::audit::RequestActor,
    Path(user_id): Path<Uuid>,
    Json(body): Json<SetStatusBody>,
) -> Result<StatusCode, Response> {
    let new_status = UserStatus::from_str(body.status.as_str())
        .map_err(|_| StatusCode::BAD_REQUEST.into_response())?;
    let db = establish_connection().await.map_err(internal_resp)?;
    let user = users::Entity::find_by_id(user_id)
        .one(&db)
        .await
        .map_err(internal_resp)?
        .ok_or_else(|| StatusCode::NOT_FOUND.into_response())?;
    let decision = user_scope::StatusDecision::load(&db, &actor).await?;
    decision.decide(&db, &user, &new_status).await?;
    write_user_status(&db, &actor, &decision, user_id, new_status).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The status write and its audit rows, in one transaction. The row is re-read under
/// `FOR UPDATE`, and the change decided again on that transaction: the first decision
/// read memberships and the target's grant before the lock, and either may have changed
/// since. `before` describes the row this write replaced.
pub(super) async fn write_user_status(
    db: &sea_orm::DatabaseConnection,
    actor: &oxy_surface_core::audit::RequestActor,
    decision: &user_scope::StatusDecision,
    user_id: Uuid,
    new_status: UserStatus,
) -> Result<(), Response> {
    let tx = db.begin().await.map_err(internal_resp)?;
    let user = users::Entity::find_by_id(user_id)
        .lock_exclusive()
        .one(&tx)
        .await
        .map_err(internal_resp)?
        .ok_or_else(|| StatusCode::NOT_FOUND.into_response())?;
    let orgs = decision.decide(&tx, &user, &new_status).await?;
    audit_status_change(&tx, actor, &user, &new_status, &orgs)
        .await
        .map_err(internal_resp)?;
    let mut active: users::ActiveModel = user.into();
    active.status = Set(new_status);
    active.update(&tx).await.map_err(internal_resp)?;
    tx.commit().await.map_err(internal_resp)
}

/// The `user.status.updated` rows for `user` going to `to`: one per org they are in
/// (`orgs`), since the change takes effect in each. So each org's trail records it, and
/// a bounded grant finds its own action in its org-scoped audit view. The rows share a
/// `metadata.event_id`, as a token's lifecycle rows do, and none names another org. A
/// person in no org gets one row with no org.
pub(super) async fn audit_status_change(
    tx: &sea_orm::DatabaseTransaction,
    actor: &oxy_surface_core::audit::RequestActor,
    user: &users::Model,
    to: &UserStatus,
    orgs: &[Uuid],
) -> Result<(), sea_orm::DbErr> {
    let event_id = Uuid::new_v4();
    let row_orgs: Vec<Option<Uuid>> = match orgs {
        [] => vec![None],
        orgs => orgs.iter().copied().map(Some).collect(),
    };
    for org in row_orgs {
        let mut entry = audit::AuditEntry::for_request(actor, "user.status.updated")
            .target("user", user.id.to_string(), user.label().to_string())
            .change(
                json!({ "status": user.status.as_str() }),
                json!({ "status": to.as_str() }),
            )
            .metadata(json!({ "surface": "admin", "event_id": event_id }));
        if let Some(org) = org {
            entry = entry.org(org);
        }
        audit::record_in_txn(tx, entry).await?;
    }
    Ok(())
}
