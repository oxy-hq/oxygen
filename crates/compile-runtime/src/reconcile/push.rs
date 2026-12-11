//! A GitHub `push` delivery: which workspaces it concerns, and a commit
//! compile for each.
//!
//! The receiver (`oxy-api-github`'s `webhook`, `POST /webhooks/github`, which
//! imports this module directly; the prelude's `compile_push` until decompose R1) verifies the
//! signature and hands the parsed payload here. Everything after that is the same path the periodic
//! check takes: the head is compared with what the workspace serves
//! ([`super::check::decide`]) and a compile is handed to the deduped enqueue,
//! so a delivery is never queued behind another compile, a duplicate delivery
//! queues nothing while the first is in flight or after it is ready, and a
//! commit that keeps failing backs off.
//!
//! **Same gate as the periodic check** ([`super::enabled`]). With it off a
//! delivery is read and dropped.
//!
//! What a push is matched on, in order:
//!
//! * a **branch**: `refs/heads/<name>`. A tag, a deletion, or a push with no
//!   usable `after` commit is ignored;
//! * the **repository**: the payload's `owner/name` against the workspace's
//!   github.com remote, ignoring case, as GitHub does;
//! * the **recorded default branch** (`workspaces.default_branch`). A
//!   workspace with none recorded cannot be matched and is left to the
//!   periodic check, which skips it too;
//! * the **subdirectory** (`workspaces.repo_subdir`), only to *narrow*: a
//!   workspace that lives below `analytics/` is skipped when the push lists
//!   its changed files and none is under `analytics/`. NULL means "the
//!   repository root" and also "nobody has recorded it", so it is never
//!   skipped on a path, and neither is a push whose file lists may be
//!   incomplete (see [`PushEvent::changed_paths`]).

use entity::workspaces::{self, WorkspaceStatus};
use sea_orm::sea_query::Expr;
use sea_orm::{ColumnTrait, DatabaseConnection, DbErr, EntityTrait, QueryFilter};
use uuid::Uuid;

use super::check::{Decision, compiled_state, decide};
use super::enqueue::{CompileEnqueue, enqueue_compile_deduped_as};
use crate::git::github_slug_of;
use crate::task_queue::OnQueue;

// The payload and the answer are the compile domain's (`oxy_compile::push`,
// domain wave S6), so the receiver names them without this crate; re-exported
// at their old paths.
pub use oxy_compile::push::{Handled, PushCommit, PushEvent, PushRepository};

/// Whether `push` concerns a workspace with these recorded facts. The row's
/// status is checked by the query, not here.
pub(super) fn concerns(
    push: &PushEvent,
    remote: &str,
    default_branch: Option<&str>,
    repo_subdir: Option<&str>,
) -> bool {
    let Some(branch) = push.branch() else {
        return false;
    };
    let Some((owner, repo)) = github_slug_of(remote) else {
        return false;
    };
    default_branch == Some(branch) && push.is_for(&owner, &repo) && push.touches(repo_subdir)
}

/// Act on one verified `push` delivery.
pub async fn handle(on: OnQueue<'_>, push: &PushEvent) -> Result<Handled, DbErr> {
    let db = on.db;
    let Some(branch) = push.branch() else {
        return Ok(Handled::Ignored("not a branch"));
    };
    let Some(head) = push.head() else {
        return Ok(Handled::Ignored(
            "the branch was deleted, or names no commit",
        ));
    };

    let rows = candidates(db, push, branch).await?;
    let mut matched = 0;
    let mut queued = 0;
    let mut failed: Option<DbErr> = None;
    for row in rows {
        let remote = row.git_remote_url.as_deref().unwrap_or_default();
        let subdir = row.repo_subdir.as_deref();
        if !concerns(push, remote, row.default_branch.as_deref(), subdir) {
            continue;
        }
        matched += 1;
        match compiled_state(db, &row, &head).await {
            Ok((promoted, ready)) => {
                if decide(&head, promoted.as_deref(), ready) == Decision::Compile {
                    queue(on, row.id, &head, branch).await;
                    queued += 1;
                }
            }
            Err(e) => {
                tracing::warn!(
                    target: "compile_reconcile", workspace_id = %row.id, error = %e,
                    "a push could not be compared with what the workspace serves"
                );
                failed.get_or_insert(e);
            }
        }
    }
    // Environments pinned to this branch follow it too, whether or not it is
    // a workspace's default. After the loop above, so a default-branch commit
    // already queued there is joined rather than compiled twice.
    match super::env_pins::on_branch_push(on, push, branch).await {
        Ok(pinned) => queued += pinned,
        Err(e) => {
            failed.get_or_insert(e);
        }
    }
    // One workspace's failure must not hide the others' compiles, but the
    // delivery still reports it, so it shows as failed in GitHub.
    match failed {
        Some(e) => Err(e),
        None => Ok(Handled::Matched { matched, queued }),
    }
}

/// Ready workspaces on `branch` whose remote mentions the pushed repository.
/// A coarse pre-filter in SQL; [`concerns`] decides.
async fn candidates(
    db: &DatabaseConnection,
    push: &PushEvent,
    branch: &str,
) -> Result<Vec<workspaces::Model>, DbErr> {
    // `strpos`, not `LIKE`: a repository name may contain `_`.
    let mentions = Expr::cust_with_values(
        "strpos(lower(git_remote_url), $1) > 0",
        [push.repository.full_name.to_ascii_lowercase()],
    );
    workspaces::Entity::find()
        .filter(workspaces::Column::Status.eq(WorkspaceStatus::Ready))
        .filter(workspaces::Column::GitRemoteUrl.is_not_null())
        .filter(workspaces::Column::DefaultBranch.eq(branch))
        .filter(mentions)
        .all(db)
        .await
}

async fn queue(on: OnQueue<'_>, workspace_id: Uuid, head: &str, branch: &str) {
    enqueue_compile_deduped_as(
        on,
        workspace_id,
        Some(head.to_string()),
        Some(branch.to_string()),
        "github push",
        // A pushed commit is new source, so a failure keeps the short retry
        // window rather than the exponential one a repeated head gets.
        CompileEnqueue {
            from_git: true,
            new_content: true,
        },
    )
    .await;
}

#[cfg(test)]
#[path = "push_tests.rs"]
mod tests;
