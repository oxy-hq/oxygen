//! `oxy dev seed` — a few anomalies for the Insights Inbox.
//!
//! The inbox is filled by a monitor scan (`.monitor.yml`), which needs the
//! warehouse data and a long enough history, so a fresh box shows an empty
//! inbox. These rows are what a scan of `examples/.monitor.yml` would have
//! written, dated relative to now so "detected 2 days ago" stays true: a re-run
//! moves the existing rows forward instead of adding new ones.
//!
//! They are written wherever the seeded workspace defines the monitors they refer
//! to (its `.monitor.yml` names the measures below), so `examples` gets them with
//! or without `--fixtures` and a workspace without those monitors (`demo_project`)
//! gets none. The Insights Inbox flow asserts one of them by name.
//!
//! Rows are keyed by a derived id, so they are written once and then re-dated;
//! a row someone acknowledged or dismissed keeps its status. Re-dating parks
//! every seeded row on a day of its own first: moved one at a time, a row could
//! land on the day another seeded row of the same measure still holds (a re-run
//! 9 days later moves `revenue-drop` onto `revenue-dip`'s day) and the
//! one-anomaly-per-period index refuses it.

use std::path::Path;

use chrono::{DateTime, Duration, DurationRound, Utc};
use entity::metric_anomalies;
use oxy_shared::errors::OxyError;
use oxy_shared::theme::StyledText;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, ConnectionTrait, DatabaseConnection,
    EntityTrait, IntoActiveModel, QueryFilter, TransactionTrait,
};
use uuid::Uuid;

/// One seeded anomaly: a daily bucket `days_ago` days back.
struct Spec {
    key: &'static str,
    measure: &'static str,
    label: &'static str,
    days_ago: i64,
    observed: f64,
    expected: f64,
    severity: &'static str,
    z_score: f64,
}

const SPECS: &[Spec] = &[
    Spec {
        key: "revenue-drop",
        measure: "orders.total_order_value",
        label: "Daily order revenue",
        days_ago: 2,
        observed: 18_400.0,
        expected: 31_200.0,
        severity: "high",
        z_score: -4.1,
    },
    Spec {
        key: "orders-spike",
        measure: "orders.total_orders",
        label: "Daily order count",
        days_ago: 5,
        observed: 412.0,
        expected: 286.0,
        severity: "medium",
        z_score: 3.2,
    },
    Spec {
        key: "revenue-dip",
        measure: "orders.total_order_value",
        label: "Daily order revenue",
        days_ago: 11,
        observed: 24_100.0,
        expected: 29_800.0,
        severity: "low",
        z_score: -2.4,
    },
    Spec {
        key: "orders-drop",
        measure: "orders.total_orders",
        label: "Daily order count",
        days_ago: 17,
        observed: 190.0,
        expected: 281.0,
        severity: "medium",
        z_score: -3.0,
    },
];

fn anomaly_id(workspace_id: Uuid, key: &str) -> Uuid {
    Uuid::new_v5(
        &Uuid::NAMESPACE_DNS,
        format!("oxy.anomaly-seed.{workspace_id}.{key}").as_bytes(),
    )
}

/// The day bucket `days_ago` before `now`, midnight UTC to midnight UTC.
fn bucket(now: DateTime<Utc>, days_ago: i64) -> (DateTime<Utc>, DateTime<Utc>) {
    let today = now.duration_trunc(Duration::days(1)).unwrap_or(now);
    let start = today - Duration::days(days_ago);
    (start, start + Duration::days(1))
}

/// Does the workspace's `.monitor.yml` name every measure the seeded anomalies refer to?
fn defines_demo_monitors(workspace_dir: &Path) -> bool {
    let Ok(monitors) = std::fs::read_to_string(workspace_dir.join(".monitor.yml")) else {
        return false;
    };
    SPECS.iter().all(|s| monitors.contains(s.measure))
}

/// Write or re-date the demo anomalies in `workspace_id`, when the workspace at
/// `workspace_dir` defines the monitors they belong to.
pub async fn seed_demo_anomalies(
    conn: &DatabaseConnection,
    workspace_id: Uuid,
    workspace_dir: &Path,
) {
    // Like the threads, invented rows cost nothing on a non-local database.
    if !super::seed_partners::is_local_db() || !defines_demo_monitors(workspace_dir) {
        return;
    }
    // Warns instead of failing, like the threads: the demo is a convenience on a usable workspace.
    match seed_at(conn, workspace_id, Utc::now()).await {
        Ok(()) => println!(
            "{} {} Insights Inbox anomalies (dated from today)",
            "📈".info(),
            SPECS.len()
        ),
        Err(e) => println!("{} demo anomalies not seeded: {e}", "⚠️".warning()),
    }
}

/// Delete the seeded anomalies of `workspace_id` (`oxy dev seed --clear`).
pub async fn clear_demo_anomalies(
    conn: &DatabaseConnection,
    workspace_id: Uuid,
) -> Result<(), OxyError> {
    let ids: Vec<Uuid> = SPECS
        .iter()
        .map(|s| anomaly_id(workspace_id, s.key))
        .collect();
    metric_anomalies::Entity::delete_many()
        .filter(metric_anomalies::Column::Id.is_in(ids))
        .exec(conn)
        .await
        .map_err(|e| OxyError::DBError(format!("clear seeded anomalies: {e}")))?;
    Ok(())
}

/// The row a scan of the spec's monitor would have written.
fn new_row(
    spec: &Spec,
    workspace_id: Uuid,
    id: Uuid,
    (start, end): (DateTime<Utc>, DateTime<Utc>),
    (detected, now): (DateTime<Utc>, DateTime<Utc>),
) -> metric_anomalies::ActiveModel {
    let margin = (spec.expected - spec.observed).abs() / spec.z_score.abs() * 1.96;
    metric_anomalies::ActiveModel {
        id: Set(id),
        workspace_id: Set(workspace_id),
        measure: Set(spec.measure.to_string()),
        time_dimension: Set("orders.order_date".to_string()),
        granularity: Set("day".to_string()),
        period_start: Set(start.fixed_offset()),
        period_end: Set(end.fixed_offset()),
        observed: Set(spec.observed),
        expected: Set(spec.expected),
        lower_bound: Set(spec.expected - margin),
        upper_bound: Set(spec.expected + margin),
        z_score: Set(spec.z_score),
        severity: Set(spec.severity.to_string()),
        status: Set("new".to_string()),
        label: Set(Some(spec.label.to_string())),
        dimension_key: Set(String::new()),
        seasonal_period: Set(Some(7)),
        detected_at: Set(detected.fixed_offset()),
        updated_at: Set(now.fixed_offset()),
        // No filters, explanation, event or cohort: the columns a scan fills later stay NULL.
        ..Default::default()
    }
}

/// Where a seeded row waits while the others move: a day in 1970 of its own
/// (`index` days past the epoch), which no scan writes and no target is.
fn parking(index: usize) -> (DateTime<Utc>, DateTime<Utc>) {
    let start = DateTime::<Utc>::UNIX_EPOCH + Duration::days(index as i64);
    (start, start + Duration::days(1))
}

pub(super) async fn seed_at(
    conn: &DatabaseConnection,
    workspace_id: Uuid,
    now: DateTime<Utc>,
) -> Result<(), OxyError> {
    let db = |e: sea_orm::DbErr| OxyError::DBError(format!("seed anomalies: {e}"));
    let txn = conn.begin().await.map_err(db)?;
    let existing = park_existing(&txn, workspace_id).await.map_err(db)?;
    for spec in SPECS {
        let row = existing
            .iter()
            .find(|(key, _)| *key == spec.key)
            .map(|(_, row)| row.clone());
        place(&txn, spec, workspace_id, row, now)
            .await
            .map_err(db)?;
    }
    txn.commit().await.map_err(db)
}

/// Move every seeded row that exists onto its [`parking`] day, and return them as they were.
async fn park_existing(
    conn: &impl ConnectionTrait,
    workspace_id: Uuid,
) -> Result<Vec<(&'static str, metric_anomalies::Model)>, sea_orm::DbErr> {
    let mut existing = Vec::new();
    for (index, spec) in SPECS.iter().enumerate() {
        let id = anomaly_id(workspace_id, spec.key);
        if let Some(row) = metric_anomalies::Entity::find_by_id(id).one(conn).await? {
            set_period(row.clone().into_active_model(), parking(index), conn).await?;
            existing.push((spec.key, row));
        }
    }
    Ok(existing)
}

/// Re-date `existing` (parked) to the spec's day as of `now`, or write the row when there is none.
async fn place(
    conn: &impl ConnectionTrait,
    spec: &Spec,
    workspace_id: Uuid,
    existing: Option<metric_anomalies::Model>,
    now: DateTime<Utc>,
) -> Result<(), sea_orm::DbErr> {
    let (start, end) = bucket(now, spec.days_ago);
    let detected = (end + Duration::hours(6)).min(now);
    let Some(row) = existing else {
        let id = anomaly_id(workspace_id, spec.key);
        new_row(spec, workspace_id, id, (start, end), (detected, now))
            .insert(conn)
            .await?;
        return Ok(());
    };
    let mut row = row.into_active_model();
    row.detected_at = Set(detected.fixed_offset());
    row.updated_at = Set(now.fixed_offset());
    set_period(row, (start, end), conn).await
}

async fn set_period(
    mut row: metric_anomalies::ActiveModel,
    (start, end): (DateTime<Utc>, DateTime<Utc>),
    conn: &impl ConnectionTrait,
) -> Result<(), sea_orm::DbErr> {
    row.period_start = Set(start.fixed_offset());
    row.period_end = Set(end.fixed_offset());
    row.update(conn).await.map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn only_a_workspace_that_defines_the_monitors_gets_the_anomalies() {
        let dir = std::env::temp_dir().join(format!("oxy-anomaly-seed-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!defines_demo_monitors(&dir), "no .monitor.yml");
        std::fs::write(
            dir.join(".monitor.yml"),
            "monitors:\n  - measure: orders.total_orders\n",
        )
        .unwrap();
        assert!(!defines_demo_monitors(&dir), "one measure of two");
        let all: String = SPECS
            .iter()
            .map(|s| format!("  - measure: {}\n", s.measure))
            .collect();
        std::fs::write(dir.join(".monitor.yml"), format!("monitors:\n{all}")).unwrap();
        assert!(defines_demo_monitors(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn keys_are_unique_and_ids_are_per_workspace() {
        let keys: std::collections::HashSet<_> = SPECS.iter().map(|s| s.key).collect();
        assert_eq!(keys.len(), SPECS.len());
        let (a, b) = (Uuid::from_u128(1), Uuid::from_u128(2));
        assert_eq!(anomaly_id(a, "k"), anomaly_id(a, "k"));
        assert_ne!(anomaly_id(a, "k"), anomaly_id(b, "k"));
    }

    #[test]
    fn buckets_are_whole_days_before_now_and_all_in_the_past() {
        let now = Utc.with_ymd_and_hms(2026, 12, 11, 15, 30, 0).unwrap();
        for s in SPECS {
            let (start, end) = bucket(now, s.days_ago);
            assert_eq!(end - start, Duration::days(1));
            assert!(end <= now, "{} ends in the future", s.key);
        }
    }

    #[test]
    fn parking_days_are_distinct_and_never_a_target() {
        let now = Utc.with_ymd_and_hms(2026, 12, 20, 3, 0, 0).unwrap();
        let parked: std::collections::HashSet<_> = (0..SPECS.len()).map(parking).collect();
        assert_eq!(parked.len(), SPECS.len());
        for s in SPECS {
            assert!(!parked.contains(&bucket(now, s.days_ago)), "{}", s.key);
        }
    }

    #[test]
    fn the_drop_and_spike_point_the_way_their_z_score_says() {
        for s in SPECS {
            assert_eq!(s.observed < s.expected, s.z_score < 0.0, "{}", s.key);
        }
    }
}
