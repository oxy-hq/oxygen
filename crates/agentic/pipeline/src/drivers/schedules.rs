//! `ScheduleFire` over `crate::scheduler`'s two fire paths.

use std::sync::Arc;

use agentic_runtime::drivers::ScheduleFire;
use agentic_runtime::schedule_fire::{BackfillRequest, BackfillResult};
use agentic_runtime::schedules::ScheduleError;
use async_trait::async_trait;
use uuid::Uuid;

use super::PipelineDrivers;
use crate::platform::{PlatformContext, workspace_of};
use crate::scheduler;

#[async_trait]
impl ScheduleFire for PipelineDrivers {
    async fn run_now(
        &self,
        platform: Arc<dyn PlatformContext>,
        workspace_id: Uuid,
        schedule_id: &str,
    ) -> Result<String, ScheduleError> {
        let workspace = workspace_of(&platform);
        scheduler::run_schedule_now(self.db(), workspace_id, workspace.as_ref(), schedule_id).await
    }

    async fn backfill(
        &self,
        platform: Arc<dyn PlatformContext>,
        workspace_id: Uuid,
        schedule_id: &str,
        request: BackfillRequest,
    ) -> Result<BackfillResult, ScheduleError> {
        let workspace = workspace_of(&platform);
        scheduler::backfill_schedule(
            self.db(),
            workspace_id,
            workspace.as_ref(),
            schedule_id,
            request,
        )
        .await
    }
}
