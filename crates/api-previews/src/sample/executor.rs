//! The `preview_airway_sample` task on the worker fleet.

use std::sync::Arc;

use agentic_core::airconductor::ExecutingTask;
use agentic_core::delegation::{TaskAssignment, TaskSpec};
use agentic_core::task_executor::TaskExecutor;
use agentic_runtime::airway::preview::{PreviewSampleRequest, SampleWindow};
use agentic_runtime::drivers::AirwayRuns;
use agentic_runtime::platform::PlatformContext;
use async_trait::async_trait;
use sea_orm::{DatabaseConnection, EntityTrait};
use serde_json::Value;

use super::outcome::{Watched, watch};
use super::{PREVIEW_AIRWAY_SAMPLE_KIND, RUN_KIND, SampleOptions, deadline, max_secs, remaining};
use crate::airhouse_ports::WorkspaceAirhouse;
use crate::ports::PreviewContexts;
use agentic_connector::preview_airhouse::PreviewAirhousePorts;

/// Runs a `preview_airway_sample` task. Registered on every driver by
/// `oxy-server`'s `drivers::driver_tasks`, with the airway driver port the
/// sample starts on (depth agentic-4 B4; a `TaskSeam` before, which cannot
/// carry the port).
pub struct PreviewAirwaySampleExecutor {
    pub db: DatabaseConnection,
    pub airhouse: Arc<dyn PreviewAirhousePorts>,
    /// Opens the preview's platform (domain S3-7, wired by `oxy-server`).
    pub contexts: Arc<dyn PreviewContexts>,
    /// The airway driver port: `AirwayRuns::preview_sample`, on the preview's
    /// own platform.
    pub airway: Arc<dyn AirwayRuns>,
}

impl PreviewAirwaySampleExecutor {
    /// On the workspace's own Airhouse.
    pub fn airhouse(
        db: DatabaseConnection,
        contexts: Arc<dyn PreviewContexts>,
        airway: Arc<dyn AirwayRuns>,
    ) -> Self {
        Self {
            db,
            airhouse: WorkspaceAirhouse::shared(Arc::clone(&contexts)),
            contexts,
            airway,
        }
    }
}

#[async_trait]
impl TaskExecutor for PreviewAirwaySampleExecutor {
    async fn execute(&self, assignment: TaskAssignment) -> Result<ExecutingTask, String> {
        let run_id = sample_run_id(&assignment.spec)?;
        let row = entity::workspace_preview_runs::Entity::find_by_id(run_id.clone())
            .one(&self.db)
            .await
            .map_err(|e| format!("preview sample {run_id}: {e}"))?
            .filter(|r| r.kind == RUN_KIND)
            .ok_or_else(|| format!("preview sample {run_id} has no workspace_preview_runs row"))?;
        let options = SampleOptions::from_json(&row.options)?;
        let platform = self
            .contexts
            .open(&self.db, &row, Arc::clone(&self.airhouse))
            .await
            .map_err(|e| e.to_string())?;
        let sample = PreviewSampleRequest {
            preview_key: row.preview_key.clone(),
            window: options.window.map(|w| SampleWindow {
                from: w.from,
                to: w.to,
            }),
            resources: options.resources.clone(),
            sandbox: platform.sample_sandbox(),
        };
        let as_platform: Arc<dyn PlatformContext> = platform.platform();
        let target = row.target_ref.clone().unwrap_or_default();
        let started = self
            .airway
            .preview_sample(as_platform, &run_id, &target, &sample)
            .await;
        let inner = match started {
            Ok(inner) => inner,
            // The platform's own words when it refused the destination: the
            // pipeline port could only answer "none".
            Err(e) => return Err(platform.sample_refusal().unwrap_or(e)),
        };
        let watched = Watched {
            db: self.db.clone(),
            workspace_id: row.workspace_id,
            preview_key: row.preview_key,
            run_id,
            pipeline: options.pipeline_name,
            dataset: options.dataset_name,
            // From the run's start: a task claimed again after a crash keeps
            // the clock it had.
            deadline: remaining(
                deadline(
                    options.wall_clock_capped,
                    max_secs(),
                    crate::runs::max_minutes(),
                ),
                row.started_at,
                chrono::Utc::now(),
            ),
        };
        Ok(watch(inner, watched))
    }
}

pub(super) fn sample_run_id(spec: &TaskSpec) -> Result<String, String> {
    match spec {
        TaskSpec::Custom { kind, payload } if kind == PREVIEW_AIRWAY_SAMPLE_KIND => payload
            .get("preview_run_id")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| "preview_airway_sample payload missing string preview_run_id".into()),
        other => Err(format!(
            "unexpected spec for PreviewAirwaySampleExecutor: {other:?}"
        )),
    }
}
