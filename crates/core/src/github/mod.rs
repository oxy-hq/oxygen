// The GitHub REST client moved to `oxy_git::github` in depth G0d (wave G,
// G-DESIGN F7); its modules are re-exported here at their old paths for one
// release. `GitHubEnv` stays here, and token resolution moved down in depth
// G3a (F7 option A); its no-connection forms are wrappers below.
pub use oxy_git::github::{app_auth, branch_head, client, default_branch, tarball, types};
pub mod auth;

pub use app_auth::*;
pub use auth::*;
pub use branch_head::BranchHeadError;
pub use client::*;
pub use default_branch::DefaultBranchError;
pub use tarball::{TarballError, transport_error};
pub use types::*;

use oxy_git::cli::CliGitClient;
use oxy_shared::errors::OxyError;

/// Construct the default git client.
///
/// All call sites that previously used `GitOperations` should migrate to
/// this factory, then to an injected `GitClient` from app state.
pub fn default_git_client() -> CliGitClient {
    CliGitClient::new()
}

pub use oxy_git::github::workspace_token::{
    github_token_for_namespace, no_git_connection_error, token_lookup_needs_database,
    unlinked_remote_failure,
};

/// Resolve an optional GitHub token for a workspace, with no requesting user.
/// [`oxy_git::github::workspace_token::github_token_for_workspace`] over the
/// platform connection, opened only when the lookup reads the database.
pub async fn github_token_for_workspace(
    workspace: &entity::workspaces::Model,
) -> Result<Option<String>, OxyError> {
    github_token_for_workspace_as_user(workspace, None).await
}

/// [`oxy_git::github::workspace_token::github_token_for_workspace_as_user`]
/// over the platform connection, opened only when the lookup reads the
/// database (see [`token_lookup_needs_database`]); its docs carry the
/// resolution order.
pub async fn github_token_for_workspace_as_user(
    workspace: &entity::workspaces::Model,
    user_id: Option<uuid::Uuid>,
) -> Result<Option<String>, OxyError> {
    if !token_lookup_needs_database(workspace, user_id) {
        return Ok(None);
    }
    let db = crate::database::client::establish_connection().await?;
    oxy_git::github::workspace_token::github_token_for_workspace_as_user(&db, workspace, user_id)
        .await
}

/// [`oxy_git::github::workspace_token::require_github_token_for_workspace`]
/// over the platform connection: a token, or the error naming the missing
/// connection.
pub async fn require_github_token_for_workspace(
    workspace: &entity::workspaces::Model,
    user_id: Option<uuid::Uuid>,
) -> Result<String, OxyError> {
    github_token_for_workspace_as_user(workspace, user_id)
        .await?
        .ok_or_else(|| no_git_connection_error(workspace))
}
