//! The driven adapter behind the kernel's tenancy membership port
//! (`oxy_shared::domain::tenancy::TenancyMembership`): the `org_members` read a
//! domain used to make itself.
//!
//! Two shapes over one query. [`OrgMembership`] reads through the connection it
//! was handed, for a caller holding one (a test on a fresh database).
//! [`ConnectingOrgMembership`] asks the connector it was handed for a
//! connection on each call: `oxy-server` hands it the process pool, which is
//! what `AppState` carries. This crate names no pool, so it stays off the
//! infrastructure tier (domain edges, H0b).

use std::future::Future;
use std::pin::Pin;

use entity::org_members;
use oxy_shared::domain::tenancy::{OrgRole, TenancyMembership};
use oxy_shared::errors::OxyError;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};
use uuid::Uuid;

/// What [`ConnectingOrgMembership`] gets a connection from.
pub type Connect =
    fn() -> Pin<Box<dyn Future<Output = Result<DatabaseConnection, OxyError>> + Send>>;

/// The membership port over a connection asked for per call.
#[derive(Clone, Copy)]
pub struct ConnectingOrgMembership {
    connect: Connect,
}

impl ConnectingOrgMembership {
    pub fn new(connect: Connect) -> Self {
        Self { connect }
    }
}

#[async_trait::async_trait]
impl TenancyMembership for ConnectingOrgMembership {
    async fn member_role(&self, org_id: Uuid, user_id: Uuid) -> Result<Option<OrgRole>, OxyError> {
        let db = (self.connect)().await?;
        member_role_in(&db, org_id, user_id).await
    }
}

/// The membership port over a connection the caller holds.
#[derive(Clone, Debug)]
pub struct OrgMembership {
    db: DatabaseConnection,
}

impl OrgMembership {
    pub fn new(db: DatabaseConnection) -> Self {
        Self { db }
    }
}

#[async_trait::async_trait]
impl TenancyMembership for OrgMembership {
    async fn member_role(&self, org_id: Uuid, user_id: Uuid) -> Result<Option<OrgRole>, OxyError> {
        member_role_in(&self.db, org_id, user_id).await
    }
}

/// The one query: the membership row of `user_id` in `org_id`, as its role.
async fn member_role_in(
    db: &DatabaseConnection,
    org_id: Uuid,
    user_id: Uuid,
) -> Result<Option<OrgRole>, OxyError> {
    let row = org_members::Entity::find()
        .filter(org_members::Column::OrgId.eq(org_id))
        .filter(org_members::Column::UserId.eq(user_id))
        .one(db)
        .await
        .map_err(|e| OxyError::DBError(format!("org membership lookup: {e}")))?;
    Ok(row.map(|m| kernel_role(&m.role)))
}

/// The column's role as the kernel's. Exhaustive, no wildcard: a role added to
/// the column fails to compile here rather than reading as some other role.
pub fn kernel_role(role: &org_members::OrgRole) -> OrgRole {
    match role {
        org_members::OrgRole::Owner => OrgRole::Owner,
        org_members::OrgRole::Admin => OrgRole::Admin,
        org_members::OrgRole::Member => OrgRole::Member,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [org_members::OrgRole; 3] = [
        org_members::OrgRole::Owner,
        org_members::OrgRole::Admin,
        org_members::OrgRole::Member,
    ];

    #[test]
    fn each_column_role_maps_to_the_kernel_role_of_the_same_name() {
        assert_eq!(kernel_role(&org_members::OrgRole::Owner), OrgRole::Owner);
        assert_eq!(kernel_role(&org_members::OrgRole::Admin), OrgRole::Admin);
        assert_eq!(kernel_role(&org_members::OrgRole::Member), OrgRole::Member);
    }

    /// The kernel's derived order is the rank the column's `level()` states, so
    /// a domain comparing kernel roles decides what it decided on the column.
    #[test]
    fn the_mapping_keeps_the_rank() {
        for a in &ALL {
            for b in &ALL {
                assert_eq!(
                    a.level().cmp(&b.level()),
                    kernel_role(a).cmp(&kernel_role(b)),
                    "{a:?} vs {b:?}"
                );
            }
        }
    }
}
