//! Per-workspace default-branch resolver.
//!
//! In `oxy-git` since domain S2-b (2026-12-03), out of `oxy-surface-core`: it
//! names only this crate, `entity` and the kernel, so moving it here took one
//! of app-core's `oxy-git` users with it (DOMAIN-DESIGN §21).
//!
//! The compile boundary serves Postgres-backed reads only when the
//! request is for the workspace's *default* branch (typically `main`,
//! sometimes `master` or a custom name). Non-default branches read
//! from FS — the IDE working copy is the freshest source by definition.
//!
//! The default branch is discovered from the local checkout via
//! `GitClient::get_default_branch` (which reads `refs/remotes/origin/HEAD`
//! under the hood). That's a sub-millisecond operation on a healthy clone
//! but still a syscall; we cache the result per-workspace with a small
//! TTL so the hybrid reader can call it on every request without cost.
//!
//! When the workspace is missing, its path is unset, or the lookup
//! errors, `resolve_default_branch` returns `None`. The hybrid reader
//! treats that as "I can't classify the branch — fall through to FS"
//! (`is_default_branch` returns `false` on `None`). Reading from FS
//! is the safer answer here: the branch-aware contract exists so
//! feature-branch users see their working-copy edits, and silently
//! serving the promoted main revision to a request that can't be
//! classified would violate that contract. The cache + GitClient
//! both fail to FS, never to stale Postgres.
//!
//! ## A process with no checkout
//!
//! A serve or worker pod has no `.git` to ask, so the git client can only
//! return its `"main"` guess there. Such a process reads
//! `workspaces.default_branch` instead — what the node holding the checkout
//! last saw `origin/HEAD` name, or what GitHub onboarding recorded. A node
//! that owns its files never reads the column: local git stays the authority
//! there, and each fresh lookup writes the column back when it has drifted
//! (see [`crate::workspace_repo_facts`]).
//!
//! `GIT_DEFAULT_BRANCH` still wins on both. The git client applies that
//! override before it looks at anything, so the stored branch is only read
//! when the override is unset — otherwise a fleet with the variable set
//! everywhere would classify the same `?branch=` differently by pod.

use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::RwLock;
use std::time::{Duration, Instant};

use crate::GitClient;
use crate::cli::repo::default_branch_override;
use sea_orm::{DatabaseConnection, EntityTrait};
use uuid::Uuid;

use crate::workspace_repo_facts::{record_from_checkout, stored_default_branch};

/// How long a per-workspace default-branch entry is reused before we
/// re-discover it from the git client. Short enough to pick up a
/// `git symbolic-ref` change inside a few seconds (rare op), long
/// enough that the typical request burst is one syscall amortised.
const CACHE_TTL: Duration = Duration::from_secs(60);

#[derive(Clone)]
struct CachedBranch {
    name: String,
    fetched_at: Instant,
}

static CACHE: OnceLock<RwLock<HashMap<Uuid, CachedBranch>>> = OnceLock::new();

fn cache() -> &'static RwLock<HashMap<Uuid, CachedBranch>> {
    CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

/// Returns the workspace's default branch name (e.g. `"main"`). `None`
/// when the workspace doesn't exist, has no path, or the git lookup
/// fails — caller should treat that as "use the safer fallback path."
pub async fn resolve_default_branch(db: &DatabaseConnection, workspace_id: Uuid) -> Option<String> {
    if let Some(hit) = read_cache(workspace_id) {
        return Some(hit);
    }

    let workspace_row = entity::workspaces::Entity::find_by_id(workspace_id)
        .one(db)
        .await
        .ok()
        .flatten()?;
    let path = workspace_row.path.as_deref()?;
    let workspace_path = std::path::Path::new(path);

    if !oxy_shared::workspace_fs_probe::process_owns_workspace_files()
        && default_branch_override().is_none()
        && let Some(stored) = stored_default_branch(&workspace_row)
    {
        write_cache(workspace_id, &stored);
        return Some(stored);
    }

    let client = crate::cli::CliGitClient::new();
    let branch = client.get_default_branch(workspace_path).await;
    if branch.is_empty() {
        return None;
    }
    record_from_checkout(db, &workspace_row, workspace_path, &branch).await;
    write_cache(workspace_id, &branch);
    Some(branch)
}

/// The default branch the Compile action gates on and ships HEAD of, or `None`
/// for a workspace with no repository at all.
///
/// Not the same question as [`resolve_default_branch`], which inherits the git
/// client's `"main"` fallback when the lookup fails — right for the compiled
/// reader, wrong here. The blank `Default` workspace every admin-created org
/// starts with has no `.git`, so that fallback sent it down the git path and
/// every Compile answered 409 "could not resolve HEAD commit on main": the
/// workspace could never pick up an edit. With no repository, Compile takes
/// the snapshot path meant for exactly this case.
pub async fn compile_default_branch(
    db: &DatabaseConnection,
    workspace_id: Uuid,
    workspace_path: &std::path::Path,
) -> Option<String> {
    if !crate::cli::CliGitClient::new().is_git_repo(workspace_path) {
        return None;
    }
    resolve_default_branch(db, workspace_id).await
}

fn read_cache(workspace_id: Uuid) -> Option<String> {
    let guard = cache().read().ok()?;
    let entry = guard.get(&workspace_id)?;
    if entry.fetched_at.elapsed() > CACHE_TTL {
        return None;
    }
    Some(entry.name.clone())
}

fn write_cache(workspace_id: Uuid, branch: &str) {
    if let Ok(mut guard) = cache().write() {
        guard.insert(
            workspace_id,
            CachedBranch {
                name: branch.to_string(),
                fetched_at: Instant::now(),
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::compile_default_branch;
    use sea_orm::DatabaseConnection;
    use uuid::Uuid;

    #[tokio::test]
    async fn a_workspace_with_no_repository_compiles_as_a_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        // No `.git`: answered before any DB read, so a disconnected handle is fine.
        let branch =
            compile_default_branch(&DatabaseConnection::default(), Uuid::new_v4(), dir.path())
                .await;
        assert_eq!(branch, None);
    }
}
