//! The anomaly retention sweep (`oxy_metric_monitoring::retention`) against a
//! real database: what it deletes is decided in unit tests there; this holds
//! the statements to it. A closed event goes whole, with its ledger row; an
//! event with a `new` bucket, one closed within the window, and a monthly one
//! a scan could still continue stay whole, ledger row included.
//!
//! Own database per test through `common::fresh_db`, so this sits in
//! `db-per-test`.
//! `cargo nextest run -p oxy-api-metric-monitoring --test integration -E 'test(anomaly_retention)'`

use chrono::{DateTime, Duration, Utc};
use entity::metric_anomalies;
use oxy_metric_monitoring::retention::{Limits, SweepStats, sweep_once, sweep_with};
use sea_orm::ActiveValue::Set;
use sea_orm::{
    ColumnTrait, ConnectionTrait, DatabaseConnection, DbBackend, EntityTrait, QueryFilter,
    Statement,
};
use uuid::Uuid;

async fn setup_db() -> DatabaseConnection {
    let (db, _url) = crate::common::fresh_db(crate::common::Schema::Central).await;
    db
}

/// One bucket: `ended` and `touched` are days before `now`.
struct Bucket<'a> {
    workspace_id: Uuid,
    event_id: Option<Uuid>,
    granularity: &'a str,
    status: &'a str,
    ended: i64,
    touched: i64,
}

async fn seed(db: &DatabaseConnection, now: DateTime<Utc>, b: Bucket<'_>) -> Uuid {
    let id = Uuid::new_v4();
    let end = now - Duration::days(b.ended);
    let start = end - Duration::days(1);
    let touched = (now - Duration::days(b.touched)).into();
    metric_anomalies::Entity::insert(metric_anomalies::ActiveModel {
        id: Set(id),
        workspace_id: Set(b.workspace_id),
        // A measure per event keeps its buckets clear of every other event's
        // in the unique index, which has no `event_id` in it.
        measure: Set(format!("m-{}", b.event_id.unwrap_or(id))),
        time_dimension: Set("order_date".into()),
        granularity: Set(b.granularity.into()),
        period_start: Set(start.into()),
        period_end: Set(end.into()),
        observed: Set(10.0),
        expected: Set(20.0),
        lower_bound: Set(15.0),
        upper_bound: Set(25.0),
        z_score: Set(-3.0),
        severity: Set("high".into()),
        status: Set(b.status.into()),
        dimension_key: Set(String::new()),
        event_id: Set(b.event_id),
        detected_at: Set(touched),
        updated_at: Set(touched),
        ..Default::default()
    })
    .exec(db)
    .await
    .expect("seed anomaly");
    id
}

/// Where a test seeds: its database, its `now`, its workspace.
struct Seeder<'a> {
    db: &'a DatabaseConnection,
    now: DateTime<Utc>,
    ws: Uuid,
}

impl Seeder<'_> {
    /// An announced event of one bucket per status, one day apart, the newest
    /// ending `ended` days ago, all touched `touched` days ago.
    async fn event(
        &self,
        granularity: &str,
        statuses: &[&str],
        (ended, touched): (i64, i64),
    ) -> Uuid {
        let event_id = Uuid::new_v4();
        for (i, status) in statuses.iter().enumerate() {
            seed(
                self.db,
                self.now,
                Bucket {
                    workspace_id: self.ws,
                    event_id: Some(event_id),
                    granularity,
                    status,
                    ended: ended + i as i64,
                    touched,
                },
            )
            .await;
        }
        announce(self.db, self.ws, event_id).await;
        event_id
    }
}

/// The ledger row that says the event was announced.
async fn announce(db: &DatabaseConnection, workspace_id: Uuid, event_id: Uuid) {
    db.execute_raw(Statement::from_sql_and_values(
        DbBackend::Postgres,
        "INSERT INTO metric_anomaly_notifications \
           (workspace_id, event_id, channel, destination, claim_id, claimed_at, delivered_at) \
         VALUES ($1, $2, 'slack', 'C1', $3, now(), now())",
        [workspace_id.into(), event_id.into(), Uuid::new_v4().into()],
    ))
    .await
    .expect("seed ledger row");
}

async fn buckets_of(db: &DatabaseConnection, event_id: Uuid) -> usize {
    metric_anomalies::Entity::find()
        .filter(metric_anomalies::Column::EventId.eq(event_id))
        .all(db)
        .await
        .expect("read buckets")
        .len()
}

async fn ledger_has(db: &DatabaseConnection, event_id: Uuid) -> bool {
    db.query_one_raw(Statement::from_sql_and_values(
        DbBackend::Postgres,
        "SELECT 1 AS one FROM metric_anomaly_notifications WHERE event_id = $1",
        [event_id.into()],
    ))
    .await
    .expect("read ledger")
    .is_some()
}

async fn row_exists(db: &DatabaseConnection, id: Uuid) -> bool {
    metric_anomalies::Entity::find_by_id(id)
        .one(db)
        .await
        .expect("read row")
        .is_some()
}

#[tokio::test]
async fn anomaly_retention_deletes_closed_events_whole_and_keeps_the_rest() {
    let db = setup_db().await;
    let now = Utc::now();
    let ws = Uuid::new_v4();
    let at = Seeder { db: &db, now, ws };
    let old = (100, 95);

    let dismissed = at.event("day", &["dismissed", "dismissed"], old).await;
    let acked = at.event("week", &["acknowledged", "dismissed"], old).await;
    // One bucket a scan bumped back to `new` keeps every bucket of the event.
    let live = at
        .event("day", &["acknowledged", "new", "acknowledged"], old)
        .await;
    // Closed ten days ago, about a period long past: the 90 days run from the close.
    let recent = at.event("day", &["dismissed"], (400, 10)).await;
    // A monthly event 100 days on can still be continued by a bucket the
    // ledger would announce.
    let monthly = at.event("month", &["acknowledged"], old).await;
    let lone = |status| Bucket {
        workspace_id: ws,
        event_id: None,
        granularity: "quarter",
        status,
        ended: 100,
        touched: 95,
    };
    let lone_closed = seed(&db, now, lone("acknowledged")).await;
    let lone_unread = seed(&db, now, lone("new")).await;

    let stats = sweep_once(&db, now, 90).await.expect("sweep");

    assert_eq!(buckets_of(&db, dismissed).await, 0);
    assert_eq!(buckets_of(&db, acked).await, 0);
    assert!(!ledger_has(&db, dismissed).await && !ledger_has(&db, acked).await);
    assert!(!row_exists(&db, lone_closed).await);

    assert_eq!(
        buckets_of(&db, live).await,
        3,
        "an open event keeps every bucket"
    );
    assert_eq!(buckets_of(&db, recent).await, 1);
    assert_eq!(buckets_of(&db, monthly).await, 1);
    for kept in [live, recent, monthly] {
        assert!(
            ledger_has(&db, kept).await,
            "a kept event keeps its ledger row"
        );
    }
    assert!(
        row_exists(&db, lone_unread).await,
        "an unread insight is never deleted"
    );

    assert_eq!(
        (stats.events, stats.rows, stats.ledger),
        (3, 5, 2),
        "{stats:?}"
    );
    // The open event's two closed buckets and the monthly one were read; the
    // recently closed one and the unread row never were.
    assert_eq!(stats.kept, 2, "{stats:?}");
    assert_eq!(
        sweep_once(&db, now, 90).await.expect("second sweep").events,
        0,
        "a second pass finds nothing more"
    );
}

/// A batch of one row walks the cursor across events whose rows span batches:
/// every expired event goes, and an event read and kept is counted once.
#[tokio::test]
async fn anomaly_retention_walks_the_cursor_one_row_at_a_time() {
    let db = setup_db().await;
    let now = Utc::now();
    let ws = Uuid::new_v4();
    let at = Seeder { db: &db, now, ws };
    let a = at.event("day", &["dismissed"; 3], (120, 110)).await;
    let b = at.event("day", &["acknowledged"; 2], (100, 95)).await;
    let kept = at
        .event("day", &["acknowledged", "acknowledged", "new"], (100, 95))
        .await;

    let stats = sweep_with(
        &db,
        now,
        90,
        Limits {
            row_batch: 1,
            budget: std::time::Duration::from_secs(60),
        },
    )
    .await
    .expect("sweep");

    assert_eq!(buckets_of(&db, a).await + buckets_of(&db, b).await, 0);
    assert_eq!(buckets_of(&db, kept).await, 3);
    assert_eq!(
        stats,
        SweepStats {
            events: 2,
            rows: 5,
            ledger: 2,
            kept: 1,
        }
    );
}

/// A connection that touches one bucket right before the sweep's delete runs:
/// the write the sweep can race between reading an event and deleting it.
struct TouchBeforeDelete<'a> {
    db: &'a DatabaseConnection,
    bucket: Uuid,
}

impl TouchBeforeDelete<'_> {
    async fn touch_if_delete(&self, stmt: &Statement) -> Result<(), sea_orm::DbErr> {
        if stmt.sql.contains("DELETE FROM metric_anomalies a") {
            self.db
                .execute_raw(Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "UPDATE metric_anomalies SET updated_at = now() WHERE id = $1",
                    [self.bucket.into()],
                ))
                .await?;
        }
        Ok(())
    }
}

#[async_trait::async_trait]
impl ConnectionTrait for TouchBeforeDelete<'_> {
    fn get_database_backend(&self) -> DbBackend {
        self.db.get_database_backend()
    }

    async fn execute_raw(&self, stmt: Statement) -> Result<sea_orm::ExecResult, sea_orm::DbErr> {
        self.touch_if_delete(&stmt).await?;
        self.db.execute_raw(stmt).await
    }

    async fn execute_unprepared(&self, sql: &str) -> Result<sea_orm::ExecResult, sea_orm::DbErr> {
        self.db.execute_unprepared(sql).await
    }

    async fn query_one_raw(
        &self,
        stmt: Statement,
    ) -> Result<Option<sea_orm::QueryResult>, sea_orm::DbErr> {
        self.touch_if_delete(&stmt).await?;
        self.db.query_one_raw(stmt).await
    }

    async fn query_all_raw(
        &self,
        stmt: Statement,
    ) -> Result<Vec<sea_orm::QueryResult>, sea_orm::DbErr> {
        self.touch_if_delete(&stmt).await?;
        self.db.query_all_raw(stmt).await
    }
}

/// A bucket touched after the sweep read its event, before the delete: the
/// delete re-checks the whole event, so every sibling stays, not just the
/// touched bucket, and the ledger row stays with them.
#[tokio::test]
async fn anomaly_retention_a_bucket_touched_mid_sweep_keeps_its_whole_event() {
    let db = setup_db().await;
    let now = Utc::now();
    let ws = Uuid::new_v4();
    let event_id = Uuid::new_v4();
    let mut buckets = Vec::new();
    for ended in [100, 101] {
        buckets.push(
            seed(
                &db,
                now,
                Bucket {
                    workspace_id: ws,
                    event_id: Some(event_id),
                    granularity: "day",
                    status: "dismissed",
                    ended,
                    touched: 95,
                },
            )
            .await,
        );
    }
    announce(&db, ws, event_id).await;

    let racing = TouchBeforeDelete {
        db: &db,
        bucket: buckets[1],
    };
    let stats = sweep_once(&racing, now, 90).await.expect("sweep");

    assert_eq!(
        buckets_of(&db, event_id).await,
        2,
        "the event is kept whole: {stats:?}"
    );
    assert!(ledger_has(&db, event_id).await);
    assert_eq!((stats.events, stats.rows), (0, 0), "{stats:?}");
}
