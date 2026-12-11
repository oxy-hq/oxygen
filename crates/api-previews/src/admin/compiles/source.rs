//! Where an operator-requested compile reads the workspace from.

use agentic_core::run_queue::RunQueue;
use axum::http::StatusCode;
use axum::response::Response;
use sea_orm::{DatabaseConnection, DatabaseTransaction, EntityTrait};
use serde::Deserialize;
use uuid::Uuid;

use super::{error_body, insert_run_and_enqueue_compile};
use oxy_compile::CompileHost;
use oxy_compile::request::{CommitCompile, MainSource, Refusal};

/// `source` on `POST /admin/compiles/run`.
#[derive(Deserialize, Debug, Default, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CompileSource {
    /// The working copy, on the node that holds one. What this route has
    /// always done, and still the default: `git_sha` is only a label.
    #[default]
    WorkingCopy,
    /// The commit `git_sha` names, fetched from the workspace's GitHub
    /// remote. Any pod can run it, and `git_sha` must be a full commit id.
    Git,
}

/// Where an operator's compile is queued: the platform database, the
/// compile host `oxy-server` wires (the compile runtime behind its ports,
/// domain wave S6), and the kernel `RunQueue` a working-copy compile is
/// written through (ac1f-5).
#[derive(Clone, Copy)]
pub struct CompileVia<'a> {
    pub db: &'a DatabaseConnection,
    pub host: &'a CompileHost,
    pub run_queue: &'a dyn RunQueue<DatabaseTransaction>,
}

/// Enqueue the compile `source` asks for. Returns the task id.
///
/// A `git` request that can never succeed — no remote, not a commit — is
/// answered here with a 400 rather than queued to fail: there is an operator
/// waiting on the response. Whether GitHub has the commit is only known once a
/// worker asks, and is reported on the task.
///
/// `owns_working_copy`: whether this process can claim a working-copy compile
/// (`process_can_compile()`); only the handler reads the real value.
pub(super) async fn enqueue(
    via: CompileVia<'_>,
    source: CompileSource,
    workspace_id: Uuid,
    git_sha: Option<String>,
    branch: Option<String>,
    promote: bool,
    owns_working_copy: bool,
) -> Result<String, Response> {
    let CompileVia { db, host, .. } = via;
    match source {
        CompileSource::WorkingCopy => enqueue_main(
            via,
            workspace_id,
            git_sha,
            branch,
            promote,
            owns_working_copy,
        )
        .await
        .map_err(refusal_response),
        CompileSource::Git => {
            let commands = host.commands();
            let sha = commands
                .validate_commit_compile(db, workspace_id, git_sha.as_deref())
                .await
                .map_err(|e| error_body(StatusCode::BAD_REQUEST, e.code, Some(e.message)))?;
            let commit = CommitCompile {
                git_sha: &sha,
                branch: branch.as_deref(),
                kind: oxy_compile::RevisionKind::Main,
                promote,
            };
            commands
                .enqueue_commit_compile(db, workspace_id, commit)
                .await
                .map_err(|e| refusal_response(e.into()))
        }
    }
}

/// Queue a compile of `main` from wherever this process can have it compiled:
/// the commit GitHub has at the branch head (any pod claims it), else this
/// process's working copy, else a [`Refusal`] — never a working-copy compile no
/// node here can claim, which would sit `queued` forever (INC-164).
///
/// `git_sha` is only a label for a working-copy compile and is ignored when
/// GitHub answers: the commit compiled is the one GitHub reports for the branch.
pub async fn enqueue_main(
    via: CompileVia<'_>,
    workspace_id: Uuid,
    git_sha: Option<String>,
    branch: Option<String>,
    promote: bool,
    owns_working_copy: bool,
) -> Result<String, Refusal> {
    let CompileVia { db, host, .. } = via;
    let workspace = entity::workspaces::Entity::find_by_id(workspace_id)
        .one(db)
        .await?
        .ok_or_else(|| Refusal::Internal(format!("workspace {workspace_id} not found")))?;
    let commands = host.commands();
    match commands
        .main_source(&workspace, branch.as_deref(), owns_working_copy)
        .await?
    {
        MainSource::Git { git_sha, branch } => {
            let commit = CommitCompile {
                git_sha: &git_sha,
                branch: Some(&branch),
                kind: oxy_compile::RevisionKind::Main,
                promote,
            };
            Ok(commands
                .enqueue_commit_compile(db, workspace_id, commit)
                .await?)
        }
        MainSource::WorkingCopy => {
            Ok(insert_run_and_enqueue_compile(via, workspace_id, git_sha, branch, promote).await?)
        }
    }
}

/// The operator-facing HTTP answer for a refusal.
pub(super) fn refusal_response(refusal: Refusal) -> Response {
    let code = match &refusal {
        Refusal::NeedsWorkingCopy { .. } => "needs_working_copy",
        Refusal::GitHubUnavailable { .. } => "github_unavailable",
        Refusal::InvalidBranch(_) => "invalid_branch",
        Refusal::Conflict(_) => "conflict",
        Refusal::Internal(_) => {
            tracing::error!(%refusal, "admin/compiles: enqueue failed");
            "enqueue_failed"
        }
        _ => "refused",
    };
    error_body(refusal.status(), code, Some(refusal.to_string()))
}

#[cfg(test)]
mod tests {
    use super::CompileSource;

    #[derive(serde::Deserialize)]
    struct Body {
        #[serde(default)]
        source: CompileSource,
    }

    #[test]
    fn a_request_that_names_no_source_compiles_the_working_copy() {
        let body: Body = serde_json::from_str("{}").unwrap();
        assert_eq!(body.source, CompileSource::WorkingCopy);
    }

    #[test]
    fn git_is_opt_in_by_name() {
        let body: Body = serde_json::from_str(r#"{"source":"git"}"#).unwrap();
        assert_eq!(body.source, CompileSource::Git);
        assert!(serde_json::from_str::<Body>(r#"{"source":"github"}"#).is_err());
    }
}
