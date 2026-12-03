//! What this surface opens a workspace through (domain S3-3, DOMAIN-DESIGN
//! §19.3): the document agent's run face and its config face, from one build,
//! so the agent the ask checks for and the agent the run reads come from the
//! same revision.
//!
//! A driven port this surface alone shapes. Its one production implementation
//! is `oxy-server`'s adapter over the workspace runtime
//! (`crates/server/src/surface_contexts/documents.rs`), so this crate never
//! names `oxy-workspace-runtime`.

use std::sync::Arc;

use agentic_runtime::platform::PlatformContext;
use async_trait::async_trait;
use entity::workspaces;
use oxy_config::workspace_source::WorkingCopySource;
use uuid::Uuid;

/// One workspace opened for a caller: the platform context an agent run takes,
/// and the workspace source the same context reads its config from.
pub struct DocumentWorkspace {
    pub platform: Arc<dyn PlatformContext>,
    pub source: Arc<dyn WorkingCopySource>,
}

/// Opens the workspace an org's document agent lives in.
#[async_trait]
pub trait DocumentWorkspaces: Send + Sync {
    /// `workspace` opened for `caller`, gated as a custom app's caller is, or
    /// the HTTP status the gate refused with.
    async fn open(
        &self,
        workspace: &workspaces::Model,
        caller: Uuid,
    ) -> Result<DocumentWorkspace, axum::http::StatusCode>;
}
