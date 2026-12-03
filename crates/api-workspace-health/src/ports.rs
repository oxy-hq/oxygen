//! What the live health runners open a workspace through (domain S3-3,
//! DOMAIN-DESIGN §19.3): the smoke probes and the reconciliation check read
//! the config face and run on the platform face of ONE context, so the
//! databases, topics and agents they find are the ones they then query.
//!
//! A driven port this surface alone shapes. Its one production implementation
//! is `oxy-server`'s adapter over the workspace runtime's `build_workspace_ctx`
//! (`crates/server/src/surface_contexts/health.rs`), so this crate never names
//! `oxy-workspace-runtime`.

use std::sync::Arc;

use agentic_core::connector::DatabaseConnector;
use agentic_runtime::platform::PlatformContext;
use async_trait::async_trait;
use oxy_config::workspace_source::WorkingCopySource;
use oxy_shared::errors::OxyError;
use sea_orm::DatabaseConnection;
use uuid::Uuid;

/// One workspace's context, as a health run reads it.
#[async_trait]
pub trait HealthWorkspace: Send + Sync {
    /// The platform face: what an agent probe runs on, and the system-mode
    /// metric-tree runner the semantic probe and the measure operands read.
    fn platform(&self) -> Arc<dyn PlatformContext>;

    /// The config face: the databases, topics, `health_check` block and
    /// integrations the same context reads.
    fn source(&self) -> &dyn WorkingCopySource;

    /// A connector to `database`, as every warehouse type is built (the real
    /// error, not a flat "not configured").
    async fn connector(&self, database: &str) -> Result<Arc<dyn DatabaseConnector>, OxyError>;
}

/// Opens a workspace for a health run.
#[async_trait]
pub trait HealthWorkspaces: Send + Sync {
    /// `workspace_id`'s context over its served revision, or `None` when it
    /// cannot be built on this node.
    async fn open(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
    ) -> Option<Arc<dyn HealthWorkspace>>;
}
