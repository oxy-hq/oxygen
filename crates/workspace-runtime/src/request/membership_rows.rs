//! The two membership rows `workspace_context::resolve_effective_role` derives
//! a person's workspace role from, read in one round trip.

use entity::org_members::Column as OrgMemberCol;
use entity::prelude::{OrgMembers, WorkspaceMembers};
use entity::workspace_members::Column as WsMemberCol;
use sea_orm::{ColumnTrait, DatabaseConnection, DbErr, EntityTrait, QueryFilter};
use uuid::Uuid;

/// The person's `org_members` row in `org_id` and `workspace_members` row in
/// `workspace_id`, read concurrently: neither query reads the other's result.
///
/// Both results come back as they are, errors included. Which error counts,
/// and when, is `resolve_effective_role`'s to decide; it keeps the order the
/// two reads ran in when they ran one after the other.
pub(super) async fn read(
    db: &DatabaseConnection,
    workspace_id: Uuid,
    org_id: Uuid,
    user_id: Uuid,
) -> (
    Result<Option<entity::org_members::Model>, DbErr>,
    Result<Option<entity::workspace_members::Model>, DbErr>,
) {
    tokio::join!(
        OrgMembers::find()
            .filter(OrgMemberCol::OrgId.eq(org_id))
            .filter(OrgMemberCol::UserId.eq(user_id))
            .one(db),
        WorkspaceMembers::find()
            .filter(WsMemberCol::WorkspaceId.eq(workspace_id))
            .filter(WsMemberCol::UserId.eq(user_id))
            .one(db),
    )
}
