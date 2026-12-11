//! A workspace preview's Airway change check, as the preview surface asks for
//! one and reads its answer: `agentic_airway::schema_compat::{change::
//! ChangedDefinitions, change::LiveRead, LiveColumn, Verdict, PipelineCheck}`
//! mirrored field for field (domain backlog PV-C, after depth agentic-4 B1's
//! `preview`). A finding crosses as what the Previews tab shows of it — its
//! kind, verdict, detail and production action — which the airway domain
//! words. `agentic-pipeline`'s `drivers` maps between the two.

use async_trait::async_trait;
use sea_orm::DbErr;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// One pipeline file a branch changed, as its two compiled definitions:
/// `live_def` the promoted revision's (`None`: added), `branch_def` the
/// staging revision's (`None`: removed).
#[derive(Clone, Debug, PartialEq)]
pub struct ChangedDefinitions {
    pub live_def: Option<serde_json::Value>,
    pub branch_def: Option<serde_json::Value>,
}

/// The changes of one branch in one workspace, in the order to answer them.
#[derive(Clone, Debug, PartialEq)]
pub struct ChangeCheckRequest {
    pub workspace_id: Uuid,
    pub changes: Vec<ChangedDefinitions>,
}

/// How a change lands on the live tables once merged, by severity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Additive,
    Warning,
    NeedsReset,
}

/// One thing the check noticed, as the Previews tab shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeFinding {
    /// The finding's name, e.g. `WriteDispositionChanged`.
    pub kind: String,
    pub verdict: Verdict,
    /// One line naming what changed, e.g. `orders: append → merge`.
    pub detail: String,
    /// What production needs after merge; `None` for an additive finding.
    pub prod_action: Option<String>,
}

/// The check's answer for one pipeline: the worst finding's verdict, and the
/// findings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeCheck {
    pub verdict: Verdict,
    pub findings: Vec<ChangeFinding>,
}

/// One row of Airhouse's `information_schema.columns` for a live dataset.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveColumn {
    pub table: String,
    pub column: String,
    pub data_type: String,
    pub nullable: bool,
}

/// What the live tables said, for the drift half of the check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LiveRead {
    Columns(Vec<LiveColumn>),
    /// Not read: a destination that is not the workspace's managed Airhouse.
    NotRead,
    /// The destination is the workspace's Airhouse and it could not be read.
    Unavailable(String),
}

/// The live columns, read by the host: the airway domain holds no Airhouse
/// credential. Asked only for an edited pipeline production has a stored
/// schema for.
#[async_trait]
pub trait LiveColumnReads: Send + Sync {
    /// The columns under `dataset` of the config database `database`;
    /// [`LiveRead::NotRead`] when that database is not one the host reads.
    async fn columns(&self, database: &str, dataset: &str) -> Result<LiveRead, DbErr>;
}
