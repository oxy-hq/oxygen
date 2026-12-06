//! The adapters for the ports `oxy_notifications` sends through,
//! for this crate's sends (`ctx.notify`, the console's test notification, the
//! production-check follow-up):
//!
//! - [`HostDispatchHosts`] (`AppHosts`): where an app's environment and the
//!   admin console are reached, from `oxy_host_dispatch`;
//! - [`OperatingGraphRoles`] (`RoleAssignments`): who holds a role, from the
//!   operating graph's reads.
//!
//! The inbox store's adapter is `crate::functions::notification_inbox`. The queue
//! (`DeliveryQueue`) is the kernel `RunQueue`, whose one adapter is
//! `agentic_runtime::run_queue::DurableRunQueue`. A surface
//! never imports another (S3), so each surface that sends a notification holds
//! its own copies; they only translate, and what is sent is decided in
//! `oxy_notifications`.

use async_trait::async_trait;
use oxy_host_dispatch::custom_apps_host_dispatch::{admin_base_url, environment_url_for};
use oxy_notifications::ports::{AppHosts, RoleAssignments, RoleHolder};
use oxy_shared::custom_app_environment::AppEnvironment;
use oxy_surface_core::operating_graph::dto::AssignmentsQuery;
use oxy_surface_core::operating_graph::readers;
use sea_orm::DatabaseConnection;
use uuid::Uuid;

/// The deployment's host config, as `oxy_host_dispatch` reads it.
pub struct HostDispatchHosts;

impl AppHosts for HostDispatchHosts {
    fn admin_base_url(&self) -> Option<String> {
        admin_base_url()
    }

    fn environment_url(
        &self,
        environment: &AppEnvironment,
        org_slug: &str,
        app_slug: &str,
    ) -> Option<String> {
        environment_url_for(environment, org_slug, app_slug)
    }
}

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
