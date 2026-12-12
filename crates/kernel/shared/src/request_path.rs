//! The path parameters a workspace route is mounted under, shared by the
//! workspace middleware and the handlers behind it.
//!
//! In the kernel since domain S3 B2 (out of
//! `oxy_workspace_runtime::request::workspace_context`, which re-exports it), so
//! a surface takes `Path<WorkspacePath>` without naming the workspace runtime.

use uuid::Uuid;

/// `/{workspace_id}/…`.
#[derive(serde::Deserialize)]
pub struct WorkspacePath {
    pub workspace_id: Uuid,
}
