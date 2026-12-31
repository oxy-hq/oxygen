//! Two queue gauges the depth gauges cannot stand in for, on the worker's
//! `GET /metrics` (`worker_metrics`):
//!
//! | Metric | Type | Labels | Reads |
//! |---|---|---|---|
//! | `oxy_queue_oldest_queued_age_seconds` | gauge | `task_kind` | the oldest claimable `queued` row per kind |
//! | `oxy_queue_pauses_active` | gauge | (none) | unexpired operator rows of `agentic_queue_pauses` (not an app's hold or a function pause) |
//! | `oxy_lane_in_flight` | gauge | `lane` | root runs a live driver holds, per queue lane |
//! | `oxy_lane_waiting` | gauge | `lane` | root runs with queued work nobody is driving, per lane |
//! | `oxy_lane_oldest_wait_seconds` | gauge | `lane` | age of the oldest of those, per lane |
//! | `oxy_lane_limit` | gauge | `lane` | the lane's `max_in_flight`; ABSENT for a lane with none |
//!
//! The lane series are one sample per lane of the process's lane map, zeros
//! included, so a lane that reads 0 is measured and a missing one means the read
//! failed. They come from `oxy_airconductor::crud::lanes` (`lane_stats` and
//! `list_lane_limits`), are DB-sourced and identical on every replica: aggregate
//! with `max`. Alert on `oxy_lane_waiting > 0` with `oxy_lane_in_flight` at
//! `oxy_lane_limit` for long, which is a lane held full by design, not an outage.
//!
//! **Why age and not depth.** Depth says how much is waiting; it does not say
//! whether anything is moving. Ten queued tasks that are each a second old is
//! a healthy fleet, and one that is ten minutes old is an outage, and the
//! depth gauge reads lower for the outage. Age is the schedule-to-start
//! latency of the work nobody has started yet, which is the number an SLO is
//! written against.
//!
//! **A row counts once it is claimable** (`available_at <= now()`), from the
//! later of `available_at` and its last write. A retry waiting out its
//! backoff, or a deferred task, is waiting on purpose and is not counted.
//!
//! **A pause holds work on purpose too, and is not subtracted.** The age keeps
//! rising while an operator holds the queue, because the work is in fact
//! waiting. Alert on the age only while `oxy_queue_pauses_active == 0`, and
//! alert on a pause that has been active for hours as its own condition: it
//! is almost always one somebody forgot.
//!
//! **An app's hold of its own work is left out of both** (pause scope `app`,
//! `oxy_airconductor::crud::pauses`). It is routine and may last days, so it
//! is not a forgotten pause, and the rows it holds are not counted in the
//! age: otherwise one app holding its work would page with
//! `oxy_queue_pauses_active` at 0. **So is an operator's pause of one app
//! function** (scopes `app_function`, `app_function_schedule`): it is set,
//! shown and lifted in the app's console, where it already was before it
//! held queued runs, and its held runs would otherwise page the same way.
//!
//! Both are DB-sourced, so identical on every replica: aggregate with `max`.
//! The age series is absent for a kind with nothing claimable, which is the
//! healthy state; `oxy_queue_pauses_active` is always emitted when the read
//! succeeds, so its absence means the read failed.

use agentic_core::lane::LaneMap;
use oxy_airconductor::crud::lanes::{LaneLimitRow, LaneStat, lane_stats, list_lane_limits};
use sea_orm::{DatabaseBackend, DatabaseConnection, DbErr, FromQueryResult, Statement};
use std::sync::LazyLock;

use crate::worker_metrics::task_kind_of;

/// One round trip for both gauges. The pause count is the left side, so the
/// statement returns a row even when nothing is queued. `queue_status =
/// 'queued'` is a literal, which is what lets the planner use the partial
/// index over live rows (`idx_task_queue_live_status`).
static QUEUE_WAIT_SQL: LazyLock<String> = LazyLock::new(|| {
    format!(
        "\
    SELECT p.active AS pauses_active, k.spec_type, k.oldest_secs \
    FROM (SELECT count(*)::bigint AS active FROM agentic_queue_pauses p \
          WHERE (p.expires_at IS NULL OR p.expires_at > now()) AND {staff}) p \
    LEFT JOIN ( \
        SELECT spec->>'type' AS spec_type, \
               GREATEST(0, EXTRACT(EPOCH FROM now() \
                   - MIN(GREATEST(available_at, updated_at))))::float8 AS oldest_secs \
        FROM agentic_task_queue \
        WHERE queue_status = 'queued' AND available_at <= now() \
          AND NOT EXISTS ( \
              SELECT 1 FROM agentic_runs r \
              WHERE r.id = agentic_task_queue.root_task_id AND {app_held}) \
        GROUP BY 1 \
    ) k ON true",
        staff = oxy_airconductor::crud::staff_pause_sql("p"),
        app_held = oxy_airconductor::crud::run_is_app_held_sql("r"),
    )
});

#[derive(FromQueryResult, Debug, Clone)]
struct QueueWaitRow {
    pauses_active: i64,
    spec_type: Option<String>,
    /// `None` on the one row a queue with nothing claimable returns.
    oldest_secs: Option<f64>,
}

/// What the two gauges report this scrape.
#[derive(Debug, Clone, Default, PartialEq)]
struct QueueWait {
    pauses_active: i64,
    /// The oldest claimable row's age per `task_kind`, in the closed label
    /// set the depth gauges use. Several spec types share a label, so the
    /// rows are folded to their maximum before emission: two samples with one
    /// label set would make Prometheus drop the whole scrape.
    oldest_secs: std::collections::BTreeMap<&'static str, f64>,
}

fn fold(rows: &[QueueWaitRow]) -> QueueWait {
    let mut wait = QueueWait {
        pauses_active: rows.first().map_or(0, |r| r.pauses_active),
        ..QueueWait::default()
    };
    for row in rows {
        let Some(age) = row.oldest_secs else { continue };
        let oldest = wait
            .oldest_secs
            .entry(task_kind_of(row.spec_type.as_deref()))
            .or_insert(0.0);
        *oldest = oldest.max(age);
    }
    wait
}

fn render(body: &mut String, wait: &QueueWait) {
    body.push_str(
        "# HELP oxy_queue_oldest_queued_age_seconds Age of the oldest claimable queued task, by task kind: how long ready work has waited for a worker. ABSENT for a kind with nothing claimable. DB-sourced, identical on every replica: aggregate with max. Keeps rising while an operator pause holds the queue, so alert on it only while oxy_queue_pauses_active == 0. Work an app holds itself, or an app function's pause holds, is not counted.\n\
         # TYPE oxy_queue_oldest_queued_age_seconds gauge\n",
    );
    // `task_kind` is `&'static str` from a closed set, so there is nothing to
    // escape (see `worker_metrics::push_queue_depth`).
    for (task_kind, age) in &wait.oldest_secs {
        body.push_str(&format!(
            "oxy_queue_oldest_queued_age_seconds{{task_kind=\"{task_kind}\"}} {age:.3}\n"
        ));
    }
    body.push_str(
        "# HELP oxy_queue_pauses_active Operator pauses of the task queue in force (whole queue, a run kind or a workspace; an app's hold of its own work and an app function's pause are not counted). 0 outside an incident; a value that stays above 0 for hours is a pause somebody forgot. DB-sourced: aggregate with max.\n\
         # TYPE oxy_queue_pauses_active gauge\n",
    );
    body.push_str(&format!("oxy_queue_pauses_active {}\n", wait.pauses_active));
}

async fn read(db: &DatabaseConnection) -> Result<QueueWait, DbErr> {
    let rows = QueueWaitRow::find_by_statement(Statement::from_string(
        DatabaseBackend::Postgres,
        QUEUE_WAIT_SQL.as_str(),
    ))
    .all(db)
    .await?;
    Ok(fold(&rows))
}

/// The lane series, one sample per lane of the map. `lane` is a name
/// `LaneMap` accepted (lower-case snake case), so there is nothing to escape.
fn render_lanes(body: &mut String, stats: &[LaneStat], limits: &[LaneLimitRow]) {
    let series: [(&str, &str, fn(&LaneStat) -> String); 3] = [
        (
            "oxy_lane_in_flight",
            "Root runs a live driver holds, per queue lane. DB-sourced: aggregate with max.",
            |s| s.in_flight.to_string(),
        ),
        (
            "oxy_lane_waiting",
            "Root runs with queued work that nobody is driving, per queue lane. Includes runs held back by an operator limit. DB-sourced: aggregate with max.",
            |s| s.waiting.to_string(),
        ),
        (
            "oxy_lane_oldest_wait_seconds",
            "Age of the oldest waiting run, per queue lane; 0 when none waits. DB-sourced: aggregate with max.",
            |s| s.oldest_wait_secs.to_string(),
        ),
    ];
    for (name, help, value) in series {
        body.push_str(&format!("# HELP {name} {help}\n# TYPE {name} gauge\n"));
        for stat in stats {
            body.push_str(&format!(
                "{name}{{lane=\"{}\"}} {}\n",
                stat.lane,
                value(stat)
            ));
        }
    }
    body.push_str(
        "# HELP oxy_lane_limit Operator cap on runs in flight in a queue lane (max_in_flight). ABSENT for a lane with no cap. DB-sourced: aggregate with max.\n\
         # TYPE oxy_lane_limit gauge\n",
    );
    for stat in stats {
        let cap = limits
            .iter()
            .find(|r| r.lane == stat.lane)
            .and_then(|r| r.max_in_flight);
        if let Some(cap) = cap {
            body.push_str(&format!("oxy_lane_limit{{lane=\"{}\"}} {cap}\n", stat.lane));
        }
    }
}

async fn read_lanes(
    db: &DatabaseConnection,
    lanes: &LaneMap,
) -> Result<(Vec<LaneStat>, Vec<LaneLimitRow>), DbErr> {
    Ok((lane_stats(db, lanes).await?, list_lane_limits(db).await?))
}

/// Append the gauges to a scrape. A failed read, or one the scrape's
/// `deadline` cut short, appends nothing and logs: the series go absent
/// rather than reading a zero nobody measured. The two reads fail apart.
pub(crate) async fn push(
    body: &mut String,
    db: &DatabaseConnection,
    deadline: tokio::time::Instant,
) {
    match crate::worker_metrics::within(deadline, read(db)).await {
        Ok(wait) => render(body, &wait),
        Err(err) => tracing::warn!(?err, "metrics: queue-wait read failed"),
    }
    let lanes = oxy_commands::drivers::lanes::lane_map();
    match crate::worker_metrics::within(deadline, read_lanes(db, lanes)).await {
        Ok((stats, limits)) => render_lanes(body, &stats, &limits),
        Err(err) => tracing::warn!(?err, "metrics: lane read failed"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(pauses_active: i64, spec_type: Option<&str>, oldest_secs: Option<f64>) -> QueueWaitRow {
        QueueWaitRow {
            pauses_active,
            spec_type: spec_type.map(str::to_string),
            oldest_secs,
        }
    }

    #[test]
    fn an_empty_queue_reports_the_pause_count_and_no_age() {
        let wait = fold(&[row(2, None, None)]);
        assert_eq!(wait.pauses_active, 2);
        assert!(wait.oldest_secs.is_empty());

        let mut body = String::new();
        render(&mut body, &wait);
        assert!(body.contains("oxy_queue_pauses_active 2\n"), "{body}");
        assert!(
            !body.contains("oxy_queue_oldest_queued_age_seconds{"),
            "{body}"
        );
    }

    /// `agent` and `resume` share a label, and every unknown kind is `other`:
    /// the label keeps the oldest of them, once.
    #[test]
    fn kinds_that_share_a_label_fold_to_the_oldest() {
        let wait = fold(&[
            row(0, Some("agent"), Some(4.0)),
            row(0, Some("resume"), Some(90.5)),
            row(0, Some("airway"), Some(7.0)),
            row(0, Some("custom"), Some(3.0)),
            row(0, Some("compile"), Some(1.25)),
        ]);
        let mut body = String::new();
        render(&mut body, &wait);
        for line in [
            "oxy_queue_oldest_queued_age_seconds{task_kind=\"agent\"} 90.500\n",
            "oxy_queue_oldest_queued_age_seconds{task_kind=\"other\"} 7.000\n",
            "oxy_queue_oldest_queued_age_seconds{task_kind=\"compile\"} 1.250\n",
        ] {
            assert!(body.contains(line), "{line} not in {body}");
        }
        let samples = body
            .lines()
            .filter(|l| l.starts_with("oxy_queue_oldest_queued_age_seconds{"))
            .count();
        assert_eq!(samples, 3, "{body}");
    }

    /// A literal status is what reaches the partial index over live rows; a
    /// deferred row or a retry in its backoff is waiting on purpose.
    #[test]
    fn the_read_counts_only_rows_a_worker_could_claim_now() {
        assert!(QUEUE_WAIT_SQL.contains("queue_status = 'queued' AND available_at <= now()"));
    }

    /// An app's hold, a function pause, an app pause or the org switch's hold
    /// is neither a forgotten pause nor work that waits by accident: the count
    /// leaves them out with the predicate the airconductor crate names, and the
    /// age leaves out the runs they hold, matched by the selections' own
    /// predicate.
    #[test]
    fn an_app_hold_or_a_function_pause_is_not_counted_as_a_pause_or_in_the_age() {
        let sql = QUEUE_WAIT_SQL.as_str();
        let scopes = "('app', 'app_function', 'app_function_schedule', \
                      'app_functions_paused', 'org_functions_paused')";
        assert!(
            sql.contains(&format!("AND p.scope NOT IN {scopes}) p")),
            "{sql}"
        );
        assert!(sql.contains(&format!("h.scope IN {scopes}")), "{sql}");
        assert!(
            sql.contains(
                "h.scope IN ('app_functions_paused', 'org_functions_paused') \
                 AND h.target = split_part(r.app_scope, '/', 1)"
            ),
            "{sql}"
        );
        assert!(
            sql.contains("h.scope = 'app' AND h.target = r.app_scope"),
            "{sql}"
        );
        assert!(
            sql.contains(
                "h.target = split_part(r.app_scope, '/', 1) || '/' || r.app_function_name"
            ),
            "{sql}"
        );
    }

    /// `oxy_commands::drivers::lanes` writes the kinds out as literals (it sits
    /// beside these surfaces, not above them), so this holds each to its constant.
    #[test]
    fn lanes_name_the_real_kinds() {
        use oxy_api_admin::isolation_agent::ISOLATION_AGENT_KIND;
        use oxy_api_admin::isolation_probe::ISOLATION_PROBE_KIND;
        use oxy_api_custom_apps_agent::agent_ask::task::AGENT_ASK_KIND;
        use oxy_api_custom_apps_agent::automation_run::task::PROCEDURE_RUN_KIND;

        let lanes = oxy_commands::drivers::lanes::lane_map();
        for kind in [ISOLATION_AGENT_KIND, ISOLATION_PROBE_KIND] {
            assert_eq!(lanes.lane_of(Some(kind)), "sandbox", "{kind}");
        }
        for kind in [AGENT_ASK_KIND, PROCEDURE_RUN_KIND] {
            assert_eq!(lanes.lane_of(Some(kind)), "interactive", "{kind}");
        }
    }

    /// `oxy_commands::drivers::execution_limits` writes four kinds out the
    /// same way.
    #[test]
    fn execution_limits_name_the_real_kinds() {
        use oxy_api_admin::isolation_agent::ISOLATION_AGENT_KIND;
        use oxy_api_admin::isolation_probe::ISOLATION_PROBE_KIND;
        use oxy_api_custom_apps::custom_apps_usage_backfill::USAGE_BACKFILL_KIND;
        use oxy_api_custom_apps_data::oltp_changes::relay::RELAY_KIND;
        use oxy_commands::drivers::execution_limits::HOST_LIMITS;

        for kind in [
            ISOLATION_AGENT_KIND,
            ISOLATION_PROBE_KIND,
            USAGE_BACKFILL_KIND,
            RELAY_KIND,
        ] {
            assert!(
                HOST_LIMITS.iter().any(|(named, _)| *named == kind),
                "`{kind}` has no execution limit row"
            );
        }
    }

    /// `agentic_pipeline::recovery` writes out the kinds the queue retries and
    /// the ones it never does: each must be a kind something really queues.
    #[test]
    fn queue_retry_names_the_real_kinds() {
        use agentic_pipeline::recovery::{AT_MOST_ONCE_KINDS, QUEUE_RETRIED_KINDS};

        for kind in [
            oxy_notifications::task::NOTIFICATION_DELIVER_KIND,
            oxy_api_notifications::settings::summary_task::QUIET_SUMMARY_KIND,
            oxy_api_custom_apps_serve::replay::forget_task::REPLAY_FORGET_KIND,
        ] {
            assert!(
                QUEUE_RETRIED_KINDS.contains(&kind),
                "`{kind}` is not retried"
            );
        }
        for kind in [
            oxy_api_custom_apps_agent::automation_run::task::PROCEDURE_RUN_KIND,
            oxy_api_custom_apps_agent::agent_ask::task::AGENT_ASK_KIND,
            agentic_runtime::queued_run::CHAT_RUN_KIND,
            oxy_api_eval::runs::executor::EVAL_RUN_KIND,
            oxy_api_previews::drop::PREVIEW_SCHEMA_DROP_KIND,
            oxy_api_custom_apps::custom_apps_usage_purge::USAGE_PURGE_KIND,
        ] {
            assert!(
                AT_MOST_ONCE_KINDS.contains(&kind),
                "`{kind}` is not at most once"
            );
        }
        // Every name in either list is one of the above or a kernel constant.
        assert_eq!(QUEUE_RETRIED_KINDS.len(), 10);
        assert_eq!(AT_MOST_ONCE_KINDS.len(), 6);
    }

    fn stat(lane: &str, in_flight: u32, waiting: u32, oldest_wait_secs: u64) -> LaneStat {
        LaneStat {
            lane: lane.into(),
            in_flight,
            waiting,
            oldest_wait_secs,
        }
    }

    fn limit_row(lane: &str, max_in_flight: Option<i32>) -> LaneLimitRow {
        LaneLimitRow {
            lane: lane.into(),
            max_in_flight,
            max_in_flight_per_workspace: Some(2),
            reason: "test".into(),
            updated_by: None,
            updated_at: chrono::Utc::now(),
        }
    }

    /// Every lane gets a sample, zeros included; only a lane with a
    /// `max_in_flight` gets a limit sample (a per-workspace cap alone is none).
    #[test]
    fn every_lane_is_rendered_and_only_a_capped_lane_has_a_limit() {
        let stats = [stat("default", 0, 0, 0), stat("sandbox", 3, 12, 84)];
        let limits = [limit_row("sandbox", Some(12)), limit_row("default", None)];
        let mut body = String::new();
        render_lanes(&mut body, &stats, &limits);
        for line in [
            "oxy_lane_in_flight{lane=\"default\"} 0\n",
            "oxy_lane_in_flight{lane=\"sandbox\"} 3\n",
            "oxy_lane_waiting{lane=\"sandbox\"} 12\n",
            "oxy_lane_oldest_wait_seconds{lane=\"sandbox\"} 84\n",
            "oxy_lane_limit{lane=\"sandbox\"} 12\n",
        ] {
            assert!(body.contains(line), "{line} not in {body}");
        }
        assert!(!body.contains("oxy_lane_limit{lane=\"default\"}"), "{body}");
        let samples = body.lines().filter(|l| l.starts_with("oxy_lane_")).count();
        assert_eq!(samples, 7, "{body}");
    }
}
