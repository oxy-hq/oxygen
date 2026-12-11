//! `AirwayRuns` over `crate::{airway_run, airway_request, backfill}` and the
//! executor's resets and preview sample, with the domain's reset types mapped
//! into `agentic_runtime::airway::reset`'s mirrors.

use std::sync::Arc;

use agentic_airway::preview::{PreviewSample, SampleWindow};
use agentic_airway::reset::CursorResetRefusal;
use agentic_core::airconductor::ExecutingTask;
use agentic_runtime::airway::backfill::{BackfillRangeInfo, CoverageReport};
use agentic_runtime::airway::change_check::{ChangeCheck, ChangeCheckRequest, LiveColumnReads};
use agentic_runtime::airway::preview::{
    PlanSampleError, PlanSampleRequest, PlannedSample, PreviewSampleRequest, SampleComparison,
};
use agentic_runtime::airway::reset::{
    ClearedCursors, CursorRefusal, CursorScope, ResetCursorsError, ResetSchemaError,
};
use agentic_runtime::airway::{AirwayLease, AirwayRunError, AirwayRunSummary};
use agentic_runtime::airway_request::StartAirwayRequest;
use agentic_runtime::drivers::{AirwayRuns, CreateBackfillRange, StartAirway};
use async_trait::async_trait;
use sea_orm::DbErr;
use uuid::Uuid;

use super::PipelineDrivers;
use crate::executor::PipelineTaskExecutor;
use crate::platform::{PlatformContext, workspace_of};
use crate::{airway_request, airway_run, backfill};

/// One refusal as the port carries it: its code, its table and its text.
pub fn mirror_cursor_refusal(refusal: &CursorResetRefusal) -> CursorRefusal {
    CursorRefusal {
        kind: refusal.kind(),
        table: refusal.table().to_string(),
        reason: refusal.to_string(),
    }
}

impl From<crate::executor::ResetCursorsError> for ResetCursorsError {
    fn from(e: crate::executor::ResetCursorsError) -> Self {
        use crate::executor::ResetCursorsError as Domain;
        // Rendered before it is taken apart: who holds the lease is said by
        // pipeline's `Display`, which reads the holder id's shape.
        let message = e.to_string();
        match e {
            Domain::BadRequest(m) => Self::BadRequest(m),
            Domain::Internal(m) => Self::Internal(m),
            Domain::Unavailable(m) => Self::Unavailable(m),
            Domain::NotInRevision(m) => Self::NotInRevision(m),
            Domain::Refused(refusals) => {
                Self::Refused(refusals.iter().map(mirror_cursor_refusal).collect())
            }
            Domain::PipelineRunning { run_id } => Self::PipelineRunning { run_id, message },
        }
    }
}

fn domain_scope(scope: &CursorScope) -> agentic_airway::reset::CursorScope {
    match scope {
        CursorScope::AllResources => agentic_airway::reset::CursorScope::AllResources,
        CursorScope::Resources(names) => {
            agentic_airway::reset::CursorScope::Resources(names.clone())
        }
    }
}

fn domain_sample(sample: &PreviewSampleRequest) -> PreviewSample {
    PreviewSample {
        preview_key: sample.preview_key.clone(),
        window: sample.window.map(|w| SampleWindow {
            from: w.from,
            to: w.to,
        }),
        resources: sample.resources.clone(),
        sandbox: sample.sandbox.clone(),
    }
}

fn lease_row(lease: agentic_airway::extension::pipeline_lease::Model) -> AirwayLease {
    AirwayLease {
        workspace_id: lease.workspace_id,
        pipeline_name: lease.pipeline_name,
        run_id: lease.run_id,
        acquired_at: lease.acquired_at,
        expires_at: lease.expires_at,
    }
}

impl PipelineDrivers {
    fn executor(&self, platform: Arc<dyn PlatformContext>) -> PipelineTaskExecutor {
        PipelineTaskExecutor::bare(platform, self.deps.db.clone(), &self.deps.runtime.observers)
    }
}

#[async_trait]
impl AirwayRuns for PipelineDrivers {
    async fn start(&self, start: StartAirway) -> Result<String, AirwayRunError> {
        let StartAirway {
            platform,
            request,
            scope,
            workspace_id,
        } = start;
        let workspace = workspace_of(&platform);
        airway_run::start_airway_run(self.db(), workspace.as_ref(), request, scope, workspace_id)
            .await
    }

    async fn submit(
        &self,
        platform: Arc<dyn PlatformContext>,
        request: StartAirwayRequest,
        workspace_id: Uuid,
    ) -> Result<String, AirwayRunError> {
        let workspace = workspace_of(&platform);
        airway_request::submit_airway_run(self.db(), workspace.as_ref(), request, workspace_id)
            .await
    }

    async fn list_runs(
        &self,
        workspace_id: Uuid,
        pipeline_ref: &str,
        limit: u64,
    ) -> Result<Vec<AirwayRunSummary>, AirwayRunError> {
        airway_run::list_airway_runs(self.db(), workspace_id, pipeline_ref, limit).await
    }

    async fn release_if_unclaimed(&self, run_id: &str) {
        airway_run::release_airway_lease_if_unclaimed(self.db(), run_id).await
    }

    async fn release_scoped(
        &self,
        workspace_id: Uuid,
        pipeline_name: &str,
        run_id: &str,
    ) -> Result<u64, DbErr> {
        airway_run::release_airway_lease_scoped(self.db(), workspace_id, pipeline_name, run_id)
            .await
    }

    async fn force_release(&self, workspace_id: Uuid, pipeline_name: &str) -> Result<u64, DbErr> {
        airway_run::force_release_airway_lease(self.db(), workspace_id, pipeline_name).await
    }

    async fn list_leases(&self, workspace_id: Uuid) -> Result<Vec<AirwayLease>, DbErr> {
        Ok(airway_run::list_airway_leases(self.db(), workspace_id)
            .await?
            .into_iter()
            .map(lease_row)
            .collect())
    }

    async fn reset_cursors(
        &self,
        platform: Arc<dyn PlatformContext>,
        pipeline_ref: &str,
        scope: &CursorScope,
        force: bool,
    ) -> Result<ClearedCursors, ResetCursorsError> {
        let cleared = self
            .executor(platform)
            .reset_airway_cursors(pipeline_ref, &domain_scope(scope), force)
            .await?;
        Ok(ClearedCursors {
            cleared: cleared.cleared,
            not_held: cleared.not_held,
        })
    }

    async fn resource_cursors(
        &self,
        platform: Arc<dyn PlatformContext>,
        pipeline_ref: &str,
    ) -> Result<Vec<String>, ResetCursorsError> {
        Ok(self
            .executor(platform)
            .airway_resource_cursors(pipeline_ref)
            .await?)
    }

    async fn reset_schema(
        &self,
        platform: Arc<dyn PlatformContext>,
        pipeline_ref: &str,
    ) -> Result<Vec<String>, ResetSchemaError> {
        self.executor(platform)
            .reset_airway_schema(pipeline_ref)
            .await
    }

    async fn preview_sample(
        &self,
        platform: Arc<dyn PlatformContext>,
        run_id: &str,
        pipeline_ref: &str,
        sample: &PreviewSampleRequest,
    ) -> Result<ExecutingTask, String> {
        self.executor(platform)
            .execute_airway_preview_sample(run_id, pipeline_ref, &domain_sample(sample))
            .await
    }

    async fn check_change(
        &self,
        request: ChangeCheckRequest,
        live: &dyn LiveColumnReads,
    ) -> Result<Vec<ChangeCheck>, DbErr> {
        super::airway_change::check_change(self.db(), request, live).await
    }

    async fn plan_sample(
        &self,
        request: PlanSampleRequest,
    ) -> Result<PlannedSample, PlanSampleError> {
        super::airway_plan::plan_sample(self.db(), request).await
    }

    async fn compare_sample(
        &self,
        workspace_id: Uuid,
        preview_key: &str,
        pipeline: &str,
    ) -> Result<SampleComparison, String> {
        super::airway_plan::compare_sample(self.db(), workspace_id, preview_key, pipeline).await
    }

    async fn create_backfill_range(&self, range: CreateBackfillRange) -> Result<Uuid, DbErr> {
        backfill::create_backfill_range(
            self.db(),
            range.workspace_id,
            &range.pipeline_ref,
            range.from,
            range.to,
            range.granularity,
            range.concurrency,
            range.created_by,
            &range.resources,
        )
        .await
    }

    async fn list_backfill_ranges(
        &self,
        workspace_id: Uuid,
        pipeline_ref: &str,
    ) -> Result<Vec<BackfillRangeInfo>, DbErr> {
        backfill::list_backfill_ranges(self.db(), workspace_id, pipeline_ref).await
    }

    async fn range_coverage(
        &self,
        workspace_id: Uuid,
        range_id: Uuid,
    ) -> Result<CoverageReport, DbErr> {
        backfill::load_range_coverage(self.db(), workspace_id, range_id).await
    }
}
