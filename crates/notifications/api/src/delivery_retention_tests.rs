//! Tests for [`super`]: the cutoff arithmetic, the zero-window refusal, and
//! the sweep against a real table (skipped when `OXY_DATABASE_URL` is unset).
//!
//! The sweep is global and the test database is shared, so the two tests that
//! run it hold one advisory lock ([`sweeps_alone`]) while they do: nextest
//! gives each a process, and one's pass would delete the other's old rows.

use chrono::TimeZone;
use entity::{notifications, organizations, users};
use oxy_test_utils::db::AdvisoryLock;
use sea_orm::{ActiveModelTrait, ActiveValue::Set, DatabaseBackend, EntityTrait};
use uuid::Uuid;

use super::*;

/// Advisory-lock key of the sweep's tests, on the shared test database.
/// `NDRET` in ASCII; distinct from every other caller's key.
const LOCK_KEY: i64 = 0x4E_4452_4554;

/// Held while a test seeds, sweeps and reads back.
async fn sweeps_alone() -> AdvisoryLock {
    let url = oxy_test_utils::db::database_url().expect("set, or test_db had skipped");
    AdvisoryLock::acquire(&url, LOCK_KEY).await
}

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

/// The sweep is by age on `attempted_at` and nothing else, so its statement
/// must keep the one predicate the index serves.
#[test]
fn the_sweep_ranges_over_attempted_at_and_skips_locked_rows() {
    assert!(DELETE_BATCH_SQL.contains("WHERE attempted_at < $1"));
    assert!(DELETE_BATCH_SQL.contains("LIMIT $2 FOR UPDATE SKIP LOCKED"));
}

/// An org and a person in it, for a notification to belong to.
async fn seed_recipient(db: &DatabaseConnection) -> (Uuid, Uuid) {
    let org = Uuid::new_v4();
    organizations::ActiveModel {
        id: Set(org),
        name: Set("Delivery Retention".into()),
        slug: Set(format!("dr-{}", org.simple())),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed org");
    let user = Uuid::new_v4();
    users::ActiveModel {
        id: Set(user),
        email: Set(Some(format!("dr-{}@example.com", user.simple()))),
        name: Set("Delivery Retention".into()),
        picture: Set(None),
        email_verified: Set(true),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed user");
    (org, user)
}

async fn seed_notification(db: &DatabaseConnection) -> Uuid {
    let (org, user) = seed_recipient(db).await;
    let id = Uuid::new_v4();
    notifications::ActiveModel {
        id: Set(id),
        org_id: Set(org),
        user_id: Set(user),
        kind: Set("announcement".into()),
        title: Set(String::new()),
        body: Set(None),
        link: Set(None),
        subject_kind: Set(None),
        subject_id: Set(None),
        created_at: Set(Utc::now().fixed_offset()),
        read_at: Set(None),
        message_id: Set(None),
        app_id: Set(None),
        thread_key: Set(None),
    }
    .insert(db)
    .await
    .expect("seed notification");
    id
}

async fn seed_delivery(db: &DatabaseConnection, notification: Uuid, channel: &str, days_ago: i64) {
    let at = (Utc::now() - chrono::Duration::days(days_ago)).fixed_offset();
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "INSERT INTO notification_deliveries (notification_id, channel, status, attempted_at) \
         VALUES ($1, $2, 'sent', $3)",
        [notification.into(), channel.into(), at.into()],
    ))
    .await
    .expect("seed delivery");
}

async fn channels_left(db: &DatabaseConnection, notification: Uuid) -> Vec<String> {
    let rows = db
        .query_all_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT channel FROM notification_deliveries WHERE notification_id = $1 \
             ORDER BY channel",
            [notification.into()],
        ))
        .await
        .expect("read deliveries");
    rows.iter()
        .map(|r| r.try_get::<String>("", "channel").unwrap())
        .collect()
}

/// Rows past the window go in batches; rows inside it, and the notification
/// they belong to, stay. Asserts only on this test's own notification: the
/// database is shared, and another test's old rows may go in the same pass.
#[tokio::test]
async fn the_sweep_deletes_only_deliveries_past_the_window() {
    let Some(db) =
        oxy_test_utils::db::test_db::<agentic_runtime::migration::RuntimeMigrator>().await
    else {
        eprintln!("{}", oxy_test_utils::db::SKIP_MSG);
        return;
    };
    let alone = sweeps_alone().await;
    let notification = seed_notification(&db).await;
    seed_delivery(&db, notification, "push", 120).await;
    seed_delivery(&db, notification, "email", 91).await;
    seed_delivery(&db, notification, "slack", 89).await;

    // A batch of one, so the loop has to come round for the second row.
    let deleted = prune_before(&db, cutoff(Utc::now(), 90), 1, Duration::from_secs(30))
        .await
        .expect("prune");

    assert!(deleted >= 2, "{deleted}");
    assert_eq!(channels_left(&db, notification).await, ["slack"]);
    let kept = notifications::Entity::find_by_id(notification)
        .one(&db)
        .await
        .unwrap();
    assert!(kept.is_some(), "the inbox row is not the sweep's to delete");

    // Idempotent: nothing of this test's is left to go.
    prune_expired(&db, 90).await.expect("second pass");
    assert_eq!(channels_left(&db, notification).await, ["slack"]);
    alone.release().await;
}

/// A pass that runs out of time stops after the batch it is in, and says how
/// many went; the next pass takes the rest.
#[tokio::test]
async fn a_pass_stops_on_its_time_budget() {
    let Some(db) =
        oxy_test_utils::db::test_db::<agentic_runtime::migration::RuntimeMigrator>().await
    else {
        eprintln!("{}", oxy_test_utils::db::SKIP_MSG);
        return;
    };
    let alone = sweeps_alone().await;
    // A cutoff of this test's own, older than any other test seeds. Whatever
    // an earlier run that died left behind it goes first, so with the lock
    // held the counts below are exact on a shared database.
    let cutoff = (Utc::now() - chrono::Duration::days(39_000)).fixed_offset();
    let unhurried = Duration::from_secs(30);
    prune_before(&db, cutoff, 100, unhurried)
        .await
        .expect("clear leftovers");
    let notification = seed_notification(&db).await;
    seed_delivery(&db, notification, "push", 40_000).await;
    seed_delivery(&db, notification, "email", 40_000).await;

    let deleted = prune_before(&db, cutoff, 1, Duration::ZERO)
        .await
        .expect("prune");

    assert_eq!(deleted, 1, "one full batch, then the budget");
    assert_eq!(channels_left(&db, notification).await.len(), 1);

    let rest = prune_before(&db, cutoff, 1, unhurried)
        .await
        .expect("next pass");
    assert_eq!(rest, 1);
    assert!(channels_left(&db, notification).await.is_empty());
    alone.release().await;
}
