//! Custom-app wide events and function logs — inserts, plus the availability
//! read the SLI is computed from.
//!
//! See `internal-docs/2026-09-04-custom-app-observability-design.md` §3.
//!
//! Every query here is scoped `org_id` **and** `app_id` and leads with them, in
//! that order, because that is the table's sort key. A query that filtered on
//! `app_id` alone would be correct and would also scan every tenant's parts.

use std::collections::HashMap;

use clickhouse::Row;
use oxy_shared::errors::OxyError;
use serde::{Deserialize, Serialize};

use super::ClickHouseObservabilityStorage;
use super::schema::PRODUCTION_ONLY;
use crate::types::{
    AppAvailabilityWindow, ClientErrorGroup, CustomAppClientErrorRecord, CustomAppEventRecord,
    CustomAppLogRecord, FunctionLogRow,
};

/// A value as the body of a ClickHouse single-quoted literal.
///
/// ClickHouse reads backslash escapes inside a string literal, so doubling the
/// quote alone is not an escape: `\'` would arrive as `\''`, which is an
/// escaped quote followed by the literal's terminator, and whatever follows is
/// SQL. The backslash is doubled **first**, so the quote's own escape cannot be
/// claimed by one the caller typed.
///
/// Only for values this process derived (an id it loaded, a parsed name). A
/// value a caller typed is bound instead — see [`BindParams`].
pub(super) fn escape_sql_literal(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\'', "''")
}

/// A `column = {column:String}` conjunct: the placeholder of a server-side
/// query parameter, never the value. ClickHouse substitutes the value after
/// parsing, so nothing a caller types is ever read as SQL.
pub(super) fn bound_equals(column: &'static str) -> String {
    format!(" AND {column} = {{{column}:String}}")
}

/// Binds a query's server-side parameters, one per [`bound_equals`] it carries.
pub(super) trait BindParams {
    fn params(self, params: &[(&'static str, &str)]) -> Self;
}

impl BindParams for clickhouse::query::Query {
    fn params(self, params: &[(&'static str, &str)]) -> Self {
        params
            .iter()
            .fold(self, |query, (name, value)| query.param(name, value))
    }
}

/// The values behind the placeholders `function_logs_sql` wrote: one per
/// filter the caller narrowed by, and none for a filter left empty — the
/// query carries no placeholder for it, and an unbound one is an error.
/// Both arrive from a query string, which is why they are bound, not escaped.
fn function_log_params<'a>(
    invocation_id: &'a str,
    request_id: &'a str,
) -> Vec<(&'static str, &'a str)> {
    [("invocation_id", invocation_id), ("request_id", request_id)]
        .into_iter()
        .filter(|(_, value)| !value.is_empty())
        .collect()
}

#[derive(Debug, Serialize, Row)]
struct CustomAppEventInsertRow {
    /// Unix milliseconds (`DateTime64(3)` is an Int64 on the wire).
    timestamp: i64,
    org_id: String,
    app_id: String,
    build_id: String,
    request_id: String,
    session_id: String,
    user_id: String,
    kind: String,
    route: String,
    status: u16,
    duration_ms: u32,
    host_calls: u32,
    init_ms: u32,
    bytes: u64,
    app_role: String,
    outcome: String,
    error_kind: String,
    error_detail: String,
    trace_id: String,
    span_id: String,
    environment: String,
}

#[derive(Debug, Serialize, Row)]
struct CustomAppLogInsertRow {
    timestamp: i64,
    org_id: String,
    app_id: String,
    build_id: String,
    invocation_id: String,
    request_id: String,
    function_name: String,
    mode: String,
    log_level: String,
    seq: u32,
    message: String,
    trace_id: String,
    span_id: String,
    environment: String,
}

#[derive(Debug, Serialize, Row)]
struct ClientErrorInsertRow {
    timestamp: i64,
    org_id: String,
    app_id: String,
    build_id: String,
    session_id: String,
    user_id: String,
    error_name: String,
    message: String,
    stack: String,
    stack_hash: String,
    path: String,
    kind: String,
    user_agent: String,
    trace_id: String,
    span_id: String,
    environment: String,
}

#[derive(Debug, Deserialize, Row)]
struct ClientErrorGroupRow {
    stack_hash: String,
    error_name: String,
    message: String,
    stack: String,
    latest_build_id: String,
    path: String,
    kind: String,
    occurrences: u64,
    sessions: u64,
    first_seen: String,
    last_seen: String,
}

#[derive(Debug, Deserialize, Row)]
struct FunctionLogQueryRow {
    timestamp_iso: String,
    build_id: String,
    invocation_id: String,
    request_id: String,
    function_name: String,
    mode: String,
    log_level: String,
    seq: u32,
    message: String,
    trace_id: String,
    environment: String,
}

#[derive(Debug, Deserialize, Row)]
struct AvailabilityRow {
    total: u64,
    failed: u64,
}

/// The same counts, plus the app they belong to, for the grouped fleet queries.
///
/// The baseline query has no failure notion and selects a literal `0` for
/// `failed` rather than getting its own row type — one shape for both keeps the
/// two fleet queries readable side by side.
#[derive(Debug, Deserialize, Row)]
struct FleetAvailabilityRow {
    app_id: String,
    total: u64,
    failed: u64,
}

/// Longest a single log line may be. A function that dumps a 4 MB response body
/// into `ctx.log` should cost one truncated row, not a multi-megabyte insert
/// repeated per line — and the truncation is visible in the stored text rather
/// than silent.
const MAX_LOG_MESSAGE_BYTES: usize = 8 * 1024;

/// Truncate on a char boundary, marking that it happened.
fn clamp_message(message: String) -> String {
    clamp_to(message, MAX_LOG_MESSAGE_BYTES)
}

fn clamp_to(mut message: String, limit: usize) -> String {
    if message.len() <= limit {
        return message;
    }
    let mut cut = limit;
    while cut > 0 && !message.is_char_boundary(cut) {
        cut -= 1;
    }
    message.truncate(cut);
    message.push_str("… [truncated]");
    message
}

pub(super) async fn insert_custom_app_events(
    storage: &ClickHouseObservabilityStorage,
    events: Vec<CustomAppEventRecord>,
) -> Result<(), OxyError> {
    if events.is_empty() {
        return Ok(());
    }

    let mut insert = storage
        .client()
        .insert::<CustomAppEventInsertRow>("custom_app_events")
        .await
        .map_err(|e| OxyError::RuntimeError(format!("ClickHouse insert init failed: {e}")))?;

    for e in events {
        let row = CustomAppEventInsertRow {
            timestamp: e.timestamp_ms,
            org_id: e.org_id,
            app_id: e.app_id,
            build_id: e.build_id,
            request_id: e.request_id,
            session_id: e.session_id,
            user_id: e.user_id,
            kind: e.kind,
            route: e.route,
            status: e.status,
            duration_ms: e.duration_ms,
            host_calls: e.host_calls,
            init_ms: e.init_ms,
            bytes: e.bytes,
            app_role: e.app_role,
            outcome: e.outcome,
            error_kind: e.error_kind,
            error_detail: e.error_detail,
            trace_id: e.trace_id,
            span_id: e.span_id,
            environment: e.environment,
        };
        insert.write(&row).await.map_err(|err| {
            OxyError::RuntimeError(format!("ClickHouse custom_app_events write failed: {err}"))
        })?;
    }

    insert.end().await.map_err(|e| {
        OxyError::RuntimeError(format!("ClickHouse custom_app_events insert failed: {e}"))
    })
}

pub(super) async fn insert_custom_app_logs(
    storage: &ClickHouseObservabilityStorage,
    logs: Vec<CustomAppLogRecord>,
) -> Result<(), OxyError> {
    if logs.is_empty() {
        return Ok(());
    }

    let mut insert = storage
        .client()
        .insert::<CustomAppLogInsertRow>("custom_app_logs")
        .await
        .map_err(|e| OxyError::RuntimeError(format!("ClickHouse insert init failed: {e}")))?;

    for l in logs {
        let row = CustomAppLogInsertRow {
            timestamp: l.timestamp_ms,
            org_id: l.org_id,
            app_id: l.app_id,
            build_id: l.build_id,
            invocation_id: l.invocation_id,
            request_id: l.request_id,
            function_name: l.function_name,
            mode: l.mode,
            log_level: l.log_level,
            seq: l.seq,
            message: clamp_message(l.message),
            trace_id: l.trace_id,
            span_id: l.span_id,
            environment: l.environment,
        };
        insert.write(&row).await.map_err(|err| {
            OxyError::RuntimeError(format!("ClickHouse custom_app_logs write failed: {err}"))
        })?;
    }

    insert.end().await.map_err(|e| {
        OxyError::RuntimeError(format!("ClickHouse custom_app_logs insert failed: {e}"))
    })
}

/// A stack can be long and this table is read by a human, not replayed. 16 KB is
/// several dozen frames — past that the tail is framework internals.
const MAX_STACK_BYTES: usize = 16 * 1024;

pub(super) async fn insert_custom_app_client_errors(
    storage: &ClickHouseObservabilityStorage,
    errors: Vec<CustomAppClientErrorRecord>,
) -> Result<(), OxyError> {
    if errors.is_empty() {
        return Ok(());
    }

    let mut insert = storage
        .client()
        .insert::<ClientErrorInsertRow>("custom_app_client_errors")
        .await
        .map_err(|e| OxyError::RuntimeError(format!("ClickHouse insert init failed: {e}")))?;

    for e in errors {
        let row = ClientErrorInsertRow {
            timestamp: e.timestamp_ms,
            org_id: e.org_id,
            app_id: e.app_id,
            build_id: e.build_id,
            session_id: e.session_id,
            user_id: e.user_id,
            error_name: e.error_name,
            message: clamp_to(e.message, MAX_LOG_MESSAGE_BYTES),
            stack: clamp_to(e.stack, MAX_STACK_BYTES),
            stack_hash: e.stack_hash,
            path: e.path,
            kind: e.kind,
            user_agent: e.user_agent,
            trace_id: e.trace_id,
            span_id: e.span_id,
            environment: e.environment,
        };
        insert.write(&row).await.map_err(|err| {
            OxyError::RuntimeError(format!(
                "ClickHouse custom_app_client_errors write failed: {err}"
            ))
        })?;
    }

    insert.end().await.map_err(|e| {
        OxyError::RuntimeError(format!(
            "ClickHouse custom_app_client_errors insert failed: {e}"
        ))
    })
}

/// Distinct client errors over a window, most-recent-first.
///
/// Grouped by `stack_hash` rather than listed raw: the same fault recurring is
/// one problem with a count, not N problems. `argMax(..., timestamp)` picks the
/// most recent occurrence's text for each group, so the sample shown is the one
/// an engineer would get by reproducing now rather than whichever landed first.
fn client_errors_sql(org_id: &str, app_id: &str, hours: u32, limit: u32, build_id: &str) -> String {
    let build_clause = if build_id.is_empty() {
        String::new()
    } else {
        format!(" AND build_id = '{}'", escape_sql_literal(build_id))
    };
    format!(
        "SELECT stack_hash, \
         argMax(error_name, timestamp) AS error_name, \
         argMax(message, timestamp) AS message, \
         argMax(stack, timestamp) AS stack, \
         argMax(build_id, timestamp) AS latest_build_id, \
         argMax(path, timestamp) AS path, \
         argMax(kind, timestamp) AS kind, \
         count() AS occurrences, \
         uniqExact(session_id) AS sessions, \
         {first_seen} AS first_seen, \
         {last_seen} AS last_seen \
         FROM custom_app_client_errors \
         WHERE org_id = '{org}' AND app_id = '{app}' \
         AND {PRODUCTION_ONLY} \
         AND timestamp >= now() - INTERVAL {hours} HOUR{build_clause} \
         GROUP BY stack_hash \
         ORDER BY max(timestamp) DESC \
         LIMIT {limit}",
        org = escape_sql_literal(org_id),
        app = escape_sql_literal(app_id),
        // The crate has ONE helper for this, and it exists because a bare
        // `formatDateTime` omits the `'UTC'` arg: on a ClickHouse whose server
        // timezone is not UTC the value renders in server-local time and then
        // gets a literal `Z` stapled on, so the browser parses a consistent,
        // plausible, wrong instant. That is the failure nobody notices during
        // an incident.
        first_seen = super::iso_utc("min(timestamp)"),
        last_seen = super::iso_utc("max(timestamp)"),
    )
}

pub(super) async fn get_client_errors(
    storage: &ClickHouseObservabilityStorage,
    org_id: &str,
    app_id: &str,
    hours: u32,
    limit: u32,
    build_id: &str,
) -> Result<Vec<ClientErrorGroup>, OxyError> {
    let sql = client_errors_sql(org_id, app_id, hours, limit, build_id);
    let rows = storage
        .read_client()
        .query(&sql)
        .fetch_all::<ClientErrorGroupRow>()
        .await
        .map_err(|e| {
            OxyError::RuntimeError(format!("ClickHouse client-error query failed: {e}"))
        })?;
    Ok(rows
        .into_iter()
        .map(|r| ClientErrorGroup {
            stack_hash: r.stack_hash,
            error_name: r.error_name,
            message: r.message,
            stack: r.stack,
            build_id: r.latest_build_id,
            path: r.path,
            kind: r.kind,
            occurrences: r.occurrences,
            sessions: r.sessions,
            first_seen: r.first_seen,
            last_seen: r.last_seen,
        })
        .collect())
}

/// Which environment's rows a read returns: one named environment's and no
/// other's. Empty, or `production` by name, is [`PRODUCTION_ONLY`] — the read
/// every caller had before the argument, which also takes the `''` rows
/// written before the column existed. The name is a literal here whatever the
/// caller checked: it arrives from a query string.
fn environment_predicate(environment: &str) -> String {
    match environment {
        "" | "production" => PRODUCTION_ONLY.to_string(),
        name => format!("environment = '{}'", escape_sql_literal(name)),
    }
}

/// Function log lines over a window, newest first.
///
/// `seq DESC` after `timestamp DESC` so the lines of one invocation stay in the
/// order the function wrote them once the page is reversed for display — a
/// millisecond holds many log lines, and ordering by timestamp alone shuffles
/// them.
fn function_logs_sql(
    org_id: &str,
    app_id: &str,
    hours: u32,
    limit: u32,
    invocation_id: &str,
    request_id: &str,
    environment: &str,
) -> String {
    let environment_clause = environment_predicate(environment);
    let invocation_clause = if invocation_id.is_empty() {
        String::new()
    } else {
        bound_equals("invocation_id")
    };
    let request_clause = if request_id.is_empty() {
        String::new()
    } else {
        bound_equals("request_id")
    };
    format!(
        "SELECT {ts} AS timestamp_iso, \
         build_id, invocation_id, request_id, function_name, mode, log_level, seq, message, \
         trace_id, environment \
         FROM custom_app_logs \
         WHERE org_id = '{org}' AND app_id = '{app}' \
         AND {environment_clause} \
         AND timestamp >= now() - INTERVAL {hours} HOUR{invocation_clause}{request_clause} \
         ORDER BY timestamp DESC, seq DESC \
         LIMIT {limit}",
        org = escape_sql_literal(org_id),
        app = escape_sql_literal(app_id),
        // Same helper, same reason — see `client_errors_sql`.
        ts = super::iso_utc("timestamp"),
    )
}

pub(super) async fn get_function_logs(
    storage: &ClickHouseObservabilityStorage,
    org_id: &str,
    app_id: &str,
    hours: u32,
    limit: u32,
    invocation_id: &str,
    request_id: &str,
    environment: &str,
) -> Result<Vec<FunctionLogRow>, OxyError> {
    let sql = function_logs_sql(
        org_id,
        app_id,
        hours,
        limit,
        invocation_id,
        request_id,
        environment,
    );
    let rows = storage
        .read_client()
        .query(&sql)
        .params(&function_log_params(invocation_id, request_id))
        .fetch_all::<FunctionLogQueryRow>()
        .await
        .map_err(|e| {
            OxyError::RuntimeError(format!("ClickHouse function-log query failed: {e}"))
        })?;
    Ok(rows
        .into_iter()
        .map(|r| FunctionLogRow {
            timestamp: r.timestamp_iso,
            build_id: r.build_id,
            invocation_id: r.invocation_id,
            request_id: r.request_id,
            function_name: r.function_name,
            mode: r.mode,
            log_level: r.log_level,
            seq: r.seq,
            message: r.message,
            trace_id: r.trace_id,
            environment: production_when_blank(r.environment),
        })
        .collect())
}

/// The environment a stored log line reports. `''` is a line written before
/// the column existed, which was production ([`PRODUCTION_ONLY`] reads it so).
fn production_when_blank(environment: String) -> String {
    if environment.is_empty() {
        "production".to_string()
    } else {
        environment
    }
}

/// The surfaces that count toward availability, as a SQL fragment.
///
/// One definition, shared by the per-app SLI and the fleet roll-up. Two copies
/// would eventually disagree, and the symptom would be the fleet table and the
/// app's own Availability panel reporting different numbers for the same app on
/// the same screen — with nothing to say which is right.
///
/// `asset` is excluded on purpose: a browser cancelling an image is not the app
/// being unavailable, and asset volume outnumbers page loads by enough to bury a
/// real shell failure. `client` is excluded because a browser-reported event is
/// already counted as the serve it belongs to.
const AVAILABILITY_KINDS: &str = "kind IN ('serve', 'fn', 'data')";

/// SQL for one availability window. Pure, so the shape can be regression-tested
/// without a live ClickHouse — which is the only way the `outcome != 'ok'`
/// clause below stays honest.
fn availability_sql(org_id: &str, app_id: &str, window_minutes: u32) -> String {
    format!(
        "SELECT count() AS total, \
         countIf(outcome != 'ok') AS failed \
         FROM custom_app_events \
         WHERE org_id = '{org}' AND app_id = '{app}' \
         AND timestamp >= now() - INTERVAL {minutes} MINUTE \
         AND {AVAILABILITY_KINDS} \
         AND {PRODUCTION_ONLY}",
        org = escape_sql_literal(org_id),
        app = escape_sql_literal(app_id),
        minutes = window_minutes,
    )
}

/// `(org_id, app_id) IN (('o','a'), …)` — the fleet predicate.
///
/// A tuple `IN` rather than `app_id IN (…)`, because the table's sort key is
/// `(org_id, app_id, timestamp)` and it is org-first. Filtering on `app_id`
/// alone would be correct and would scan every tenant's parts — the same trap
/// the per-app query's own test guards against, and it matters more here, where
/// one query covers the whole fleet.
fn fleet_predicate(apps: &[(String, String)]) -> String {
    let pairs = apps
        .iter()
        .map(|(org, app)| {
            format!(
                "('{}','{}')",
                escape_sql_literal(org),
                escape_sql_literal(app)
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    format!("(org_id, app_id) IN ({pairs})")
}

/// SQL for one availability window across many apps at once.
///
/// The per-app query runs one statement per window; doing that per app would be
/// `windows × apps` round trips for a page of the fleet table. This is one
/// statement per window, grouped by app.
fn fleet_availability_sql(apps: &[(String, String)], window_minutes: u32) -> String {
    format!(
        "SELECT app_id, count() AS total, \
         countIf(outcome != 'ok') AS failed \
         FROM custom_app_events \
         WHERE {predicate} \
         AND timestamp >= now() - INTERVAL {window_minutes} MINUTE \
         AND {AVAILABILITY_KINDS} \
         AND {PRODUCTION_ONLY} \
         GROUP BY app_id",
        predicate = fleet_predicate(apps),
    )
}

/// SQL for the heartbeat baseline: the same window, one cycle back.
///
/// **Both** bounds shift. A predicate with only a lower bound would compare the
/// current window against everything since a week ago — a week of traffic
/// against six hours of it — and no live app would ever read as silent.
fn fleet_baseline_sql(apps: &[(String, String)], window_minutes: u32, cycle_days: u32) -> String {
    format!(
        "SELECT app_id, count() AS total, \
         toUInt64(0) AS failed \
         FROM custom_app_events \
         WHERE {predicate} \
         AND timestamp >= now() - INTERVAL {cycle_days} DAY - INTERVAL {window_minutes} MINUTE \
         AND timestamp < now() - INTERVAL {cycle_days} DAY \
         AND {AVAILABILITY_KINDS} \
         AND {PRODUCTION_ONLY} \
         GROUP BY app_id",
        predicate = fleet_predicate(apps),
    )
}

/// Success/failure counts for one app across several windows.
///
/// Windows are queried independently rather than derived from one another: a
/// burn-rate rule compares a short window against a long one, and computing the
/// short from a bucketed long window rounds exactly the spike it exists to
/// catch.
pub(super) async fn get_app_availability(
    storage: &ClickHouseObservabilityStorage,
    org_id: &str,
    app_id: &str,
    windows_minutes: &[u32],
) -> Result<Vec<AppAvailabilityWindow>, OxyError> {
    let mut out = Vec::with_capacity(windows_minutes.len());
    for window in windows_minutes {
        let sql = availability_sql(org_id, app_id, *window);
        let rows = storage
            .read_client()
            .query(&sql)
            .fetch_all::<AvailabilityRow>()
            .await
            .map_err(|e| {
                OxyError::RuntimeError(format!("ClickHouse availability query failed: {e}"))
            })?;
        let row = rows.first();
        out.push(AppAvailabilityWindow {
            window_minutes: *window,
            total: row.map(|r| r.total).unwrap_or(0),
            failed: row.map(|r| r.failed).unwrap_or(0),
        });
    }
    Ok(out)
}

/// Availability counts for many apps at once, keyed by `app_id`.
///
/// An app absent from the result served nothing in that window — ClickHouse
/// returns no group for it. The caller must read that as a zero rather than as
/// missing data, which is why this returns totals rather than an `Option`: the
/// distinction between "served nothing" and "we did not ask" belongs to whether
/// this function returned `Ok` at all.
pub(super) async fn get_fleet_availability(
    storage: &ClickHouseObservabilityStorage,
    apps: &[(String, String)],
    windows_minutes: &[u32],
) -> Result<HashMap<String, Vec<AppAvailabilityWindow>>, OxyError> {
    // An empty `IN ()` is a ClickHouse syntax error, and an empty fleet is a
    // perfectly ordinary state (a dev box with no published apps).
    if apps.is_empty() {
        return Ok(HashMap::new());
    }

    let mut out: HashMap<String, Vec<AppAvailabilityWindow>> = apps
        .iter()
        .map(|(_, app_id)| (app_id.clone(), Vec::with_capacity(windows_minutes.len())))
        .collect();

    for window in windows_minutes {
        let rows = storage
            .read_client()
            .query(&fleet_availability_sql(apps, *window))
            .fetch_all::<FleetAvailabilityRow>()
            .await
            .map_err(|e| {
                OxyError::RuntimeError(format!("ClickHouse fleet availability query failed: {e}"))
            })?;
        let by_app: HashMap<&str, &FleetAvailabilityRow> =
            rows.iter().map(|r| (r.app_id.as_str(), r)).collect();

        // Iterate the requested apps, not the returned rows: every app must end
        // with one entry per window, including the ones that served nothing.
        for (_, app_id) in apps {
            let row = by_app.get(app_id.as_str());
            if let Some(windows) = out.get_mut(app_id) {
                windows.push(AppAvailabilityWindow {
                    window_minutes: *window,
                    total: row.map(|r| r.total).unwrap_or(0),
                    failed: row.map(|r| r.failed).unwrap_or(0),
                });
            }
        }
    }
    Ok(out)
}

/// Request counts for the same window one cycle back, keyed by `app_id`, for
/// the absence-of-traffic heartbeat.
///
/// An app absent from the result had no traffic in that window a cycle ago,
/// which [`crate::heartbeat::evaluate`] reads as "no baseline" — no rhythm to
/// have broken.
pub(super) async fn get_fleet_heartbeat_baseline(
    storage: &ClickHouseObservabilityStorage,
    apps: &[(String, String)],
    window_minutes: u32,
    cycle_days: u32,
) -> Result<HashMap<String, u64>, OxyError> {
    if apps.is_empty() {
        return Ok(HashMap::new());
    }
    let rows = storage
        .read_client()
        .query(&fleet_baseline_sql(apps, window_minutes, cycle_days))
        .fetch_all::<FleetAvailabilityRow>()
        .await
        .map_err(|e| {
            OxyError::RuntimeError(format!("ClickHouse heartbeat baseline query failed: {e}"))
        })?;
    Ok(rows.into_iter().map(|r| (r.app_id, r.total)).collect())
}

#[cfg(test)]
mod literal_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// Availability counts **every** non-`ok` outcome, not just 5xx. The whole
    /// point of storing `outcome` beside `status` is that a white-screened app
    /// serves 200s: a `status >= 500` predicate would report it as perfectly
    /// available, which is the failure this table was added to catch.
    #[test]
    fn availability_counts_every_failure_class_not_just_5xx() {
        let sql = availability_sql("org", "app", 60);
        assert!(
            sql.contains("countIf(outcome != 'ok')"),
            "availability must be outcome-driven, not status-driven: {sql}"
        );
        assert!(
            !sql.contains("status >= 500"),
            "a status predicate misses the implicit (white-screen) failure class: {sql}"
        );
    }

    /// The sort key is `(org_id, app_id, timestamp)`. Filtering on app alone
    /// would be correct and would scan every tenant.
    #[test]
    fn availability_is_scoped_by_org_and_app() {
        let sql = availability_sql("acme", "app-1", 5);
        assert!(sql.contains("org_id = 'acme'"), "{sql}");
        assert!(sql.contains("app_id = 'app-1'"), "{sql}");
        assert!(sql.contains("INTERVAL 5 MINUTE"), "{sql}");
    }

    /// Assets are excluded from the SLI on purpose: a browser cancelling an
    /// image request is not the app being unavailable, and asset volume
    /// outnumbers page loads by enough to bury a real shell failure.
    #[test]
    fn availability_excludes_assets_and_client_beacons() {
        let sql = availability_sql("o", "a", 60);
        assert!(sql.contains("kind IN ('serve', 'fn', 'data')"), "{sql}");
    }

    #[test]
    fn quotes_in_an_id_cannot_break_out_of_the_literal() {
        let sql = availability_sql("o'; DROP TABLE custom_app_events; --", "a", 60);
        assert!(sql.contains("''; DROP"), "quote must be doubled: {sql}");
    }

    /// What a caller types to end a literal early. A doubled quote alone stops
    /// only the last two: ClickHouse reads `\'` as an escaped quote, so a
    /// backslash in front of a doubled quote turns its second half into the
    /// terminator.
    const BREAKOUTS: &[&str] = &[
        r"\",
        r"\' OR 1=1 -- ",
        r"x\' OR 1=1 -- ",
        r"\\' OR 1=1 -- ",
        r"\\",
        "' OR '1'='1",
        "it's",
    ];

    /// Reads one single-quoted literal off the front of `sql` the way
    /// ClickHouse's lexer does — a backslash takes the next character with it,
    /// a doubled quote is a quote, a lone quote ends the literal — and returns
    /// the value it holds and the SQL that follows it.
    fn read_literal(sql: &str) -> Option<(String, &str)> {
        let body = sql.strip_prefix('\'')?;
        let mut chars = body.char_indices().peekable();
        let mut value = String::new();
        while let Some((at, c)) = chars.next() {
            match c {
                '\\' => value.push(chars.next()?.1),
                '\'' if matches!(chars.peek(), Some((_, '\''))) => {
                    chars.next();
                    value.push('\'');
                }
                '\'' => return Some((value, &body[at + 1..])),
                c => value.push(c),
            }
        }
        None
    }

    #[test]
    fn a_backslash_or_a_quote_cannot_end_a_literal_early() {
        for payload in BREAKOUTS {
            let sql = format!("'{}' AND tail", escape_sql_literal(payload));
            let (value, rest) = read_literal(&sql)
                .unwrap_or_else(|| panic!("{payload:?} left the literal open: {sql}"));
            assert_eq!(&value, payload, "the literal must hold the value: {sql}");
            assert_eq!(rest, " AND tail", "{payload:?} ended the literal: {sql}");
        }
    }

    /// `/errors?build_id=` reaches this query from a query string.
    #[test]
    fn a_build_id_cannot_break_out_of_the_client_error_query() {
        for payload in BREAKOUTS {
            let sql = client_errors_sql("o", "a", 24, 50, payload);
            let (_, after) = sql.split_once(" AND build_id = ").expect("a build clause");
            let (value, rest) = read_literal(after)
                .unwrap_or_else(|| panic!("{payload:?} left the literal open: {sql}"));
            assert_eq!(&value, payload, "{sql}");
            assert!(
                rest.starts_with(" GROUP BY stack_hash"),
                "{payload:?} reached the SQL after its literal: {sql}"
            );
        }
    }

    /// ClickHouse resolves a name in `WHERE` to a `SELECT` alias before the
    /// column, so `argMax(build_id, ..) AS build_id` turned the build filter
    /// into an aggregate inside `WHERE` and every filtered read failed
    /// (`ILLEGAL_AGGREGATION`). The alias has its own name; the filter reads
    /// the column.
    #[test]
    fn the_build_filter_reads_the_column_not_a_select_alias() {
        let sql = client_errors_sql("o", "a", 24, 50, "b1");
        assert!(
            sql.contains("argMax(build_id, timestamp) AS latest_build_id,"),
            "{sql}"
        );
        assert!(!sql.contains(" AS build_id"), "{sql}");
        assert!(sql.contains(" AND build_id = 'b1' GROUP BY"), "{sql}");
    }

    /// `/logs?invocation_id=&request_id=` arrive from a query string too, and
    /// are bound: the query text carries a placeholder and the value travels
    /// beside it, so there is no literal for either to break out of.
    #[test]
    fn function_log_filters_are_bound_not_written_into_the_query() {
        assert_eq!(
            bound_equals("invocation_id"),
            " AND invocation_id = {invocation_id:String}"
        );
        assert_eq!(
            bound_equals("request_id"),
            " AND request_id = {request_id:String}"
        );
        for payload in BREAKOUTS {
            assert_eq!(
                function_log_params(payload, payload),
                vec![("invocation_id", *payload), ("request_id", *payload)],
                "a bound value is passed as typed, unescaped"
            );
        }
        assert_eq!(function_log_params("", "r"), vec![("request_id", "r")]);
        assert_eq!(
            function_log_params("", ""),
            vec![],
            "an empty filter has no placeholder, so it binds nothing"
        );
    }

    #[test]
    fn long_log_lines_are_truncated_on_a_char_boundary() {
        let message = "é".repeat(MAX_LOG_MESSAGE_BYTES);
        let clamped = clamp_message(message);
        assert!(clamped.ends_with("… [truncated]"));
        // Round-trips as UTF-8 — the truncation did not split a code point.
        assert_eq!(
            clamped,
            String::from_utf8(clamped.clone().into_bytes()).unwrap()
        );
    }

    #[test]
    fn short_log_lines_are_left_alone() {
        assert_eq!(clamp_message("hello".into()), "hello");
    }

    /// An app with no traffic has no availability opinion. Reporting 100% for a
    /// silent app is how a dead app pages nobody.
    #[test]
    fn an_empty_window_has_no_failure_ratio() {
        let window = AppAvailabilityWindow {
            window_minutes: 5,
            total: 0,
            failed: 0,
        };
        assert_eq!(window.failure_ratio(), None);
    }

    // ── Fleet queries ────────────────────────────────────────────────────────

    fn fleet() -> Vec<(String, String)> {
        vec![
            ("acme".into(), "app-1".into()),
            ("globex".into(), "app-2".into()),
        ]
    }

    /// The sort key is `(org_id, app_id, timestamp)`. A fleet query that filtered
    /// on `app_id` alone would be correct and would scan every tenant's parts on
    /// every window — the per-app query has the same guard, and it matters more
    /// here, where one statement covers the whole fleet.
    #[test]
    fn the_fleet_predicate_leads_with_org_so_it_uses_the_sort_key() {
        let sql = fleet_availability_sql(&fleet(), 60);
        assert!(
            sql.contains("(org_id, app_id) IN"),
            "must be a tuple IN on the sort key, not an app_id list: {sql}"
        );
        assert!(sql.contains("('acme','app-1')"), "{sql}");
        assert!(sql.contains("('globex','app-2')"), "{sql}");
    }

    /// The fleet roll-up and the per-app SLI must count the same surfaces, or
    /// the fleet table and the app's own Availability panel disagree about the
    /// same app on the same screen.
    #[test]
    fn fleet_and_per_app_availability_count_the_same_surfaces() {
        let per_app = availability_sql("acme", "app-1", 60);
        let fleet_sql = fleet_availability_sql(&fleet(), 60);
        assert!(per_app.contains(AVAILABILITY_KINDS), "{per_app}");
        assert!(fleet_sql.contains(AVAILABILITY_KINDS), "{fleet_sql}");
        // Outcome-driven, not status-driven, on both paths: a white-screened app
        // serves 200s, and `status >= 500` would call that available.
        assert!(
            fleet_sql.contains("countIf(outcome != 'ok')"),
            "{fleet_sql}"
        );
        assert!(!fleet_sql.contains("status >= 500"), "{fleet_sql}");
    }

    /// Grouped, or every app in the fleet collapses into one row and the table
    /// reports the fleet's aggregate as each app's own health.
    #[test]
    fn the_fleet_query_groups_by_app() {
        let sql = fleet_availability_sql(&fleet(), 60);
        assert!(sql.contains("GROUP BY app_id"), "{sql}");
        assert!(
            sql.contains("SELECT app_id"),
            "the group key must come back or rows cannot be attributed: {sql}"
        );
    }

    /// **Both** bounds shift by a cycle. With only a lower bound the baseline
    /// would be a week of traffic compared against six hours of it, and no live
    /// app would ever read as silent — the heartbeat would be permanently,
    /// invisibly off.
    #[test]
    fn the_baseline_window_is_bounded_on_both_sides() {
        let sql = fleet_baseline_sql(&fleet(), 360, 7);
        assert!(
            sql.contains("timestamp >= now() - INTERVAL 7 DAY - INTERVAL 360 MINUTE"),
            "missing the lower bound one cycle back: {sql}"
        );
        assert!(
            sql.contains("timestamp < now() - INTERVAL 7 DAY"),
            "missing the upper bound; the window would run to now: {sql}"
        );
    }

    /// An empty `IN ()` is a ClickHouse syntax error, and an empty fleet is an
    /// ordinary state — a dev box with nothing published.
    #[test]
    fn an_empty_fleet_builds_no_predicate_list() {
        // The callers short-circuit before building SQL; this pins the reason.
        assert_eq!(fleet_predicate(&[]), "(org_id, app_id) IN ()");
    }

    /// The slice-0 meters have to exist in BOTH the fresh-create DDL and the
    /// idempotent ALTER, or a deployment gets them depending on when its tables
    /// were made — and the insert names every column, so the half without them
    /// fails every write.
    #[test]
    fn the_invocation_meters_are_in_the_create_and_the_alter() {
        use super::super::schema;
        for col in ["host_calls", "init_ms"] {
            assert!(
                schema::CREATE_CUSTOM_APP_EVENTS_TABLE.contains(col),
                "{col} missing from CREATE"
            );
            assert!(
                schema::CUSTOM_APP_METER_ALTERS
                    .iter()
                    .any(|a| a.contains(col)),
                "{col} missing from the ALTERs"
            );
        }
        assert!(
            schema::CUSTOM_APP_METER_ALTERS
                .iter()
                .all(|a| a.contains("IF NOT EXISTS")),
            "the ALTERs run on every boot, so they must be idempotent"
        );
    }

    /// Design §3.4: the SLI, the fleet view and the default log and error reads
    /// count production only, so a failing staging page dents nothing and pages
    /// nobody. `''` stays production for a row from before the column.
    #[test]
    fn every_default_read_counts_production_only() {
        let fleet = vec![("o".to_string(), "a".to_string())];
        for (name, sql) in [
            ("availability", availability_sql("o", "a", 60)),
            ("fleet availability", fleet_availability_sql(&fleet, 60)),
            ("fleet baseline", fleet_baseline_sql(&fleet, 60, 7)),
            ("client errors", client_errors_sql("o", "a", 24, 50, "")),
            (
                "function logs",
                function_logs_sql("o", "a", 24, 50, "", "", ""),
            ),
        ] {
            assert!(
                sql.contains("environment IN ('production', '')"),
                "{name} must read production only: {sql}"
            );
        }
    }

    /// Naming an environment reads that environment's lines and no other's:
    /// the production default is replaced, not widened, so a sandbox read
    /// never returns production's lines and one sandbox never returns
    /// another's.
    #[test]
    fn function_logs_for_a_named_environment_read_only_that_environment() {
        for name in ["staging", "dev-a1"] {
            let sql = function_logs_sql("o", "a", 24, 50, "", "", name);
            assert!(
                sql.contains(&format!("AND environment = '{name}' ")),
                "{name}: {sql}"
            );
            assert!(
                !sql.contains("environment IN ('production', '')"),
                "{name} must not also read production: {sql}"
            );
        }
    }

    /// `""` is production only, exactly the default every read had before the
    /// argument — and so is naming production, which must keep reading the
    /// `''` rows from before the column.
    #[test]
    fn function_logs_without_an_environment_stay_production_only() {
        let before = function_logs_sql("o", "a", 24, 50, "inv", "req", "");
        assert!(
            before.contains("AND environment IN ('production', '') "),
            "{before}"
        );
        assert!(!before.contains("environment = "), "{before}");
        assert_eq!(
            function_logs_sql("o", "a", 24, 50, "inv", "req", "production"),
            before,
            "naming production is the default read"
        );
    }

    /// The window and the row cap are in every shape of the query: an
    /// environment filter must not cost the bounds that keep one read from
    /// scanning the table.
    #[test]
    fn function_logs_keep_their_time_and_row_bounds_in_every_environment() {
        for environment in ["", "production", "staging", "dev-a1"] {
            let sql = function_logs_sql("o", "a", 24, 50, "", "", environment);
            assert!(
                sql.contains("timestamp >= now() - INTERVAL 24 HOUR"),
                "{environment:?}: {sql}"
            );
            assert!(sql.ends_with("LIMIT 50"), "{environment:?}: {sql}");
            assert!(
                sql.contains("WHERE org_id = 'o' AND app_id = 'a' "),
                "{environment:?} must stay scoped to the org and app: {sql}"
            );
        }
    }

    /// The row type is read positionally, so the column the reader gained has
    /// to be selected last, where its field is, and as an ISO-8601 UTC
    /// timestamp like every other serving query.
    #[test]
    fn function_logs_select_the_environment_last_and_an_iso_utc_timestamp() {
        let sql = function_logs_sql("o", "a", 24, 50, "", "", "staging");
        assert!(
            sql.contains("message, trace_id, environment FROM custom_app_logs"),
            "{sql}"
        );
        assert!(
            sql.starts_with(
                "SELECT formatDateTime(timestamp, '%Y-%m-%dT%H:%i:%S.%fZ', 'UTC') AS timestamp"
            ),
            "{sql}"
        );
    }

    #[test]
    fn function_logs_report_a_blank_environment_as_production() {
        assert_eq!(production_when_blank(String::new()), "production");
        assert_eq!(production_when_blank("staging".into()), "staging");
    }

    #[test]
    fn the_environment_column_is_in_every_create_and_its_alter() {
        use super::super::schema;
        for (table, ddl) in [
            ("custom_app_events", schema::CREATE_CUSTOM_APP_EVENTS_TABLE),
            ("custom_app_logs", schema::CREATE_CUSTOM_APP_LOGS_TABLE),
            (
                "custom_app_client_errors",
                schema::CREATE_CUSTOM_APP_CLIENT_ERRORS_TABLE,
            ),
        ] {
            assert!(
                ddl.contains("environment LowCardinality(String) DEFAULT 'production'"),
                "{table} CREATE lacks the environment column"
            );
            assert!(
                schema::CUSTOM_APP_ENVIRONMENT_ALTERS.iter().any(|a| {
                    a.contains(&format!("ALTER TABLE {table} ")) && a.contains("IF NOT EXISTS")
                }),
                "{table} lacks an idempotent environment ALTER"
            );
        }
    }

    /// Single quotes are the one escape ClickHouse takes unconditionally, and a
    /// slug reaches this predicate from the database.
    #[test]
    fn fleet_predicate_escapes_quotes() {
        let apps = vec![("o'rg".to_string(), "app".to_string())];
        assert!(fleet_predicate(&apps).contains("('o''rg','app')"));
    }
}
