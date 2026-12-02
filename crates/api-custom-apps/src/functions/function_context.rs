//! The production `FunctionProjectContext`: [`OxyFunctionContext`], a newtype
//! over the request's [`OxyProjectContext`].
//!
//! The Oxy Functions runtime (`custom_apps_functions`) depends on the
//! `FunctionProjectContext` trait (`oxy_app_core::function_seam`), not on this
//! adapter, so its host names no `OxyProjectContext`. The data plane's
//! executor (`super::function_query::DataPlaneQueryExecutor::build_project_context`)
//! wraps the context `custom_apps_gates` resolves per invocation in it.
//!
//! It was a direct impl on `OxyProjectContext` in `oxy-workspace-runtime`
//! (`project_ctx::function_context`) until depth E6 (4/5). Its Airway seed
//! drives the pipeline, which the workspace runtime is leaving, so the impl
//! came up here. Since depth agentic-4 B4b the seed goes through the airway
//! driver port (`AirwayRuns::start`), which the newtype carries: `oxy-server`
//! builds the data plane's executor over its drivers. The orphan rule
//! allows the impl only on a type local to this crate, hence the newtype; every
//! method delegates to a `pub` method of the workspace runtime.
//!
//! **No log lines here, by design.** This module's path carries the
//! `custom_apps` marker, so Sentry drops whatever it would write
//! (`oxy_telemetry::sentry_filter`), where at the old path it was kept. It
//! writes nothing, so the move changes nothing; `writes_no_log_lines` below
//! keeps it that way.

use std::sync::Arc;

use agentic_connector::DatabaseConnector;
use agentic_runtime::airway_request::StartAirwayRequest;
use agentic_runtime::crud::TaskScope;
use agentic_runtime::drivers::{AirwayRuns, StartAirway};
use agentic_runtime::platform::PlatformContext;
use agentic_runtime::project_host::ProjectHost;
use oxy_app_core::function_seam::{
    DecisionDetailQuery, DecisionLatestRun, DecisionLiveTarget, DecisionRunError, DecisionRunStart,
    DecisionRuns, FunctionProjectContext,
};
use oxy_shared::errors::OxyError;
use oxy_workspace_runtime::project_ctx::OxyProjectContext;
use sea_orm::DatabaseConnection;
use uuid::Uuid;

/// The request's project context, as an Oxy Function sees it, with the airway
/// driver port its Airway seed starts on.
pub struct OxyFunctionContext(pub Arc<OxyProjectContext>, pub Arc<dyn AirwayRuns>);

impl OxyFunctionContext {
    pub fn new(context: OxyProjectContext, airway: Arc<dyn AirwayRuns>) -> Self {
        Self(Arc::new(context), airway)
    }
}

#[async_trait::async_trait]
impl FunctionProjectContext for OxyFunctionContext {
    fn workspace(&self) -> &dyn oxy_config::workspace_source::WorkspaceSource {
        OxyProjectContext::workspace_manager(&self.0)
    }

    async fn build_connector_for(
        &self,
        db_name: &str,
    ) -> Result<Arc<dyn DatabaseConnector>, OxyError> {
        OxyProjectContext::build_connector_for(&self.0, db_name).await
    }

    async fn build_app_airhouse_connector(
        &self,
        app_slug: &str,
        schema: &str,
    ) -> Result<Arc<dyn DatabaseConnector>, OxyError> {
        oxy_workspace_runtime::app_airhouse::connector(
            self.0.workspace_id(),
            app_slug,
            schema,
            oxy_app_core::config::BootConfig::current()
                .airhouse_pool
                .ceiling(),
        )
        .await
    }

    async fn build_app_airhouse_reader(
        &self,
        app_slug: &str,
        schema: &str,
    ) -> Result<Arc<dyn DatabaseConnector>, OxyError> {
        oxy_workspace_runtime::app_airhouse::reader(
            self.0.workspace_id(),
            app_slug,
            schema,
            oxy_app_core::config::BootConfig::current()
                .airhouse_pool
                .ceiling(),
        )
        .await
    }

    async fn start_airway_seed(
        &self,
        // The port's own database, the process's (`oxy-server` builds both
        // from one `AgenticState`), seeds the run.
        _db: &DatabaseConnection,
        request: StartAirwayRequest,
    ) -> Result<String, String> {
        // `TaskScope::Global` seeds the run on the global queue with NO
        // co-located coordinator — the worker fleet drives it to completion —
        // so this returns the run id immediately (an ELT run routinely
        // outlasts a function's timeout; see the caller in `host::airway_run`).
        let workspace_id = self.0.workspace_id();
        let platform: Arc<dyn PlatformContext> = self.0.clone();
        self.1
            .start(StartAirway {
                platform,
                request,
                scope: TaskScope::Global,
                workspace_id,
            })
            .await
            .map_err(|e| format!("failed to start airway run: {e}"))
    }

    /// `ctx.math.simulate` / `optimize`: the public route's start, as the app, through the
    /// decision surface the composition root installed (`SurfaceSeams::decision_runs`).
    async fn start_decision_run(
        &self,
        db: &DatabaseConnection,
        start: DecisionRunStart,
    ) -> Result<Uuid, DecisionRunError> {
        decision_runs()?.start_for_app(db, start).await
    }

    /// `ctx.math.run`: the poll route's view of one of the app's own runs.
    async fn read_decision_run(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
        app_slug: &str,
        run_id: Uuid,
    ) -> Result<Option<serde_json::Value>, DecisionRunError> {
        decision_runs()?
            .read_for_app(db, workspace_id, app_slug, run_id)
            .await
    }

    /// `ctx.math.latestRun`: the newest done run of a decision and mode the app may read.
    async fn latest_decision_run(
        &self,
        db: &DatabaseConnection,
        query: DecisionLatestRun,
    ) -> Result<Option<serde_json::Value>, DecisionRunError> {
        decision_runs()?.latest_for_app(db, query).await
    }

    /// `ctx.math.detail`: the per-entity detail of a run the app may read.
    async fn read_decision_detail(
        &self,
        db: &DatabaseConnection,
        query: DecisionDetailQuery,
    ) -> Result<Option<serde_json::Value>, DecisionRunError> {
        decision_runs()?.detail_for_app(db, query).await
    }

    /// `ctx.math.liveParameters`: the decision's stored live values and overrides.
    async fn read_decision_live(
        &self,
        db: &DatabaseConnection,
        target: DecisionLiveTarget,
    ) -> Result<serde_json::Value, DecisionRunError> {
        decision_runs()?.read_live_for_app(db, target).await
    }

    /// `ctx.math.setLiveParameters`: the app's write of its own levers' rows.
    async fn write_decision_live(
        &self,
        db: &DatabaseConnection,
        target: DecisionLiveTarget,
        body: serde_json::Value,
    ) -> Result<serde_json::Value, DecisionRunError> {
        decision_runs()?.write_live_for_app(db, target, body).await
    }
}

/// The installed decision surface, or the refusal a process without one gives.
fn decision_runs() -> Result<&'static Arc<dyn DecisionRuns>, DecisionRunError> {
    oxy_app_core::seams::decision_runs().ok_or_else(|| {
        DecisionRunError::Internal("this process cannot start or read decision runs".into())
    })
}

#[cfg(test)]
mod tests {
    /// The `custom_apps` marker drops every line this module writes from
    /// Sentry (see the module doc). Nothing is lost while it writes none.
    #[test]
    fn writes_no_log_lines() {
        let source = include_str!("function_context.rs");
        let production = source
            .split("#[cfg(test)]")
            .next()
            .expect("the production half");
        for needle in [
            "tracing::",
            "error!(",
            "warn!(",
            "info!(",
            "debug!(",
            "trace!(",
            "event!(",
        ] {
            assert!(
                !production.contains(needle),
                "{needle} in functions/function_context.rs: its lines would be dropped from \
                 Sentry by the `custom_apps` marker; log from a kept module instead, or add \
                 the path to `CUSTOM_APPS_MARKER_EXEMPT`"
            );
        }
    }
}
