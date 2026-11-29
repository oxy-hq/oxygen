//! The workspace preview a platform drives, and what an `airway` step does
//! inside one.
//!
//! Moved down from `agentic_pipeline::platform::preview` (depth E6), which
//! re-exports both, so the workspace runtime's preview platform names them
//! without depending on the facade.

/// What an automation's `airway` step does inside a preview run.
///
/// One answer: held. A bounded sample of a pipeline into preview-owned state
/// (phase 2b) is not a step mode but a run of its own, queued by the host and
/// started through `PipelineTaskExecutor::execute_airway_preview_sample`, so
/// no step inside a procedure dry run can take a lease or a destination.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AirwayStepMode {
    /// The step succeeds without running: its result records the pipeline it
    /// would have run, and the production lease, cursor and destination are
    /// never touched.
    Hold,
}

/// The preview a platform is driving, when it is one. `None` from
/// `agentic_pipeline::platform::ProjectContext::preview_scope` (every
/// production host) means "not a preview".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewScope {
    /// The root run this platform drives. Names scoped to any other run id are
    /// refused (`agentic_automation::preview_names::unscope`).
    pub run_id: String,
    /// The preview's namespace key (`<slug>_<hash>`).
    pub preview_key: String,
    /// The staging revision every compile-boundary read answers from.
    pub revision_id: uuid::Uuid,
    pub airway_steps: AirwayStepMode,
}
