//! The task list's query string, parsed: the status class, the finished window, the
//! keyset cursor and the plain filters, and the WHERE they become.
//!
//! The list is bounded by construction: it reads one *class* of the queue (live or
//! finished), a finished view reads a time window, and it pages by keyset, never by
//! OFFSET. See `internal_jobs_tasks` for the handler.

use axum::http::StatusCode;
use axum::response::Response;
use chrono::{DateTime, SecondsFormat, Utc};
use sea_orm::Value;
use serde::Deserialize;
use uuid::Uuid;

use oxy_access::staff::admin_scope::AdminScope;
use oxy_surface_core::admin_db::error_body;

/// The queue statuses a `status` filter may name.
const STATUSES: [&str; 6] = [
    "queued",
    "claimed",
    "completed",
    "failed",
    "cancelled",
    "dead",
];
const LIVE_STATUSES: [&str; 2] = ["queued", "claimed"];

/// What a task is: its run's `source_type`, else its spec's kind (a `custom` spec
/// names it in `kind`, every other in `type`). Needs the `r` (run) alias.
pub(super) const KIND_EXPR: &str = "COALESCE(r.source_type, \
     CASE WHEN q.spec->>'type' = 'custom' THEN q.spec->>'kind' ELSE q.spec->>'type' END)";

/// The `kind` value that selects tasks nothing names (a null [`KIND_EXPR`]).
const UNKNOWN_KIND: &str = "unknown";

/// A task's last error: the error of the attempt a retry replaced, or of the
/// one that ended the task `failed` (an execution limit, a refused start,
/// whatever the executor reported). Read only in those two states, so a row
/// written before an enqueue cleared the column cannot show an old failure on
/// a task that has not failed yet.
pub(super) const LAST_ERROR_EXPR: &str =
    "CASE WHEN q.retry_attempt > 0 OR q.queue_status = 'failed' THEN q.last_error END";

#[derive(Deserialize, Default)]
pub struct TasksQuery {
    pub status: Option<String>,
    pub kind: Option<String>,
    pub org: Option<String>,
    pub worker: Option<String>,
    pub q: Option<String>,
    pub limit: Option<u64>,
    /// How far back a finished view reads: `1h`, `24h` (default), `7d` or `30d`.
    pub since: Option<String>,
    /// The keyset cursor: the sort timestamp (RFC 3339, microseconds) and task id of
    /// the last row of the previous page. Both or neither.
    pub after_at: Option<String>,
    pub after_id: Option<String>,
}

/// The two classes of queue status. A list reads exactly one, so its predicate can be
/// proved against a partial index from literals.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Class {
    /// `queued` and `claimed`: ordered by `created_at`, no time window.
    #[default]
    Live,
    /// `completed`, `failed`, `cancelled`, `dead`: ordered by `updated_at`, windowed.
    Finished,
}

impl Class {
    /// The column the class sorts and pages by.
    pub(super) fn sort_col(self) -> &'static str {
        match self {
            Class::Live => "created_at",
            Class::Finished => "updated_at",
        }
    }

    /// The class as a SQL literal list. Literals, not binds: the planner proves a
    /// partial index's predicate only from constants in the query text.
    fn literals(self) -> &'static str {
        match self {
            Class::Live => "('queued', 'claimed')",
            Class::Finished => "('completed', 'cancelled', 'failed', 'dead')",
        }
    }

    fn of(status: &str) -> Class {
        if LIVE_STATUSES.contains(&status) {
            Class::Live
        } else {
            Class::Finished
        }
    }
}

/// `status` as a list of known statuses. `None` means absent or only empty segments;
/// an unknown word is the error, so a typo cannot silently widen a filter.
pub(super) fn parse_statuses(raw: Option<&str>) -> Result<Option<Vec<String>>, String> {
    let mut out: Vec<String> = Vec::new();
    for word in raw.unwrap_or_default().split(',') {
        let word = word.trim();
        if word.is_empty() {
            continue;
        }
        if !STATUSES.contains(&word) {
            return Err(word.to_string());
        }
        if !out.iter().any(|s| s == word) {
            out.push(word.to_string());
        }
    }
    Ok(if out.is_empty() { None } else { Some(out) })
}

/// The class a status list names, and the narrowing to bind within it. No list is the
/// live class; a list naming every status of its class narrows nothing. `Err` is a
/// list that mixes the two classes.
pub(super) fn split_class(
    statuses: Option<Vec<String>>,
) -> Result<(Class, Option<Vec<String>>), ()> {
    let Some(statuses) = statuses else {
        return Ok((Class::Live, None));
    };
    let class = Class::of(&statuses[0]);
    if statuses.iter().any(|s| Class::of(s) != class) {
        return Err(());
    }
    let whole = match class {
        Class::Live => LIVE_STATUSES.len(),
        Class::Finished => STATUSES.len() - LIVE_STATUSES.len(),
    };
    Ok((class, (statuses.len() < whole).then_some(statuses)))
}

/// How far back a finished view reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Since {
    Hour,
    #[default]
    Day,
    Week,
    Month,
}

impl Since {
    /// `Err` is the unknown word.
    pub(super) fn parse(raw: Option<&str>) -> Result<Self, String> {
        match raw.map(str::trim).filter(|s| !s.is_empty()) {
            None | Some("24h") => Ok(Since::Day),
            Some("1h") => Ok(Since::Hour),
            Some("7d") => Ok(Since::Week),
            Some("30d") => Ok(Since::Month),
            Some(other) => Err(other.to_string()),
        }
    }

    /// The Postgres interval literal, mapped here so the raw param is never
    /// interpolated.
    fn interval(self) -> &'static str {
        match self {
            Since::Hour => "1 hour",
            Since::Day => "24 hours",
            Since::Week => "7 days",
            Since::Month => "30 days",
        }
    }
}

/// The last row of the previous page: the sort timestamp and the task id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Cursor {
    pub(super) at: DateTime<Utc>,
    pub(super) id: String,
}

impl Cursor {
    /// Both parts or neither; `Err` is one alone, an empty id or an unparseable time.
    pub(super) fn parse(at: Option<&str>, id: Option<&str>) -> Result<Option<Self>, ()> {
        let at = at.map(str::trim).filter(|s| !s.is_empty());
        let id = id.map(str::trim).filter(|s| !s.is_empty());
        match (at, id) {
            (None, None) => Ok(None),
            (Some(at), Some(id)) => {
                let at = DateTime::parse_from_rfc3339(at).map_err(|_| ())?;
                Ok(Some(Self {
                    at: at.with_timezone(&Utc),
                    id: id.to_string(),
                }))
            }
            _ => Err(()),
        }
    }

    /// The timestamp as a `after_at` value. Postgres keeps microseconds, so the cursor
    /// does too: a coarser one would repeat or skip the rows inside the lost digits.
    pub(super) fn format_at(at: &DateTime<impl chrono::TimeZone>) -> String {
        at.with_timezone(&Utc)
            .to_rfc3339_opts(SecondsFormat::Micros, true)
    }
}

/// The `ILIKE` pattern for a substring search: the needle with `\`, `%` and `_`
/// escaped (Postgres's default `LIKE` escape is the backslash), wrapped in `%`.
pub(super) fn like_needle(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 2);
    out.push('%');
    for c in raw.chars() {
        if matches!(c, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('%');
    out
}

/// A non-empty trimmed value, or `None`.
pub(super) fn non_empty(raw: Option<&String>) -> Option<String> {
    raw.map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn bad_request(code: &'static str, message: String) -> Response {
    error_body(StatusCode::BAD_REQUEST, code, Some(message))
}

/// The list's filters, parsed.
#[derive(Debug, Default, PartialEq)]
pub(super) struct TaskFilter {
    pub(super) class: Class,
    /// A subset of the class to narrow to, bound; `None` reads the whole class.
    statuses: Option<Vec<String>>,
    since: Since,
    pub(super) cursor: Option<Cursor>,
    kind: Option<String>,
    org: Option<Uuid>,
    worker: Option<String>,
    needle: Option<String>,
}

impl TaskFilter {
    /// `Err` is the 400 to answer.
    pub(super) fn parse(q: &TasksQuery) -> Result<Self, Response> {
        let statuses = parse_statuses(q.status.as_deref()).map_err(|bad| {
            bad_request(
                "invalid_status",
                format!(
                    "'{bad}' is not a queue status; use a comma list of {}",
                    STATUSES.join(", ")
                ),
            )
        })?;
        let (class, statuses) = split_class(statuses).map_err(|()| {
            bad_request(
                "mixed_statuses",
                "Ask for live statuses (queued, claimed) or finished statuses \
                 (completed, failed, cancelled, dead), not both."
                    .into(),
            )
        })?;
        let since = Since::parse(q.since.as_deref()).map_err(|bad| {
            bad_request(
                "invalid_since",
                format!("'{bad}' is not a window; use one of 1h, 24h, 7d, 30d"),
            )
        })?;
        let cursor = Cursor::parse(q.after_at.as_deref(), q.after_id.as_deref()).map_err(|()| {
            bad_request(
                "invalid_cursor",
                "after_at (an RFC 3339 time) and after_id go together, as the last row's".into(),
            )
        })?;
        Ok(Self {
            class,
            statuses,
            since,
            cursor,
            kind: non_empty(q.kind.as_ref()),
            org: parse_org(q.org.as_ref())?,
            worker: non_empty(q.worker.as_ref()),
            needle: non_empty(q.q.as_ref()).map(|n| like_needle(&n)),
        })
    }

    /// The WHERE, with every value bound. The grant's scope is part of it, so the page
    /// and the count it is built into cannot differ on what the caller may see. Needs
    /// the `q`, `r`, `w`, `o`, `u` aliases.
    pub(super) fn where_sql(&self, scope: &AdminScope, values: &mut Vec<Value>) -> String {
        let mut sql = String::from("WHERE TRUE");
        sql.push_str(&scope.sql_clause("w.org_id", values));
        sql.push_str(&self.filter_sql(values));
        sql
    }

    /// The caller's filters as ` AND ...` predicates, each value bound after those
    /// already in `values`.
    fn filter_sql(&self, values: &mut Vec<Value>) -> String {
        let mut sql = self.class_sql(values);
        sql.push_str(&self.field_sql(values));
        sql.push_str(&self.needle_sql(values));
        sql.push_str(&self.cursor_sql(values));
        sql
    }

    /// The class as SQL literals, whatever the caller narrowed to. The partial indexes
    /// (`idx_task_queue_live_status`, and `idx_task_queue_terminal_updated` on
    /// `updated_at WHERE queue_status IN ('completed', 'cancelled', 'failed', 'dead')`)
    /// are usable only when the planner can prove their predicate from literals in the
    /// query; a bound `= ANY($n)` alone is opaque to it, so it narrows *within* the
    /// literal class and never replaces it.
    fn class_sql(&self, values: &mut Vec<Value>) -> String {
        let mut sql = format!(" AND q.queue_status IN {}", self.class.literals());
        if let Some(statuses) = &self.statuses {
            values.push(statuses.clone().into());
            sql.push_str(&format!(" AND q.queue_status = ANY(${})", values.len()));
        }
        if self.class == Class::Finished {
            sql.push_str(&format!(
                " AND q.updated_at >= now() - interval '{}'",
                self.since.interval()
            ));
        }
        sql
    }

    /// The kind, org and worker filters.
    fn field_sql(&self, values: &mut Vec<Value>) -> String {
        let mut sql = String::new();
        match self.kind.as_deref() {
            // A task nothing names has a null kind, which `= $n` never matches.
            Some(UNKNOWN_KIND) => sql.push_str(&format!(" AND {KIND_EXPR} IS NULL")),
            Some(kind) => {
                values.push(kind.to_string().into());
                sql.push_str(&format!(" AND {KIND_EXPR} = ${}", values.len()));
            }
            None => {}
        }
        if let Some(org) = self.org {
            values.push(org.into());
            sql.push_str(&format!(" AND w.org_id = ${}", values.len()));
        }
        if let Some(worker) = &self.worker {
            values.push(worker.clone().into());
            sql.push_str(&format!(" AND q.worker_id = ${}", values.len()));
        }
        sql
    }

    fn needle_sql(&self, values: &mut Vec<Value>) -> String {
        let Some(needle) = &self.needle else {
            return String::new();
        };
        values.push(needle.clone().into());
        let n = values.len();
        format!(
            " AND (q.task_id ILIKE ${n} OR q.run_id ILIKE ${n} OR w.name ILIKE ${n} \
             OR o.name ILIKE ${n} OR u.email ILIKE ${n} \
             OR r.error_message ILIKE ${n} OR {LAST_ERROR_EXPR} ILIKE ${n})"
        )
    }

    /// Rows strictly after the cursor in the list's order (newest first, task id
    /// breaking a tie).
    fn cursor_sql(&self, values: &mut Vec<Value>) -> String {
        let Some(cursor) = &self.cursor else {
            return String::new();
        };
        values.push(cursor.at.into());
        let at = values.len();
        values.push(cursor.id.clone().into());
        let id = values.len();
        format!(
            " AND (q.{}, q.task_id) < (${at}::timestamptz, ${id})",
            self.class.sort_col()
        )
    }
}

fn parse_org(raw: Option<&String>) -> Result<Option<Uuid>, Response> {
    match non_empty(raw) {
        None => Ok(None),
        Some(raw) => Uuid::parse_str(&raw)
            .map(Some)
            .map_err(|_| bad_request("invalid_org", "org must be an organization id".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn statuses(words: &[&str]) -> Option<Vec<String>> {
        Some(words.iter().map(|w| w.to_string()).collect())
    }

    #[test]
    fn no_status_filter_is_none() {
        assert_eq!(parse_statuses(None), Ok(None));
        assert_eq!(parse_statuses(Some("")), Ok(None));
        assert_eq!(parse_statuses(Some(" , ,")), Ok(None));
    }

    #[test]
    fn a_status_list_keeps_known_words_once_in_order() {
        assert_eq!(
            parse_statuses(Some("failed, dead,failed,queued")),
            Ok(statuses(&["failed", "dead", "queued"]))
        );
    }

    #[test]
    fn an_unknown_status_is_named_in_the_error() {
        assert_eq!(
            parse_statuses(Some("queued,running")),
            Err("running".to_string())
        );
        // Case matters: the column holds lower-case words.
        assert_eq!(parse_statuses(Some("Dead")), Err("Dead".to_string()));
    }

    #[test]
    fn no_status_is_the_live_class_and_a_class_alone_narrows_nothing() {
        assert_eq!(split_class(None), Ok((Class::Live, None)));
        assert_eq!(
            split_class(statuses(&["claimed", "queued"])),
            Ok((Class::Live, None))
        );
        assert_eq!(
            split_class(statuses(&["completed", "failed", "cancelled", "dead"])),
            Ok((Class::Finished, None))
        );
        assert_eq!(
            split_class(statuses(&["dead", "failed"])),
            Ok((Class::Finished, statuses(&["dead", "failed"])))
        );
        assert_eq!(
            split_class(statuses(&["claimed"])),
            Ok((Class::Live, statuses(&["claimed"])))
        );
    }

    #[test]
    fn a_list_mixing_live_and_finished_is_refused() {
        assert_eq!(split_class(statuses(&["queued", "dead"])), Err(()));
        assert_eq!(split_class(statuses(&["failed", "claimed"])), Err(()));
        let q = TasksQuery {
            status: Some("queued,failed".into()),
            ..Default::default()
        };
        let err = TaskFilter::parse(&q).err().expect("refused");
        assert_eq!(err.status(), StatusCode::BAD_REQUEST);
    }

    #[test]
    fn since_defaults_to_a_day_and_maps_four_words_to_literals() {
        assert_eq!(Since::parse(None), Ok(Since::Day));
        assert_eq!(Since::parse(Some("")), Ok(Since::Day));
        let all = [
            ("1h", "1 hour"),
            ("24h", "24 hours"),
            ("7d", "7 days"),
            ("30d", "30 days"),
        ];
        for (word, literal) in all {
            assert_eq!(Since::parse(Some(word)).unwrap().interval(), literal);
        }
        assert_eq!(Since::parse(Some("1y")), Err("1y".to_string()));
        assert_eq!(
            Since::parse(Some("1 hour'; DROP")),
            Err("1 hour'; DROP".to_string())
        );
    }

    #[test]
    fn a_cursor_is_both_parts_or_neither() {
        assert_eq!(Cursor::parse(None, None), Ok(None));
        assert_eq!(Cursor::parse(Some("2026-12-19T01:02:03Z"), None), Err(()));
        assert_eq!(Cursor::parse(None, Some("task-1")), Err(()));
        assert_eq!(Cursor::parse(Some("yesterday"), Some("task-1")), Err(()));
    }

    #[test]
    fn a_cursor_round_trips_microseconds() {
        let raw = "2026-12-19T01:02:03.123457Z";
        let cursor = Cursor::parse(Some(raw), Some("task-1"))
            .unwrap()
            .expect("a cursor");
        assert_eq!(Cursor::format_at(&cursor.at), raw);
        assert_eq!(cursor.id, "task-1");
        // A whole second still carries six digits, and an offset is normalized to UTC.
        let whole = Cursor::parse(Some("2026-12-19T08:02:03+07:00"), Some("t"))
            .unwrap()
            .unwrap();
        assert_eq!(Cursor::format_at(&whole.at), "2026-12-19T01:02:03.000000Z");
    }

    #[test]
    fn the_needle_escapes_every_like_metacharacter() {
        assert_eq!(like_needle("abc"), "%abc%");
        assert_eq!(like_needle("50%_off"), "%50\\%\\_off%");
        assert_eq!(like_needle("a\\b"), "%a\\\\b%");
        assert_eq!(like_needle(""), "%%");
    }

    #[test]
    fn blank_filters_are_absent() {
        let blank = "  ".to_string();
        assert_eq!(non_empty(Some(&blank)), None);
        assert_eq!(non_empty(None), None);
        let padded = " ws-1 ".to_string();
        assert_eq!(non_empty(Some(&padded)), Some("ws-1".to_string()));
    }

    #[test]
    fn the_filter_parses_each_field() {
        let org = Uuid::new_v4();
        let q = TasksQuery {
            status: Some("dead".into()),
            kind: Some(" compile ".into()),
            org: Some(org.to_string()),
            worker: Some("w-1".into()),
            q: Some("50%".into()),
            since: Some("7d".into()),
            after_at: Some("2026-12-19T01:02:03.5Z".into()),
            after_id: Some("task-9".into()),
            ..Default::default()
        };
        let f = TaskFilter::parse(&q).ok().expect("a valid filter");
        assert_eq!(
            f,
            TaskFilter {
                class: Class::Finished,
                statuses: statuses(&["dead"]),
                since: Since::Week,
                cursor: Cursor::parse(Some("2026-12-19T01:02:03.5Z"), Some("task-9")).unwrap(),
                kind: Some("compile".to_string()),
                org: Some(org),
                worker: Some("w-1".to_string()),
                needle: Some("%50\\%%".to_string()),
            }
        );
    }

    #[test]
    fn a_bad_status_org_since_or_cursor_is_a_400() {
        let bad = [
            TasksQuery {
                status: Some("nope".into()),
                ..Default::default()
            },
            TasksQuery {
                org: Some("not-a-uuid".into()),
                ..Default::default()
            },
            TasksQuery {
                since: Some("2w".into()),
                ..Default::default()
            },
            TasksQuery {
                after_id: Some("task-1".into()),
                ..Default::default()
            },
        ];
        for q in bad {
            let err = TaskFilter::parse(&q).err().expect("refused");
            assert_eq!(err.status(), StatusCode::BAD_REQUEST);
        }
    }

    #[test]
    fn a_status_and_a_needle_are_bound_never_interpolated() {
        let f = TaskFilter {
            class: Class::Finished,
            statuses: statuses(&["dead"]),
            worker: Some("w'; DROP TABLE x; --".into()),
            needle: Some("%'x%".into()),
            ..Default::default()
        };
        let mut values: Vec<Value> = vec![1i64.into()];
        let sql = f.filter_sql(&mut values);
        assert!(sql.contains("q.queue_status = ANY($2)"), "{sql}");
        assert!(sql.contains("q.worker_id = $3"), "{sql}");
        assert!(sql.contains("q.task_id ILIKE $4"), "{sql}");
        assert!(!sql.contains("DROP"), "{sql}");
        assert_eq!(values.len(), 4);
    }

    #[test]
    fn each_class_is_spelled_as_literals_and_only_finished_is_windowed() {
        let mut values: Vec<Value> = Vec::new();
        let live = TaskFilter::default().filter_sql(&mut values);
        assert!(
            live.contains("q.queue_status IN ('queued', 'claimed')"),
            "{live}"
        );
        assert!(!live.contains("interval"), "{live}");
        assert!(values.is_empty(), "no narrowing, nothing bound");

        let finished = TaskFilter {
            class: Class::Finished,
            since: Since::Hour,
            ..Default::default()
        }
        .filter_sql(&mut values);
        assert!(
            finished.contains("q.queue_status IN ('completed', 'cancelled', 'failed', 'dead')"),
            "{finished}"
        );
        assert!(
            finished.contains("q.updated_at >= now() - interval '1 hour'"),
            "{finished}"
        );
    }

    #[test]
    fn the_cursor_compares_the_class_sort_column_and_the_id() {
        let cursor = Cursor::parse(Some("2026-12-19T01:02:03Z"), Some("t")).unwrap();
        for (class, col) in [(Class::Live, "created_at"), (Class::Finished, "updated_at")] {
            let mut values: Vec<Value> = vec![1i64.into()];
            let sql = TaskFilter {
                class,
                cursor: cursor.clone(),
                ..Default::default()
            }
            .filter_sql(&mut values);
            assert!(
                sql.contains(&format!("(q.{col}, q.task_id) < ($2::timestamptz, $3)")),
                "{sql}"
            );
            assert_eq!(values.len(), 3);
        }
    }

    #[test]
    fn kind_unknown_matches_a_task_with_no_kind() {
        let mut values: Vec<Value> = Vec::new();
        let sql = TaskFilter {
            kind: Some("unknown".into()),
            ..Default::default()
        }
        .filter_sql(&mut values);
        assert!(sql.contains(&format!("{KIND_EXPR} IS NULL")), "{sql}");
        assert!(values.is_empty());

        let named = TaskFilter {
            kind: Some("compile".into()),
            ..Default::default()
        }
        .filter_sql(&mut values);
        assert!(named.contains(&format!("{KIND_EXPR} = $1")), "{named}");
    }

    #[test]
    fn the_search_reads_the_same_last_error_the_row_shows() {
        let mut values: Vec<Value> = Vec::new();
        let sql = TaskFilter {
            needle: Some("%x%".into()),
            ..Default::default()
        }
        .filter_sql(&mut values);
        assert!(
            sql.contains(&format!("{LAST_ERROR_EXPR} ILIKE $1")),
            "{sql}"
        );
    }
}
