//! The weekly custom-app usage report's rows: the apps and the two weeks it
//! asks about, and what an app's usage store answers.
//!
//! The reads themselves (an app's workspace Airhouse, else Postgres) are the
//! custom-apps core's `usage_reads`; the report, its judgement and its delivery
//! are `oxy-usage-report` and `oxy-api-billing`'s. These are plain rows so
//! either side names them without the other's store.

use chrono::{DateTime, Utc};
use uuid::Uuid;

/// An app the report asks about, with the workspace whose store holds its usage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReportApp {
    pub app_id: Uuid,
    pub workspace_id: Uuid,
}

/// The two weeks the report compares: `[previous_start, start)` and
/// `[start, end)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReportWindow {
    pub previous_start: DateTime<Utc>,
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
}

/// One app's production page views, people and sessions in each of the two weeks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ViewRow {
    pub app_id: Uuid,
    pub views: i64,
    pub people: i64,
    pub sessions: i64,
    pub prev_views: i64,
    pub prev_people: i64,
    pub prev_sessions: i64,
}

/// One app's sessions that raised an `oxy-error` event, in each of the two weeks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ErrorRow {
    pub app_id: Uuid,
    pub errored: i64,
    pub prev_errored: i64,
}

/// One person's page views of one app in each of the two weeks. The report
/// counts people per org across apps, which no per-app row can: a person who
/// opened two apps is one person.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PersonRow {
    pub app_id: Uuid,
    pub user_id: Uuid,
    pub views: i64,
    pub prev_views: i64,
}

/// What the report reads from the usage tables for a set of apps.
#[derive(Debug, Default)]
pub struct ReportUsage {
    pub views: Vec<ViewRow>,
    pub errors: Vec<ErrorRow>,
    pub people: Vec<PersonRow>,
}
