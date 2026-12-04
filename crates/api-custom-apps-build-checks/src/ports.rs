//! The driven port the promote checks open the app's own workspace through
//! (domain S3-7, CA-a): the advisory notes ask the workspace's default model,
//! so all they need is its [`ModelResolver`]. `oxy-server` implements it over
//! the workspace runtime (`surface_contexts::build_checks`), so this crate
//! does not name `oxy-workspace-runtime`.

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

/// Opens an app's own workspace for the advisory notes.
#[async_trait]
pub trait BuildChecksWorkspaces: Send + Sync {
    /// `workspace_id`'s workspace, or `None` when it cannot be loaded on this
    /// node.
    async fn open(&self, db: &DatabaseConnection, workspace_id: Uuid) -> Option<OpenedWorkspace>;
}
