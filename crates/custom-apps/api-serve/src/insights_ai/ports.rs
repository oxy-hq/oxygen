//! The driven port the session insights open an app's own workspace through:
//! the notes, digests and answers ask the workspace's default model, so all
//! they need is its `ModelResolver`. `oxy-server` implements it over the
//! workspace runtime (`surface_contexts::session_insights`), so this crate does
//! not name `oxy-workspace-runtime`, as the promote checks' notes do
//! (`oxy_api_custom_apps_build_checks::ports`).

use std::sync::Arc;

use agentic_core::llm::ModelResolver;
use async_trait::async_trait;
use sea_orm::DatabaseConnection;
use uuid::Uuid;

/// An app's workspace, opened for its model.
pub struct OpenedWorkspace {
    /// What resolves the workspace's models.
    pub models: Arc<dyn ModelResolver>,
    /// The id the opened context reports for the workspace.
    pub workspace_id: Uuid,
}

/// Opens an app's own workspace for the session insights.
#[async_trait]
pub trait InsightsWorkspaces: Send + Sync {
    /// `workspace_id`'s workspace, or `None` when it cannot be loaded on this
    /// node.
    async fn open(&self, db: &DatabaseConnection, workspace_id: Uuid) -> Option<OpenedWorkspace>;
}
