//! What the experiment jobs open a workspace through (domain S3-3,
//! DOMAIN-DESIGN §19.3): the promoted revision's semantic model for a panel
//! read, and the system-mode metric-tree runner the check reads.
//!
//! A driven port this surface alone shapes. Its one production implementation
//! is `oxy-server`'s adapter over the workspace runtime
//! (`crates/server/src/surface_contexts/experiment.rs`), so this crate never
//! names `oxy-workspace-runtime`. The query executor comes from the shared
//! metric-executor port ([`WorkspaceMetricExecutors`], domain S3-2), over the
//! engine this crate caches itself.

use std::sync::Arc;

use async_trait::async_trait;
use oxy_airlayer_compat::MetricTreeRunner;
use oxy_config::workspace_source::WorkspaceSource;
use oxy_workspace_request::{MetricScan, WorkspaceMetricExecutors};
use sea_orm::DatabaseConnection;
use uuid::Uuid;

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
}
