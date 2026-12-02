//! [`CompileTask`], the compile kind's payload: what a queued compile carries
//! (domain AC0a part 2, `internal-docs/task-spec-registry.md` step 2).
//!
//! A compile is a platform task, not an agentic one, so its fields belong
//! here, beside the worker that reads them, and not in `agentic-core`. Every
//! writer builds a [`CompileTask`] and stores it with [`CompileTask::to_spec`];
//! the host's compile dispatcher reads it back with [`CompileTask::from_spec`].
//! No executor spells `TaskSpec::Compile` or its fields any more, and of the
//! writers only the staff admin compile in `oxy-api-previews` does: that
//! surface may not name this crate (domain S6), so it moves when it queues
//! through a `CompileHost` port. What else names the variant is the shim
//! itself, exhaustive matches that enumerate every stored kind, and test
//! fixtures of old rows.
//!
//! The stored form does not change, in either direction. `TaskSpec::Compile`
//! stays in core as the deserialization shim, the payload goes through it both
//! ways (`agentic_core::task_payload`), and the fields below carry the shim's
//! keys and serde attributes one for one. So a row the previous build queued
//! decodes here, a row this build queues is one the previous build parses as
//! `TaskSpec::Compile`, and the raw SQL on `spec->>'type' | 'workspace_id' |
//! 'kind' | 'from_git'` (`reconcile`, the internal-jobs failure groups) reads
//! the same keys. `task_wire_tests.rs` pins each stored form both ways.

use std::path::PathBuf;

use agentic_core::delegation::TaskSpec;
use agentic_core::task_kind::TaskKind;
use agentic_core::task_payload::{PayloadError, TaskPayload};
use oxy_compile::RevisionKind;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::worker::CompileSpec;

#[inline]
fn is_false(b: &bool) -> bool {
    !*b
}

/// One queued compile: walk a workspace and write a compile-boundary revision
/// (optionally promoting `workspaces.current_revision_id`).
///
/// Field for field, and attribute for attribute, the stored `compile` task.
/// Reordering, renaming or re-attributing a field changes the stored bytes;
/// the wire tests fail first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompileTask {
    /// Workspace UUID whose source to compile.
    pub workspace_id: Uuid,
    /// Git SHA recorded on the revision. When `None`, the worker records the
    /// literal "local".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_sha: Option<String>,
    /// Optional branch name (e.g. `main`, `feature/x`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// When true AND the compile succeeds AND `kind == "main"`, atomically
    /// updates `workspaces.current_revision_id` inside the finalisation
    /// transaction.
    #[serde(default, skip_serializing_if = "is_false")]
    pub promote: bool,
    /// The revision kind (`main` when absent). Stored as the string
    /// [`RevisionKind::as_str`] spells, parsed at the worker
    /// ([`Self::worker_spec`]), so a value valid at enqueue and unknown after a
    /// downgrade fails the task loudly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// Required when `kind == "draft"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_user_id: Option<Uuid>,
    /// A commit compile: `git_sha` names a real commit and the worker fetches
    /// it from the workspace's remote instead of reading a working copy. Its
    /// run is stamped `compile_git` rather than `compile`, which is what
    /// selection keys on. Absent = false, so a row queued before this key
    /// existed is a working-copy compile, as it always was.
    #[serde(default, skip_serializing_if = "is_false")]
    pub from_git: bool,
}

impl TaskPayload for CompileTask {
    const KIND: TaskKind = TaskKind::COMPILE;
}

impl CompileTask {
    /// A compile of `workspace_id` as a `kind` revision, everything else unset.
    pub fn new(workspace_id: Uuid, kind: RevisionKind) -> Self {
        Self {
            workspace_id,
            git_sha: None,
            branch: None,
            promote: false,
            kind: Some(kind.as_str().to_string()),
            owner_user_id: None,
            from_git: false,
        }
    }

    /// The stored task for this compile.
    pub fn to_spec(&self) -> Result<TaskSpec, PayloadError> {
        TaskSpec::from_payload(self)
    }

    /// The compile a stored task carries. Refuses a task of another kind and a
    /// stored form that is not a compile's, so the dispatcher fails that task
    /// with the reason instead of running anything.
    pub fn from_spec(spec: &TaskSpec) -> Result<Self, PayloadError> {
        spec.decode()
    }

    /// What the worker drives for this compile, reading `workspace_path` (a
    /// commit compile passes an empty path: it reads no working copy).
    ///
    /// Refuses a revision kind this build does not know, and a draft without
    /// its owner. `asked_at` is left unset; the dispatcher fills it for a
    /// commit compile.
    pub fn worker_spec(self, workspace_path: PathBuf) -> Result<CompileSpec, String> {
        let kind = match self.kind.as_deref() {
            None => RevisionKind::Main,
            Some(s) => {
                RevisionKind::parse(s).ok_or_else(|| format!("unknown revision kind: {s}"))?
            }
        };
        if matches!(kind, RevisionKind::Draft) && self.owner_user_id.is_none() {
            return Err("draft revision requires owner_user_id".to_string());
        }
        Ok(CompileSpec {
            workspace_id: self.workspace_id,
            workspace_path,
            from_git: self.from_git,
            git_sha: self.git_sha,
            branch: self.branch,
            promote: self.promote,
            kind,
            owner_user_id: self.owner_user_id,
            asked_at: None,
        })
    }
}

#[cfg(test)]
#[path = "task_wire_tests.rs"]
mod wire_tests;
