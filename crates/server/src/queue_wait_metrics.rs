//! Two queue gauges the depth gauges cannot stand in for, on the worker's
//! `GET /metrics` (`worker_metrics`):
//!
//! | Metric | Type | Labels | Reads |
//! |---|---|---|---|
//! | `oxy_queue_oldest_queued_age_seconds` | gauge | `task_kind` | the oldest claimable `queued` row per kind |
//! | `oxy_queue_pauses_active` | gauge | (none) | unexpired rows of `agentic_queue_pauses` |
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
//! Both are DB-sourced, so identical on every replica: aggregate with `max`.
//! The age series is absent for a kind with nothing claimable, which is the
//! healthy state; `oxy_queue_pauses_active` is always emitted when the read
//! succeeds, so its absence means the read failed.

use sea_orm::{DatabaseBackend, DatabaseConnection, DbErr, FromQueryResult, Statement};

use crate::worker_metrics::task_kind_of;

/// One round trip for both gauges. The pause count is the left side, so the
/// statement returns a row even when nothing is queued. `queue_status =
/// 'queued'` is a literal, which is what lets the planner use the partial
/// index over live rows (`idx_task_queue_live_status`).
const QUEUE_WAIT_SQL: &str = "\
    SELECT p.active AS pauses_active, k.spec_type, k.oldest_secs \
    FROM (SELECT count(*)::bigint AS active FROM agentic_queue_pauses \
          WHERE expires_at IS NULL OR expires_at > now()) p \
    LEFT JOIN ( \
        SELECT spec->>'type' AS spec_type, \
               GREATEST(0, EXTRACT(EPOCH FROM now() \
                   - MIN(GREATEST(available_at, updated_at))))::float8 AS oldest_secs \
        FROM agentic_task_queue \
        WHERE queue_status = 'queued' AND available_at <= now() \
        GROUP BY 1 \
    ) k ON true";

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
        "# HELP oxy_queue_oldest_queued_age_seconds Age of the oldest claimable queued task, by task kind: how long ready work has waited for a worker. ABSENT for a kind with nothing claimable. DB-sourced, identical on every replica: aggregate with max. Keeps rising while an operator pause holds the queue, so alert on it only while oxy_queue_pauses_active == 0.\n\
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
        "# HELP oxy_queue_pauses_active Operator pauses of the task queue in force (whole queue, a run kind or a workspace). 0 outside an incident; a value that stays above 0 for hours is a pause somebody forgot. DB-sourced: aggregate with max.\n\
         # TYPE oxy_queue_pauses_active gauge\n",
    );
    body.push_str(&format!("oxy_queue_pauses_active {}\n", wait.pauses_active));
}

async fn read(db: &DatabaseConnection) -> Result<QueueWait, DbErr> {
    let rows = QueueWaitRow::find_by_statement(Statement::from_string(
        DatabaseBackend::Postgres,
        QUEUE_WAIT_SQL,
    ))
    .all(db)
    .await?;
    Ok(fold(&rows))
}

/// Append both gauges to a scrape. A failed read, or one the scrape's
/// `deadline` cut short, appends nothing and logs: the series go absent
/// rather than reading a zero nobody measured.
pub(crate) async fn push(
    body: &mut String,
    db: &DatabaseConnection,
    deadline: tokio::time::Instant,
) {
    match crate::worker_metrics::within(deadline, read(db)).await {
        Ok(wait) => render(body, &wait),
        Err(err) => tracing::warn!(?err, "metrics: queue-wait read failed"),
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
}
