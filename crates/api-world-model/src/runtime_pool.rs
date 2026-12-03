//! The warehouse and the scan as this surface reaches them (domain S3-3):
//! through the workspace SQL port and the metric-executor port
//! ([`crate::ports`]), which `oxy-server` implements over the workspace
//! runtime. What a connect draws on (the process's Airhouse ceiling, the local
//! DuckDB pool, the request's preview write hold) is the ports', so no call
//! site here carries it.

use std::sync::Arc;

use agentic_connector::DatabaseConnector;
use axum::extract::{FromRef, FromRequestParts};
use axum::http::request::Parts;
use entity::workspace_members::WorkspaceRole;
use oxy::adapters::workspace::extract::{WorkspaceManagerMissing, WorkspaceManagerReadOnly};
use oxy::adapters::workspace::manager::WorkspaceManager;
use oxy::config::ReadOnly;
use oxy_config::workspace_source::WorkspaceSource;
use oxy_shared::errors::OxyError;
use oxy_workspace_request::SqlCaller;
use uuid::Uuid;

/// The workspace SQL port, as the handlers take it from router state.
pub type Sql = Arc<dyn oxy_workspace_request::WorkspaceSql>;
/// The metric-executor port, as the handlers take it from router state.
pub type Executors = Arc<dyn oxy_workspace_request::WorkspaceMetricExecutors>;

/// The read-only workspace and the metric-executor port its scan resolves
/// through: the extractor of a handler that resolves a semantic scan. It
/// rejects exactly as [`WorkspaceManagerReadOnly`] does.
pub struct ScanInputs(pub WorkspaceManager<ReadOnly>, pub Executors);

impl<S> FromRequestParts<S> for ScanInputs
where
    S: Send + Sync,
    Executors: FromRef<S>,
{
    type Rejection = WorkspaceManagerMissing;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let WorkspaceManagerReadOnly(manager) =
            WorkspaceManagerReadOnly::from_request_parts(parts, state).await?;
        Ok(Self(manager, Executors::from_ref(state)))
    }
}

/// The graph handlers' scan inputs with the SQL port beside them,
/// re-exported with their parts so a handler names one module.
pub(crate) type ScanAndPool = WithState<ScanInputs, Sql>;
pub(crate) use oxy_workspace_request::WithState;
// The graph handlers' other request-context extractors, so their imports
// stay one group.
pub(crate) use oxy_shared::request_path::WorkspacePath;
pub(crate) use oxy_workspace_request::{SemanticEngineCacheCtx, SemanticLayerCacheCtx};

/// A connector to one of the workspace's databases, with the port that reads
/// rows off it.
#[derive(Clone)]
pub(crate) struct WarehouseConnector {
    connector: Arc<dyn DatabaseConnector>,
    sql: Sql,
}

/// A connector to `database` for `user_id` as `role`, as the Dev Portal's
/// queries connect (the same builder, subject, role and preview hold).
pub(crate) async fn build_connector(
    workspace_manager: &dyn WorkspaceSource,
    user_id: Uuid,
    role: WorkspaceRole,
    database: &str,
    sql: &Sql,
) -> Result<WarehouseConnector, OxyError> {
    let connector = sql
        .connect(workspace_manager, database, SqlCaller::user(user_id, role))
        .await?;
    Ok(WarehouseConnector {
        connector,
        sql: sql.clone(),
    })
}

/// The data rows (header row dropped) `sql` returns on `connector`, or none
/// when the query fails (logged).
pub(crate) async fn run_with_connector(
    connector: &WarehouseConnector,
    sql: &str,
) -> Vec<Vec<String>> {
    connector.sql.rows(&connector.connector, sql).await
}
