//! `oxy-api-experiment`'s ports. [`oxy_api_experiment::ports::ExperimentWorkspaces`]
//! over the workspace runtime: the promoted revision's compiled scan, and
//! `build_workspace_ctx`'s system-mode metric-tree runner.
//! [`oxy_api_experiment::ports::AnomalyScans`] and
//! [`oxy_api_experiment::ports::TreeFits`] over the metric-monitoring domain:
//! the check's anomaly scan and pricing's driver-edge fit, which kept
//! `oxy-api-experiment -> oxy-metric-monitoring` on the domain backlog until
//! they moved here.
//!
//! The experiment tests build their executors over it through
//! `oxy_server::surface_contexts::experiment`, as `oxy-server` wires it.

use std::sync::Arc;

use agentic_runtime::platform::ProjectContext;
use chrono::NaiveDate;
use chrono_tz::Tz;
use oxy_airlayer_compat::engine::metric_tree_fit::FittedDriver;
use oxy_airlayer_compat::{MetricTreeRunner, SemanticLayer};
use oxy_api_experiment::experiment::check::guardrails::sensitivity_for;
use oxy_api_experiment::experiment::check::reader::{
    AnomalyQuery, AnomalyScan, Axis, UnitAxis, unit_axis,
};
use oxy_api_experiment::ports::{
    AnomalyScans, CompiledWorkspace, ExperimentWorkspaces, NoSystemRunner, OpenRefusal, TreeFit,
    TreeFits,
};
use oxy_config::workspace_source::WorkspaceIdentity;
use oxy_config_loader::adapters::workspace::background::build_workspace_manager;
use oxy_metric_monitoring::MonitorEntry;
use oxy_metric_monitoring::service::scan_one;
use oxy_workspace_request::MetricScan;
use oxy_workspace_runtime::runtime_host::RuntimeHost;
use sea_orm::DatabaseConnection;
use uuid::Uuid;

/// [`ExperimentWorkspaces`] over the workspace runtime.
pub struct ExperimentWorkspacesAdapter {
    host: RuntimeHost,
}

impl ExperimentWorkspacesAdapter {
    /// The port over the runtime host the experiment jobs open their
    /// workspaces with.
    pub fn port(host: RuntimeHost) -> Arc<dyn ExperimentWorkspaces> {
        Arc::new(Self { host })
    }
}

#[async_trait::async_trait]
impl ExperimentWorkspaces for ExperimentWorkspacesAdapter {
    async fn open_compiled(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
        revision: Uuid,
    ) -> Result<CompiledWorkspace, OpenRefusal> {
        let manager = build_workspace_manager(db, workspace_id, self.host.revisions())
            .await
            .map_err(OpenRefusal::Building)?;
        // Checked before the scan is resolved: a miss asks for a compile,
        // which a stale revision must not.
        let actual = manager.revision_id();
        if actual != Some(revision) {
            return Err(OpenRefusal::Revision { actual });
        }
        let resolved = oxy_workspace_runtime::scan_source::resolve_compiled_scan_source(
            &manager,
            self.host.compile(),
        )
        .await
        .map_err(|e| OpenRefusal::Scan(e.message()))?;
        let scan = MetricScan {
            source_revision: resolved.source_revision(&manager),
            databases: oxy_workspace_runtime::metric_tree_exec::workspace_databases(&manager),
            scan: resolved.scan,
        };
        Ok(CompiledWorkspace {
            source: Arc::new(manager.into_read_only()),
            scan,
        })
    }

    async fn system_runner(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
    ) -> Result<Arc<dyn MetricTreeRunner>, NoSystemRunner> {
        let ctx =
            oxy_workspace_runtime::driver_ctx::build_workspace_ctx(workspace_id, db, &self.host)
                .await
                .ok_or(NoSystemRunner::NoContext)?;
        ctx.metric_tree_runner_system()
            .ok_or(NoSystemRunner::NoRunner)
    }
}

/// [`AnomalyScans`] over the metric-monitoring detector.
pub struct AnomalyScansAdapter;

impl AnomalyScansAdapter {
    /// The port the check builds its anomaly scan through.
    pub fn port() -> Arc<dyn AnomalyScans> {
        Arc::new(Self)
    }
}

impl AnomalyScans for AnomalyScansAdapter {
    fn for_check(
        &self,
        runner: Arc<dyn MetricTreeRunner>,
        layer: SemanticLayer,
        axis: Axis,
        tz: Tz,
    ) -> Box<dyn AnomalyScan> {
        Box::new(MonitorAnomalyScan {
            runner,
            layer,
            axis,
            tz,
        })
    }
}

/// [`TreeFits`] over the metric tree's grouped fit, with no scope filters:
/// the prior is the slope between the unfiltered measures.
pub struct TreeFitsAdapter;

impl TreeFitsAdapter {
    /// The port pricing fits a driver edge through.
    pub fn port() -> Arc<dyn TreeFits> {
        Arc::new(Self)
    }
}

impl TreeFits for TreeFitsAdapter {
    fn grouped_fit(&self, fit: TreeFit<'_>) -> Vec<FittedDriver> {
        oxy_metric_monitoring::metric_tree_groups::grouped_fit(
            fit.tree,
            fit.layer,
            fit.roots,
            fit.time_dimension,
            fit.period,
            &[],
            fit.executor,
        )
    }
}

/// A `MonitorEntry` scanning `q.measure` over exactly `q.members` — what
/// `group_by` expands one value into (`oxy_metric_monitoring::service`), built through the
/// entry's own deserializer (it is `deny_unknown_fields`).
fn monitor_entry(axis: &UnitAxis, q: &AnomalyQuery<'_>, tz: Tz) -> Result<MonitorEntry, String> {
    serde_json::from_value(serde_json::json!({
        "measure": q.measure,
        "time_dimension": axis.time_member,
        "granularity": "day",
        "sensitivity": sensitivity_for(q.significance)?,
        "direction": q.direction.as_str(),
        "filters": [{ "member": axis.unit_member, "values": q.members }],
        "timezone": tz.name(),
    }))
    .map_err(|e| format!("building the anomaly scan for `{}`: {e}", q.measure))
}

/// The check's [`AnomalyScan`]: the detector a monitor runs (`scan_one`), over
/// one treated unit or group at a time.
struct MonitorAnomalyScan {
    runner: Arc<dyn MetricTreeRunner>,
    layer: SemanticLayer,
    axis: Axis,
    tz: Tz,
}

#[async_trait::async_trait]
impl AnomalyScan for MonitorAnomalyScan {
    async fn flagged(&self, q: &AnomalyQuery<'_>) -> Result<Vec<(NaiveDate, String)>, String> {
        let axis = unit_axis(&self.layer, &self.axis, q.measure)?;
        let entry = monitor_entry(&axis, q, self.tz)?;
        let scan = scan_one(self.runner.clone(), &entry, q.now, None, 0)
            .await
            .map_err(|e| e.to_string())?;
        if scan.coverage.is_warming_up() {
            return Err(format!(
                "`{}` at `{}` has {} of the {} days of history the detector needs",
                q.measure,
                q.members.join("`, `"),
                scan.coverage.measured,
                scan.coverage.required
            ));
        }
        Ok(scan
            .anomalies
            .iter()
            .map(|a| (a.timestamp.with_timezone(&self.tz).date_naive(), a))
            .filter(|(day, _)| *day >= q.since)
            .map(|(day, a)| {
                let detail = format!(
                    "observed {:.4}, expected {:.4} (band {:.4} to {:.4})",
                    a.observed, a.expected, a.lower, a.upper
                );
                (day, detail)
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use oxy_experiment::config::GuardDirection;

    use super::*;

    #[test]
    fn the_anomaly_scan_is_one_unit_as_its_own_group_by_value() {
        let axis = UnitAxis {
            unit_member: "store_days.store".into(),
            time_member: "store_days.day".into(),
        };
        let members = vec!["bondi".to_string()];
        let q = AnomalyQuery {
            measure: "store_days.refund_rate",
            members: &members,
            significance: 0.95,
            direction: GuardDirection::Decrease,
            since: "2026-03-02".parse().unwrap(),
            now: "2026-03-10T00:00:00Z".parse().unwrap(),
        };
        let entry =
            monitor_entry(&axis, &q, chrono_tz::Australia::Sydney).expect("a valid monitor entry");
        assert_eq!(entry.measure, "store_days.refund_rate");
        assert_eq!(entry.time_dimension, "store_days.day");
        assert_eq!(entry.granularity, oxy_metric_monitoring::Granularity::Day);
        assert_eq!(entry.sensitivity, oxy_metric_monitoring::Sensitivity::High);
        assert_eq!(
            entry.direction,
            oxy_metric_monitoring::Direction::Decrease,
            "only the side that hurts is flagged"
        );
        assert_eq!(
            entry.group_by, None,
            "the runner expands it, over exactly the treated units"
        );
        assert_eq!(entry.filters.len(), 1);
        assert_eq!(
            (
                entry.filters[0].member.as_str(),
                entry.filters[0].values.clone()
            ),
            ("store_days.store", members)
        );
        assert_eq!(entry.timezone.as_deref(), Some("Australia/Sydney"));
    }
}
