//! The host ports a workspace runtime context carries, as one required value.
//!
//! The runtime sits below the crates that implement these ports (the compile
//! runtime's lazy compile, and the dispatcher that runs a `TaskSpec::Compile`;
//! depth E3), so it names each through a port
//! and the composition root, `oxy-server`, hands it the implementations. The
//! API crates take theirs from `AppState` (`compile_host`) and pass it in; the
//! runtime itself never reads `AppState` for it.
//!
//! One struct so a port that joins later is a field here and an argument of
//! [`RuntimeHost::new`], not a new parameter on every context constructor.
//! There is no `Default` and no no-op constructor: a missing wire is a compile
//! error.

/// Re-exported so a surface that hands a reader the compile ports names them
/// through the runtime, without its own `oxy-compile` dependency.
pub use oxy_compile::CompileHost;

use std::sync::Arc;

use agentic_runtime::compile_dispatch::{CompileDispatcher, CompileDispatcherFactory};
/// Re-exported so a surface that builds a host names the monitoring port
/// through the runtime.
pub use oxy_airlayer_compat::MonitoringAdapters;

/// What a [`crate::project_ctx::OxyProjectContext`] and the runtime's
/// free-standing readers need from the host.
#[derive(Clone)]
pub struct RuntimeHost {
    compile: CompileHost,
    /// What runs a `TaskSpec::Compile` a context drives (`compile_dispatcher()`).
    dispatcher: Arc<dyn CompileDispatcherFactory>,
    /// The metric-monitoring ports: the anomaly store a context hands its
    /// analytics tools, and the scheduled scan (`MonitorScanPort`). Depth E9d;
    /// `oxy-metric-monitoring`'s `OxyMonitoring` in production.
    monitoring: Arc<dyn MonitoringAdapters>,
}

impl RuntimeHost {
    pub fn new(
        compile: CompileHost,
        dispatcher: Arc<dyn CompileDispatcherFactory>,
        monitoring: Arc<dyn MonitoringAdapters>,
    ) -> Self {
        Self {
            compile,
            dispatcher,
            monitoring,
        }
    }

    /// The metric-monitoring ports. Whether a context may use them (it holds
    /// a database, it is not holding writes) is the context's decision.
    pub fn monitoring(&self) -> &dyn MonitoringAdapters {
        self.monitoring.as_ref()
    }

    /// The compile dispatcher over `db`, for a context that may compile.
    pub fn dispatcher_for(
        &self,
        db: Arc<sea_orm::DatabaseConnection>,
    ) -> Arc<dyn CompileDispatcher> {
        self.dispatcher.for_db(db)
    }

    /// The compile ports: how a reader that found nothing compiled asks for a
    /// lazy compile.
    pub fn compile(&self) -> &CompileHost {
        &self.compile
    }

    /// Ask for a lazy compile of `workspace_id` ([`CompileHost`]).
    pub async fn request_lazy_compile(
        &self,
        db: &sea_orm::DatabaseConnection,
        workspace_id: uuid::Uuid,
    ) {
        self.compile.request_lazy_compile(db, workspace_id).await;
    }
}

impl std::fmt::Debug for RuntimeHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RuntimeHost").finish_non_exhaustive()
    }
}
