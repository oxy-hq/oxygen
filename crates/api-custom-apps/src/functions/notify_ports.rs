//! The adapters for the ports `oxy_app_core::notifications` sends through,
//! for this crate's sends (`ctx.notify`, the console's test notification, the
//! production-check follow-up):
//!
//! - [`RuntimeQueue`] (`DeliveryQueue`): the delivery run and its task on
//!   `agentic_runtime`'s durable queue;
//! - [`HostDispatchHosts`] (`AppHosts`): where an app's environment and the
//!   admin console are reached, from `oxy_host_dispatch`;
//! - [`OperatingGraphRoles`] (`RoleAssignments`): who holds a role, from the
//!   operating graph's reads.
//!
//! The inbox store's adapter is `crate::oltp::notification_inbox`. A surface
//! never imports another (S3), so each surface that sends a notification holds
//! its own copies; they only translate, and what is sent is decided in
//! `oxy_app_core::notifications`.

use agentic_runtime::crud::{TaskScope, enqueue_task, insert_run};
use async_trait::async_trait;
use oxy_app_core::notifications::ports::{
    AppHosts, DeliveryQueue, RoleAssignments, RoleHolder, RootTask,
};
use oxy_app_core::operating_graph::dto::AssignmentsQuery;
use oxy_app_core::operating_graph::readers;
use oxy_host_dispatch::custom_apps_host_dispatch::{admin_base_url, environment_url_for};
use oxy_shared::custom_app_environment::AppEnvironment;
use sea_orm::{DatabaseConnection, DatabaseTransaction, DbErr};
use uuid::Uuid;

/// The run row and its root task, in the caller's transaction: the task id is
/// the run id and the scope global, as [`RootTask`] says.
pub struct RuntimeQueue;

#[async_trait]
impl DeliveryQueue for RuntimeQueue {
    async fn enqueue(&self, txn: &DatabaseTransaction, task: RootTask) -> Result<(), DbErr> {
        insert_run(
            txn,
            &task.run_id,
            task.name,
            None,
            task.source_type,
            Some(task.metadata),
            task.workspace_id,
        )
        .await?;
        enqueue_task(
            txn,
            &task.run_id,
            &task.run_id,
            None,
            &task.spec,
            Some(&task.policy),
            TaskScope::Global,
        )
        .await
    }
}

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
