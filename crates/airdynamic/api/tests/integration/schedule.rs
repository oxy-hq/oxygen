//! The schedule tick over real Postgres and the real queue: reconcile rows from the compiled
//! definitions at each promoted revision, then fire the due ones exactly once.

use crate::control::support;
use agentic_core::task_queue::{DedupeKey, Enqueued, NewTask, QueueEntry, QueueError, TaskQueue};
use chrono::{DateTime, TimeZone, Utc};
use oxy_api_airdynamic::schedule::tick;
use oxy_surface_core::seams::TickDeps;
use sea_orm::{ConnectionTrait, DatabaseConnection, DatabaseTransaction, DbBackend, Statement};
use sea_orm_migration::MigratorTrait;
use std::sync::Arc;
use uuid::Uuid;

struct Rig {
    db: DatabaseConnection,
    queue: Arc<dyn TaskQueue<DatabaseTransaction>>,
    ws: Uuid,
    rev: Uuid,
}

fn at(y: i32, mo: u32, d: u32, h: u32, mi: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(y, mo, d, h, mi, 0).unwrap()
}

impl Rig {
    async fn new() -> Self {
        let db = support::db().await;
        agentic_runtime::migration::RuntimeMigrator::up(&db, None)
            .await
            .expect("runtime migrator");
        let ws = Uuid::new_v4();
        let rev = support::promoted(&db, ws).await;
        Self {
            db,
            queue: Arc::new(oxy_airconductor::task_queue::DurableTaskQueue),
            ws,
            rev,
        }
    }

    /// The same rig over a queue that refuses every enqueue.
    async fn refusing() -> Self {
        Self {
            queue: Arc::new(RefusingQueue),
            ..Self::new().await
        }
    }

    /// A world compiled at `rev` with this schedule and stage timezone.
    async fn define(&self, rev: Uuid, world: &str, schedule: Option<&str>, tz: Option<&str>) {
        support::exec(
            &self.db,
            "INSERT INTO airdynamic_definitions (revision_id, world, workspace_id, file_path, \
             source, schema_hash, schedule, timezone, compiled_at) \
             VALUES ($1, $2, $3, 'w.dynamic.yml', '', '', $4, $5, now())",
            vec![
                rev.into(),
                world.into(),
                self.ws.into(),
                schedule.map(str::to_owned).into(),
                tz.map(str::to_owned).into(),
            ],
        )
        .await;
    }

    async fn tick(&self, now: DateTime<Utc>) -> usize {
        let deps = TickDeps {
            db: &self.db,
            task_queue: &self.queue,
        };
        tick(&deps, now).await
    }

    async fn rows(&self, sql: &str) -> Vec<sea_orm::QueryResult> {
        self.db
            .query_all_raw(Statement::from_string(DbBackend::Postgres, sql.to_owned()))
            .await
            .unwrap_or_else(|e| panic!("{sql}: {e}"))
    }

    async fn schedule_worlds(&self) -> Vec<String> {
        self.rows("SELECT world FROM airdynamic_schedules ORDER BY world")
            .await
            .iter()
            .map(|r| r.try_get("", "world").unwrap())
            .collect()
    }

    async fn next_run(&self, world: &str) -> DateTime<Utc> {
        let r = self
            .rows(&format!(
                "SELECT next_run_at FROM airdynamic_schedules WHERE world = '{world}'"
            ))
            .await;
        r[0].try_get("", "next_run_at").unwrap()
    }

    async fn queued(&self) -> usize {
        self.rows(
            "SELECT 1 AS one FROM agentic_task_queue WHERE spec ->> 'kind' = 'airdynamic_score'",
        )
        .await
        .len()
    }
}

#[tokio::test]
async fn reconcile_creates_and_removes_rows_on_promotion() {
    let r = Rig::new().await;
    r.define(r.rev, "keep", Some("0 5 * * *"), None).await;
    r.define(r.rev, "drop", Some("0 5 * * *"), None).await;
    r.tick(at(2027, 1, 10, 0, 0)).await;
    assert_eq!(r.schedule_worlds().await, ["drop", "keep"]);

    let next = support::revision(&r.db, r.ws).await;
    r.define(next, "keep", Some("0 6 * * *"), None).await;
    support::promote(&r.db, r.ws, next).await;
    r.tick(at(2027, 1, 10, 0, 1)).await;
    assert_eq!(
        r.schedule_worlds().await,
        ["keep"],
        "the dropped world's row is gone"
    );
    assert_eq!(
        r.next_run("keep").await,
        at(2027, 1, 10, 6, 0),
        "the new revision's cron took over"
    );
}

#[tokio::test]
async fn world_without_schedule_gets_no_row() {
    let r = Rig::new().await;
    r.define(r.rev, "manual", None, None).await;
    r.define(r.rev, "cron", Some("0 5 * * *"), None).await;
    r.tick(at(2027, 1, 10, 0, 0)).await;
    assert_eq!(r.schedule_worlds().await, ["cron"]);

    let next = support::revision(&r.db, r.ws).await;
    r.define(next, "cron", None, None).await;
    support::promote(&r.db, r.ws, next).await;
    r.tick(at(2027, 1, 10, 0, 1)).await;
    assert!(
        r.schedule_worlds().await.is_empty(),
        "a world that lost its schedule"
    );
}

#[tokio::test]
async fn due_row_enqueues_once_and_advances() {
    let r = Rig::new().await;
    r.define(r.rev, "w", Some("0 5 * * *"), None).await;
    assert_eq!(r.tick(at(2027, 1, 10, 0, 0)).await, 0, "created, not due");
    let due = at(2027, 1, 10, 5, 0);
    assert_eq!(r.tick(due).await, 1);
    assert_eq!(r.queued().await, 1);
    assert_eq!(
        r.next_run("w").await,
        at(2027, 1, 11, 5, 0),
        "advanced to the next slot"
    );
    assert_eq!(r.tick(due).await, 0, "the same instant fires nothing more");
    assert_eq!(r.queued().await, 1);
}

#[tokio::test]
async fn two_ticks_racing_enqueue_one_task() {
    let r = Rig::new().await;
    r.define(r.rev, "w", Some("0 5 * * *"), None).await;
    r.tick(at(2027, 1, 10, 0, 0)).await;
    let due = at(2027, 1, 10, 5, 0);
    let (a, b) = tokio::join!(r.tick(due), r.tick(due));
    assert_eq!(a + b, 1);
    assert_eq!(r.queued().await, 1);
}

#[tokio::test]
async fn not_due_enqueues_nothing() {
    let r = Rig::new().await;
    r.define(r.rev, "w", Some("0 5 * * *"), None).await;
    r.tick(at(2027, 1, 10, 0, 0)).await;
    assert_eq!(r.tick(at(2027, 1, 10, 4, 59)).await, 0);
    assert_eq!(r.queued().await, 0);
}

#[tokio::test]
async fn schedule_follows_the_world_timezone() {
    let r = Rig::new().await;
    r.define(r.rev, "w", Some("30 6 * * *"), Some("America/Los_Angeles"))
        .await;
    r.tick(at(2027, 1, 10, 0, 0)).await;
    assert_eq!(r.next_run("w").await, at(2027, 1, 10, 14, 30));
}

#[tokio::test]
async fn schedule_without_timezone_is_utc() {
    let r = Rig::new().await;
    r.define(r.rev, "w", Some("30 6 * * *"), None).await;
    r.tick(at(2027, 1, 10, 0, 0)).await;
    assert_eq!(r.next_run("w").await, at(2027, 1, 10, 6, 30));
    let tz = r.rows("SELECT timezone FROM airdynamic_schedules").await;
    assert_eq!(tz[0].try_get::<String>("", "timezone").unwrap(), "UTC");
}

#[tokio::test]
async fn promotion_with_the_same_schedule_keeps_a_due_slot() {
    let r = Rig::new().await;
    r.define(r.rev, "w", Some("0 5 * * *"), None).await;
    r.tick(at(2027, 1, 10, 0, 0)).await;
    let next = support::revision(&r.db, r.ws).await;
    r.define(next, "w", Some("0 5 * * *"), None).await;
    support::promote(&r.db, r.ws, next).await;
    assert_eq!(
        r.tick(at(2027, 1, 10, 5, 0)).await,
        1,
        "the due slot survives the promotion"
    );
}

#[tokio::test]
async fn a_bad_row_is_deferred_and_a_fire_clears_the_error() {
    let r = Rig::new().await;
    r.define(r.rev, "w", Some("0 5 * * *"), None).await;
    r.tick(at(2027, 1, 10, 0, 0)).await;
    support::exec(
        &r.db,
        "UPDATE airdynamic_schedules SET cron = 'nonsense', last_error = 'old'",
        vec![],
    )
    .await;
    let due = at(2027, 1, 10, 5, 0);
    assert_eq!(r.tick(due).await, 0);
    assert_eq!(r.next_run("w").await, at(2027, 1, 10, 6, 0), "an hour out");
    let e = r.rows("SELECT last_error FROM airdynamic_schedules").await;
    let msg: String = e[0].try_get("", "last_error").unwrap();
    assert!(msg.starts_with("schedule:"), "{msg}");
    support::exec(
        &r.db,
        "UPDATE airdynamic_schedules SET cron = '0 5 * * *', next_run_at = $1",
        vec![due.into()],
    )
    .await;
    assert_eq!(r.tick(due).await, 1);
    let e = r.rows("SELECT last_error FROM airdynamic_schedules").await;
    let cleared: Option<String> = e[0].try_get("", "last_error").unwrap();
    assert!(cleared.is_none());
}

/// A queue whose every enqueue fails, as a queue outage would.
struct RefusingQueue;

#[async_trait::async_trait]
impl TaskQueue<DatabaseTransaction> for RefusingQueue {
    async fn enqueue(&self, _: &DatabaseTransaction, t: NewTask<'_>) -> Result<(), QueueError> {
        Err(QueueError::new(t.task_id, "queue down"))
    }
    async fn enqueue_once(
        &self,
        _: &DatabaseTransaction,
        t: NewTask<'_>,
        _: &DedupeKey,
    ) -> Result<Enqueued, QueueError> {
        Err(QueueError::new(t.task_id, "queue down"))
    }
    async fn count_live_under(
        &self,
        _: &DatabaseTransaction,
        _: &DedupeKey,
    ) -> Result<u64, QueueError> {
        Ok(0)
    }
    async fn entry(
        &self,
        _: &DatabaseTransaction,
        _: &str,
    ) -> Result<Option<QueueEntry>, QueueError> {
        Ok(None)
    }
    async fn cancel_for_run(&self, _: &DatabaseTransaction, _: &str) -> Result<u64, QueueError> {
        Ok(0)
    }
}

#[tokio::test]
async fn an_enqueue_failure_retries_in_five_minutes() {
    let r = Rig::refusing().await;
    r.define(r.rev, "w", Some("0 5 * * *"), None).await;
    r.tick(at(2027, 1, 10, 0, 0)).await;
    let due = at(2027, 1, 10, 5, 0);
    assert_eq!(r.tick(due).await, 0);
    assert_eq!(
        r.next_run("w").await,
        at(2027, 1, 10, 5, 5),
        "retried 5 minutes on, not a day later and not every tick"
    );
    let e = r.rows("SELECT last_error FROM airdynamic_schedules").await;
    let msg: String = e[0].try_get("", "last_error").unwrap();
    assert!(msg.contains("queue down"), "{msg}");
}
