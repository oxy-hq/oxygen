//! What became of the runs a message started: many at once, for a list, from the
//! run's row and its queue entry. Statuses are the run detail's
//! ([`effective_run_status`]).

use std::collections::HashMap;

use agentic_runtime::entity::run;
use chrono::{DateTime, Utc};
use oxy_airconductor::entity::task_queue;
use oxy_custom_apps_runtime::function_runs::effective_run_status;
use sea_orm::{ColumnTrait, DatabaseConnection, DbErr, EntityTrait, QueryFilter, QuerySelect};
use serde::Serialize;

/// How many runs one statement asks for.
const CHUNK: usize = 1_000;

/// One run of the function on a message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MailRun {
    pub run_id: String,
    /// `queued` | `running` | `done` | `failed` | `cancelled` | `timed_out`.
    pub status: String,
    /// Why it failed; while it waits for another try, why the last one did.
    pub error: Option<String>,
    pub started_at: DateTime<Utc>,
    /// The try it is on, from 1, of `attempts`.
    pub attempt: i64,
    pub attempts: i64,
}

impl MailRun {
    pub(super) fn is_failed(&self) -> bool {
        matches!(self.status.as_str(), "failed" | "timed_out" | "cancelled")
    }

    pub(super) fn is_done(&self) -> bool {
        self.status == "done"
    }

    fn of(run: RunRow, queued: Option<&QueueRow>) -> Self {
        let status = effective_run_status(
            run.status.as_deref(),
            queued.map(|q| q.queue_status.as_str()),
        );
        let retries = queued.map_or(0, |q| i64::from(q.retry_attempt));
        let last_error = queued.and_then(|q| q.last_error.clone());
        let error = match status.as_str() {
            "queued" | "running" => last_error.filter(|_| retries > 0),
            _ => run.error,
        };
        Self {
            run_id: run.id,
            status,
            error,
            started_at: run.created_at.with_timezone(&Utc),
            attempt: retries + 1,
            attempts: queued.map_or(1, QueueRow::attempts).max(retries + 1),
        }
    }
}

#[derive(Debug, sea_orm::FromQueryResult)]
struct RunRow {
    id: String,
    status: Option<String>,
    error: Option<String>,
    created_at: sea_orm::prelude::DateTimeWithTimeZone,
}

#[derive(Debug, sea_orm::FromQueryResult)]
struct QueueRow {
    task_id: String,
    queue_status: String,
    retry_attempt: i32,
    last_error: Option<String>,
    policy: Option<serde_json::Value>,
}

impl QueueRow {
    /// The first try, and the retries its policy declares.
    fn attempts(&self) -> i64 {
        let retries = self
            .policy
            .as_ref()
            .and_then(|p| p.pointer("/retry/max_retries"))
            .and_then(serde_json::Value::as_i64);
        1 + retries.unwrap_or(0)
    }
}

/// The runs of `ids` that still have a row, by id.
pub(super) async fn read(
    db: &DatabaseConnection,
    ids: &[String],
) -> Result<HashMap<String, MailRun>, DbErr> {
    let mut runs = HashMap::with_capacity(ids.len());
    for ids in ids.chunks(CHUNK) {
        let (rows, queued) = tokio::try_join!(run_rows(db, ids), queue_rows(db, ids))?;
        let queued: HashMap<String, QueueRow> =
            queued.into_iter().map(|q| (q.task_id.clone(), q)).collect();
        runs.extend(rows.into_iter().map(|row| {
            let entry = queued.get(&row.id);
            (row.id.clone(), MailRun::of(row, entry))
        }));
    }
    Ok(runs)
}

async fn run_rows(db: &DatabaseConnection, ids: &[String]) -> Result<Vec<RunRow>, DbErr> {
    run::Entity::find()
        .select_only()
        .column(run::Column::Id)
        .column_as(run::Column::TaskStatus, "status")
        .column_as(run::Column::ErrorMessage, "error")
        .column(run::Column::CreatedAt)
        .filter(run::Column::Id.is_in(ids))
        .into_model::<RunRow>()
        .all(db)
        .await
}

/// A function run's task has the run's own id.
async fn queue_rows(db: &DatabaseConnection, ids: &[String]) -> Result<Vec<QueueRow>, DbErr> {
    task_queue::Entity::find()
        .select_only()
        .column(task_queue::Column::TaskId)
        .column(task_queue::Column::QueueStatus)
        .column(task_queue::Column::RetryAttempt)
        .column(task_queue::Column::LastError)
        .column(task_queue::Column::Policy)
        .filter(task_queue::Column::TaskId.is_in(ids))
        .into_model::<QueueRow>()
        .all(db)
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(status: &str, error: Option<&str>) -> RunRow {
        RunRow {
            id: "r".into(),
            status: Some(status.into()),
            error: error.map(str::to_string),
            created_at: "2026-12-23T00:00:00Z".parse().unwrap(),
        }
    }

    fn queued(status: &str, retry_attempt: i32) -> QueueRow {
        QueueRow {
            task_id: "r".into(),
            queue_status: status.into(),
            retry_attempt,
            last_error: Some("the try before".into()),
            policy: Some(serde_json::json!({ "retry": { "max_retries": 2 } })),
        }
    }

    #[test]
    fn a_run_waiting_for_another_try_says_which_and_why() {
        let waiting = MailRun::of(run("running", None), Some(&queued("queued", 1)));
        assert_eq!(waiting.status, "queued");
        assert_eq!((waiting.attempt, waiting.attempts), (2, 3));
        assert_eq!(waiting.error.as_deref(), Some("the try before"));
        assert!(!waiting.is_failed() && !waiting.is_done());
        // The first try has no try before it, whatever the column holds.
        let first = MailRun::of(run("running", None), Some(&queued("claimed", 0)));
        assert_eq!((first.status.as_str(), first.error), ("running", None));
    }

    #[test]
    fn a_finished_run_says_its_own_error() {
        let failed = MailRun::of(run("failed", Some("boom")), Some(&queued("completed", 2)));
        assert!(failed.is_failed());
        assert_eq!(failed.error.as_deref(), Some("boom"));
        assert_eq!((failed.attempt, failed.attempts), (3, 3));
        let done = MailRun::of(run("done", None), Some(&queued("completed", 1)));
        assert!(done.is_done());
        assert_eq!(done.error, None);
        // Its queue entry was pruned.
        assert_eq!(MailRun::of(run("done", None), None).attempts, 1);
    }
}
