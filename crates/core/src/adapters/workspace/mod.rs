/// Background workspace managers (depth G4a).
pub mod background;
pub mod builder;
/// The workspace-manager extractors and their rejection (depth G4b).
pub mod extract;
pub mod manager;
/// The workspace ports' implementations (depth G4a).
pub mod source;

pub use source::OxyWorkspaceOpener;

use std::path::PathBuf;

use sea_orm::EntityTrait;
use uuid::Uuid;

use crate::config::resolve_local_workspace_path;
use crate::database::client::establish_connection;
use crate::state_dir::get_state_dir;
use oxy_shared::errors::OxyError;

/// Canonical on-disk root for a workspace: `<state_dir>/workspaces/<workspace_id>`.
///
/// Single generation point for a workspace's filesystem location. The value is
/// stored in `workspaces.path` at registration time; no other code should
/// synthesize this path.
pub fn workspace_root_path(workspace_id: Uuid) -> PathBuf {
    get_state_dir()
        .join("workspaces")
        .join(workspace_id.to_string())
}

/// The working copy `(workspace, branch)` resolves to. Moved to
/// `oxy_git::workspace_path` in depth G3a (wave G); re-exported here for one
/// release.
pub use oxy_git::workspace_path::effective_workspace_path;

pub async fn resolve_workspace_path(workspace_id: Uuid) -> Result<PathBuf, OxyError> {
    if workspace_id.is_nil() {
        // The nil workspace is local mode by definition; it always owns its files.
        return resolve_local_workspace_path().map_err(|e| {
            OxyError::ConfigurationError(format!("Failed to resolve local project path: {}", e))
        });
    }

    let conn = establish_connection().await?;
    let workspace = entity::prelude::Workspaces::find_by_id(workspace_id)
        .one(&conn)
        .await
        .map_err(|e| OxyError::DBError(e.to_string()))?
        .ok_or_else(|| OxyError::DBError(format!("Workspace {} not found", workspace_id)))?;

    effective_workspace_path(&workspace, None).await
}
