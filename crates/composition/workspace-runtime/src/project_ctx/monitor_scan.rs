//! [`MonitorScanPort`] implementation for [`OxyProjectContext`].

use std::sync::Arc;

use agentic_runtime::monitor_scan::MonitorScanPort;
use agentic_runtime::workspace_host::WorkspaceHost;
use async_trait::async_trait;
use oxy_airlayer_compat::MetricTreeRunner;
use oxy_airlayer_compat::monitoring::{MonitorConfigAt, ScanRequest};
use oxy_authz::WorkspaceRole;

use super::OxyProjectContext;
use crate::metric_tree_runner::ScanRoot;
use crate::preagg_context::RollupFreshness;
use crate::scan_source::resolve_compiled_scan_source;

impl OxyProjectContext {
    /// The runner a background caller gets, reading the semantic model from
    /// `scan_root`. `None` while holding writes: its callers persist what it
    /// computes.
    pub(super) fn system_runner(&self, scan_root: ScanRoot) -> Option<Arc<dyn MetricTreeRunner>> {
        if self.holds_writes() {
            return None;
        }
        Some(crate::metric_tree_runner::make_runner(
            self.workspace_manager.clone(),
            uuid::Uuid::nil(),
            WorkspaceRole::Owner,
            self.runner_preagg(RollupFreshness::RequireFresh),
            scan_root,
            crate::connector::ConnectPolicy::new(false, self.host.connect_ports()),
        ))
    }

    /// The semantic model a scan reads: the revision its monitors came from.
    ///
    /// The driver's contexts carry no scan of their own, and a worker holds no
    /// workspace files. With the monitors read from the revision and the model
    /// from the working copy, every monitor failed on every scheduled scan
    /// (Poke House, 14 Nov to 29 Dec 2026), and on a node that does hold the
    /// files the two could be different versions.
    async fn monitor_scan_root(&self, monitors_are_compiled: bool) -> Result<ScanRoot, String> {
        if self.semantic_scan.is_some() || !monitors_are_compiled {
            return Ok(self.semantic_scan_root());
        }
        resolve_compiled_scan_source(self.workspace_manager(), self.host.compile())
            .await
            .map(|source| ScanRoot::Compiled(source.scan))
            .map_err(|unavailable| format!("monitor scan: {}", unavailable.message()))
    }
}

#[async_trait]
impl MonitorScanPort for OxyProjectContext {
    async fn run_monitor_scan(
        &self,
        db: &sea_orm::DatabaseConnection,
        workspace_id: uuid::Uuid,
        granularity: &str,
    ) -> Result<String, String> {
        // `.monitor.yml` from the compiled revision, materialised into a
        // tempdir the way the HTTP `/scan` handler does, so a scheduled scan on
        // a worker reads what was compiled rather than a working copy it does
        // not have. `materialised_monitor` owns the tempdir for the whole scan. A
        // manager with no revision (the CLI, single-process mode) reads the
        // working copy's file, and a node with neither says so.
        let materialised_monitor = self
            .workspace_manager
            .materialise_monitor_config()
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
        let scan_root = self
            .monitor_scan_root(materialised_monitor.is_some())
            .await?;
        let runner = self
            .system_runner(scan_root)
            .ok_or_else(|| "no metric tree runner available".to_string())?;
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
