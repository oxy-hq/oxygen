//! Anomaly scans that keep failing.
//!
//! A scan is one run a day, so the failure rate cannot see it: Poke House's
//! scans failed on every run for six weeks (14 Nov to 29 Dec 2026) with the
//! workspace reading Healthy, and an inbox with nothing in it looks like a
//! quiet month.

use sea_orm::{DatabaseBackend, DatabaseConnection, DbErr, FromQueryResult, Statement};
use uuid::Uuid;

use crate::evaluator::{DimensionResult, HealthStatus, WorkspaceSignals};

/// How many of a schedule's last scans must all have failed. One failure is
/// often a warehouse that was briefly away, and the next scan covers its day.
const IN_A_ROW: i64 = 3;

#[derive(Debug, FromQueryResult)]
struct FailingScanRow {
    workspace_id: Uuid,
    error: String,
}

/// Each workspace with an enabled scan schedule whose last [`IN_A_ROW`]
/// finished runs all failed, with the latest run's error.
///
/// By schedule and not by workspace, so a daily scan that works does not hide a
/// weekly one that never does. Reads a few rows per schedule through
/// `idx_agentic_runs_schedule_id_created_at`.
pub(crate) async fn failing_scans(
    db: &DatabaseConnection,
    workspace_id: Option<Uuid>,
) -> Result<Vec<(Uuid, String)>, DbErr> {
    let rows = FailingScanRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT DISTINCT ON (s.workspace_id) s.workspace_id, \
                COALESCE(r.errors[1], 'no error recorded') AS error \
         FROM agentic_schedules s \
         CROSS JOIN LATERAL ( \
             SELECT array_agg(last.error_message ORDER BY last.created_at DESC) AS errors, \
                    COUNT(*) FILTER (WHERE last.task_status <> 'done') AS failed, \
                    MAX(last.created_at) AS latest \
             FROM ( \
                 SELECT error_message, task_status, created_at FROM agentic_runs \
                 WHERE schedule_id = s.id AND task_status IN ('done', 'failed', 'timed_out') \
                 ORDER BY created_at DESC LIMIT $1 \
             ) last \
         ) r \
         WHERE s.target_kind = 'monitor_scan' AND s.enabled AND r.failed = $1 \
           AND ($2::uuid IS NULL OR s.workspace_id = $2) \
         ORDER BY s.workspace_id, r.latest DESC",
        [IN_A_ROW.into(), workspace_id.into()],
    ))
    .all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| (r.workspace_id, r.error))
        .collect())
}

/// Job liveness with the workspace's failing scans in it. They make a healthy
/// `rate` (the run failure rate) Degraded, not Unhealthy: the workspace still
/// answers, and only Unhealthy pages.
pub(crate) fn job_liveness(rate: DimensionResult, s: &WorkspaceSignals) -> DimensionResult {
    let Some(error) = &s.failing_anomaly_scan else {
        return rate;
    };
    let scans = format!("anomaly scans keep failing: {error}");
    DimensionResult {
        dimension: rate.dimension,
        status: rate.status.max(HealthStatus::Degraded),
        reason: Some(match rate.reason {
            Some(rate) => format!("{rate}; {scans}"),
            None => scans,
        }),
    }
}

#[cfg(test)]
mod tests {
    use sea_orm::ConnectionTrait;

    use super::*;
    use crate::evaluator::{HealthDimension, HealthThresholds, evaluate};
    use crate::queries::gather_signals;
    use crate::test_support::{SKIP_MSG, test_db};

    #[test]
    fn failing_scans_are_reported_whatever_the_failure_rate() {
        let evaluated = |s: &WorkspaceSignals| {
            let health = evaluate(s, &HealthThresholds::default());
            let mut dimensions = health.dimensions.into_iter();
            let dimension = dimensions.find(|d| d.dimension == HealthDimension::JobLiveness);
            let dimension = dimension.expect("always evaluated");
            (dimension.status, dimension.reason.unwrap_or_default())
        };
        let mut s = WorkspaceSignals::empty(Uuid::nil());
        s.total_runs = 300;
        s.failed_runs = 1;
        s.failing_anomaly_scan = Some("no model".into());
        let (status, reason) = evaluated(&s);
        assert_eq!(status, HealthStatus::Degraded);
        assert_eq!(reason, "anomaly scans keep failing: no model");

        s.failed_runs = 200;
        let (status, reason) = evaluated(&s);
        assert_eq!(status, HealthStatus::Unhealthy);
        assert!(reason.contains("200/300 runs failed"), "{reason}");
        assert!(
            reason.ends_with("anomaly scans keep failing: no model"),
            "{reason}"
        );
    }

    async fn run(db: &DatabaseConnection, sql: &str, values: Vec<sea_orm::Value>) {
        let statement = Statement::from_sql_and_values(DatabaseBackend::Postgres, sql, values);
        db.execute_raw(statement).await.expect("seed");
    }

    /// A scan schedule whose runs ended as `statuses`, oldest first, a day
    /// apart. Each failure's error is its place in that order.
    async fn schedule(db: &DatabaseConnection, ws: Uuid, enabled: bool, statuses: &[&str]) {
        let id = Uuid::new_v4().to_string();
        run(
            db,
            "INSERT INTO agentic_schedules \
                (id, workspace_id, name, target_kind, target_ref, cron_expr, timezone, enabled, \
                 next_run_at, missed_runs, created_at, updated_at) \
             VALUES ($1, $2, 'scan', 'monitor_scan', $1, '0 14 * * *', 'UTC', $3, now(), 0, \
                     now(), now())",
            vec![id.clone().into(), ws.into(), enabled.into()],
        )
        .await;
        for (i, status) in statuses.iter().enumerate() {
            let age_days = (statuses.len() - i) as i32;
            run(
                db,
                "INSERT INTO agentic_runs \
                    (id, workspace_id, question, task_status, source_type, schedule_id, \
                     error_message, attempt, created_at, updated_at) \
                 VALUES ($1, $2, '', $3, 'monitor_scan', $4, $5, 0, \
                         now() - make_interval(days => $6), now())",
                vec![
                    Uuid::new_v4().to_string().into(),
                    ws.into(),
                    (*status).into(),
                    id.clone().into(),
                    format!("error {i}").into(),
                    age_days.into(),
                ],
            )
            .await;
        }
    }

    async fn reported(db: &DatabaseConnection, ws: Uuid) -> Option<String> {
        let signals = gather_signals(db, &HealthThresholds::default(), Some(ws)).await;
        let mut signals = signals.expect("signals").into_iter();
        signals.find(|s| s.workspace_id == ws)?.failing_anomaly_scan
    }

    #[tokio::test]
    async fn a_schedule_whose_last_scans_all_failed_is_reported_with_the_latest_error() {
        let Some(db) = test_db().await else {
            eprintln!("{SKIP_MSG}");
            return;
        };
        let ws = Uuid::new_v4();
        // A scan running now has not failed yet, and has not succeeded either.
        let failing = ["done", "failed", "failed", "failed", "running"];
        schedule(&db, ws, true, &failing).await;
        // Another tier that works does not hide it.
        schedule(&db, ws, true, &["done", "done", "done"]).await;

        assert_eq!(reported(&db, ws).await.as_deref(), Some("error 3"));
    }

    #[tokio::test]
    async fn scans_that_recovered_are_new_or_are_switched_off_are_not_reported() {
        let Some(db) = test_db().await else {
            eprintln!("{SKIP_MSG}");
            return;
        };
        for (enabled, statuses) in [
            (true, ["failed", "failed", "failed", "done"].as_slice()),
            (true, &["failed", "failed"]),
            (false, &["failed", "failed", "failed"]),
        ] {
            let ws = Uuid::new_v4();
            schedule(&db, ws, enabled, statuses).await;
            assert_eq!(reported(&db, ws).await, None, "{enabled} {statuses:?}");
        }
    }
}
