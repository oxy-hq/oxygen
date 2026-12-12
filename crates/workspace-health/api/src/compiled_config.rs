//! The adapter for `oxy_workspace_health::ports::CompiledConfigReader`: the
//! compiled `config.yml` read, through the `oxy_compile::CompiledRevisions`
//! port `oxy-server` hands the executor (domain S2-f). It is built beside the
//! live runners in [`crate::run_eval_pass_single`], the one place an eval pass
//! is assembled.

use async_trait::async_trait;
use oxy_workspace_health::ports::CompiledConfigReader;
use sea_orm::DbErr;
use serde_json::Value;
use uuid::Uuid;

/// Reads the promoted revision's merged `config.yml`, the read the smoke
/// config resolution made directly before it became a port.
pub struct RevisionsCompiledConfig<'a>(pub &'a dyn oxy_compile::CompiledRevisions);

#[async_trait]
impl CompiledConfigReader for RevisionsCompiledConfig<'_> {
    async fn workspace_config(&self, workspace_id: Uuid) -> Result<Option<Value>, DbErr> {
        self.0.resolve_workspace_config(workspace_id, None).await
    }
}
