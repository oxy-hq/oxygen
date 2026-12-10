//! The notifications domain's driver ports, over their one implementation
//! (`oxy_notifications::service::NotificationService`) and the driven-port
//! adapters it writes and reads through: the runtime's durable queue and
//! `oxy-api-notifications`' inbox store, host config and role reads. The
//! database is each caller's own, handed to every call. The one place they are put together; each caller
//! takes the port as a required value (notifications contracts PR3).

use std::sync::Arc;

use oxy_notifications::service::{NotificationService, ServicePorts};
use oxy_notifications_contracts::app::AppNotifications;
use oxy_notifications_contracts::platform::PlatformNotices;

/// The service over this binary's adapters. Cheap: every adapter holds
/// nothing of its own.
fn service() -> NotificationService {
    NotificationService::new(ServicePorts {
        inbox: Arc::new(oxy_api_notifications::inbox_store::OltpInbox),
        hosts: Arc::new(oxy_api_notifications::app_hosts::HostDispatchHosts),
        roles: Arc::new(oxy_api_notifications::role_assignments::OperatingGraphRoles),
        queue: crate::runtime_host::run_queue(),
    })
}

/// [`AppNotifications`]: what a custom app's function host sends `ctx.notify`
/// and reads an app's audience through.
pub fn app_notifications() -> Arc<dyn AppNotifications<sea_orm::DatabaseConnection>> {
    Arc::new(service())
}

/// [`PlatformNotices`]: what another context raises a platform notice through
/// (identity's CLI approval and tenancy's workspace-ready, through their router
/// states; insights delivery and a failed production check, through
/// `TaskDeps::platform_notices`). Notifications contracts PR2.
pub fn platform_notices() -> Arc<dyn PlatformNotices<sea_orm::DatabaseConnection>> {
    Arc::new(service())
}
