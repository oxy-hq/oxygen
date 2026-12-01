//! Where the compile of one commit stands: the status read beside the
//! branch compile a person waits on ([`crate::request::CompileCommands::compile`],
//! `oxy-compile-runtime`'s `request::compile`). Postgres only, so any pod
//! answers it, and a route reads it without the crate that runs a compile
//! (moved here from `oxy_compile_runtime::request::status`, domain wave S6).

use crate::{FileFailure, RevisionKind};
use sea_orm::{
    ColumnTrait, ConnectionTrait, DatabaseBackend, DatabaseConnection, DbErr, EntityTrait,
    QueryFilter, QueryOrder, Statement,
};
use serde::Serialize;
use uuid::Uuid;

/// The answer of a branch compile (`oxy-compile-runtime`'s `request::compile`)
/// and of [`status`], and the body of the
/// two `/compile/staging` routes. `revision_id` is set exactly when `status`
/// is `ready`: that id is what a caller pins.
#[derive(Serialize, Debug, PartialEq, Eq)]
pub struct CompileState {
    pub workspace_id: Uuid,
    pub git_sha: String,
    /// `ready` | `compiling` | `pending` (queued, no revision row yet) |
    /// `stale` (a ready revision this server won't reuse; ask again once) |
    /// `failed`.
    pub status: String,
    pub revision_id: Option<Uuid>,
    /// The enqueued compile task, when this call enqueued one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The per-file failures of a `failed` revision, structured: the same
    /// `{path, kind, message}` objects `oxy compile --json` printed, read back
    /// from the row's `error_summary`. `error` carries the same summary as a
    /// string, as it always has. Empty (and absent) for every other status, and
    /// for a compile that failed before it wrote a revision.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub failures: Vec<FileFailure>,
    /// The revision row's counts, when the answer read the row (a `failed` or
    /// `compiling` one). Absent otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_count_seen: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_count_compiled: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_count_failed: Option<u32>,
}

impl CompileState {
    /// A ready revision of the commit: what a caller pins.
    pub fn ready(workspace_id: Uuid, git_sha: String, revision_id: Uuid) -> Self {
        Self {
            revision_id: Some(revision_id),
            ..Self::bare(workspace_id, git_sha, "ready")
        }
    }

    /// Queued (`task_id` when this call queued it), with no revision row yet.
    pub fn pending(workspace_id: Uuid, git_sha: String, task_id: Option<String>) -> Self {
        Self {
            task_id,
            ..Self::bare(workspace_id, git_sha, "pending")
        }
    }

    fn failed(workspace_id: Uuid, git_sha: String, error: String) -> Self {
        Self {
            error: Some(error),
            ..Self::bare(workspace_id, git_sha, "failed")
        }
    }

    fn bare(workspace_id: Uuid, git_sha: String, status: &str) -> Self {
        Self {
            workspace_id,
            git_sha,
            status: status.into(),
            revision_id: None,
            task_id: None,
            error: None,
            failures: Vec::new(),
            file_count_seen: None,
            file_count_compiled: None,
            file_count_failed: None,
        }
    }

    /// The row's counts, and its per-file failures when it recorded any.
    fn with_row(mut self, row: &entity::revisions::Model) -> Self {
        self.file_count_seen = u32::try_from(row.file_count_seen).ok();
        self.file_count_compiled = u32::try_from(row.file_count_compiled).ok();
        self.file_count_failed = u32::try_from(row.file_count_failed).ok();
        self.failures = failures_of(row.error_summary.as_ref());
        self
    }
}

/// The `failures` array of a revision's `error_summary` (`{"failures": [...]}`,
/// written by `oxy_compile::writer`). Anything else there — a superseded row's
/// `{"superseded_by", "reason"}`, or an entry this build cannot read — is no
/// failure list, and reads as none rather than failing the status read.
fn failures_of(summary: Option<&serde_json::Value>) -> Vec<FileFailure> {
    summary
        .and_then(|v| v.get("failures"))
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default()
}

/// Where the compile of `git_sha` as `kind` stands.
///
/// A ready revision the caller may reuse answers first. Otherwise the newest
/// revision row of the commit says what happened to it. With no row at all the
/// queue is asked: a compile that failed before it wrote a revision — the
/// commit could not be fetched, the tree was refused — is `failed` with the
/// task's reason (`compiling` for the moment its run is still writing that
/// reason), and anything else is `pending`.
pub async fn status(
    db: &DatabaseConnection,
    workspace_id: Uuid,
    git_sha: &str,
    kind: RevisionKind,
) -> Result<CompileState, DbErr> {
    let git_sha = git_sha.to_string();
    if let Some(revision_id) =
        crate::find_reusable_revision(db, workspace_id, kind, &git_sha).await?
    {
        return Ok(CompileState::ready(workspace_id, git_sha, revision_id));
    }
    if let Some(row) = latest_for_sha(db, workspace_id, &git_sha, kind).await? {
        // A row that is not compiling is the outcome of an EARLIER compile. When a
        // compile of the commit is queued or claimed now (a re-run after a failure,
        // a recompile after a deploy), that row says nothing about it: until the
        // worker writes the new row, the commit is pending. Without this a caller
        // polling after its own re-POST reads the old `failed` as the new outcome.
        if row.status != "compiling" && compile_task_in_flight(db, workspace_id, &git_sha).await? {
            return Ok(CompileState::pending(workspace_id, git_sha, None));
        }
        return Ok(from_row(workspace_id, git_sha, row));
    }
    Ok(
        match failed_before_a_revision(db, workspace_id, &git_sha, kind).await? {
            Outcome::Failed(error) => CompileState::failed(workspace_id, git_sha, error),
            // Not `pending`: a preview reads `pending` with nothing in flight as
            // `stale` and offers a refresh that recompiles a failed commit.
            Outcome::Settling => CompileState::bare(workspace_id, git_sha, "compiling"),
            Outcome::None => CompileState::pending(workspace_id, git_sha, None),
        },
    )
}

/// What the queue says about a commit that has no revision row.
#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    /// The newest compile task failed, with its reason.
    Failed(String),
    /// It failed, but its run is still recording why: still in progress.
    Settling,
    /// Nothing failed: queued, running or never asked for.
    None,
}

/// Whether a compile of `git_sha` for this workspace is queued or running on the
/// task queue — the one state `revisions` cannot show, because a compile writes
/// its revision row only once a worker has claimed it. Any kind counts: a main
/// compile of the commit in flight will leave a revision a staging one reuses.
pub async fn compile_task_in_flight(
    db: &DatabaseConnection,
    workspace_id: Uuid,
    git_sha: &str,
) -> Result<bool, DbErr> {
    let row = db
        .query_one_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT 1 FROM agentic_task_queue \
             WHERE queue_status IN ('queued', 'claimed') \
               AND spec->>'type' = 'compile' \
               AND spec->>'workspace_id' = $1 \
               AND spec->>'git_sha' = $2 \
             LIMIT 1",
            [workspace_id.to_string().into(), git_sha.into()],
        ))
        .await?;
    Ok(row.is_some())
}

/// The reason the newest compile task of this commit failed, when it did and
/// nothing is queued after it. Only asked when the commit has no revision row,
/// which is what a compile that never started compiling leaves: fetching the
/// commit happens before the row is written.
///
/// Without it such a failure reads as `pending` for good, and a caller polling
/// for `ready` waits out its whole timeout on a compile that ended in seconds.
///
/// It looks at every kind a compile of `kind` may reuse, as the row lookup
/// does, not at `kind` alone: a branch compile joins a compile of the commit
/// that is in flight whatever its kind, so a staging request can be waiting on
/// a main compile, and has to hear that it failed.
async fn failed_before_a_revision(
    db: &DatabaseConnection,
    workspace_id: Uuid,
    git_sha: &str,
    kind: RevisionKind,
) -> Result<Outcome, DbErr> {
    let kinds: Vec<String> = kind
        .reusable_kinds()
        .iter()
        .map(|k| k.to_string())
        .collect();
    if kinds.is_empty() {
        return Ok(Outcome::None);
    }
    let row = db
        .query_one_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT q.queue_status, r.error_message, r.task_status, \
                    q.updated_at > now() - make_interval(secs => $4) AS settling \
             FROM agentic_task_queue q \
             JOIN agentic_runs r ON r.id = q.run_id \
             WHERE q.spec->>'type' = 'compile' \
               AND q.spec->>'workspace_id' = $1 \
               AND q.spec->>'git_sha' = $2 \
               AND COALESCE(q.spec->>'kind', 'main') = ANY($3) \
             ORDER BY q.created_at DESC \
             LIMIT 1",
            [
                workspace_id.to_string().into(),
                git_sha.into(),
                kinds.into(),
                OUTCOME_SETTLE_SECS.into(),
            ],
        ))
        .await?;
    let Some(row) = row else {
        return Ok(Outcome::None);
    };
    let queue_status: String = row.try_get("", "queue_status")?;
    if !matches!(queue_status.as_str(), "failed" | "dead") {
        return Ok(Outcome::None);
    }
    let run_status: Option<String> = row.try_get("", "task_status")?;
    let settling: bool = row.try_get("", "settling")?;
    if outcome_still_recording(&queue_status, run_status.as_deref(), settling) {
        return Ok(Outcome::Settling);
    }
    let reason: Option<String> = row.try_get("", "error_message")?;
    Ok(Outcome::Failed(
        reason
            .filter(|r| !r.trim().is_empty())
            .unwrap_or_else(|| unexplained(&queue_status).to_string()),
    ))
}

/// How long after its queue row fails a compile's run may still be recording
/// why. The worker's transport marks the queue row `failed` first and the
/// coordinator writes the run's `task_status` and `error_message` (one update)
/// a moment later; inside that window the outcome is not readable yet.
const OUTCOME_SETTLE_SECS: f64 = 60.0;

/// Whether a failed task's reason is still being written: its queue row failed,
/// but its run is not terminal yet and the row failed recently. Reading it then
/// would report the generic reason for a compile that has a real one, so the
/// status reads `compiling` until the next read. A `dead` row has no worker
/// outcome on the way, and a run that stays unfinished past the window is not
/// coming, so both read as failed at once.
fn outcome_still_recording(queue_status: &str, run_status: Option<&str>, settling: bool) -> bool {
    let run_terminal = matches!(
        run_status,
        Some("failed" | "cancelled" | "timed_out" | "done")
    );
    queue_status == "failed" && settling && !run_terminal
}

/// What to say for a task that ended without a reason of its own.
fn unexplained(queue_status: &str) -> &'static str {
    match queue_status {
        // Dead-lettered: its wait or its claims ran out, so no worker ever
        // reported an outcome for it.
        "dead" => {
            "the compile was dead-lettered before it produced a revision: no worker ran it \
             to an outcome"
        }
        _ => "the compile failed before it produced a revision",
    }
}

/// Newest revision row of this SHA among the kinds a compile of `kind` may
/// reuse, whatever its status.
pub async fn latest_for_sha(
    db: &DatabaseConnection,
    workspace_id: Uuid,
    git_sha: &str,
    kind: RevisionKind,
) -> Result<Option<entity::revisions::Model>, DbErr> {
    entity::revisions::Entity::find()
        .filter(entity::revisions::Column::WorkspaceId.eq(workspace_id))
        .filter(entity::revisions::Column::GitSha.eq(git_sha))
        .filter(entity::revisions::Column::Kind.is_in(kind.reusable_kinds().iter().copied()))
        .order_by_desc(entity::revisions::Column::StartedAt)
        .one(db)
        .await
}

/// A non-reusable row: in flight, failed, or superseded. A `ready` row that
/// [`crate::find_reusable_revision`] skipped (another compiler or schema
/// version, e.g. a deploy landed mid-poll) reports `stale`, its own status and
/// not `pending`: `pending` also means "queued, no row yet", where asking
/// again would enqueue a second compile. On `stale` the caller asks once more,
/// which enqueues a fresh compile rather than pinning a revision this build
/// can't read.
pub fn from_row(
    workspace_id: Uuid,
    git_sha: String,
    row: entity::revisions::Model,
) -> CompileState {
    match row.status.as_str() {
        "compiling" => CompileState::bare(workspace_id, git_sha, "compiling").with_row(&row),
        "failed" => CompileState::failed(
            workspace_id,
            git_sha,
            row.error_summary
                .as_ref()
                .map(|v| v.to_string())
                .unwrap_or_else(|| "compile failed".into()),
        )
        .with_row(&row),
        "ready" => CompileState::bare(workspace_id, git_sha, "stale"),
        _ => CompileState::bare(workspace_id, git_sha, "pending"),
    }
}

#[cfg(test)]
mod outcome_tests {
    use super::outcome_still_recording;

    #[test]
    fn a_failed_task_whose_run_is_still_recording_is_not_failed_yet() {
        assert!(outcome_still_recording("failed", Some("running"), true));
        assert!(outcome_still_recording("failed", None, true));
    }

    #[test]
    fn a_recorded_run_dead_letter_or_old_row_reads_failed_at_once() {
        assert!(!outcome_still_recording("failed", Some("failed"), true));
        assert!(!outcome_still_recording("dead", Some("running"), true));
        assert!(!outcome_still_recording("failed", Some("running"), false));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(status: &str) -> entity::revisions::Model {
        let now = chrono::Utc::now().fixed_offset();
        entity::revisions::Model {
            revision_id: Uuid::new_v4(),
            workspace_id: Uuid::nil(),
            git_sha: "abc".into(),
            branch: Some("feature".into()),
            schema_version: 1,
            status: status.into(),
            kind: "staging".into(),
            owner_user_id: None,
            compiler_version: "x".into(),
            started_at: now,
            finished_at: None,
            file_count_seen: 0,
            file_count_compiled: 0,
            file_count_failed: 0,
            error_summary: None,
        }
    }

    /// The structured failures `oxyc compile --json` prints come from the row's
    /// `error_summary`, in the shape `oxy compile --json` printed them.
    #[test]
    fn a_failed_row_carries_its_failures_and_counts() {
        let mut failed = row("failed");
        failed.file_count_seen = 3;
        failed.file_count_compiled = 2;
        failed.file_count_failed = 1;
        failed.error_summary = Some(serde_json::json!({
            "failures": [{"path": "semantics/a.view.yml", "kind": "yaml", "message": "bad"}]
        }));
        let state = from_row(Uuid::nil(), "abc".into(), failed);
        let body = serde_json::to_value(&state).unwrap();
        assert_eq!(
            body["failures"],
            serde_json::json!([{"path": "semantics/a.view.yml", "kind": "yaml", "message": "bad"}])
        );
        assert_eq!(body["file_count_seen"], 3);
        assert_eq!(body["file_count_compiled"], 2);
        assert_eq!(body["file_count_failed"], 1);
        // `error` keeps the summary string it has always carried.
        assert!(
            body["error"]
                .as_str()
                .unwrap()
                .contains("semantics/a.view.yml")
        );
    }

    #[test]
    fn a_summary_that_is_not_a_failure_list_reads_as_none() {
        let mut superseded = row("failed");
        superseded.error_summary = Some(serde_json::json!({"superseded_by": "x", "reason": "y"}));
        let body = serde_json::to_value(from_row(Uuid::nil(), "abc".into(), superseded)).unwrap();
        assert!(body.get("failures").is_none(), "{body}");
    }

    /// The bodies the existing callers read are unchanged: no new key appears
    /// on a ready or pending answer.
    #[test]
    fn a_ready_or_pending_answer_has_no_new_keys() {
        for state in [
            CompileState::ready(Uuid::nil(), "abc".into(), Uuid::nil()),
            CompileState::pending(Uuid::nil(), "abc".into(), None),
        ] {
            let body = serde_json::to_value(&state).unwrap();
            // Sorted: the map's order depends on serde_json's `preserve_order`.
            let mut keys: Vec<&str> = body
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect();
            keys.sort_unstable();
            assert_eq!(
                keys,
                ["git_sha", "revision_id", "status", "workspace_id"],
                "{body}"
            );
        }
    }

    #[test]
    fn a_non_reusable_row_never_hands_out_a_revision_id() {
        for s in ["compiling", "failed", "ready", "superseded"] {
            let r = from_row(Uuid::nil(), "abc".into(), row(s));
            assert_eq!(r.revision_id, None, "status {s}");
        }
        assert_eq!(
            from_row(Uuid::nil(), "abc".into(), row("failed")).status,
            "failed"
        );
        // A ready row this server won't reuse is `stale` (the CLI asks again);
        // `pending` stays "queued, nothing to recompile", which it must not.
        assert_eq!(
            from_row(Uuid::nil(), "abc".into(), row("ready")).status,
            "stale"
        );
        assert_eq!(
            from_row(Uuid::nil(), "abc".into(), row("superseded")).status,
            "pending"
        );
    }
}
