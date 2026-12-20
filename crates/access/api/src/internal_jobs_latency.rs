//! `/admin/internal-jobs/latency` — how long work waits and how long it runs, by kind.
//!
//! Two grouped queries, merged by kind here: the backlog as it stands (the queue), and
//! what the last `hours` of transitions say (waits are `queued -> claimed`, runs are
//! `claimed -> terminal`). Every count and percentile is narrowed to the grant's orgs
//! in the query, as every other count on this surface.

use std::collections::BTreeMap;

use axum::Json;
use axum::extract::Query;
use axum::response::Response;
use sea_orm::{DatabaseBackend, DatabaseConnection, DbErr, FromQueryResult, Statement, Value};
use serde::{Deserialize, Serialize};

use super::internal_jobs_reach::run_scope_clause;
use super::internal_jobs_task_filter::KIND_EXPR;
use oxy_access::staff::admin_scope::AdminScope;
use oxy_surface_core::admin_db::{connect, db_err};

const DEFAULT_HOURS: i64 = 24;
const MAX_HOURS: i64 = 168;

/// A transition that is a claim: the task waited `elapsed_ms` while claimable.
const STARTED: &str = "t.from_status = 'queued' AND t.to_status = 'claimed'";
/// A transition that ends a claim: the task ran `elapsed_ms`.
const FINISHED: &str =
    "t.from_status = 'claimed' AND t.to_status IN ('completed', 'failed', 'cancelled', 'dead')";
/// Of those, the ones that did not succeed.
const FAILED: &str = "t.from_status = 'claimed' AND t.to_status IN ('failed', 'dead')";

#[derive(Deserialize, Default)]
pub struct LatencyQuery {
    pub hours: Option<i64>,
}

#[derive(Debug, Serialize, PartialEq, Default)]
pub struct KindLatencyDto {
    pub kind: String,
    pub queued: i64,
    pub running: i64,
    pub oldest_queued_secs: Option<i64>,
    pub started: i64,
    pub wait_p50_ms: Option<i64>,
    pub wait_p95_ms: Option<i64>,
    pub finished: i64,
    pub failed: i64,
    pub run_p50_ms: Option<i64>,
    pub run_p95_ms: Option<i64>,
}

#[derive(Debug, Serialize)]
pub struct LatencyResponse {
    pub hours: i64,
    pub oldest_queued_secs: Option<i64>,
    pub wait_p95_ms: Option<i64>,
    pub kinds: Vec<KindLatencyDto>,
    /// What a pause's kind can name: the distinct `source_type` of root runs that have
    /// live fleet work, sorted. A pause matches the ROOT run's `source_type`
    /// (`oxy_airconductor::crud::run_is_paused_sql`), while `kinds` is per task and
    /// holds values a pause never matches.
    pub pause_kinds: Vec<String>,
}

#[derive(Debug, FromQueryResult)]
struct BacklogRow {
    kind: String,
    queued: i64,
    running: i64,
    oldest_queued_secs: Option<i64>,
}

#[derive(Debug, FromQueryResult)]
struct HistoryRow {
    kind: String,
    started: i64,
    wait_p50_ms: Option<i64>,
    wait_p95_ms: Option<i64>,
    finished: i64,
    failed: i64,
    run_p50_ms: Option<i64>,
    run_p95_ms: Option<i64>,
}

#[derive(Debug, FromQueryResult)]
struct PauseKindRow {
    source_type: String,
}

#[derive(Debug, FromQueryResult)]
struct WaitRow {
    wait_p95_ms: Option<i64>,
}

/// The kind of a row; a task nothing names reads `unknown`.
fn kind_sql() -> String {
    format!("COALESCE({KIND_EXPR}, 'unknown')")
}

/// A percentile of `elapsed_ms` over the rows `filter` selects, as a bigint.
fn percentile_sql(p: &str, filter: &str) -> String {
    format!(
        "(percentile_cont({p}) WITHIN GROUP (ORDER BY t.elapsed_ms) \
          FILTER (WHERE {filter} AND t.elapsed_ms IS NOT NULL))::bigint"
    )
}

async fn backlog(db: &DatabaseConnection, scope: &AdminScope) -> Result<Vec<BacklogRow>, DbErr> {
    let mut values: Vec<Value> = Vec::new();
    let in_scope = run_scope_clause("q.run_id", scope.orgs(), &mut values);
    let kind = kind_sql();
    let sql = format!(
        "SELECT {kind} AS kind, \
                COUNT(*) FILTER (WHERE q.queue_status = 'queued' AND q.available_at <= now()) AS queued, \
                COUNT(*) FILTER (WHERE q.queue_status = 'claimed') AS running, \
                (MAX(EXTRACT(EPOCH FROM now() - GREATEST(q.updated_at, q.available_at))) \
                   FILTER (WHERE q.queue_status = 'queued' AND q.available_at <= now()))::bigint \
                   AS oldest_queued_secs \
         FROM agentic_task_queue q \
         LEFT JOIN agentic_runs r ON r.id = q.run_id \
         WHERE q.queue_status IN ('queued', 'claimed'){in_scope} \
         GROUP BY 1"
    );
    BacklogRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        sql,
        values,
    ))
    .all(db)
    .await
}

async fn history(
    db: &DatabaseConnection,
    scope: &AdminScope,
    hours: i64,
) -> Result<Vec<HistoryRow>, DbErr> {
    let mut values: Vec<Value> = vec![hours.into()];
    let in_scope = run_scope_clause("q.run_id", scope.orgs(), &mut values);
    let kind = kind_sql();
    let wait_p50 = percentile_sql("0.5", STARTED);
    let wait_p95 = percentile_sql("0.95", STARTED);
    let run_p50 = percentile_sql("0.5", FINISHED);
    let run_p95 = percentile_sql("0.95", FINISHED);
    let sql = format!(
        "SELECT {kind} AS kind, \
                COUNT(*) FILTER (WHERE {STARTED}) AS started, \
                {wait_p50} AS wait_p50_ms, {wait_p95} AS wait_p95_ms, \
                COUNT(*) FILTER (WHERE {FINISHED}) AS finished, \
                COUNT(*) FILTER (WHERE {FAILED}) AS failed, \
                {run_p50} AS run_p50_ms, {run_p95} AS run_p95_ms \
         FROM agentic_task_transitions t \
         JOIN agentic_task_queue q ON q.task_id = t.task_id \
         LEFT JOIN agentic_runs r ON r.id = q.run_id \
         WHERE t.at > now() - make_interval(hours => $1::int){in_scope} \
         GROUP BY 1"
    );
    HistoryRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        sql,
        values,
    ))
    .all(db)
    .await
}

/// The wait p95 over every kind at once: the percentile of all the waits, which is not
/// the largest of the kinds' percentiles.
async fn overall_wait_p95(
    db: &DatabaseConnection,
    scope: &AdminScope,
    hours: i64,
) -> Result<Option<i64>, DbErr> {
    let mut values: Vec<Value> = vec![hours.into()];
    let in_scope = run_scope_clause("q.run_id", scope.orgs(), &mut values);
    let sql = format!(
        "SELECT (percentile_cont(0.95) WITHIN GROUP (ORDER BY t.elapsed_ms))::bigint \
                  AS wait_p95_ms \
         FROM agentic_task_transitions t \
         JOIN agentic_task_queue q ON q.task_id = t.task_id \
         WHERE t.at > now() - make_interval(hours => $1::int) \
           AND {STARTED} AND t.elapsed_ms IS NOT NULL{in_scope}"
    );
    Ok(WaitRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        sql,
        values,
    ))
    .one(db)
    .await?
    .and_then(|r| r.wait_p95_ms))
}

/// The root runs' source types that have live fleet work (not a request's own
/// `scope_owned` row, which no pause holds), in the grant's reach.
async fn pause_kinds(db: &DatabaseConnection, scope: &AdminScope) -> Result<Vec<String>, DbErr> {
    let mut values: Vec<Value> = Vec::new();
    let in_scope = run_scope_clause("q.run_id", scope.orgs(), &mut values);
    let sql = format!(
        "SELECT DISTINCT rr.source_type AS source_type \
         FROM agentic_task_queue q \
         JOIN agentic_runs rr ON rr.id = q.root_task_id \
         WHERE q.queue_status IN ('queued', 'claimed') AND q.scope_owned = FALSE \
           AND rr.source_type IS NOT NULL{in_scope} \
         ORDER BY 1"
    );
    let rows = PauseKindRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        sql,
        values,
    ))
    .all(db)
    .await?;
    Ok(rows.into_iter().map(|r| r.source_type).collect())
}

/// Join the two views by kind. A kind in only one of them keeps zeros and `None`s for
/// the other. Busiest first: most queued, then most running, then by name.
fn merge_kinds(backlog: Vec<BacklogRow>, history: Vec<HistoryRow>) -> Vec<KindLatencyDto> {
    let mut by_kind: BTreeMap<String, KindLatencyDto> = BTreeMap::new();
    for b in backlog {
        let dto = entry(&mut by_kind, b.kind);
        dto.queued = b.queued;
        dto.running = b.running;
        dto.oldest_queued_secs = b.oldest_queued_secs;
    }
    for h in history {
        let dto = entry(&mut by_kind, h.kind);
        dto.started = h.started;
        dto.wait_p50_ms = h.wait_p50_ms;
        dto.wait_p95_ms = h.wait_p95_ms;
        dto.finished = h.finished;
        dto.failed = h.failed;
        dto.run_p50_ms = h.run_p50_ms;
        dto.run_p95_ms = h.run_p95_ms;
    }
    let mut kinds: Vec<KindLatencyDto> = by_kind.into_values().collect();
    kinds.sort_by(|a, b| {
        b.queued
            .cmp(&a.queued)
            .then(b.running.cmp(&a.running))
            .then_with(|| a.kind.cmp(&b.kind))
    });
    kinds
}

fn entry(by_kind: &mut BTreeMap<String, KindLatencyDto>, kind: String) -> &mut KindLatencyDto {
    by_kind
        .entry(kind.clone())
        .or_insert_with(|| KindLatencyDto {
            kind,
            ..Default::default()
        })
}

/// The longest wait across kinds.
fn oldest_queued(kinds: &[KindLatencyDto]) -> Option<i64> {
    kinds.iter().filter_map(|k| k.oldest_queued_secs).max()
}

pub async fn latency(
    scope: AdminScope,
    Query(q): Query<LatencyQuery>,
) -> Result<Json<LatencyResponse>, Response> {
    let db = connect(&oxy_platform::ProcessPlatformDb).await?;
    let hours = q.hours.unwrap_or(DEFAULT_HOURS).clamp(1, MAX_HOURS);
    let backlog = backlog(&db, &scope).await.map_err(db_err)?;
    let history = history(&db, &scope, hours).await.map_err(db_err)?;
    let wait_p95_ms = overall_wait_p95(&db, &scope, hours).await.map_err(db_err)?;
    let pause_kinds = pause_kinds(&db, &scope).await.map_err(db_err)?;
    let kinds = merge_kinds(backlog, history);
    Ok(Json(LatencyResponse {
        hours,
        oldest_queued_secs: oldest_queued(&kinds),
        wait_p95_ms,
        kinds,
        pause_kinds,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn backlog_row(kind: &str, queued: i64, running: i64, oldest: Option<i64>) -> BacklogRow {
        BacklogRow {
            kind: kind.into(),
            queued,
            running,
            oldest_queued_secs: oldest,
        }
    }

    fn history_row(kind: &str, started: i64, finished: i64) -> HistoryRow {
        HistoryRow {
            kind: kind.into(),
            started,
            wait_p50_ms: Some(10),
            wait_p95_ms: Some(90),
            finished,
            failed: 1,
            run_p50_ms: Some(1_000),
            run_p95_ms: Some(9_000),
        }
    }

    #[test]
    fn a_kind_in_both_views_is_one_row() {
        let kinds = merge_kinds(
            vec![backlog_row("compile", 3, 2, Some(40))],
            vec![history_row("compile", 7, 5)],
        );
        assert_eq!(
            kinds,
            vec![KindLatencyDto {
                kind: "compile".into(),
                queued: 3,
                running: 2,
                oldest_queued_secs: Some(40),
                started: 7,
                wait_p50_ms: Some(10),
                wait_p95_ms: Some(90),
                finished: 5,
                failed: 1,
                run_p50_ms: Some(1_000),
                run_p95_ms: Some(9_000),
            }]
        );
    }

    #[test]
    fn a_kind_in_one_view_keeps_zeros_for_the_other() {
        let kinds = merge_kinds(
            vec![backlog_row("agent", 1, 0, Some(5))],
            vec![history_row("airway", 2, 2)],
        );
        let agent = kinds.iter().find(|k| k.kind == "agent").unwrap();
        assert_eq!(
            (agent.started, agent.finished, agent.wait_p95_ms),
            (0, 0, None)
        );
        let airway = kinds.iter().find(|k| k.kind == "airway").unwrap();
        assert_eq!(
            (airway.queued, airway.running, airway.oldest_queued_secs),
            (0, 0, None)
        );
    }

    #[test]
    fn the_busiest_kind_is_first_and_ties_break_by_name() {
        let kinds = merge_kinds(
            vec![
                backlog_row("b", 1, 0, None),
                backlog_row("a", 1, 0, None),
                backlog_row("c", 5, 0, None),
                backlog_row("d", 1, 4, None),
            ],
            vec![],
        );
        let order: Vec<&str> = kinds.iter().map(|k| k.kind.as_str()).collect();
        assert_eq!(order, vec!["c", "d", "a", "b"]);
    }

    #[test]
    fn the_oldest_wait_is_the_largest_across_kinds_and_none_without_any() {
        let kinds = merge_kinds(
            vec![
                backlog_row("a", 1, 0, Some(30)),
                backlog_row("b", 1, 0, Some(900)),
                backlog_row("c", 0, 1, None),
            ],
            vec![],
        );
        assert_eq!(oldest_queued(&kinds), Some(900));
        assert_eq!(
            oldest_queued(&merge_kinds(vec![backlog_row("c", 0, 1, None)], vec![])),
            None
        );
        assert_eq!(oldest_queued(&[]), None);
    }

    #[test]
    fn a_percentile_is_taken_over_its_own_rows_and_cast_to_bigint() {
        let sql = percentile_sql("0.95", STARTED);
        assert!(sql.contains("percentile_cont(0.95)"), "{sql}");
        assert!(
            sql.contains("FILTER (WHERE t.from_status = 'queued'"),
            "{sql}"
        );
        assert!(sql.contains("t.elapsed_ms IS NOT NULL"), "{sql}");
        assert!(sql.ends_with("::bigint"), "{sql}");
    }
}
