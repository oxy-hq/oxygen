//! The adapter for `oxy_notifications::ports::RoleAssignments`: who holds a
//! role, from the operating graph's reads, for a `ctx.notify` target that
//! names one (`oxy_notifications::recipients`).
//!
//! Here since the `AppNotifications` driver port (notifications contracts
//! PR3): the function host sends through `oxy_notifications`'
//! `NotificationService`, which `oxy-server` builds over this crate's
//! adapters, so the host holds none of its own. It only translates the
//! read; whose role counts is decided in `oxy_notifications::recipients`.

use async_trait::async_trait;
use oxy_notifications::ports::{RoleAssignments, RoleHolder};
use oxy_surface_core::operating_graph::dto::AssignmentsQuery;
use oxy_surface_core::operating_graph::readers;
use sea_orm::DatabaseConnection;
use uuid::Uuid;

/// The org's role assignments, from the operating graph's reads.
pub struct OperatingGraphRoles;

#[async_trait]
impl RoleAssignments for OperatingGraphRoles {
    async fn holders(
        &self,
        db: &DatabaseConnection,
        org_id: Uuid,
        location: Option<Uuid>,
    ) -> Result<Vec<RoleHolder>, String> {
        let query = AssignmentsQuery {
            user_id: None,
            location_id: location,
        };
        Ok(readers::rows(db, org_id, &query)
            .await
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|a| RoleHolder {
                user_id: a.user_id,
                role_id: a.role_id,
                role_name: a.role_name,
            })
            .collect())
    }
}
