//! `AirwayRuns::plan_sample` over `agentic_airway::preview::plan`, with the
//! plan and its refusal mapped into `agentic_runtime::airway::preview`'s
//! mirrors (domain backlog PV-C).

use agentic_airway::AirwayPipelineSpec;
use agentic_airway::preview::plan::{self, Asked, PlanError};
use agentic_airway::preview::{RequestedWindow, SampleRefusal as DomainRefusal};
use agentic_runtime::airway::preview::{
    PlanSampleError, PlanSampleRequest, PlannedSample, SampleRefusal, SampleWindow,
};
use sea_orm::DatabaseConnection;

/// Plan the sample `request` asks for.
pub(super) async fn plan_sample(
    db: &DatabaseConnection,
    request: PlanSampleRequest,
) -> Result<PlannedSample, PlanSampleError> {
    let spec: AirwayPipelineSpec = serde_json::from_value(request.definition)
        .map_err(|e| PlanSampleError::BadRequest(e.to_string()))?;
    let asked = Asked {
        window: request.window.map(|w| RequestedWindow {
            from: w.from,
            to: w.to,
        }),
        resources: &request.resources,
        has_sandbox: request.has_sandbox,
    };
    let planned = plan::plan_sample(db, request.workspace_id, &spec, &asked, request.managed)
        .await
        .map_err(|e| match e {
            PlanError::Refused(refusal) => PlanSampleError::Refused(mirror_refusal(&refusal)),
            PlanError::Internal(message) => PlanSampleError::Internal(message),
        })?;
    Ok(PlannedSample {
        pipeline_name: planned.pipeline_name,
        dataset_name: planned.dataset_name,
        window: planned.window.map(|w| SampleWindow {
            from: w.from,
            to: w.to,
        }),
        resources: planned.resources,
        wall_clock_capped: planned.wall_clock_capped,
    })
}

/// A refusal as the port carries it: its code and its text.
fn mirror_refusal(refusal: &DomainRefusal) -> SampleRefusal {
    SampleRefusal {
        code: refusal.code(),
        message: refusal.to_string(),
    }
}
