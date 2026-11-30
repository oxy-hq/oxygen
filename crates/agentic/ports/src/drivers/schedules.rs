//! [`ScheduleFire`]: firing a schedule, the half of `agentic_pipeline::scheduler`
//! that starts runs. The schedule CRUD is `agentic_runtime::schedules`'.

use std::sync::Arc;

use agentic_runtime::schedules::ScheduleError;
use async_trait::async_trait;
use uuid::Uuid;

use crate::platform::PlatformContext;
use crate::schedule_fire::{BackfillRequest, BackfillResult};

/// Fire a schedule now, or once per cron occurrence over a window.
#[async_trait]
pub trait ScheduleFire: Send + Sync {
    /// `scheduler::run_schedule_now`: the run's id, or the in-flight run's.
    async fn run_now(
        &self,
        platform: Arc<dyn PlatformContext>,
        workspace_id: Uuid,
        schedule_id: &str,
    ) -> Result<String, ScheduleError>;

    /// `scheduler::backfill_schedule`.
    async fn backfill(
        &self,
        platform: Arc<dyn PlatformContext>,
        workspace_id: Uuid,
        schedule_id: &str,
        request: BackfillRequest,
    ) -> Result<BackfillResult, ScheduleError>;
}
