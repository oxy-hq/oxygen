//! [`HostPorts`]: the ports every function host carries.

use std::sync::Arc;

use sea_orm::DatabaseConnection;
use uuid::Uuid;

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
    /// The workspace's registered QuickBooks sandbox companies, which a
    /// provider-sandbox `ctx.fetch` may reach ([`SandboxCompanies`]).
    pub sandbox_companies: Arc<dyn SandboxCompanies>,
}

/// The QuickBooks sandbox companies a workspace has registered, by realm id:
/// the only companies a provider-sandbox `ctx.fetch` outside production may
/// reach. The registry is the previews domain's, so `oxy-server` implements
/// this over it and the functions surface names no previews code.
#[async_trait::async_trait]
pub trait SandboxCompanies: Send + Sync {
    /// The realm ids `workspace_id` has registered a sandbox for, read from
    /// `db`. `Err` is the read that failed, as text: the caller logs it and
    /// holds the call, so it is never a credential.
    async fn registered(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
    ) -> Result<Vec<String>, String>;
}
