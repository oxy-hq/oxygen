//! [`HostPorts`]: the ports every function host carries.

use std::sync::Arc;

use sea_orm::DatabaseConnection;

/// The ports a function host reaches beyond its invocation, each the one
/// adapter `oxy-server` wires. They travel together from the composition
/// root to every host: a route call's, a queued run's, a callee's and a
/// decision module's.
#[derive(Clone)]
pub struct HostPorts {
    /// Where the custom-app usage facts are read back from
    /// (`ctx.platform.facts`' page views, domain CA8).
    pub usage_sink: Arc<dyn oxy_custom_apps::usage_airhouse::UsageSink>,
    /// App events: a publish's relay, a table write's nudge and
    /// `ctx.tables.changes` (custom-apps split C5-prep).
    pub app_events: Arc<dyn oxy_custom_apps_data::ports::AppEventsHost>,
    /// Where a sandbox's own OLTP branch is read from (C6-prep).
    pub env_homes: Arc<dyn oxy_custom_apps_runtime::env_policy::EnvBranchHomes>,
    /// Notifications: `ctx.notify`'s send and an app's audience
    /// (`oxy_notifications_contracts::app::AppNotifications`).
    pub notifications:
        Arc<dyn oxy_notifications_contracts::app::AppNotifications<DatabaseConnection>>,
}
