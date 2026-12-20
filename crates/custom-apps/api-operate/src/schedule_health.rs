//! How a scheduled function's last fires went, for the Functions list: the
//! newest fire, its status, and how many in a row (newest first) failed.
//!
//! One query for every scheduled function of the build, not one per function:
//! a `LATERAL` probe per function name (the shape of `recent_traces`) reads
//! that function's newest [`CHECKED`] `mode = 'schedule'` rows and stops, so a
//! `*/1` cron costs 20 index entries, not the 43k fires of the window. The
//! probe walks `idx_app_function_invocations_app_fn_env_created` `(app_id,
//! function_name, environment, created_at DESC, id DESC)`, bounded to the last
//! [`LOOKBACK_DAYS`] days. A function that has not fired in that window reads
//! `checked: 0`.
//!
//! **Failure is the pager's rule**, [`counted_as_failure`] (a fingerprint, or
//! an `error` / `timeout` status), applied to each row in Rust: the same
//! function the invocation listings mark `failed` with, so the badge here and
//! the History row cannot disagree. A `cancelled` or `shed` fire is not a
//! failure, and it ends the run of failures as a success does.

use std::collections::HashMap;

use chrono::{DateTime, Duration, Utc};
use sea_orm::{DatabaseConnection, DbBackend, FromQueryResult, Statement, Value};
use serde::Serialize;
use uuid::Uuid;

use super::environment_scope::ScopeError;
use super::invocations::counted_as_failure;

/// The most fires read per function.
pub const CHECKED: i64 = 20;
/// How far back a fire is looked for.
pub const LOOKBACK_DAYS: i64 = 30;

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct ScheduleHealth {
    /// RFC 3339: when the newest fire started. `None` when none was read.
    pub last_at: Option<String>,
    pub last_status: Option<String>,
    /// Failures counted from the newest fire back until one that was not;
    /// equal to `checked` when every fire read failed.
    pub consecutive_failures: u32,
    /// How many fires were read, at most [`CHECKED`].
    pub checked: u32,
}

/// One fire, as far as the health reads it.
#[derive(Debug, FromQueryResult)]
struct Fire {
    function_name: String,
    created_at: DateTime<Utc>,
    status: String,
    failure_fingerprint: Option<String>,
}

impl ScheduleHealth {
    /// The health of `fires`, newest first.
    fn of(fires: &[Fire]) -> Self {
        let consecutive = fires
            .iter()
            .take_while(|f| counted_as_failure(&f.status, f.failure_fingerprint.as_deref()))
            .count();
        Self {
            last_at: fires.first().map(|f| f.created_at.to_rfc3339()),
            last_status: fires.first().map(|f| f.status.clone()),
            consecutive_failures: consecutive as u32,
            checked: fires.len() as u32,
        }
    }
}

/// The health of each of `functions` (a scheduled function of `app_id`'s
/// build) in `environment`: one entry per name, `checked: 0` for one that has
/// not fired in the window.
pub(crate) async fn load(
    db: &DatabaseConnection,
    app_id: Uuid,
    environment: &str,
    functions: &[String],
    now: DateTime<Utc>,
) -> Result<HashMap<String, ScheduleHealth>, ScopeError> {
    if functions.is_empty() {
        return Ok(HashMap::new());
    }
    let names: Vec<String> = functions.to_vec();
    let values: Vec<Value> = vec![
        app_id.into(),
        environment.into(),
        (now - Duration::days(LOOKBACK_DAYS)).into(),
        CHECKED.into(),
        names.into(),
    ];
    let sql = "SELECT i.function_name, i.created_at, i.status, i.failure_fingerprint \
         FROM unnest($5::text[]) AS f(name) \
         CROSS JOIN LATERAL ( \
           SELECT function_name, created_at, status, failure_fingerprint, id \
           FROM app_function_invocations \
           WHERE app_id = $1 AND function_name = f.name AND environment = $2 \
             AND mode = 'schedule' AND created_at >= $3 \
           ORDER BY created_at DESC, id DESC LIMIT $4 \
         ) i ORDER BY i.function_name, i.created_at DESC, i.id DESC";
    let fires = Fire::find_by_statement(Statement::from_sql_and_values(
        DbBackend::Postgres,
        sql,
        values,
    ))
    .all(db)
    .await
    .map_err(|e| ScopeError::internal("schedule health query failed", e))?;
    let mut by_function: HashMap<String, Vec<Fire>> = HashMap::new();
    for fire in fires {
        by_function
            .entry(fire.function_name.clone())
            .or_default()
            .push(fire);
    }
    Ok(functions
        .iter()
        .map(|name| {
            let fires = by_function.remove(name).unwrap_or_default();
            (name.clone(), ScheduleHealth::of(&fires))
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fire(minutes_ago: i64, status: &str, fingerprint: Option<&str>) -> Fire {
        Fire {
            function_name: "f".into(),
            created_at: Utc::now() - Duration::minutes(minutes_ago),
            status: status.into(),
            failure_fingerprint: fingerprint.map(str::to_string),
        }
    }

    #[test]
    fn no_fires_is_checked_zero() {
        let health = ScheduleHealth::of(&[]);
        assert_eq!(
            health,
            ScheduleHealth {
                last_at: None,
                last_status: None,
                consecutive_failures: 0,
                checked: 0
            }
        );
    }

    #[test]
    fn failures_count_from_the_newest_until_one_that_was_not() {
        let fires = [
            fire(1, "error", None),
            fire(2, "success", Some("fp")), // a success that caught a host failure
            fire(3, "timeout", None),
            fire(4, "success", None),
            fire(5, "error", None),
        ];
        let health = ScheduleHealth::of(&fires);
        assert_eq!(health.consecutive_failures, 3);
        assert_eq!(health.checked, 5);
        assert_eq!(health.last_status.as_deref(), Some("error"));
    }

    #[test]
    fn a_healthy_newest_fire_resets_the_run_and_every_failure_equals_checked() {
        let healthy = [fire(1, "success", None), fire(2, "error", None)];
        assert_eq!(ScheduleHealth::of(&healthy).consecutive_failures, 0);
        let cancelled = [fire(1, "cancelled", None), fire(2, "error", None)];
        assert_eq!(ScheduleHealth::of(&cancelled).consecutive_failures, 0);
        let all = [fire(1, "error", None), fire(2, "timeout", None)];
        let health = ScheduleHealth::of(&all);
        assert_eq!(health.consecutive_failures, health.checked);
    }
}
