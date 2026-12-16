//! The weekly slow-statement report: the control-plane Postgres's top
//! statements by total and by mean execution time, read from
//! `pg_stat_statements`, against the request-path budget.
//!
//! `pg_stat_statements` and `auto_explain` have been in the production
//! parameter group for a long time, and nothing read them on a schedule, so a
//! regression arrived as a slow page rather than as a named statement (review
//! gap G12, `internal-docs/2026-12-13-reference-architecture-review.md`). This
//! module reads the view and turns it into a short report; `oxy-server`'s
//! fleet job (`drivers/statement_report.rs`) runs it once a week across the
//! fleet, logs it and posts it to the ops Slack channel.
//!
//! **The budget.** A statement on a request path should take at most
//! [`REQUEST_PATH_BUDGET_MS`] on average (GitLab's general budget; background
//! work may take a second). The report marks every statement whose mean is
//! over it. It cannot tell a request-path statement from a background one, so
//! a mark is a question for the reader, not a verdict
//! (`internal-docs/scalability.md`, "Query-time budget").
//!
//! **What it never carries.** `pg_stat_statements` already stores statements
//! with their constants replaced by `$n`, and bind values are never in it. A
//! statement it could not normalise (a utility statement) may still hold a
//! literal, so [`sanitize_query`] (`super::statement_text`) redacts any
//! statement that names a credential, masks every literal form and drops
//! comments before anything is logged or posted, then folds whitespace and
//! truncates to [`QUERY_CHARS`]. The Slack message escapes `&`, `<` and `>`.
//!
//! **What the numbers cover.** The view is cumulative since its statistics
//! were last reset (a server restart or `pg_stat_statements_reset()`), not one
//! week; the report says since when (`pg_stat_statements_info.stats_reset`).
//! It never resets them: that needs a privilege the app should not hold, and
//! would empty the view for whoever is reading it by hand.
//!
//! **When the view is not there** (the library not preloaded, the extension
//! not created in this database, a role that may not read it), [`read`]
//! answers [`ReadOutcome::Unavailable`] with the reason, and the job logs one
//! notice a week. A local `oxy start` Postgres is that case.

use chrono::{DateTime, Utc};
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, DbErr, RuntimeErr, Statement};

/// The request-path budget: the mean execution time, in milliseconds, a
/// statement on a request path should stay under.
pub const REQUEST_PATH_BUDGET_MS: f64 = 100.0;

/// How many statements each list holds.
pub const TOP_N: usize = 10;

/// The fewest calls a statement needs to be ranked by mean. One-off statements
/// (a migration's DDL, a manual query) would otherwise fill the list and say
/// nothing about a path the product runs.
pub const MIN_CALLS_FOR_MEAN: i64 = 10;

pub use super::statement_text::{QUERY_CHARS, REDACTED, sanitize_query};

/// The statements in this database, one row per normalised text (summed over
/// the roles and nesting levels the view splits them by), the read itself left
/// out. `left(…, 2000)` keeps a huge generated statement off the wire; what is
/// kept is masked and truncated by [`sanitize_query`].
const BY_TOTAL_SQL: &str = "\
WITH s AS (\
  SELECT query, min(queryid) AS queryid, sum(calls)::bigint AS calls, \
         sum(total_exec_time) AS total_ms, sum(rows)::bigint AS rows \
  FROM pg_stat_statements \
  WHERE dbid = (SELECT oid FROM pg_database WHERE datname = current_database()) \
    AND query NOT LIKE '%pg_stat_statements%' \
  GROUP BY query) \
SELECT left(query, 2000) AS query, queryid, calls, total_ms, \
       total_ms / greatest(calls, 1) AS mean_ms, rows \
FROM s WHERE calls >= $1 ORDER BY total_ms DESC LIMIT $2";

/// [`BY_TOTAL_SQL`], ranked by mean.
const BY_MEAN_SQL: &str = "\
WITH s AS (\
  SELECT query, min(queryid) AS queryid, sum(calls)::bigint AS calls, \
         sum(total_exec_time) AS total_ms, sum(rows)::bigint AS rows \
  FROM pg_stat_statements \
  WHERE dbid = (SELECT oid FROM pg_database WHERE datname = current_database()) \
    AND query NOT LIKE '%pg_stat_statements%' \
  GROUP BY query) \
SELECT left(query, 2000) AS query, queryid, calls, total_ms, \
       total_ms / greatest(calls, 1) AS mean_ms, rows \
FROM s WHERE calls >= $1 ORDER BY mean_ms DESC LIMIT $2";

/// When the view's statistics were last reset (PostgreSQL 14 and later).
const SINCE_SQL: &str = "SELECT stats_reset FROM pg_stat_statements_info";

/// One normalised statement, as the report shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct StatementStat {
    /// The statement's text, masked and truncated ([`sanitize_query`]).
    pub query: String,
    /// The view's `queryid` (the smallest, when one text has several), which
    /// finds the statement in `pg_stat_statements` when its text is redacted.
    pub queryid: Option<i64>,
    pub calls: i64,
    /// Execution time summed over every call, in milliseconds.
    pub total_ms: f64,
    /// `total_ms / calls`.
    pub mean_ms: f64,
    /// Rows returned or affected, over every call.
    pub rows: i64,
}

impl StatementStat {
    /// A row as the view gave it: its text and `queryid`, then its numbers.
    /// The text is sanitised here, so no unsanitised text can reach a report.
    pub fn new(
        (raw_query, queryid): (&str, Option<i64>),
        calls: i64,
        total_ms: f64,
        mean_ms: f64,
        rows: i64,
    ) -> Self {
        Self {
            query: sanitize_query(raw_query, queryid),
            queryid,
            calls,
            total_ms,
            mean_ms,
            rows,
        }
    }

    /// Whether the mean is over [`REQUEST_PATH_BUDGET_MS`].
    pub fn over_budget(&self) -> bool {
        self.mean_ms > REQUEST_PATH_BUDGET_MS
    }

    /// Rows per call, for a reader to spot a statement that returns far more
    /// than a page shows.
    pub fn rows_per_call(&self) -> f64 {
        if self.calls > 0 {
            self.rows as f64 / self.calls as f64
        } else {
            0.0
        }
    }
}

/// The week's report.
#[derive(Debug, Clone, PartialEq)]
pub struct StatementReport {
    /// When the view's statistics were last reset; `None` when the server did
    /// not say.
    pub since: Option<DateTime<Utc>>,
    /// The top [`TOP_N`] by total time.
    pub by_total: Vec<StatementStat>,
    /// The top [`TOP_N`] by mean time, among statements of at least
    /// [`MIN_CALLS_FOR_MEAN`] calls.
    pub by_mean: Vec<StatementStat>,
}

impl StatementReport {
    /// Distinct statements over the budget, across both lists.
    pub fn over_budget_count(&self) -> usize {
        let mut seen: Vec<&str> = Vec::new();
        for s in self.by_total.iter().chain(&self.by_mean) {
            if s.over_budget() && !seen.contains(&s.query.as_str()) {
                seen.push(&s.query);
            }
        }
        seen.len()
    }
}

/// What [`read`] found.
#[derive(Debug, Clone, PartialEq)]
pub enum ReadOutcome {
    Report(StatementReport),
    /// The view cannot be read here, and why: a deployment fact, not a fault.
    Unavailable(&'static str),
}

/// Read this week's report from `db`. An error the view's absence explains is
/// [`ReadOutcome::Unavailable`]; any other is returned.
pub async fn read(db: &DatabaseConnection, top: usize) -> Result<ReadOutcome, DbErr> {
    let by_total = match fetch(db, BY_TOTAL_SQL, 1, top).await {
        Ok(rows) => rows,
        Err(e) => {
            return match unavailable_reason(&e) {
                Some(why) => Ok(ReadOutcome::Unavailable(why)),
                None => Err(e),
            };
        }
    };
    let by_mean = fetch(db, BY_MEAN_SQL, MIN_CALLS_FOR_MEAN, top).await?;
    // Only a convenience for the reader: a server that cannot say leaves it out.
    let since = match db
        .query_one_raw(Statement::from_string(DatabaseBackend::Postgres, SINCE_SQL))
        .await
    {
        Ok(Some(row)) => row
            .try_get::<Option<DateTime<Utc>>>("", "stats_reset")
            .ok()
            .flatten(),
        _ => None,
    };
    Ok(ReadOutcome::Report(StatementReport {
        since,
        by_total,
        by_mean,
    }))
}

async fn fetch(
    db: &DatabaseConnection,
    sql: &'static str,
    min_calls: i64,
    top: usize,
) -> Result<Vec<StatementStat>, DbErr> {
    let limit = i64::try_from(top).unwrap_or(i64::MAX);
    let rows = db
        .query_all_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            sql,
            [min_calls.into(), limit.into()],
        ))
        .await?;
    rows.iter()
        .map(|row| {
            Ok(StatementStat::new(
                (
                    &row.try_get::<String>("", "query")?,
                    row.try_get::<Option<i64>>("", "queryid")?,
                ),
                row.try_get("", "calls")?,
                row.try_get("", "total_ms")?,
                row.try_get("", "mean_ms")?,
                row.try_get("", "rows")?,
            ))
        })
        .collect()
}

/// The SQLSTATE of a database error, when the server sent one.
fn sqlstate(e: &DbErr) -> Option<String> {
    let sqlx_err = match e {
        DbErr::Query(RuntimeErr::SqlxError(e))
        | DbErr::Exec(RuntimeErr::SqlxError(e))
        | DbErr::Conn(RuntimeErr::SqlxError(e)) => e,
        _ => return None,
    };
    sqlx_err
        .as_database_error()
        .and_then(|d| d.code())
        .map(|c| c.into_owned())
}

/// Why the view cannot be read, when `e` says it cannot.
fn unavailable_reason(e: &DbErr) -> Option<&'static str> {
    reason_for_sqlstate(&sqlstate(e)?)
}

/// The SQLSTATEs that mean "this deployment has no readable
/// `pg_stat_statements`", each with what to do about it.
pub fn reason_for_sqlstate(code: &str) -> Option<&'static str> {
    match code {
        // undefined_table
        "42P01" => Some(
            "the pg_stat_statements extension is not created in this database \
             (CREATE EXTENSION pg_stat_statements)",
        ),
        // object_not_in_prerequisite_state
        "55000" => Some(
            "pg_stat_statements is not loaded (add it to shared_preload_libraries and restart)",
        ),
        // insufficient_privilege
        "42501" => Some("this role may not read pg_stat_statements (grant pg_read_all_stats)"),
        // undefined_column: a server older than PostgreSQL 13
        "42703" => {
            Some("this server's pg_stat_statements predates total_exec_time (PostgreSQL 13)")
        }
        _ => None,
    }
}

/// The report as one Slack message (mrkdwn).
pub fn render(report: &StatementReport) -> String {
    let mut out = String::from("*Control-plane Postgres: the week's slowest statements*\n");
    match report.since {
        Some(at) => out.push_str(&format!(
            "From `pg_stat_statements`, counted since {} (the last stats reset, so cumulative, not this week alone).\n",
            at.format("%Y-%m-%d %H:%M UTC")
        )),
        None => out.push_str(
            "From `pg_stat_statements`, cumulative since its last stats reset (the server did not say when).\n",
        ),
    }
    out.push_str(&format!(
        "Request-path budget: {} ms mean per statement. Over it here: {}.\n",
        REQUEST_PATH_BUDGET_MS,
        report.over_budget_count()
    ));
    section(&mut out, "By total time", &report.by_total);
    section(
        &mut out,
        &format!("By mean time (at least {MIN_CALLS_FOR_MEAN} calls)"),
        &report.by_mean,
    );
    out.push_str("How to read it: internal-docs/scalability.md, \"Query-time budget\".");
    out
}

fn section(out: &mut String, title: &str, stats: &[StatementStat]) {
    out.push_str(&format!("\n*{title}*\n"));
    if stats.is_empty() {
        out.push_str("Nothing recorded.\n");
        return;
    }
    for (i, s) in stats.iter().enumerate() {
        out.push_str(&format!(
            "{}. total {} ms · {} calls · mean {:.1} ms · {:.1} rows/call{}\n    `{}`\n",
            i + 1,
            thousands(s.total_ms.round() as i64),
            thousands(s.calls),
            s.mean_ms,
            s.rows_per_call(),
            if s.over_budget() {
                " · *over budget*"
            } else {
                ""
            },
            slack_code(&s.query),
        ));
    }
}

/// A statement's text made safe inside a Slack code span: `&`, `<` and `>`
/// escaped, as Slack's mrkdwn requires (a `<…>` is read as a link or a
/// mention otherwise), and a backtick, which would end the span early, made a
/// quote.
fn slack_code(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('`', "'")
}

/// `1234567` as `1,234,567`.
fn thousands(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3 + 1);
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(d);
    }
    if n < 0 { format!("-{out}") } else { out }
}

/// One structured log line per listed statement, on target
/// `db_statement_report`, so the report is in the logs whether or not a Slack
/// channel is configured.
pub fn log(report: &StatementReport) {
    tracing::info!(
        target: "db_statement_report",
        since = ?report.since,
        by_total = report.by_total.len(),
        by_mean = report.by_mean.len(),
        over_budget = report.over_budget_count(),
        budget_ms = REQUEST_PATH_BUDGET_MS,
        "control-plane Postgres: weekly statement report"
    );
    for (list, stats) in [("by_total", &report.by_total), ("by_mean", &report.by_mean)] {
        for (i, s) in stats.iter().enumerate() {
            tracing::info!(
                target: "db_statement_report",
                list,
                rank = i + 1,
                queryid = s.queryid,
                calls = s.calls,
                total_ms = s.total_ms.round() as i64,
                mean_ms = s.mean_ms,
                rows = s.rows,
                over_budget = s.over_budget(),
                query = %s.query,
                "control-plane Postgres: statement"
            );
        }
    }
}

#[cfg(test)]
#[path = "statement_report_tests.rs"]
mod tests;
