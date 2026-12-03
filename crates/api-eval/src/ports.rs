//! What an eval opens its workspace context through (domain S3-3,
//! DOMAIN-DESIGN §19.3/§19.4): the platform face its agents run on, the
//! config face its test files and databases are read from, the connector and
//! model ports its graders use, and the identity it grades as — all of ONE
//! context, so what the eval reads and what it runs agree on a revision.
//!
//! A driven port this surface alone shapes. Its one production implementation
//! is `oxy-server`'s adapter over the workspace runtime
//! (`crates/server/src/surface_contexts/eval.rs`), so this crate never names
//! `oxy-workspace-runtime`.

use std::sync::Arc;

use agentic_core::connector::ProjectConnectors;
use agentic_core::llm::ModelResolver;
use agentic_runtime::platform::PlatformContext;
use async_trait::async_trait;
use entity::workspace_members::WorkspaceRole;
use oxy_app_core::preagg_cache_ctx::PreaggCacheCtx;
use oxy_config::workspace_source::{WorkingCopySource, WorkspaceSecretWrites};
use sea_orm::DatabaseConnection;
use uuid::Uuid;

/// One workspace context, as an eval reads and runs on it.
pub trait EvalContext: Send + Sync {
    /// What the eval's agents run on, and its notes merge against.
    fn platform(&self) -> Arc<dyn PlatformContext>;
    /// The workspace the context reads: test files, databases, config.
    fn source(&self) -> Arc<dyn WorkingCopySource>;
    /// Where a secret the context resolves is written back.
    fn secret_writes(&self) -> Arc<dyn WorkspaceSecretWrites>;
    /// The grader's connectors, opened as the context's caller.
    fn connectors(&self) -> &dyn ProjectConnectors;
    /// The judge's model resolution.
    fn models(&self) -> &dyn ModelResolver;
    /// The caller the context acts as, if any.
    fn subject(&self) -> Option<Uuid>;
}

/// The caller a queued eval run grades as: who requested it, at the role the
/// request recorded.
#[derive(Clone, Debug)]
pub struct EvalCaller {
    pub user_id: Uuid,
    pub role: Option<WorkspaceRole>,
}

/// Builds an eval's workspace context.
#[async_trait]
pub trait EvalContexts: Send + Sync {
    /// A context over a working copy (`oxy test`): `source` read as is.
    fn over(
        &self,
        source: Arc<dyn WorkingCopySource>,
        secret_writes: Arc<dyn WorkspaceSecretWrites>,
    ) -> Arc<dyn EvalContext>;

    /// The workspace's context over its promoted revision, as `caller`, with
    /// the rollups a served chat would read; the message when it cannot be
    /// built.
    async fn for_run(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
        preagg: &PreaggCacheCtx,
        caller: EvalCaller,
    ) -> Result<Arc<dyn EvalContext>, String>;
}
