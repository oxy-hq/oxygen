//! The host port a workspace anomaly scan runs through.
//!
//! Moved down from `agentic_pipeline::platform` (depth E6), which re-exports
//! it, so the workspace runtime implements it without depending on the facade.

use async_trait::async_trait;

/// Port for running a workspace anomaly scan for one granularity tier.
///
/// Implemented by `OxyProjectContext` in `oxy-workspace-runtime`. The default impl
/// returns `None` so test fakes and non-Oxy adapters compile unchanged.
#[async_trait]
pub trait MonitorScanPort: Send + Sync {
    /// Run monitors matching `granularity` ("day" | "week" | "month"),
    /// persist anomaly rows, and return a brief audit summary.
    async fn run_monitor_scan(
        &self,
        db: &sea_orm::DatabaseConnection,
        workspace_id: uuid::Uuid,
        granularity: &str,
    ) -> Result<String, String>;
}
