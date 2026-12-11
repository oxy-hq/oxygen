//! `AirwayRuns::{plan_sample, compare_sample}` over
//! `agentic_airway::preview::{plan, compare}`, with the plan, its refusal and
//! the comparison mapped into `agentic_runtime::airway::preview`'s mirrors
//! (domain backlog PV-C).

use agentic_airway::AirwayPipelineSpec;
use agentic_airway::preview::plan::{self, Asked, PlanError};
use agentic_airway::preview::{RequestedWindow, SampleRefusal as DomainRefusal};
use agentic_runtime::airway::preview::{
    PlanSampleError, PlanSampleRequest, PlannedSample, SampleComparison, SampleRefusal,
    SampleTable, SampleWindow,
};
use sea_orm::DatabaseConnection;
use uuid::Uuid;

use super::airway_change::{mirror_finding, mirror_verdict};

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

/// Compare a finished sample with production.
pub(super) async fn compare_sample(
    db: &DatabaseConnection,
    workspace_id: Uuid,
    preview_key: &str,
    pipeline: &str,
) -> Result<SampleComparison, String> {
    let c =
        agentic_airway::preview::compare::compare_sample(db, workspace_id, preview_key, pipeline)
            .await?;
    Ok(SampleComparison {
        preview_pipeline: c.preview_pipeline,
        tables: c.tables.map(|tables| {
            tables
                .into_iter()
                .map(|t| SampleTable {
                    name: t.name,
                    replacing: t.replacing,
                })
                .collect()
        }),
        compared_with_live: c.compared_with_live,
        verdict: c.verdict.map(mirror_verdict),
        findings: c.findings.iter().map(mirror_finding).collect(),
    })
}
