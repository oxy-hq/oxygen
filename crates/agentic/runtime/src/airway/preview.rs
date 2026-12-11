//! A workspace preview's airway sample, as the preview surface asks for one:
//! `agentic_airway::preview::{PreviewSample, SampleWindow}`, mirrored field for
//! field (depth agentic-4, B1), and its submit-time plan,
//! `agentic_airway::preview::{RequestedWindow, plan::PlannedSample}` and the
//! refusal as its code and text, and a finished sample's comparison with
//! production, `agentic_airway::preview::compare` (domain backlog PV-C). `agentic-pipeline`'s
//! `drivers` maps them. The sandbox source is already the runtime's.

use crate::airway::change_check::{ChangeFinding, Verdict};
use crate::preview_sample::SandboxSource;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// A sample's date window, `[from, to)`. Serialized as the domain's is: a
/// queued sample's options store it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SampleWindow {
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
}

/// One preview sample of a pipeline: which preview, which window, which
/// resources, and the registered sandbox for a rotate-on-use source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewSampleRequest {
    pub preview_key: String,
    pub window: Option<SampleWindow>,
    pub resources: Vec<String>,
    pub sandbox: Option<SandboxSource>,
}

/// The window a request asked for; either bound may be missing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct RequestedWindow {
    #[serde(default)]
    pub from: Option<DateTime<Utc>>,
    #[serde(default)]
    pub to: Option<DateTime<Utc>>,
}

/// A sample to plan: the branch's compiled pipeline definition, what was
/// asked, and what the host knows of the workspace.
#[derive(Clone, Debug, PartialEq)]
pub struct PlanSampleRequest {
    pub workspace_id: Uuid,
    /// The staging revision's compiled definition, already parsed and
    /// validated by the host.
    pub definition: serde_json::Value,
    pub window: Option<RequestedWindow>,
    pub resources: Vec<String>,
    /// A sandbox company is registered for the pipeline.
    pub has_sandbox: bool,
    /// The destination is the workspace's managed Airhouse.
    pub managed: bool,
}

/// What an accepted sample runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlannedSample {
    pub pipeline_name: String,
    /// `None` for an inline (memory) destination.
    pub dataset_name: Option<String>,
    pub window: Option<SampleWindow>,
    pub resources: Vec<String>,
    pub wall_clock_capped: bool,
}

/// Why the rules refuse a sample: the contract's code, and the domain's text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SampleRefusal {
    pub code: &'static str,
    pub message: String,
}

impl SampleRefusal {
    /// The contract's error code.
    pub fn code(&self) -> &'static str {
        self.code
    }
}

impl std::fmt::Display for SampleRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

/// Why a sample could not be planned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlanSampleError {
    /// The definition does not parse as a pipeline (the host already checked).
    BadRequest(String),
    Refused(SampleRefusal),
    /// Production's stored schema could not be read.
    Internal(String),
}

/// One table a sample's stored schema holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SampleTable {
    pub name: String,
    /// Loaded as `replacing`, so it has a `<dataset>_raw` buffer too.
    pub replacing: bool,
}

/// What a finished sample left, against production.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SampleComparison {
    /// `preview:<key>:<name>`, which the sample's rows are keyed by.
    pub preview_pipeline: String,
    /// The sample's stored schema's tables, by name; `None` when it has none.
    pub tables: Option<Vec<SampleTable>>,
    /// Production and the sample both had a stored schema to compare.
    pub compared_with_live: bool,
    /// The worst finding's verdict; `None` when nothing was compared.
    pub verdict: Option<Verdict>,
    pub findings: Vec<ChangeFinding>,
}
