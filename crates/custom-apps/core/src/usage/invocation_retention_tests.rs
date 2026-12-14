//! Tests for [`super`]: the cutoff arithmetic, the zero-window refusal, and
//! the sweep against a real table (skipped when `OXY_DATABASE_URL` is unset).

use chrono::TimeZone;
use entity::{app_builds, app_function_invocations as invocations, apps, organizations};
use oxy_custom_apps_contracts::call_trace::CallSnapshot;
use oxy_test_utils::db::AdvisoryLock;
use sea_orm::{ActiveModelTrait, ActiveValue::Set, EntityTrait};
use uuid::Uuid;

use super::*;
use crate::call_trace_store::{self, TraceRow};

#[test]
fn the_cutoff_is_the_window_before_now() {
    let now = Utc.with_ymd_and_hms(2026, 12, 13, 8, 30, 0).unwrap();
    assert_eq!(
        cutoff(now, 90),
        Utc.with_ymd_and_hms(2026, 9, 14, 8, 30, 0).unwrap()
    );
    assert_eq!(
        cutoff(now, 1),
        Utc.with_ymd_and_hms(2026, 12, 12, 8, 30, 0).unwrap()
    );
    // The longest window the boot config hands in is a date, not an overflow.
    assert!(cutoff(now, 36_500) < Utc.with_ymd_and_hms(1930, 1, 1, 0, 0, 0).unwrap());
}

/// Refused before any statement: the connection here is not a database.
#[tokio::test]
async fn a_zero_day_window_is_refused() {
    let db = DatabaseConnection::default();
    let refused = prune_expired(&db, 0).await.unwrap_err();
    assert!(refused.to_string().contains("0-day window"), "{refused}");
}

/// Serializes the database case below against another run of itself on the
/// same shared test database: its counts assume nobody else is deleting
/// rows from the era it seeds.
const LOCK_KEY: i64 = 0x1A7E_9013;

/// The era the database case seeds its expired rows in. The shared test
/// database holds other tests' invocation rows, all of them dated around
/// now, so a cutoff this far back can only ever match this test's own.
fn long_ago(day: u32) -> DateTime<FixedOffset> {
    Utc.with_ymd_and_hms(2001, 3, day, 12, 0, 0)
        .unwrap()
        .fixed_offset()
}

/// An app with one build, for invocation rows to hang off (`build_id` is
/// a real foreign key). Inserts only, each under a fresh id.
async fn seeded_build(db: &DatabaseConnection) -> (Uuid, Uuid) {
    let org = seeded_org(db).await;
    let app = seeded_app(db, org).await;
    let build = Uuid::new_v4();
    app_builds::ActiveModel {
        id: Set(build),
        app_id: Set(app),
        build_id: Set("b1".into()),
        s3_prefix: Set("apps/b1".into()),
        created_at: Set(Utc::now().fixed_offset()),
        validation_status: Set("passed".into()),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed build");
    (app, build)
}

async fn seeded_org(db: &DatabaseConnection) -> Uuid {
    let org = Uuid::new_v4();
    organizations::ActiveModel {
        id: Set(org),
        name: Set("Invocation retention".into()),
        slug: Set(format!("invocation-retention-{}", org.simple())),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed org");
    org
}

async fn seeded_app(db: &DatabaseConnection, org: Uuid) -> Uuid {
    let app = Uuid::new_v4();
    apps::ActiveModel {
        id: Set(app),
        org_id: Set(org),
        project_id: Set(Uuid::new_v4()),
        slug: Set(format!("invocation-retention-{}", app.simple())),
        name: Set("Invocation retention".into()),
        branch: Set("main".into()),
        source_repo: Set("git@example.com:acme/app.git".into()),
        status: Set("active".into()),
        source_type: Set("s3".into()),
        source_config: Set(serde_json::json!({})),
        visibility: Set("org".into()),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed app");
    app
}

async fn invocation(
    db: &DatabaseConnection,
    (app, build): (Uuid, Uuid),
    status: &str,
    created_at: DateTime<FixedOffset>,
) -> Uuid {
    let id = Uuid::new_v4();
    invocations::ActiveModel {
        id: Set(id),
        app_id: Set(app),
        build_id: Set(build),
        function_name: Set("sync".into()),
        mode: Set("route".into()),
        status: Set(status.into()),
        created_at: Set(created_at),
        environment: Set("production".into()),
        // Every other column is nullable; leaving them unset keeps this
        // seed compiling when the table gains one.
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed invocation");
    id
}

async fn exists(db: &DatabaseConnection, id: Uuid) -> bool {
    invocations::Entity::find_by_id(id)
        .one(db)
        .await
        .expect("lookup")
        .is_some()
}

/// The whole contract against a real table: rows past the cutoff go
/// whatever their status, taking their call trace with them; rows inside
/// it stay, `running` included; a pass stops on its budget and the next
/// one finishes; and a pass with nothing to do deletes nothing.
#[tokio::test]
async fn a_pass_deletes_only_rows_past_the_cutoff_and_stops_on_its_budget() {
    let Some(db) = crate::test_support::test_db().await else {
        return;
    };
    let url = oxy_test_utils::db::database_url().expect("set, or test_db had skipped");
    let lock = AdvisoryLock::acquire(&url, LOCK_KEY).await;

    let build = seeded_build(&db).await;
    let old_done = invocation(&db, build, "success", long_ago(1)).await;
    let old_running = invocation(&db, build, "running", long_ago(2)).await;
    let now = Utc::now().fixed_offset();
    let fresh_done = invocation(&db, build, "success", now).await;
    let fresh_running = invocation(&db, build, "running", now).await;
    let trace = TraceRow {
        invocation_id: old_done,
        app_id: build.0,
        init_ms: Some(3),
        snapshot: CallSnapshot {
            calls: Vec::new(),
            total_calls: 0,
            dropped: 0,
            unfinished: 0,
        },
    };
    call_trace_store::write(&db, trace)
        .await
        .expect("seed trace");

    let cutoff = long_ago(28);

    // No budget at all: one full batch, then stop with a row still due.
    let first = prune_before(&db, cutoff, 1, Duration::ZERO)
        .await
        .expect("first pass");
    assert_eq!(
        first, 1,
        "a pass out of budget stops after the batch it ran"
    );
    assert!(
        exists(&db, old_done).await != exists(&db, old_running).await,
        "exactly one of the two expired rows is left for the next pass"
    );

    // Budget to spare: batches of one until one comes back empty.
    let second = prune_before(&db, cutoff, 1, Duration::from_secs(60))
        .await
        .expect("second pass");
    assert_eq!(second, 1, "the next pass deletes what the first left");
    assert!(!exists(&db, old_done).await);
    assert!(
        !exists(&db, old_running).await,
        "a `running` row past the window is a lost settle, and goes"
    );
    assert!(
        call_trace_store::read(&db, build.0, old_done)
            .await
            .expect("read trace")
            .is_none(),
        "the call trace cascades from its invocation"
    );
    assert!(exists(&db, fresh_done).await);
    assert!(exists(&db, fresh_running).await);

    let third = prune_before(&db, cutoff, 1, Duration::from_secs(60))
        .await
        .expect("third pass");
    assert_eq!(third, 0, "nothing past the cutoff is left");

    lock.release().await;
}
