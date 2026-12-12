//! The workspace ports the composition root wires (depth G5b, wave G): what
//! opens a workspace, the process's local-directory DuckDB pool, the
//! feature-flags port (domain K7) and the metric-usage port (domain S3 B1).
//! `AppState`, `TaskDeps` and every `RuntimeHost` carry all four as required
//! values; this module is their one
//! production implementation. Beside them, the tenancy membership port
//! `AppState` carries (domain K6), and the platform database port its
//! authorization guards read through (domain wave D).
//!
//! Test crates `#[path]`-include this file (as they include
//! `tooling/test-utils/harness/no_compiles.rs`), so the hosts and states a test builds
//! carry the same real ports production does: the opener builds the same
//! `WorkspaceManager` the middleware always built, and the pool is `oxy`'s one
//! process-wide pool, never a second one.

use std::sync::Arc;

/// `oxy`'s opener: builds the workspace manager the workspace middleware, the
/// background drivers, the custom-app gates and the workspace preview build.
pub fn workspace_opener() -> Arc<oxy_config_loader::adapters::workspace::OxyWorkspaceOpener> {
    Arc::new(oxy_config_loader::adapters::workspace::OxyWorkspaceOpener)
}

/// `oxy`'s opener for a fleet surface state (domain S7-3a-2). The state's
/// field is `Arc<dyn ReadOnlyWorkspaceOpener>`, so what it holds can open a
/// workspace but never a working copy; the concrete type is returned here only
/// because test crates `#[path]`-include this file without naming
/// `oxy-config`.
pub fn read_only_workspace_opener()
-> Arc<oxy_config_loader::adapters::workspace::OxyWorkspaceOpener> {
    Arc::new(oxy_config_loader::adapters::workspace::OxyWorkspaceOpener)
}

/// The local-directory DuckDB pool, over the process-wide one in
/// `agentic_connector::local_duckdb_pool`.
pub fn local_duckdb() -> &'static OxyLocalDuckDb {
    &OxyLocalDuckDb
}

/// [`agentic_connector::LocalDuckDb`] over
/// `agentic_connector::local_duckdb_pool::checkout_local_connection`: the files of a directory are
/// loaded once per process, and every checkout after the first is a clone of
/// that database.
pub struct OxyLocalDuckDb;

impl agentic_connector::LocalDuckDb for OxyLocalDuckDb {
    fn checkout_local_connection(
        &self,
        file_search_path: &str,
    ) -> Result<Arc<dyn agentic_connector::DatabaseConnector>, oxy_shared::errors::OxyError> {
        let conn =
            agentic_connector::local_duckdb_pool::checkout_local_connection(file_search_path)?;
        Ok(Arc::new(agentic_connector::DuckDbConnector::new(conn)))
    }
}

/// The feature-flags port ([`oxy_shared::feature_flags::FeatureFlags`],
/// domain K7): `oxy-feature-flags`' adapter over the process's flag cache.
/// The compile worker's config gate, every `RuntimeHost` and `AppState` read
/// their flags through it; nothing below the surfaces names the adapter.
pub fn feature_flags() -> &'static dyn oxy_shared::feature_flags::FeatureFlags {
    oxy_feature_flags::port()
}

/// The metric-usage port ([`oxy_shared::metric_usage::MetricUsage`], domain
/// S3 B1): `oxy-observability`'s adapter over the process's registered store,
/// read at call time. Every `RuntimeHost` and `AppState` carry it; the
/// workspace runtime hands it to an analytics run as its metric sink.
pub fn metric_usage() -> &'static dyn oxy_shared::metric_usage::MetricUsage {
    oxy_observability::metric_usage::port()
}

/// The tenancy membership port (`oxy_shared::domain::tenancy`): `oxy-tenancy`'s
/// adapter over `org_members`, taking a connection from the process pool per
/// call as the request handlers do.
pub fn tenancy_membership() -> Arc<dyn oxy_shared::domain::tenancy::TenancyMembership> {
    Arc::new(oxy_tenancy::membership::ConnectingOrgMembership::new(
        pooled_connection,
    ))
}

/// The platform database port (`entity::platform_db::PlatformDb`) the
/// authorization guards open the platform database through, from router state
/// (`AppState::platform_db`, domain wave D): `oxy-platform`'s
/// `ProcessPlatformDb`, whose connect is the process pool.
pub fn platform_db()
-> Arc<dyn entity::platform_db::PlatformDb<Error = oxy_shared::errors::OxyError>> {
    Arc::new(oxy_platform::ProcessPlatformDb)
}

/// The process pool, as `ConnectingOrgMembership` asks for a connection.
#[allow(clippy::type_complexity)]
fn pooled_connection() -> std::pin::Pin<
    Box<
        dyn std::future::Future<
                Output = Result<sea_orm::DatabaseConnection, oxy_shared::errors::OxyError>,
            > + Send,
    >,
> {
    Box::pin(oxy_platform::db::establish_connection())
}
