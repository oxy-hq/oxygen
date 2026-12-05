//! `oxy-api-eval`'s port ([`oxy_api_eval::ports::EvalContexts`]) over the
//! workspace runtime's `OxyProjectContext`: `from_parts` over a working copy
//! (`oxy test`), and `build_eval_workspace_ctx` stamped with the caller for a
//! queued eval run.
//!
//! Standalone (it names no sibling module), because the eval tests
//! `#[path]`-include it to build an executor over the real port.

use std::sync::Arc;

use agentic_core::connector::ProjectConnectors;
use agentic_core::llm::ModelResolver;
use agentic_runtime::platform::PlatformContext;
use oxy_api_eval::ports::{EvalCaller, EvalContext, EvalContexts};
use oxy_config::workspace_source::{WorkingCopySource, WorkspaceSecretWrites};
use oxy_surface_core::preagg_cache_ctx::PreaggCacheCtx;
use oxy_workspace_runtime::project_ctx::OxyProjectContext;
use oxy_workspace_runtime::runtime_host::RuntimeHost;
use sea_orm::DatabaseConnection;
use uuid::Uuid;

/// [`EvalContexts`] over the workspace runtime.
pub struct EvalContextsAdapter {
    host: RuntimeHost,
}

impl EvalContextsAdapter {
    /// The port over the runtime host an eval's contexts are built with.
    pub fn port(host: RuntimeHost) -> Arc<dyn EvalContexts> {
        Arc::new(Self { host })
    }
}

/// One built context, every face of it.
struct EvalCtx(Arc<OxyProjectContext>);

impl EvalContext for EvalCtx {
    fn platform(&self) -> Arc<dyn PlatformContext> {
        self.0.clone()
    }

    fn source(&self) -> Arc<dyn WorkingCopySource> {
        self.0.workspace_source()
    }

    fn secret_writes(&self) -> Arc<dyn WorkspaceSecretWrites> {
        self.0.secret_writes()
    }

    fn connectors(&self) -> &dyn ProjectConnectors {
        &*self.0
    }

    fn models(&self) -> &dyn ModelResolver {
        &*self.0
    }

    fn subject(&self) -> Option<Uuid> {
        self.0.subject()
    }
}

#[async_trait::async_trait]
impl EvalContexts for EvalContextsAdapter {
    fn over(
        &self,
        source: Arc<dyn WorkingCopySource>,
        secret_writes: Arc<dyn WorkspaceSecretWrites>,
    ) -> Arc<dyn EvalContext> {
        Arc::new(EvalCtx(Arc::new(OxyProjectContext::from_parts(
            source,
            secret_writes,
            &self.host,
        ))))
    }

    async fn for_run(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
        preagg: &PreaggCacheCtx,
        caller: EvalCaller,
    ) -> Result<Arc<dyn EvalContext>, String> {
        let ctx = oxy_workspace_runtime::driver_ctx::build_eval_workspace_ctx(
            workspace_id,
            db,
            &preagg.parts(),
            &self.host,
        )
        .await
        .ok_or_else(|| format!("workspace {workspace_id} could not be loaded"))?;
        // Freshly built, so this is the only handle; stamping the identity
        // needs the value, and `airhouse_managed` mints the caller's role from
        // it.
        let ctx = Arc::try_unwrap(ctx)
            .map_err(|_| "the workspace context is shared; cannot stamp the caller".to_string())?
            .with_subject(caller.user_id);
        let ctx = match caller.role {
            Some(role) => ctx.with_role(role),
            None => ctx,
        };
        Ok(Arc::new(EvalCtx(Arc::new(ctx))))
    }
}
