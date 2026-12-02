//! Seeding a sample's run when the workspace's preview queue starts it
//! ([`super::run::advance`], in its transaction): the `agentic_runs` row and the
//! worker-fleet task. Rows only; the sample runs on the fleet.

use agentic_core::delegation::TaskSpec;
use agentic_core::run_queue::{NewRootRun, RunQueue};
use sea_orm::DbErr;
use serde_json::{Value, json};
use uuid::Uuid;

use agentic_core::preview_sample::PREVIEW_AIRWAY_SAMPLE as PREVIEW_AIRWAY_SAMPLE_KIND;

/// The `workspace_preview_runs.kind` of a sample. The constant is
/// `agentic_core::preview_sample::PREVIEW_SAMPLE_RUN_KIND`, which the
/// preview platform a sample runs on (`oxy_workspace_runtime::preview_ctx`)
/// names too; re-exported here, beside the queue that seeds the run.
pub use agentic_core::preview_sample::PREVIEW_SAMPLE_RUN_KIND as RUN_KIND;

/// The run `runs::advance` just started.
pub struct SampleSeed<'a> {
    pub run_id: &'a str,
    pub workspace_id: Uuid,
    pub branch: &'a str,
    pub preview_key: &'a str,
    pub target_ref: &'a str,
    pub options: &'a Value,
}

/// The sample's `agentic_runs` row — `source_type = preview_airway_sample`, so
/// the run viewer renders its Airway events, and `metadata.trigger =
/// "preview"`, so workspace health never counts it — and its task, on the
/// global queue. No retry policy: a failed sample is looked at, not re-run.
pub async fn seed<Tx: Sync>(
    tx: &Tx,
    queue: &dyn RunQueue<Tx>,
    s: &SampleSeed<'_>,
) -> Result<(), DbErr> {
    let metadata = json!({
        "trigger": "preview",
        "branch": s.branch,
        "preview_key": s.preview_key,
        "target_ref": s.target_ref,
        "pipeline_name": s.options.get("pipeline_name"),
    });
    let run = NewRootRun {
        run_id: s.run_id.to_string(),
        workspace_id: s.workspace_id,
        name: format!("Airway sample of {} on {}", s.target_ref, s.branch),
        source_type: PREVIEW_AIRWAY_SAMPLE_KIND.to_string(),
        metadata: Some(metadata),
        spec: TaskSpec::Custom {
            kind: PREVIEW_AIRWAY_SAMPLE_KIND.to_string(),
            payload: json!({ "preview_run_id": s.run_id }),
        },
        policy: None,
    };
    queue
        .submit_root(tx, run)
        .await
        .map_err(super::ports::queue_err)
}
