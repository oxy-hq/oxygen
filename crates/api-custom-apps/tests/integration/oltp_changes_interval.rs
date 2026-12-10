//! An org's relay passes paced to a minimum interval
//! (`oltp_change_relays.min_interval_secs`, set by [`set_interval`]), on the
//! control plane's database. Time is steered as `oltp_changes_marks` steers
//! it: timestamps written in SQL against `now()`, never sleeps. Every test
//! asserting a mark is not due holds that file's sweep lock shared
//! ([`guard`]), so the weekly sweep's test never nudges a mark mid-test.
//!
//! The busy store's timeline runs each 5 s step in one transaction, where
//! `now()` stands still: the mark is written from the timeline, nudged, read
//! for due and drained there, then read back into the timeline.

use std::time::Duration;

use chrono::{DateTime, Utc};
use oxy_custom_apps_data::oltp_changes::relay_marks::{drained, due, nudge, set_interval};
use oxy_server::custom_apps_data_door::oltp_changes::relay::sweep::sweep_once;
use oxy_server::custom_apps_data_door::oltp_changes::relay::{REDRAIN_EVERY, REDRAIN_MARGIN};
use sea_orm::{
    ConnectionTrait, DatabaseBackend, DatabaseConnection, DatabaseTransaction, Statement,
    TransactionTrait,
};
use uuid::Uuid;

use crate::oltp_changes_marks::{
    ENV, enable_oltp_changes, exec, guard, instant, org, org_with_an_app,
};

/// The mark's due entry at the relay's own redrain interval, if it is due:
/// whether it waits, and its interval.
async fn due_now(db: &impl ConnectionTrait, org_id: Uuid) -> Option<(bool, Option<Duration>)> {
    due(db, REDRAIN_MARGIN, REDRAIN_EVERY)
        .await
        .expect("due")
        .into_iter()
        .find(|d| d.org_id == org_id && d.environment == ENV)
        .map(|d| (d.waiting, d.min_interval))
}

/// Nudge now, and say the last drain began `drained_ago` seconds ago.
async fn nudged_now_drained(db: &DatabaseConnection, org_id: Uuid, drained_ago: i64) {
    nudge(db, org_id, ENV).await.expect("nudge");
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE oltp_change_relays \
            SET drain_started_at = now() - make_interval(secs => $3) \
          WHERE org_id = $1 AND environment = $2",
        [org_id.into(), ENV.into(), (drained_ago as f64).into()],
    ))
    .await
    .expect("backdate the drain");
}

async fn min_interval(db: &DatabaseConnection, org_id: Uuid) -> Option<i32> {
    db.query_one_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT min_interval_secs FROM oltp_change_relays \
          WHERE org_id = $1 AND environment = $2",
        [org_id.into(), ENV.into()],
    ))
    .await
    .expect("read the mark")
    .expect("the mark")
    .try_get("", "min_interval_secs")
    .expect("min_interval_secs")
}

/// With no interval, or one cleared, the mark is due exactly as before the
/// column: a drain 20 s ago inside a nudge's margin is past the 10 s redrain
/// interval, and the entry carries no interval.
#[tokio::test]
async fn due_ignores_interval_when_null() {
    let t = org().await;
    let _sweep = guard(&t.db, false).await;
    nudged_now_drained(&t.db, t.org_id, 20).await;
    assert_eq!(due_now(&t.db, t.org_id).await, Some((true, None)));
    set_interval(&t.db, t.org_id, ENV, Some(300))
        .await
        .expect("set");
    assert_eq!(due_now(&t.db, t.org_id).await, None, "paced to 300 s");
    set_interval(&t.db, t.org_id, ENV, None)
        .await
        .expect("clear");
    assert_eq!(due_now(&t.db, t.org_id).await, Some((true, None)));
    // An interval below the redrain interval changes nothing either.
    set_interval(&t.db, t.org_id, ENV, Some(0))
        .await
        .expect("set");
    assert_eq!(
        due_now(&t.db, t.org_id).await,
        Some((true, Some(Duration::ZERO)))
    );
}

/// A store written all the time: nudged now, its last drain 100 s ago is
/// inside a 300 s interval, so it is not due; 301 s ago is past it.
#[tokio::test]
async fn due_paces_a_busy_mark_to_its_interval() {
    let t = org().await;
    let _sweep = guard(&t.db, false).await;
    set_interval(&t.db, t.org_id, ENV, Some(300))
        .await
        .expect("set");
    nudged_now_drained(&t.db, t.org_id, 100).await;
    assert_eq!(due_now(&t.db, t.org_id).await, None, "inside the interval");
    nudged_now_drained(&t.db, t.org_id, 301).await;
    assert_eq!(
        due_now(&t.db, t.org_id).await,
        Some((true, Some(Duration::from_secs(300)))),
        "past the interval"
    );
}

/// The first write after an idle hour ships at the next sweep: the interval
/// has long passed since the last drain began, so nothing waits 300 s.
#[tokio::test]
async fn due_is_immediate_after_idle() {
    let t = org().await;
    set_interval(&t.db, t.org_id, ENV, Some(300))
        .await
        .expect("set");
    nudged_now_drained(&t.db, t.org_id, 3600).await;
    assert_eq!(
        due_now(&t.db, t.org_id).await,
        Some((true, Some(Duration::from_secs(300))))
    );
}

/// One step of the busy store's timeline: offsets in seconds before the
/// step's `now()`, or `None`.
#[derive(Clone, Copy, Debug, Default)]
struct Mark {
    nudged: Option<f64>,
    drained: Option<f64>,
    pending: Option<f64>,
}

/// Write `mark`, `elapsed` seconds after it was read, as of `tx`'s `now()`.
async fn write_mark(tx: &DatabaseTransaction, org_id: Uuid, mark: Mark, elapsed: f64) {
    let ago = |at: Option<f64>| at.map(|a| a + elapsed);
    tx.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE oltp_change_relays \
            SET nudged_at = now() - make_interval(secs => $3), \
                drain_started_at = now() - make_interval(secs => $4), \
                pending_since = now() - make_interval(secs => $5) \
          WHERE org_id = $1 AND environment = $2",
        [
            org_id.into(),
            ENV.into(),
            ago(mark.nudged).into(),
            ago(mark.drained).into(),
            ago(mark.pending).into(),
        ],
    ))
    .await
    .expect("write the mark");
}

/// The mark as offsets before `tx`'s `now()`.
async fn read_mark(tx: &DatabaseTransaction, org_id: Uuid) -> Mark {
    let row = tx
        .query_one_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT EXTRACT(EPOCH FROM now() - nudged_at)::float8 AS nudged, \
                    EXTRACT(EPOCH FROM now() - drain_started_at)::float8 AS drained, \
                    EXTRACT(EPOCH FROM now() - pending_since)::float8 AS pending \
               FROM oltp_change_relays WHERE org_id = $1 AND environment = $2",
            [org_id.into(), ENV.into()],
        ))
        .await
        .expect("read the mark")
        .expect("the mark");
    Mark {
        nudged: row.try_get("", "nudged").expect("nudged"),
        drained: row.try_get("", "drained").expect("drained"),
        pending: row.try_get("", "pending").expect("pending"),
    }
}

async fn now_of(tx: &DatabaseTransaction) -> DateTime<Utc> {
    tx.query_one_raw(Statement::from_string(
        DatabaseBackend::Postgres,
        "SELECT now() AS now",
    ))
    .await
    .expect("now")
    .expect("a row")
    .try_get("", "now")
    .expect("now")
}

/// Nudged every 5 s sweep for ten minutes under a 300 s interval, the store
/// gets at most ⌈600/300⌉+1 passes while it is written, and one more after:
/// the last pass begins a margin after the last write, so the redrain sees
/// that write's commit, and then the mark settles with nothing waiting.
#[tokio::test]
async fn a_busy_mark_passes_once_per_interval_and_its_last_write_ships() {
    const STEP: f64 = 5.0;
    const BURST: f64 = 600.0;
    const INTERVAL: i32 = 300;
    let t = org().await;
    let _sweep = guard(&t.db, false).await;
    // The mark, made with no nudge: the timeline's first step nudges it.
    set_interval(&t.db, t.org_id, ENV, Some(INTERVAL))
        .await
        .expect("set");
    let mut mark = Mark::default();
    let mut passes = Vec::new();
    let mut at = 0.0;
    while at <= BURST + 2.0 * f64::from(INTERVAL) {
        let tx = t.db.begin().await.expect("begin");
        write_mark(&tx, t.org_id, mark, STEP).await;
        if at <= BURST {
            nudge(&tx, t.org_id, ENV).await.expect("nudge");
        }
        if due_now(&tx, t.org_id).await.is_some() {
            passes.push(at);
            drained(&tx, t.org_id, ENV, now_of(&tx).await, REDRAIN_MARGIN)
                .await
                .expect("drained");
        }
        mark = read_mark(&tx, t.org_id).await;
        tx.commit().await.expect("commit");
        at += STEP;
    }
    let during = passes.iter().filter(|&&p| p <= BURST).count();
    let bound = (BURST / f64::from(INTERVAL)).ceil() as usize + 1;
    assert!(during <= bound, "{during} passes while written: {passes:?}");
    let last = *passes.last().expect("a pass");
    assert!(
        last >= BURST + REDRAIN_MARGIN.as_secs_f64(),
        "the last pass began a margin after the last write: {passes:?}"
    );
    assert!(passes.len() <= bound + 1, "one redrain after: {passes:?}");
    assert!(mark.pending.is_none(), "settled: {mark:?}");
}

/// A paced mark's change waits out its interval by design: 400 s waiting
/// under a 600 s interval is not stale, though it is past the 5 minute
/// bound, and the same wait with the interval cleared alarms.
#[tokio::test]
async fn sweep_does_not_alarm_stale_within_interval() {
    let t = org_with_an_app().await;
    let _sweep = guard(&t.db, false).await;
    enable_oltp_changes(&t).await;
    nudge(&t.db, t.org_id, ENV).await.expect("nudge");
    set_interval(&t.db, t.org_id, ENV, Some(600))
        .await
        .expect("set");
    exec(
        &t.db,
        "UPDATE oltp_change_relays SET pending_since = now() - interval '400 seconds' \
          WHERE org_id = $1 AND environment = $2",
        t.org_id,
    )
    .await;
    let report = sweep_once(&t.db, crate::QUEUE).await.expect("sweep");
    assert!(!report.stale.contains(&t.org_id), "{report:?}");

    set_interval(&t.db, t.org_id, ENV, None)
        .await
        .expect("clear");
    let report = sweep_once(&t.db, crate::QUEUE).await.expect("sweep");
    assert!(report.stale.contains(&t.org_id), "{report:?}");
}

/// A busy paced mark due again, its pass queued but not yet drained: the
/// wait counts from the drain before, so it is already past the interval.
/// 60 s past a 300 s interval (a pass waking a cold store, say) is not
/// stale; 5 min and 10 s past it is, at every sweep outside a backoff.
#[tokio::test]
async fn sweep_gives_a_paced_pass_in_flight_its_headroom() {
    let t = org_with_an_app().await;
    let _sweep = guard(&t.db, false).await;
    enable_oltp_changes(&t).await;
    set_interval(&t.db, t.org_id, ENV, Some(300))
        .await
        .expect("set");
    let waited = async |secs: f64| {
        nudged_now_drained(&t.db, t.org_id, secs as i64).await;
        t.db.execute_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "UPDATE oltp_change_relays \
                SET pending_since = now() - make_interval(secs => $3) \
              WHERE org_id = $1 AND environment = $2",
            [t.org_id.into(), ENV.into(), secs.into()],
        ))
        .await
        .expect("backdate the wait");
        assert_eq!(
            due_now(&t.db, t.org_id).await,
            Some((true, Some(Duration::from_secs(300)))),
            "due and waiting after {secs} s"
        );
        sweep_once(&t.db, crate::QUEUE)
            .await
            .expect("sweep")
            .stale
            .contains(&t.org_id)
    };
    assert!(!waited(360.0).await, "a minute past the interval");
    assert!(waited(610.0).await, "five minutes past the interval");
    assert!(waited(610.0).await, "and again at the next sweep");
}

/// Setting an interval makes a missing mark with no nudge, so it is not due;
/// clearing it keeps the mark and its nudge. (The staff route bounds the
/// value: `oltp_changes_staff`.)
#[tokio::test]
async fn set_interval_creates_and_clears() {
    let t = org().await;
    let _sweep = guard(&t.db, false).await;
    set_interval(&t.db, t.org_id, ENV, Some(300))
        .await
        .expect("set");
    assert_eq!(min_interval(&t.db, t.org_id).await, Some(300));
    assert_eq!(instant(&t.db, t.org_id, "nudged_at").await, None);
    assert_eq!(due_now(&t.db, t.org_id).await, None, "never nudged");

    nudge(&t.db, t.org_id, ENV).await.expect("nudge");
    set_interval(&t.db, t.org_id, ENV, None)
        .await
        .expect("clear");
    assert_eq!(min_interval(&t.db, t.org_id).await, None);
    assert!(instant(&t.db, t.org_id, "nudged_at").await.is_some());
    assert!(due_now(&t.db, t.org_id).await.is_some(), "the nudge stands");
}
