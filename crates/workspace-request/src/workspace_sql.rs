//! The workspace SQL port (domain S3-1, DOMAIN-DESIGN §19.2): what a surface
//! connects to one of the workspace's configured databases through, without
//! naming `oxy-workspace-runtime`.
//!
//! Every type here is kernel vocabulary: the workspace source the database is
//! resolved from (`oxy-config`), the caller's workspace role (`entity`) and the
//! connector the call returns (`agentic-core`). What the connect draws on (the
//! process's Airhouse budget and local DuckDB pool) is the implementation's,
//! not the caller's, so a surface no longer carries those ports.
//!
//! One production implementation, `oxy-server`'s `WorkspaceSqlAdapter`
//! (`crates/server/src/workspace_sql.rs`), over the workspace runtime's
//! connector builder. A surface takes it as a required field of its state.

use std::sync::Arc;

use agentic_core::connector::DatabaseConnector;
use async_trait::async_trait;
use entity::workspace_members::WorkspaceRole;
use oxy_config::workspace_source::WorkspaceSource;
use oxy_shared::errors::OxyError;
use uuid::Uuid;

/// Who is connecting: the subject an Airhouse-managed database mints a role
/// for, and that subject's workspace role. `None` for a system caller.
#[derive(Debug, Clone, Default)]
pub struct SqlCaller {
    pub subject: Option<Uuid>,
    pub role: Option<WorkspaceRole>,
}

impl SqlCaller {
    /// A signed-in user with their effective workspace role.
    pub fn user(subject: Uuid, role: WorkspaceRole) -> Self {
        Self {
            subject: Some(subject),
            role: Some(role),
        }
    }
}

/// Connects to the workspace's configured databases.
#[async_trait]
pub trait WorkspaceSql: Send + Sync {
    /// A connector to `database`, as `source` configures it, for `caller`.
    ///
    /// Inside a workspace-preview request the connector is held (reads are
    /// sent, writes refused), exactly as the workspace runtime's
    /// `connector::build_connector_for_db` holds it.
    async fn connect(
        &self,
        source: &dyn WorkspaceSource,
        database: &str,
        caller: SqlCaller,
    ) -> Result<Arc<dyn DatabaseConnector>, OxyError>;
}
