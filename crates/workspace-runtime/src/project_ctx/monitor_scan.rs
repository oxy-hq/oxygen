//! [`MonitorScanPort`] implementation for [`OxyProjectContext`].

use agentic_pipeline::platform::ProjectContext;
use agentic_runtime::monitor_scan::MonitorScanPort;
use agentic_runtime::workspace_host::WorkspaceHost;
use async_trait::async_trait;
use oxy_airlayer_compat::monitoring::{MonitorConfigAt, ScanRequest};

use super::OxyProjectContext;

#[async_trait]
impl MonitorScanPort for OxyProjectContext {
    async fn run_monitor_scan(
        &self,
        db: &sea_orm::DatabaseConnection,
        workspace_id: uuid::Uuid,
        granularity: &str,
    ) -> Result<String, String> {
        let runner = self
            .metric_tree_runner_system()
            .ok_or_else(|| "no metric tree runner available".to_string())?;
        // `.monitor.yml` from the compiled revision, materialised into a
        // tempdir the way the HTTP `/scan` handler does, so a scheduled scan on
        // a worker reads what was compiled rather than a working copy it does
        // not have. `materialised_monitor` owns the tempdir for the whole scan. A
        // manager with no revision (the CLI, single-process mode) reads the
        // working copy's file, and a node with neither says so.
        let materialised_monitor =
            oxy::config::scan::materialise_monitor_config(&self.workspace_manager.config_manager)
                .await
                .map_err(|e| {
                    format!("monitor scan: could not read the compiled `.monitor.yml`: {e:?}")
                })?;
        let config = match (&materialised_monitor, self.workspace_path()) {
            (Some(m), _) => MonitorConfigAt::File(&m.config_path),
            (None, Some(root)) => MonitorConfigAt::WorkspaceRoot(root),
            (None, None) => {
                return Err(
                    "monitor scan: the workspace has no compiled `.monitor.yml` and \
                            this node holds no workspace files"
                        .to_string(),
                );
            }
        };
        // The scan itself (granularity tier, open events, detection, persist,
        // notify) is the metric-monitoring domain's, behind the host's
        // monitoring port (depth E9d).
        self.host
            .monitoring()
            .scan(
                runner,
                db,
                ScanRequest {
                    workspace_id,
                    granularity,
                    config,
                },
            )
            .await
    }
}
