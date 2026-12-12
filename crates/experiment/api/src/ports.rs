//! What the experiment jobs open a workspace through (domain S3-3,
//! DOMAIN-DESIGN §19.3): the promoted revision's semantic model for a panel
//! read, and the system-mode metric-tree runner the check reads.
//!
//! Driven ports this surface alone shapes. Each one production implementation
//! is `oxy-server`'s adapter (`crates/server/src/surface_contexts/experiment.rs`):
//! the workspace one over the workspace runtime, so this crate never names
//! `oxy-workspace-runtime`, and the anomaly scan and the metric-tree fit over
//! the metric-monitoring domain, so it never names `oxy-metric-monitoring`
//! (domain backlog, `oxy-api-experiment -> oxy-metric-monitoring`). The query
//! executor comes from the shared metric-executor port
//! ([`WorkspaceMetricExecutors`], domain S3-2), over the engine this crate
//! caches itself.

use std::sync::Arc;

use async_trait::async_trait;
use chrono_tz::Tz;
use oxy_airlayer_compat::engine::metric_tree::MetricTree;
use oxy_airlayer_compat::engine::metric_tree_fit::FittedDriver;
use oxy_airlayer_compat::engine::metric_tree_ops::QueryExecutor;
use oxy_airlayer_compat::{MetricTreeRunner, SemanticLayer};
use oxy_config::workspace_source::WorkspaceSource;
use oxy_workspace_request::{MetricScan, WorkspaceMetricExecutors};
use sea_orm::DatabaseConnection;
use uuid::Uuid;

use crate::experiment::check::reader::{AnomalyScan, Axis};

/// A workspace opened at its promoted revision, its semantic model resolved
/// from the compile boundary only.
pub struct CompiledWorkspace {
    /// The workspace, read-only: what the query executor reads its config and
    /// secrets from.
    pub source: Arc<dyn WorkspaceSource>,
    /// The compiled scan, the revision it read and the configured databases.
    pub scan: MetricScan,
}

/// Why [`ExperimentWorkspaces::open_compiled`] opened nothing, one variant per
/// step, in the order the steps run.
#[derive(Debug)]
pub enum OpenRefusal {
    /// The workspace could not be built.
    Building(String),
    /// The promoted revision is not the one the caller named (`None`: never
    /// promoted). Nothing was resolved, so no compile was asked for.
    Revision { actual: Option<Uuid> },
    /// No compiled semantic model to read; a compile has been asked for.
    Scan(String),
}

/// Why [`ExperimentWorkspaces::system_runner`] has no runner.
#[derive(Debug)]
pub enum NoSystemRunner {
    /// The workspace context could not be built on this node.
    NoContext,
    /// The context was built, but it has no system-mode metric-tree runner.
    NoRunner,
}

/// Opens a workspace for an experiment job.
#[async_trait]
pub trait ExperimentWorkspaces: Send + Sync {
    /// `workspace_id` at its promoted revision, which must be `revision`, and
    /// its compiled semantic model. Pricing judges the workspace, it does not
    /// serve it: never a working copy.
    async fn open_compiled(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
        revision: Uuid,
    ) -> Result<CompiledWorkspace, OpenRefusal>;

    /// `workspace_id`'s system-mode metric-tree runner, over its served
    /// revision's semantic model.
    async fn system_runner(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
    ) -> Result<Arc<dyn MetricTreeRunner>, NoSystemRunner>;
}

/// What the experiment jobs read a workspace's warehouse through: the
/// workspace port and the metric-executor port, carried together.
#[derive(Clone)]
pub struct ExperimentPorts {
    pub workspaces: Arc<dyn ExperimentWorkspaces>,
    pub executors: Arc<dyn WorkspaceMetricExecutors>,
    /// The check's anomaly scan over a guardrail measure.
    pub anomaly_scans: Arc<dyn AnomalyScans>,
    /// Pricing's fit of the lever's driver edge, when the edge declares no slope.
    pub tree_fits: Arc<dyn TreeFits>,
}

/// Builds the check's [`AnomalyScan`] over a workspace's system-mode runner:
/// the detector a monitor runs, over one treated unit or group at a time.
pub trait AnomalyScans: Send + Sync {
    /// The scan for one check: `axis` names the unit and the day, `tz` the
    /// design's local calendar.
    fn for_check(
        &self,
        runner: Arc<dyn MetricTreeRunner>,
        layer: SemanticLayer,
        axis: Axis,
        tz: Tz,
    ) -> Box<dyn AnomalyScan>;
}

/// One metric-tree fit: every fittable edge forward of `roots`, over `period`.
pub struct TreeFit<'a> {
    pub tree: &'a MetricTree,
    pub layer: &'a SemanticLayer,
    /// The measures the fit walks forward from.
    pub roots: &'a [String],
    pub time_dimension: &'a str,
    /// `(from, to)`, as dates.
    pub period: (&'a str, &'a str),
    pub executor: &'a QueryExecutor,
}

/// The metric tree's grouped fit, which sizes an edge that declares no slope.
///
/// Synchronous: pricing reads inside one blocking thread (`source.rs`), and
/// the fit borrows that thread's query executor.
pub trait TreeFits: Send + Sync {
    /// One [`FittedDriver`] per fittable edge, a refusal among them.
    fn grouped_fit(&self, fit: TreeFit<'_>) -> Vec<FittedDriver>;
}
