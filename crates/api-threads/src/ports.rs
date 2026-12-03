//! What this surface's drivers build a run's requester context through
//! (domain S3-3, DOMAIN-DESIGN §19.4): a queued chat and a memory merge run
//! as the user the run records, at the role it records, never as the driver.
//!
//! A driven port this surface alone shapes. Its one production implementation
//! is `oxy-server`'s adapter over the workspace runtime's
//! `queued_analytics::requester` (`crates/server/src/surface_contexts/threads.rs`),
//! so this crate never names `oxy-workspace-runtime`.

use std::sync::Arc;

use agentic_runtime::entity::run;
use agentic_runtime::platform::PlatformContext;
use agentic_runtime::requester::Requester;
use async_trait::async_trait;
use sea_orm::DatabaseConnection;
use thiserror::Error;
use uuid::Uuid;

/// Why a recorded requester's context could not be produced. Either way the
/// run is not driven as anyone else. Variant for variant the workspace
/// runtime's own error, which the adapter translates.
#[derive(Debug, Error)]
pub enum RequesterContextError {
    #[error("{0}")]
    Unreadable(String),
    #[error("workspace lookup failed: {0}")]
    Lookup(String),
    #[error("the run's workspace no longer exists")]
    WorkspaceGone,
    #[error("the run's workspace has no path to build a context at")]
    NoPath,
    #[error("the workspace is not compiled yet on this node; a compile was queued")]
    NotCompiled,
    #[error("the run's workspace context could not be built: its config does not load here")]
    Build,
    #[error("the run's recorded role `{0}` is not a workspace role")]
    Role(String),
}

impl RequesterContextError {
    /// Might the same build succeed a minute from now? A failed read, and a
    /// workspace with nothing compiled yet (the compile was just queued).
    pub fn is_transient(&self) -> bool {
        matches!(self, Self::Lookup(_) | Self::NotCompiled)
    }
}

/// Builds the context a run's recorded requester had.
#[async_trait]
pub trait RequesterContexts: Send + Sync {
    /// The context `requester` had in `workspace_id`: the driver's workspace
    /// context with the requester as subject, at the recorded role.
    async fn context(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
        requester: &Requester,
    ) -> Result<Arc<dyn PlatformContext>, RequesterContextError>;

    /// The context of the requester `root` records, or `None` when it records
    /// none or its workspace is gone.
    async fn platform(
        &self,
        db: &DatabaseConnection,
        root: &run::Model,
    ) -> Result<Option<Arc<dyn PlatformContext>>, RequesterContextError>;
}
