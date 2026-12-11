//! The custom-apps domain's driver ports (`oxy-custom-apps-contracts`), each
//! over its one implementation in `oxy-custom-apps`. The one place they are put
//! together; each caller takes its port as a required value, never through
//! `AppState`, as `notifications_ports` does for notifications.
//!
//! Custom-apps contracts PRs 2-5 each append their port's constructor here.

/// [`AppUsageReports`](oxy_custom_apps_contracts::usage_report::AppUsageReports):
/// what the weekly usage report (`oxy-api-billing`) reads custom-app usage
/// through, over the workspaces' Airhouse behind the one usage sink
/// ([`custom_apps_usage_sink`](crate::custom_apps_seams::custom_apps_usage_sink))
/// and Oxy's Postgres. Custom-apps contracts PR 4.
pub fn app_usage_reports() -> std::sync::Arc<
    dyn oxy_custom_apps_contracts::usage_report::AppUsageReports<sea_orm::DatabaseConnection>,
> {
    std::sync::Arc::new(oxy_custom_apps::usage_reads::SinkAppUsageReports::new(
        crate::custom_apps_seams::custom_apps_usage_sink(),
    ))
}

/// [`AppCacheInvalidation`](oxy_custom_apps_contracts::caches::AppCacheInvalidation):
/// the custom-app serve caches on this replica, which tenancy (its org,
/// partner-console and staff routes), frontline, the workspaces lockdown and
/// identity's user directory clear once a write commits. Custom-apps contracts
/// PR 2.
pub(crate) fn app_cache_invalidation()
-> std::sync::Arc<dyn oxy_custom_apps_contracts::caches::AppCacheInvalidation> {
    std::sync::Arc::new(oxy_custom_apps::cache::ReplicaAppCacheInvalidation)
}

/// [`ProjectSecretHooks`](oxy_custom_apps_contracts::project_secrets::ProjectSecretHooks):
/// what the workspace's project-secrets routes (`oxy-api-workspace-config`)
/// owe custom apps on a write, an app secret's audit and its grants.
/// Custom-apps contracts PR 5.
pub fn project_secret_hooks() -> oxy_api_workspace_config::SecretHooks {
    std::sync::Arc::new(oxy_custom_apps::secret_audit::CustomAppProjectSecretHooks)
}

/// [`LiveBuilds`](oxy_custom_apps_contracts::live_builds::LiveBuilds): which
/// build production runs, per app, over the pointer rows, for notifications
/// (an app's live catalogue: its routes, the staff console's "Test
/// notifications", the delivery task and the inline transport) and identity's
/// platform-access approvals. Custom-apps contracts PR 3.
pub fn live_builds() -> std::sync::Arc<
    dyn oxy_custom_apps_contracts::live_builds::LiveBuilds<
            sea_orm::DatabaseConnection,
            Error = sea_orm::DbErr,
        >,
> {
    std::sync::Arc::new(oxy_custom_apps::env_resolve::PointerLiveBuilds)
}
