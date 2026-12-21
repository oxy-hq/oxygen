//! The weekly report's reads: page views, error sessions and per-person views
//! over two weeks, and which apps were opened before.
//!
//! The report is about customers using their apps, so no read here counts a
//! platform service principal (the external monitor): its views, its errors and
//! its opens are left out, in both stores.

use std::collections::HashSet;

use chrono::{DateTime, Utc};
use oxy_shared::ducklake_sql::sql_str;
use sea_orm::{DatabaseBackend, DatabaseConnection, DbErr, FromQueryResult, Statement, Value};
use uuid::Uuid;

use super::principals::{not_service, service_user_ids, without_services};
use super::{PRODUCTION, Reads, Split, at, facts_without, or_fall_back, query, split};
use crate::usage_airhouse::{SinkError, TABLE, micros, ts_literal};

// ── The weekly report ───────────────────────────────────────────────────────

pub use oxy_custom_apps_contracts::usage_report::{
    ErrorRow, PersonRow, ReportApp, ReportUsage, ReportWindow, ViewRow,
};

/// `w` with each edge cut to the microsecond the stores keep.
fn micros_window(w: ReportWindow) -> ReportWindow {
    ReportWindow {
        previous_start: micros(w.previous_start),
        start: micros(w.start),
        end: micros(w.end),
    }
}

// The Postgres rows, decoded by sea-orm and handed back as the plain kernel rows.

#[derive(FromQueryResult)]
struct PgViewRow {
    app_id: Uuid,
    views: i64,
    people: i64,
    sessions: i64,
    prev_views: i64,
    prev_people: i64,
    prev_sessions: i64,
}

impl From<PgViewRow> for ViewRow {
    fn from(r: PgViewRow) -> Self {
        Self {
            app_id: r.app_id,
            views: r.views,
            people: r.people,
            sessions: r.sessions,
            prev_views: r.prev_views,
            prev_people: r.prev_people,
            prev_sessions: r.prev_sessions,
        }
    }
}

#[derive(FromQueryResult)]
struct PgErrorRow {
    app_id: Uuid,
    errored: i64,
    prev_errored: i64,
}

impl From<PgErrorRow> for ErrorRow {
    fn from(r: PgErrorRow) -> Self {
        Self {
            app_id: r.app_id,
            errored: r.errored,
            prev_errored: r.prev_errored,
        }
    }
}

#[derive(FromQueryResult)]
struct PgPersonRow {
    app_id: Uuid,
    user_id: Uuid,
    views: i64,
    prev_views: i64,
}

impl From<PgPersonRow> for PersonRow {
    fn from(r: PgPersonRow) -> Self {
        Self {
            app_id: r.app_id,
            user_id: r.user_id,
            views: r.views,
            prev_views: r.prev_views,
        }
    }
}

/// The report's page views, error sessions and per-person views for `apps` over
/// `window`. Each app is answered by its workspace's store; an Airhouse that
/// cannot answer hands its apps to Postgres.
pub async fn report_usage(
    reads: Reads<'_>,
    apps: &[ReportApp],
    window: ReportWindow,
) -> Result<ReportUsage, DbErr> {
    let db = reads.db;
    let window = micros_window(window);
    let Split {
        airhouse,
        mut postgres,
    } = split(db, apps).await?;
    let services = &service_user_ids(db).await?;
    let mut out = ReportUsage::default();
    let answers = futures::future::join_all(airhouse.iter().map(|(workspace_id, app_ids)| async {
        (
            *workspace_id,
            airhouse_report(reads, *workspace_id, app_ids, window, services).await,
        )
    }))
    .await;
    for (workspace_id, result) in answers {
        match or_fall_back(workspace_id, "the usage report", result) {
            Some(found) => {
                out.views.extend(found.views);
                out.errors.extend(found.errors);
                out.people.extend(found.people);
            }
            None => postgres.extend(airhouse[&workspace_id].iter().copied()),
        }
    }
    if !postgres.is_empty() {
        let found = postgres_report(db, postgres, window).await?;
        out.views.extend(found.views);
        out.errors.extend(found.errors);
        out.people.extend(found.people);
    }
    Ok(out)
}

/// Which of `candidates` had a production page view before `before`. Used for
/// an app that first appears this week: was it ever opened earlier?
pub async fn apps_seen_before(
    reads: Reads<'_>,
    candidates: &[ReportApp],
    before: DateTime<Utc>,
) -> Result<HashSet<Uuid>, DbErr> {
    let db = reads.db;
    let before = micros(before);
    let Split {
        airhouse,
        mut postgres,
    } = split(db, candidates).await?;
    let services = &service_user_ids(db).await?;
    let mut seen = HashSet::new();
    let answers = futures::future::join_all(airhouse.iter().map(|(workspace_id, app_ids)| async {
        (
            *workspace_id,
            airhouse_seen_before(reads, *workspace_id, app_ids, before, services).await,
        )
    }))
    .await;
    for (workspace_id, result) in answers {
        match or_fall_back(workspace_id, "which apps were opened before", result) {
            Some(found) => seen.extend(found),
            None => postgres.extend(airhouse[&workspace_id].iter().copied()),
        }
    }
    if !postgres.is_empty() {
        #[derive(FromQueryResult)]
        struct Row {
            app_id: Uuid,
        }
        let found = Row::find_by_statement(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            SEEN_BEFORE_SQL,
            [postgres.into(), at(before).into()],
        ))
        .all(db)
        .await?;
        seen.extend(found.into_iter().map(|r| r.app_id));
    }
    Ok(seen)
}

// $1 the apps, $2 the instant.
const SEEN_BEFORE_SQL: &str = concat!(
    "SELECT t.app_id FROM unnest($1::uuid[]) AS t(app_id) \
     WHERE EXISTS (SELECT 1 FROM custom_app_view_event v \
                   WHERE v.app_id = t.app_id AND v.environment = 'production' \
                     AND v.viewed_at < $2 AND ",
    not_service!("v.user_id"),
    ")"
);

async fn airhouse_seen_before(
    reads: Reads<'_>,
    workspace_id: Uuid,
    apps: &[Uuid],
    before: DateTime<Utc>,
    services: &[Uuid],
) -> Result<Vec<Uuid>, SinkError> {
    // Existence needs no per-id dedupe: a duplicate row is still a row.
    let list = apps
        .iter()
        .map(|a| sql_str(&a.to_string()))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "SELECT DISTINCT app_id FROM {TABLE} \
         WHERE kind = 'view' AND environment = '{PRODUCTION}' AND app_id IN ({list}) \
           AND occurred_at < {before}{people}",
        before = ts_literal(before),
        people = without_services(services),
    );
    let rows = query(reads, workspace_id, &sql).await?;
    rows.iter().map(|row| row.uuid("app_id")).collect()
}

async fn airhouse_report(
    reads: Reads<'_>,
    workspace_id: Uuid,
    apps: &[Uuid],
    w: ReportWindow,
    services: &[Uuid],
) -> Result<ReportUsage, SinkError> {
    let start = ts_literal(w.start);
    let facts = facts_without(apps, Some(w.previous_start), Some(w.end), services);
    Ok(ReportUsage {
        views: airhouse_views(reads, workspace_id, &facts, &start).await?,
        errors: airhouse_errors(reads, workspace_id, &facts, &start).await?,
        people: airhouse_people(reads, workspace_id, &facts, &start).await?,
    })
}

async fn airhouse_views(
    reads: Reads<'_>,
    workspace_id: Uuid,
    facts: &str,
    start: &str,
) -> Result<Vec<ViewRow>, SinkError> {
    let sql = format!(
        "WITH u AS ({facts}) SELECT app_id, \
           count(*) FILTER (WHERE occurred_at >= {start})::BIGINT AS views, \
           count(DISTINCT user_id) FILTER (WHERE occurred_at >= {start})::BIGINT AS people, \
           count(DISTINCT session_id) FILTER (WHERE occurred_at >= {start})::BIGINT AS sessions, \
           count(*) FILTER (WHERE occurred_at < {start})::BIGINT AS prev_views, \
           count(DISTINCT user_id) FILTER (WHERE occurred_at < {start})::BIGINT AS prev_people, \
           count(DISTINCT session_id) FILTER (WHERE occurred_at < {start})::BIGINT \
             AS prev_sessions \
         FROM u WHERE kind = 'view' GROUP BY app_id"
    );
    query(reads, workspace_id, &sql)
        .await?
        .iter()
        .map(|r| {
            Ok(ViewRow {
                app_id: r.uuid("app_id")?,
                views: r.int("views")?,
                people: r.int("people")?,
                sessions: r.int("sessions")?,
                prev_views: r.int("prev_views")?,
                prev_people: r.int("prev_people")?,
                prev_sessions: r.int("prev_sessions")?,
            })
        })
        .collect()
}

async fn airhouse_errors(
    reads: Reads<'_>,
    workspace_id: Uuid,
    facts: &str,
    start: &str,
) -> Result<Vec<ErrorRow>, SinkError> {
    let sql = format!(
        "WITH u AS ({facts}) SELECT app_id, \
           count(DISTINCT session_id) FILTER (WHERE occurred_at >= {start})::BIGINT AS errored, \
           count(DISTINCT session_id) FILTER (WHERE occurred_at < {start})::BIGINT \
             AS prev_errored \
         FROM u WHERE kind = 'event' AND event_name = 'oxy-error' GROUP BY app_id"
    );
    query(reads, workspace_id, &sql)
        .await?
        .iter()
        .map(|r| {
            Ok(ErrorRow {
                app_id: r.uuid("app_id")?,
                errored: r.int("errored")?,
                prev_errored: r.int("prev_errored")?,
            })
        })
        .collect()
}

async fn airhouse_people(
    reads: Reads<'_>,
    workspace_id: Uuid,
    facts: &str,
    start: &str,
) -> Result<Vec<PersonRow>, SinkError> {
    let sql = format!(
        "WITH u AS ({facts}) SELECT app_id, user_id, \
           count(*) FILTER (WHERE occurred_at >= {start})::BIGINT AS views, \
           count(*) FILTER (WHERE occurred_at < {start})::BIGINT AS prev_views \
         FROM u WHERE kind = 'view' GROUP BY app_id, user_id"
    );
    query(reads, workspace_id, &sql)
        .await?
        .iter()
        .map(|r| {
            Ok(PersonRow {
                app_id: r.uuid("app_id")?,
                user_id: r.uuid("user_id")?,
                views: r.int("views")?,
                prev_views: r.int("prev_views")?,
            })
        })
        .collect()
}

// $1 start of the week before, $2 start of the week, $3 its end, $4 the apps.
const VIEWS_SQL: &str = concat!(
    "SELECT app_id, \
       COUNT(*) FILTER (WHERE viewed_at >= $2)::bigint AS views, \
       COUNT(DISTINCT user_id) FILTER (WHERE viewed_at >= $2)::bigint AS people, \
       COUNT(DISTINCT session_id) FILTER (WHERE viewed_at >= $2)::bigint AS sessions, \
       COUNT(*) FILTER (WHERE viewed_at < $2)::bigint AS prev_views, \
       COUNT(DISTINCT user_id) FILTER (WHERE viewed_at < $2)::bigint AS prev_people, \
       COUNT(DISTINCT session_id) FILTER (WHERE viewed_at < $2)::bigint AS prev_sessions \
     FROM custom_app_view_event \
     WHERE app_id = ANY($4) AND environment = 'production' \
       AND viewed_at >= $1 AND viewed_at < $3 AND ",
    not_service!("user_id"),
    " GROUP BY app_id"
);

const PEOPLE_SQL: &str = concat!(
    "SELECT app_id, user_id, \
       COUNT(*) FILTER (WHERE viewed_at >= $2)::bigint AS views, \
       COUNT(*) FILTER (WHERE viewed_at < $2)::bigint AS prev_views \
     FROM custom_app_view_event \
     WHERE app_id = ANY($4) AND environment = 'production' \
       AND viewed_at >= $1 AND viewed_at < $3 AND ",
    not_service!("user_id"),
    " GROUP BY app_id, user_id"
);

const ERRORS_SQL: &str = concat!(
    "SELECT app_id, \
       COUNT(DISTINCT session_id) FILTER (WHERE occurred_at >= $2)::bigint AS errored, \
       COUNT(DISTINCT session_id) FILTER (WHERE occurred_at < $2)::bigint AS prev_errored \
     FROM custom_app_event \
     WHERE app_id = ANY($4) AND environment = 'production' AND event_name = 'oxy-error' \
       AND occurred_at >= $1 AND occurred_at < $3 AND ",
    not_service!("user_id"),
    " GROUP BY app_id"
);

async fn postgres_report(
    db: &DatabaseConnection,
    apps: Vec<Uuid>,
    w: ReportWindow,
) -> Result<ReportUsage, DbErr> {
    let window = || -> Vec<Value> {
        vec![
            at(w.previous_start).into(),
            at(w.start).into(),
            at(w.end).into(),
            apps.clone().into(),
        ]
    };
    async fn rows<R: FromQueryResult + Into<T>, T>(
        db: &DatabaseConnection,
        sql: &str,
        values: Vec<Value>,
    ) -> Result<Vec<T>, DbErr> {
        let rows = R::find_by_statement(Statement::from_sql_and_values(
            db.get_database_backend(),
            sql,
            values,
        ))
        .all(db)
        .await?;
        Ok(rows.into_iter().map(Into::into).collect())
    }
    Ok(ReportUsage {
        views: rows::<PgViewRow, _>(db, VIEWS_SQL, window()).await?,
        errors: rows::<PgErrorRow, _>(db, ERRORS_SQL, window()).await?,
        people: rows::<PgPersonRow, _>(db, PEOPLE_SQL, window()).await?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn a_window_edge_is_cut_to_microseconds() {
        let edge = Utc.timestamp_opt(1_790_000_000, 999_999_999).unwrap();
        let w = micros_window(ReportWindow {
            previous_start: edge,
            start: edge,
            end: edge,
        });
        assert_eq!(w.start.timestamp_subsec_nanos(), 999_999_000);
    }
}
