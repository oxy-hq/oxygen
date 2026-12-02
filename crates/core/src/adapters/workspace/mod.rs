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
use oxy_shared::errors::OxyError;

/// `oxy_shared::state_dir`'s since domain S7-2; re-exported at its old path.
pub use oxy_shared::state_dir::workspace_root_path;

// The working copy `(workspace, branch)` resolves to: `oxy_git::workspace_path`'s
// since depth G3a (wave G).
use oxy_git::workspace_path::effective_workspace_path;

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
