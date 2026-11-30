//! A workspace preview's airway sample, as the preview surface asks for one:
//! `agentic_airway::preview::{PreviewSample, SampleWindow}`, mirrored field for
//! field (depth agentic-4, B1). `agentic-pipeline`'s `drivers` maps it back.
//! The sandbox source is already the runtime's.

use agentic_runtime::preview_sample::SandboxSource;
use chrono::{DateTime, Utc};

/// A sample's date window, `[from, to)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
