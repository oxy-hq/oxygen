//! The workspace role override writes, each in one transaction with its audit
//! row: an override that cannot be recorded must not commit. The handlers in
//! `workspace_members` keep the authorization; this holds the write.

use axum::http::StatusCode;
use chrono::Utc;
use entity::prelude::WorkspaceMembers;
use entity::workspace_members::{self, WorkspaceRole};
use oxy_surface_core::audit::{self, AuditEntry, RequestActor};
use sea_orm::{
    ActiveModelTrait, ActiveValue, ColumnTrait, ConnectionTrait, DatabaseConnection, DbErr,
    EntityTrait, QueryFilter, TransactionTrait,
};
use serde_json::{Value, json};
use uuid::Uuid;

/// The override a write targets: whose role, in which workspace, of which org.
#[derive(Clone, Copy)]
pub struct RoleTarget {
    pub workspace_id: Uuid,
    pub org_id: Uuid,
    pub user_id: Uuid,
}

fn internal(e: DbErr) -> StatusCode {
    tracing::error!("workspace role override write failed: {e}");
    StatusCode::INTERNAL_SERVER_ERROR
}

/// `{ "role": .. }` for an override, `null` for none: `before: null` reads as
/// "no override, the org-derived role applied".
fn role_json(role: Option<&WorkspaceRole>) -> Value {
    role.map_or(Value::Null, |r| json!({ "role": r.as_str() }))
}

async fn find_override<C: ConnectionTrait>(
    db: &C,
    target: RoleTarget,
) -> Result<Option<workspace_members::Model>, DbErr> {
    WorkspaceMembers::find()
        .filter(workspace_members::Column::WorkspaceId.eq(target.workspace_id))
        .filter(workspace_members::Column::UserId.eq(target.user_id))
        .one(db)
        .await
}

fn entry(
    actor: &RequestActor,
    action: &'static str,
    target: RoleTarget,
    (before, after): (Option<&WorkspaceRole>, Option<&WorkspaceRole>),
) -> AuditEntry {
    AuditEntry::for_request(actor, action)
        .org(target.org_id)
        .workspace(target.workspace_id)
        .target("user", target.user_id.to_string(), "")
        .change(role_json(before), role_json(after))
        .metadata(json!({ "surface": "workspace" }))
}

/// Set the override (insert or update) and record `workspace.member.role_updated`.
pub async fn set_override(
    db: &DatabaseConnection,
    actor: &RequestActor,
    target: RoleTarget,
    role: WorkspaceRole,
) -> Result<(), StatusCode> {
    let tx = db.begin().await.map_err(internal)?;
    let existing = find_override(&tx, target).await.map_err(internal)?;
    let before = existing.as_ref().map(|m| m.role.clone());
    let now = Utc::now().fixed_offset();
    match existing {
        Some(member) => {
            let mut active: workspace_members::ActiveModel = member.into();
            active.role = ActiveValue::Set(role.clone());
            active.updated_at = ActiveValue::Set(now);
            active.update(&tx).await.map_err(internal)?;
        }
        None => {
            workspace_members::ActiveModel {
                id: ActiveValue::Set(Uuid::new_v4()),
                workspace_id: ActiveValue::Set(target.workspace_id),
                user_id: ActiveValue::Set(target.user_id),
                role: ActiveValue::Set(role.clone()),
                created_at: ActiveValue::Set(now),
                updated_at: ActiveValue::Set(now),
            }
            .insert(&tx)
            .await
            .map_err(internal)?;
        }
    }
    let row = entry(
        actor,
        "workspace.member.role_updated",
        target,
        (before.as_ref(), Some(&role)),
    );
    audit::record_in_txn(&tx, row).await.map_err(internal)?;
    tx.commit().await.map_err(internal)
}

/// Delete the override and record `workspace.member.role_reset`. Returns whether
/// there was one; removing nothing writes nothing.
pub async fn remove_override(
    db: &DatabaseConnection,
    actor: &RequestActor,
    target: RoleTarget,
) -> Result<bool, StatusCode> {
    let tx = db.begin().await.map_err(internal)?;
    let Some(member) = find_override(&tx, target).await.map_err(internal)? else {
        return Ok(false);
    };
    let before = member.role.clone();
    let active: workspace_members::ActiveModel = member.into();
    active.delete(&tx).await.map_err(internal)?;
    let row = entry(
        actor,
        "workspace.member.role_reset",
        target,
        (Some(&before), None),
    );
    audit::record_in_txn(&tx, row).await.map_err(internal)?;
    tx.commit().await.map_err(internal)?;
    Ok(true)
}
