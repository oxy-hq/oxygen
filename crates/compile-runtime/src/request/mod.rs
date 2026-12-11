//! One call to compile a branch or a commit of a workspace, for a caller with
//! a person waiting on the answer: [`compile`], with [`status`] beside it.
//!
//! Any pod can answer both. `compile` finds the commit, answers with a ready
//! revision of it when there is one, and otherwise queues the compile and
//! returns; the queued task does the work and `status` reports it. Nothing
//! here compiles in the request.
//!
//! **Where the commit comes from.** A branch is looked up on GitHub
//! ([`from_git`]) and compiled from the commit GitHub has, by whichever pod
//! claims the `compile_git` task: no worktree, nothing pulled first, and
//! uncommitted edits on some node's disk are not part of it. When GitHub
//! cannot serve the branch — it was never pushed, or the workspace has no
//! remote or no connection ([`NotFromGit`]) — only a working copy has it. A
//! process that owns working copies then compiles its own, as every branch
//! compile did before ([`working_copy`]); a process that owns none answers
//! [`Refusal::NeedsWorkingCopy`], naming the reason, and its route refuses
//! with it: nothing is sent on to a Factory.
//!
//! **Kinds.** `staging` is the only kind compiled here: a revision that is
//! never promoted, and that nothing reads unless it is pinned
//! (`internal-docs/compile-boundary.md` § "Staging revisions"). `main` is the
//! Compile button's and the periodic check's, and which branch it follows is
//! not this call's to decide; `draft` needs an owner and nothing queues one.
//!
//! This is not the path for an automatic trigger. Those go through
//! `enqueue_compile_deduped_as`, which backs off a commit that keeps failing;
//! a person asking again is the retry here.

mod enqueue_task;
mod from_git;
mod main_source;
mod working_copy;

use oxy_compile::RevisionKind;
use oxy_compile::request::CommitCompile;
use uuid::Uuid;

use crate::task_queue::OnQueue;

pub use main_source::main_source;
// The vocabulary and the status read are the compile domain's
// (`oxy_compile::{request, compile_status}`, domain wave S6), so a route names
// them without this crate; re-exported at their old paths.
pub use oxy_compile::compile_status::{CompileState, compile_task_in_flight, status};
pub use oxy_compile::request::{MainSource, NotFromGit, Refusal, Target};

use from_git::Unresolved;
use oxy_compile::compile_status;

/// One commit to compile, and where its files are read from.
struct Commit {
    git_sha: String,
    branch: Option<String>,
    /// Fetched from GitHub by the pod that claims the task, rather than read
    /// from the branch's worktree on this node.
    from_git: bool,
}

/// Compile `target` of `workspace` as `kind`, or answer with what already
/// exists: a ready revision of the commit is reused, and a compile already
/// queued or running is reported rather than doubled. Returns as soon as the
/// task is queued; [`status`] says how it went.
#[tracing::instrument(skip_all, fields(workspace_id = %workspace.id, kind = kind.as_str()))]
pub async fn compile(
    on: OnQueue<'_>,
    workspace: &entity::workspaces::Model,
    target: Target<'_>,
    kind: RevisionKind,
) -> Result<CompileState, Refusal> {
    supported(kind)?;
    let commit = resolve(workspace, target).await?;
    let (ws, sha) = (workspace.id, commit.git_sha.clone());

    if let Some(revision_id) = oxy_compile::find_reusable_revision(on.db, ws, kind, &sha).await? {
        return Ok(CompileState::ready(ws, sha, revision_id));
    }
    // One in flight already: answer with it rather than compiling twice.
    if let Some(latest) = compile_status::latest_for_sha(on.db, ws, &sha, kind).await?
        && latest.status == "compiling"
    {
        return Ok(compile_status::from_row(ws, sha, latest));
    }
    // Queued but not yet claimed has no revision row, so the check above cannot
    // see it; the queue can. Without this a second request before a worker
    // picks the first up compiles the same commit twice.
    if compile_task_in_flight(on.db, ws, &sha).await? {
        return Ok(CompileState::pending(ws, sha, None));
    }

    let task_id = enqueue(on, ws, &commit, kind).await?;
    tracing::info!(
        %task_id,
        git_sha = %sha,
        branch = ?commit.branch,
        from_git = commit.from_git,
        "compile request: queued"
    );
    Ok(CompileState::pending(ws, sha, Some(task_id)))
}

/// The kinds this call compiles. See the module docs for why the other two
/// are refused rather than passed through.
fn supported(kind: RevisionKind) -> Result<(), Refusal> {
    match kind {
        RevisionKind::Staging => Ok(()),
        RevisionKind::Main | RevisionKind::Draft => Err(Refusal::UnsupportedKind(kind.as_str())),
    }
}

/// Where `branch` points now, without queueing anything: the commit
/// [`compile`] would compile for `Target::Branch(branch)`, or the same
/// [`Refusal`] it would answer. For a caller that must validate a branch name
/// before it writes anything that names it (`crate::reconcile::env_pins`).
pub async fn resolve_branch(
    workspace: &entity::workspaces::Model,
    branch: &str,
) -> Result<String, Refusal> {
    Ok(resolve(workspace, Target::Branch(branch)).await?.git_sha)
}

async fn resolve(
    workspace: &entity::workspaces::Model,
    target: Target<'_>,
) -> Result<Commit, Refusal> {
    let branch = match target {
        Target::Branch(branch) => branch.trim(),
        Target::Commit(sha) => {
            return Ok(Commit {
                git_sha: crate::git::commit_sha(Some(sha))
                    .map_err(|e| Refusal::NotACommit(e.to_string()))?,
                branch: None,
                from_git: true,
            });
        }
    };
    // "Compile the current branch" from a detached workspace: there is no
    // branch whose head could be compiled, which is a state to fix, not a bad
    // name.
    if let Some(detached) = oxy_git::detached_label_refusal(branch) {
        return Err(Refusal::Conflict(detached.to_string()));
    }
    oxy_git::cli::branch::validate_branch_name(branch)
        .map_err(|e| Refusal::InvalidBranch(e.to_string()))?;

    let (git_sha, from_git) = match from_git::branch_head(workspace, branch).await {
        Ok(sha) => (sha, true),
        Err(Unresolved::Unavailable(message)) => {
            return Err(Refusal::GitHubUnavailable {
                branch: branch.to_string(),
                message,
            });
        }
        Err(Unresolved::NotFromGit(why)) => {
            if !oxy_shared::workspace_fs_probe::process_owns_workspace_files() {
                return Err(Refusal::NeedsWorkingCopy {
                    branch: branch.to_string(),
                    why,
                });
            }
            (
                working_copy::branch_head(workspace, branch, &why).await?,
                false,
            )
        }
    };
    Ok(Commit {
        git_sha,
        branch: Some(branch.to_string()),
        from_git,
    })
}

/// Queue the compile. `promote` is `false` whatever is asked: the only kind
/// compiled here is one that must never become what the workspace serves.
async fn enqueue(
    on: OnQueue<'_>,
    workspace_id: Uuid,
    commit: &Commit,
    kind: RevisionKind,
) -> Result<String, Refusal> {
    const PROMOTE: bool = false;
    let branch = commit.branch.as_deref();
    let compile = CommitCompile {
        git_sha: &commit.git_sha,
        branch,
        kind,
        promote: PROMOTE,
    };
    if commit.from_git {
        return Ok(crate::git::enqueue(on, workspace_id, compile).await?);
    }
    let branch = branch.ok_or_else(|| Refusal::internal("a working-copy compile has no branch"))?;
    enqueue_task::enqueue_compile_task(on, workspace_id, branch, compile)
        .await
        .map_err(|(_, message)| Refusal::Internal(message))
}
