//! The host ports a workspace runtime context carries, as one required value.
//!
//! The runtime sits below the crates that implement these ports (the compile
//! runtime's lazy compile, and the dispatcher that runs a `TaskSpec::Compile`;
//! depth E3; the compiled-revision resolver, depth E10), so it names each
//! through a port
//! and the composition root, `oxy-server`, hands it the implementations. The
//! API crates take theirs from `AppState` (`compile_host`) and pass it in; the
//! runtime itself never reads `AppState` for it.
//!
//! One struct so a port that joins later is a field here and of
//! [`RuntimeHostParts`], not a new parameter on every context constructor.
//! There is no `Default` and no no-op constructor: a missing wire is a compile
//! error.

/// Re-exported so a surface that hands a reader the compile ports names them
/// through the runtime, without its own `oxy-compile` dependency.
pub use oxy_compile::CompileHost;
/// Re-exported so a surface that builds a host names the resolver port and
/// the ceiling through the runtime.
pub use oxy_compile::CompiledRevisions;
pub use oxy_shared::airhouse_pool::PoolCeiling;

use std::sync::Arc;

/// Re-exported so a surface that builds a host names the two workspace ports
/// through the runtime (depth G5b).
pub use agentic_connector::LocalDuckDb;
/// Re-exported so a surface that builds a host names the model-call gate
/// through the runtime (G3).
pub use agentic_core::llm::LlmCallGate;
use agentic_runtime::compile_dispatch::{CompileDispatcher, CompileDispatcherFactory};
/// Re-exported so a surface that builds a host names the monitoring port
/// through the runtime.
pub use oxy_airlayer_compat::MonitoringAdapters;
pub use oxy_config::workspace_source::WorkspaceOpener;
/// Re-exported so a surface that builds a host names the feature-flags port
/// through the runtime (domain K7).
pub use oxy_shared::feature_flags::FeatureFlags;
/// Re-exported so a surface that builds a host names the metric-usage port
/// through the runtime (domain S3 B1).
pub use oxy_shared::metric_usage::MetricUsage;

use crate::connector::ConnectPorts;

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
    monitoring: Arc<dyn MonitoringAdapters<sea_orm::DatabaseConnection>>,
    /// Which compiled revision a context reads (depth E10);
    /// `oxy_compile_runtime::compiled_revisions()` in production.
    revisions: Arc<dyn CompiledRevisions>,
    /// The process's Airhouse connection budget every Airhouse connect a
    /// context opens draws on (depth E10), from the deployment's
    /// `BootConfig`.
    pool_ceiling: PoolCeiling,
    /// What opens a workspace where a context has none yet: the workspace
    /// middleware, the background drivers, the custom-app gates and the
    /// workspace preview (depth G5b). `oxy`'s `OxyWorkspaceOpener` in
    /// production.
    workspace_opener: Arc<dyn WorkspaceOpener>,
    /// The process's local-directory DuckDB pool, which a `Local` DuckDB
    /// database connects through (depth G5b). `oxy-server`'s, over `oxy`'s
    /// pool, in production.
    local_duckdb: &'static dyn LocalDuckDb,
    /// The feature-flags port a context reads its per-org flags through
    /// (`react_runtime`, `react_memory`; domain K7). `oxy-feature-flags`'
    /// adapter in production (`crates/server/src/workspace_ports.rs`).
    feature_flags: &'static dyn FeatureFlags,
    /// Where a context's analytics runs record their metric usage (domain S3
    /// B1); `oxy_observability::metric_usage`'s port in production
    /// (`crates/server/src/workspace_ports.rs`).
    metric_usage: &'static dyn MetricUsage,
    /// The gate every model call of a run on a context of this host passes
    /// (`ProjectHost::llm_call_gate`): the org's kill switch. `oxy-server`'s
    /// `PgLlmCallGate` in production.
    llm_call_gate: Arc<dyn LlmCallGate>,
}

/// Every port a [`RuntimeHost`] carries, by name: [`RuntimeHost::new`]'s one
/// argument (depth G5b, G-DESIGN F9). A struct rather than parameters so the
/// constructor stays inside the parameter limit as ports join, and every
/// field is required: a site that leaves one out does not compile. There is
/// no `Default`.
pub struct RuntimeHostParts {
    pub compile: CompileHost,
    pub dispatcher: Arc<dyn CompileDispatcherFactory>,
    pub monitoring: Arc<dyn MonitoringAdapters<sea_orm::DatabaseConnection>>,
    pub revisions: Arc<dyn CompiledRevisions>,
    pub pool_ceiling: PoolCeiling,
    pub workspace_opener: Arc<dyn WorkspaceOpener>,
    pub local_duckdb: &'static dyn LocalDuckDb,
    pub feature_flags: &'static dyn FeatureFlags,
    pub metric_usage: &'static dyn MetricUsage,
    pub llm_call_gate: Arc<dyn LlmCallGate>,
}

impl RuntimeHost {
    pub fn new(parts: RuntimeHostParts) -> Self {
        let RuntimeHostParts {
            compile,
            dispatcher,
            monitoring,
            revisions,
            pool_ceiling,
            workspace_opener,
            local_duckdb,
            feature_flags,
            metric_usage,
            llm_call_gate,
        } = parts;
        Self {
            compile,
            dispatcher,
            monitoring,
            revisions,
            pool_ceiling,
            workspace_opener,
            local_duckdb,
            feature_flags,
            metric_usage,
            llm_call_gate,
        }
    }

    /// The gate this host's contexts hand their runs' model clients.
    pub fn llm_call_gate(&self) -> Arc<dyn LlmCallGate> {
        self.llm_call_gate.clone()
    }

    /// The feature-flags port this host's contexts read their flags through.
    pub fn feature_flags(&self) -> &'static dyn FeatureFlags {
        self.feature_flags
    }

    /// The metric-usage port this host's contexts hand their analytics runs.
    pub fn metric_usage(&self) -> &'static dyn MetricUsage {
        self.metric_usage
    }

    /// What opens a workspace where a context has none yet.
    pub fn workspace_opener(&self) -> &dyn WorkspaceOpener {
        self.workspace_opener.as_ref()
    }

    /// What a connect this host's contexts open draws on: the Airhouse budget
    /// and the local DuckDB pool.
    pub fn connect_ports(&self) -> ConnectPorts {
        ConnectPorts {
            ceiling: self.pool_ceiling,
            local_duckdb: self.local_duckdb,
        }
    }

    /// The compiled-revision resolver.
    pub fn revisions(&self) -> &dyn CompiledRevisions {
        self.revisions.as_ref()
    }

    /// The revision a request or a context reads
    /// ([`CompiledRevisions::resolve_request_revision`]).
    pub async fn resolve_request_revision(
        &self,
        workspace_id: uuid::Uuid,
        branch_hint: Option<&str>,
    ) -> Option<uuid::Uuid> {
        self.revisions
            .resolve_request_revision(workspace_id, branch_hint)
            .await
    }

    /// [`Self::resolve_request_revision`] from a workspace row read for this
    /// request ([`CompiledRevisions::resolve_request_revision_for_workspace`]).
    pub async fn resolve_request_revision_for_workspace(
        &self,
        workspace: &entity::workspaces::Model,
        branch_hint: Option<&str>,
    ) -> Option<uuid::Uuid> {
        self.revisions
            .resolve_request_revision_for_workspace(workspace, branch_hint)
            .await
    }

    /// The Airhouse connection budget's ceiling.
    pub fn pool_ceiling(&self) -> PoolCeiling {
        self.pool_ceiling
    }

    /// The metric-monitoring ports. Whether a context may use them (it holds
    /// a database, it is not holding writes) is the context's decision.
    pub fn monitoring(&self) -> &dyn MonitoringAdapters<sea_orm::DatabaseConnection> {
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
