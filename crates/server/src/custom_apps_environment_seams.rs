//! The custom-app environments' seams (custom-apps split C6): the
//! environments piece's routes and state (`oxy-api-custom-apps-environments`),
//! and the adapters of the two ports the C6 prep added around it, the
//! function gate's `EnvBranchHomes` and the sandbox sweep's
//! `SandboxTokenAudit`. Out of `custom_apps_seams` so that file stays under
//! the size limit; it imports these from here.

use std::sync::Arc;

use crate::custom_apps_seams::custom_apps_publisher;
use crate::router::AppState;

/// The environments piece's console routes (`oxy-api-custom-apps-environments`,
/// custom-apps split C6), for `oxy_api_custom_apps::routes` to merge inside
/// its `/customer-apps` nest's guard stack, lifted into the tree's state.
pub fn custom_apps_environment_routes(state: &AppState) -> oxy_api_custom_apps::EnvironmentRoutes {
    oxy_api_custom_apps::EnvironmentRoutes {
        console: oxy_api_custom_apps_environments::console_routes(custom_apps_environments_state(
            state,
        ))
        .with_state(()),
    }
}

/// The environments piece's state: the platform database its `WorkspaceAdmin`
/// guard reads, the publish saga's carrier and the task queue its sandbox
/// routes enqueue on. Public so a sibling surface's
/// tests build it as served.
pub fn custom_apps_environments_state(
    state: &AppState,
) -> oxy_api_custom_apps_environments::EnvironmentsState {
    oxy_api_custom_apps_environments::EnvironmentsState {
        platform: state.platform_db.clone(),
        publisher: custom_apps_publisher(),
        task_queue: crate::runtime_host::task_queue(),
    }
}

/// Where the function gate reads a sandbox's own OLTP branch from
/// (`oxy_custom_apps_runtime::env_policy::EnvBranchHomes`, custom-apps split
/// C6-prep): the environment branches' own reading.
pub fn custom_apps_env_branch_homes() -> Arc<dyn oxy_custom_apps_runtime::env_policy::EnvBranchHomes>
{
    Arc::new(OltpEnvBranchHomes)
}

/// What the sandboxes' maintenance sweep records an ended token's event
/// through (`oxy_custom_apps::sandbox_token_audit::SandboxTokenAudit`,
/// custom-apps split C6-prep): the identity domain's token lifecycle.
pub fn custom_apps_sandbox_token_audit()
-> Arc<dyn oxy_custom_apps::sandbox_token_audit::SandboxTokenAudit> {
    Arc::new(LifecycleSandboxTokenAudit)
}

/// [`custom_apps_sandbox_token_audit`]' one implementation: forwards to
/// `oxy_identity::token_lifecycle::sandboxes_queued::record`, the one writer of
/// `token.expired_sandboxes_queued`.
struct LifecycleSandboxTokenAudit;

#[async_trait::async_trait]
impl oxy_custom_apps::sandbox_token_audit::SandboxTokenAudit for LifecycleSandboxTokenAudit {
    async fn record_queued(
        &self,
        txn: &sea_orm::DatabaseTransaction,
        sink: &dyn entity::audit_sink::AuditSink,
        token: &entity::api_tokens::Model,
        ended_at: chrono::DateTime<chrono::Utc>,
        queued: &[oxy_custom_apps::sandbox_token_audit::QueuedTeardown],
    ) -> Result<(), oxy_shared::errors::OxyError> {
        use oxy_identity::token_lifecycle::sandboxes_queued::{self, QueuedSandbox};
        let named: Vec<QueuedSandbox> = queued
            .iter()
            .map(|sandbox| QueuedSandbox {
                org_id: sandbox.org_id,
                app_id: sandbox.app_id,
                environment: sandbox.environment.clone(),
                run_id: sandbox.run_id.clone(),
            })
            .collect();
        sandboxes_queued::record(txn, sink, token, ended_at, &named).await
    }
}

/// [`custom_apps_env_branch_homes`]' one implementation: forwards to
/// `custom_apps_env_branch::home::home_for`, so the gate admits a run to the
/// same home it always did.
struct OltpEnvBranchHomes;

#[async_trait::async_trait]
impl oxy_custom_apps_runtime::env_policy::EnvBranchHomes for OltpEnvBranchHomes {
    async fn home_for(
        &self,
        db: &sea_orm::DatabaseConnection,
        app: &entity::apps::Model,
        environment: &oxy_shared::custom_app_environment::AppEnvironment,
        mode: oxy_shared::custom_apps_planes::OltpMode,
    ) -> Result<oxy_custom_apps_runtime::env_policy::OltpHome, sea_orm::DbErr> {
        oxy_api_custom_apps_environments::custom_apps_env_branch::home::home_for(
            db,
            app,
            environment,
            mode,
        )
        .await
    }
}
