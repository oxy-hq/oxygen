//! `oxy-api-threads`' port ([`oxy_api_threads::ports::RequesterContexts`]) over
//! the workspace runtime's `queued_analytics::requester`: a queued chat and a
//! memory merge build the context their run's recorded requester had.
//!
//! Standalone (it names no sibling module), because the threads tests
//! `#[path]`-include it to drive production's executors over the real port.

use std::sync::Arc;

use agentic_runtime::entity::run;
use agentic_runtime::platform::PlatformContext;
use agentic_runtime::requester::Requester;
use oxy_api_threads::ports::{RequesterContextError, RequesterContexts};
use oxy_workspace_runtime::queued_analytics::requester as runtime;
use oxy_workspace_runtime::runtime_host::RuntimeHost;
use sea_orm::DatabaseConnection;
use uuid::Uuid;

/// [`RequesterContexts`] over `requester_context` and `requester_platform`.
pub struct RequesterContextsAdapter {
    host: RuntimeHost,
}

impl RequesterContextsAdapter {
    /// The port over the runtime host the drivers build contexts with.
    pub fn port(host: RuntimeHost) -> Arc<dyn RequesterContexts> {
        Arc::new(Self { host })
    }
}

/// The runtime's error in the surface's terms, variant for variant.
fn translate(e: runtime::RequesterContextError) -> RequesterContextError {
    use runtime::RequesterContextError as R;
    match e {
        R::Unreadable(m) => RequesterContextError::Unreadable(m),
        R::Lookup(m) => RequesterContextError::Lookup(m),
        R::WorkspaceGone => RequesterContextError::WorkspaceGone,
        R::NoPath => RequesterContextError::NoPath,
        R::NotCompiled => RequesterContextError::NotCompiled,
        R::Build => RequesterContextError::Build,
        R::Role(r) => RequesterContextError::Role(r),
    }
}

#[async_trait::async_trait]
impl RequesterContexts for RequesterContextsAdapter {
    async fn context(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
        requester: &Requester,
    ) -> Result<Arc<dyn PlatformContext>, RequesterContextError> {
        let ctx = runtime::requester_context(db, workspace_id, requester, &self.host)
            .await
            .map_err(translate)?;
        Ok(Arc::new(ctx))
    }

    async fn platform(
        &self,
        db: &DatabaseConnection,
        root: &run::Model,
    ) -> Result<Option<Arc<dyn PlatformContext>>, RequesterContextError> {
        let ctx = runtime::requester_platform(db, root, &self.host)
            .await
            .map_err(translate)?;
        Ok(ctx.map(|ctx| Arc::new(ctx) as Arc<dyn PlatformContext>))
    }
}
