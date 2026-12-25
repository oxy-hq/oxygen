//! The task kinds of an Airconductor pipeline, and what each one carries
//! (`internal-docs/2026-12-24-airconductor-pipelines-design.md` §3.1–§3.2).
//!
//! A pipeline is a chain of page tasks. Each one pulls one page from a source,
//! loads it into Airhouse and saves the cursor. Reset and rewind run as control
//! tasks. All of them are `TaskSpec::Custom { kind, payload }`:
//!
//! | kind (`source_type`) | lane | payload |
//! | --- | --- | --- |
//! | [`PIPELINE_PAGE_KIND`] | `pipeline` | [`PipelinePageTask`]: one page from a TypeScript source function |
//! | [`PIPELINE_PAGE_BUILTIN_KIND`] | `heavy` | [`PipelinePageTask`]: one page from a Rust built-in connector |
//! | [`PIPELINE_CONTROL_KIND`] | `pipeline` | [`PipelineControlTask`]: a reset or a rewind |
//!
//! **Ids only.** A payload names the app, the environment, the pipeline, the
//! run and the position of the page. It never carries a cursor, a record or an
//! error: the cursor is in the resource's state row, and records live only in
//! the app's Airhouse schema (design §10). So nothing in a queue row is org
//! data.
//!
//! **This release only knows the kinds.** It parses them, puts them in their
//! lanes and registers an executor for each that refuses the task (phase 2b).
//! Nothing queues them yet. The page executor is phase 2c, and the control
//! executor is phase 2d. A worker that knows the kinds before any writer
//! exists never fails a page as an unknown kind during the rollout of the
//! writer.
//!
//! **One page in flight per pipeline.** Every root run of a pipeline is in
//! one concurrency group, [`pipeline_group`]: `<app_scope>/pipeline:<name>`
//! with `max: 1` (§3.1). A function's group comes from its manifest, and
//! [`crate::concurrency_group::is_group_name`] refuses a `:`, so a function
//! group can never be a pipeline's.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::concurrency_group::ConcurrencyGroup;

/// The `TaskSpec::Custom` kind, and the run's `source_type`, of one page from
/// a TypeScript source function.
pub const PIPELINE_PAGE_KIND: &str = "pipeline_page";

/// The `TaskSpec::Custom` kind, and the run's `source_type`, of one page from
/// a Rust built-in connector (`builtin:<kind>`). Its own kind because it runs
/// where the Airway connectors run (the `heavy` lane), not in an isolate.
pub const PIPELINE_PAGE_BUILTIN_KIND: &str = "pipeline_page_builtin";

/// The `TaskSpec::Custom` kind, and the run's `source_type`, of a reset or a
/// rewind. It runs in the pipeline's concurrency group, so it never overlaps
/// a page.
pub const PIPELINE_CONTROL_KIND: &str = "pipeline_control";

/// Every pipeline task kind.
pub const PIPELINE_KINDS: [&str; 3] = [
    PIPELINE_PAGE_KIND,
    PIPELINE_PAGE_BUILTIN_KIND,
    PIPELINE_CONTROL_KIND,
];

/// What comes before a pipeline's name in its concurrency group's key.
pub const PIPELINE_GROUP_PREFIX: &str = "pipeline:";

/// One page of one resource of a pipeline run, for [`PIPELINE_PAGE_KIND`] and
/// [`PIPELINE_PAGE_BUILTIN_KIND`] (design §3.2, §5.2).
///
/// The page's identity is `(run_id, resource, chunk, page_seq)`. The ledger
/// key is not here: the executor derives it from the state it reads (§5.2
/// step 2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelinePageTask {
    /// The app's id. For a migrated `.airway.yml` pipeline, the `ingest`
    /// install's id.
    pub app_id: Uuid,
    /// The app environment, as an `app_environments.name` (`production`,
    /// `staging`, `dev-<handle>`).
    pub env: String,
    /// The pipeline's name in the manifest.
    pub pipeline: String,
    /// The `pipeline_runs.id` this page belongs to.
    pub run_id: Uuid,
    /// The resource this page pulls.
    pub resource: String,
    /// The backfill chunk, from 1; 0 outside a backfill.
    pub chunk: u32,
    /// The page's place in its `(resource, chunk)`, from 1.
    pub page_seq: u32,
    /// The resource's epoch when the run started
    /// (`pipeline_runs.epochs_at_start[resource]`). A page whose epoch is not
    /// the state row's is superseded by a reset or a rewind (§5.2 step 1).
    pub epoch: i64,
}

/// What a [`PIPELINE_CONTROL_KIND`] task does (design §8.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PipelineControlAction {
    /// Drop the pipeline's tables and clear every resource's state.
    Reset,
    /// Move one or more resources' cursors; the tables stay.
    Rewind,
}

/// A reset or a rewind of a pipeline, for [`PIPELINE_CONTROL_KIND`] (design
/// §3.2, §8.1). What to rewind to is not here: the route records the request,
/// and the task names it by `request_id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineControlTask {
    pub app_id: Uuid,
    pub env: String,
    pub pipeline: String,
    pub action: PipelineControlAction,
    /// The request this task carries out.
    pub request_id: Uuid,
}

/// The concurrency group of every root run of pipeline `pipeline` in app
/// environment `app_scope` (`agentic_runs.app_scope`, `<app_id>/<environment>`):
/// key `<app_scope>/pipeline:<pipeline>`, `max: 1` (design §3.1).
///
/// `None` for an empty name, or one with a `/`: the name ends the key, so a
/// `/` in it could make two pipelines' groups one. Which names a manifest may
/// give is decided by the manifest parse (phase 2c); this refuses only what
/// would break the key.
pub fn pipeline_group(app_scope: &str, pipeline: &str) -> Option<ConcurrencyGroup> {
    if pipeline.is_empty() || pipeline.contains('/') {
        return None;
    }
    Some(ConcurrencyGroup {
        key: format!("{app_scope}/{PIPELINE_GROUP_PREFIX}{pipeline}"),
        max: 1,
    })
}

#[cfg(test)]
#[path = "pipeline_task_tests.rs"]
mod tests;
