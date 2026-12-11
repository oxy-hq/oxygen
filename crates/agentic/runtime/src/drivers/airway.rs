//! [`AirwayRuns`]: the airway driver port.

use std::sync::Arc;

use crate::airway_request::StartAirwayRequest;
use crate::worker::ExecutingTask;
use agentic_core::airconductor::TaskScope;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sea_orm::DbErr;
use uuid::Uuid;

use crate::airway::backfill::{BackfillRangeInfo, ChunkGranularity, CoverageReport};
use crate::airway::change_check::{ChangeCheck, ChangeCheckRequest, LiveColumnReads};
use crate::airway::preview::{
    PlanSampleError, PlanSampleRequest, PlannedSample, PreviewSampleRequest, SampleComparison,
};
use crate::airway::reset::{ClearedCursors, CursorScope, ResetCursorsError, ResetSchemaError};
use crate::airway::{AirwayLease, AirwayRunError, AirwayRunSummary};
use crate::platform::PlatformContext;

/// `agentic_pipeline::airway_run::start_airway_run`'s arguments.
pub struct StartAirway {
    pub platform: Arc<dyn PlatformContext>,
    pub request: StartAirwayRequest,
    pub scope: TaskScope,
    pub workspace_id: Uuid,
}

/// `agentic_pipeline::backfill::create_backfill_range`'s arguments.
pub struct CreateBackfillRange {
    pub workspace_id: Uuid,
    pub pipeline_ref: String,
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    pub granularity: ChunkGranularity,
    pub concurrency: i32,
    pub created_by: Option<Uuid>,
    pub resources: Vec<String>,
}

/// Start and submit airway runs, and the operations a transport makes on a
/// pipeline: its leases, its two resets, its backfill ranges, and a preview's
/// sample and change check.
#[async_trait]
pub trait AirwayRuns: Send + Sync {
    /// `start_airway_run`: seed a run (no admission, no coalescing).
    async fn start(&self, start: StartAirway) -> Result<String, AirwayRunError>;

    /// `airway_request::submit_airway_run`: an interactive submit, which
    /// coalesces onto a queued run and may ask for a compile.
    async fn submit(
        &self,
        platform: Arc<dyn PlatformContext>,
        request: StartAirwayRequest,
        workspace_id: Uuid,
    ) -> Result<String, AirwayRunError>;

    /// `list_airway_runs`.
    async fn list_runs(
        &self,
        workspace_id: Uuid,
        pipeline_ref: &str,
        limit: u64,
    ) -> Result<Vec<AirwayRunSummary>, AirwayRunError>;

    /// `release_airway_lease_if_unclaimed`: best effort, logs its failure.
    async fn release_if_unclaimed(&self, run_id: &str);

    /// `release_airway_lease_scoped`: rows removed.
    async fn release_scoped(
        &self,
        workspace_id: Uuid,
        pipeline_name: &str,
        run_id: &str,
    ) -> Result<u64, DbErr>;

    /// `force_release_airway_lease`: rows removed.
    async fn force_release(&self, workspace_id: Uuid, pipeline_name: &str) -> Result<u64, DbErr>;

    /// `list_airway_leases`, as [`AirwayLease`] rows.
    async fn list_leases(&self, workspace_id: Uuid) -> Result<Vec<AirwayLease>, DbErr>;

    /// `PipelineTaskExecutor::reset_airway_cursors`.
    async fn reset_cursors(
        &self,
        platform: Arc<dyn PlatformContext>,
        pipeline_ref: &str,
        scope: &CursorScope,
        force: bool,
    ) -> Result<ClearedCursors, ResetCursorsError>;

    /// `PipelineTaskExecutor::airway_resource_cursors`: the resources holding
    /// a cursor.
    async fn resource_cursors(
        &self,
        platform: Arc<dyn PlatformContext>,
        pipeline_ref: &str,
    ) -> Result<Vec<String>, ResetCursorsError>;

    /// `PipelineTaskExecutor::reset_airway_schema`: the tables dropped.
    async fn reset_schema(
        &self,
        platform: Arc<dyn PlatformContext>,
        pipeline_ref: &str,
    ) -> Result<Vec<String>, ResetSchemaError>;

    /// `PipelineTaskExecutor::execute_airway_preview_sample`, on the preview's
    /// own platform.
    async fn preview_sample(
        &self,
        platform: Arc<dyn PlatformContext>,
        run_id: &str,
        pipeline_ref: &str,
        sample: &PreviewSampleRequest,
    ) -> Result<ExecutingTask, String>;

    /// `schema_compat::change::check_changes`: a workspace preview's change
    /// check, one answer per change in order. `live` reads the live columns
    /// an edited pipeline is checked for drift against.
    async fn check_change(
        &self,
        request: ChangeCheckRequest,
        live: &dyn LiveColumnReads,
    ) -> Result<Vec<ChangeCheck>, DbErr>;

    /// `preview::plan::plan_sample`: what a preview's sample of a branch's
    /// pipeline runs, or why the rules refuse it, at submit.
    async fn plan_sample(
        &self,
        request: PlanSampleRequest,
    ) -> Result<PlannedSample, PlanSampleError>;

    /// `preview::compare::compare_sample`: the sample of `pipeline` in
    /// preview `preview_key`, its stored schema compared with production's.
    async fn compare_sample(
        &self,
        workspace_id: Uuid,
        preview_key: &str,
        pipeline: &str,
    ) -> Result<SampleComparison, String>;

    /// `backfill::create_backfill_range`: the new range's id.
    async fn create_backfill_range(&self, range: CreateBackfillRange) -> Result<Uuid, DbErr>;

    /// `backfill::list_backfill_ranges`.
    async fn list_backfill_ranges(
        &self,
        workspace_id: Uuid,
        pipeline_ref: &str,
    ) -> Result<Vec<BackfillRangeInfo>, DbErr>;

    /// `backfill::load_range_coverage`.
    async fn range_coverage(
        &self,
        workspace_id: Uuid,
        range_id: Uuid,
    ) -> Result<CoverageReport, DbErr>;
}
