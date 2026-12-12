//! The AppDetail "Activity" tab's reads: the headline card, the visitors
//! table and the events table, under the console's guard stack (`routes`'
//! `activity_routes`), and the list's "last active" column. All gated by
//! app-admin, like the rest of the console.
//!
//! Split from `custom_apps_activity` (the bundle SDK's event ingest) in
//! custom-apps split C11 prep: the ingest leaves with the launcher, and these
//! stay with the console. Both read usage through
//! [`oxy_custom_apps::usage_reads`], which picks the store (PostgreSQL, or the
//! workspace's own Airhouse once its usage backfill has finished).

use std::collections::HashMap;
use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use chrono::{DateTime, FixedOffset, Utc};
use oxy_custom_apps::usage_airhouse::UsageSink;
use oxy_custom_apps::usage_reads::{self, Reads};
use oxy_platform::db::establish_connection;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

// ── Admin endpoints: activity queries ───────────────────────────────────
//
// Every read below counts **production only** (design §3.4). A staff member
// opening an app's staging host is not an app user, and a staging page's
// events are not the app's: counting them would put release testing in the
// numbers a customer is shown.

#[derive(Debug, Serialize)]
pub struct ActivitySummary {
    pub total_views_7d: i64,
    pub unique_users_7d: i64,
    pub total_events_7d: i64,
    pub last_viewed_at: Option<DateTime<FixedOffset>>,
}

/// `GET /api/admin/apps/<app_id>/activity/summary`
pub async fn get_summary(
    State(sink): State<Arc<dyn UsageSink>>,
    Path(app_id): Path<Uuid>,
) -> Result<Json<ActivitySummary>, (StatusCode, String)> {
    let db = establish_connection()
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let cutoff = Utc::now() - chrono::Duration::days(7);
    let found = usage_reads::summary(
        Reads {
            db: &db,
            sink: sink.as_ref(),
        },
        app_id,
        cutoff,
    )
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(ActivitySummary {
        total_views_7d: found.views,
        unique_users_7d: found.unique_users,
        total_events_7d: found.events,
        last_viewed_at: found.last_viewed_at,
    }))
}

#[derive(Debug, Deserialize)]
pub struct VisitorsQuery {
    #[serde(default = "default_days")]
    pub days: i64,
    #[serde(default = "default_limit")]
    pub limit: i64,
}

fn default_days() -> i64 {
    7
}

fn default_limit() -> i64 {
    50
}

#[derive(Debug, Serialize)]
pub struct VisitorRow {
    pub user_id: Uuid,
    pub user_email: String,
    pub sessions: i64,
    pub views: i64,
    pub first_seen_at: DateTime<FixedOffset>,
    pub last_seen_at: DateTime<FixedOffset>,
    /// The visitor's app role on their **most recent view that recorded one**,
    /// not their role today — see the query below for why the two differ.
    pub app_role: Option<String>,
    /// Their org role, same basis.
    pub org_role: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct VisitorsResponse {
    pub rows: Vec<VisitorRow>,
}

/// `GET /api/admin/apps/<app_id>/activity/visitors`
pub async fn get_visitors(
    State(sink): State<Arc<dyn UsageSink>>,
    Path(app_id): Path<Uuid>,
    Query(q): Query<VisitorsQuery>,
) -> Result<Json<VisitorsResponse>, (StatusCode, String)> {
    let db = establish_connection()
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let cutoff = Utc::now() - chrono::Duration::days(q.days);
    let rows = usage_reads::visitors(
        Reads {
            db: &db,
            sink: sink.as_ref(),
        },
        app_id,
        cutoff,
        q.limit,
    )
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(VisitorsResponse {
        rows: rows
            .into_iter()
            .map(|r| VisitorRow {
                user_id: r.user_id,
                user_email: r.user_email,
                sessions: r.sessions,
                views: r.views,
                first_seen_at: r.first_seen_at,
                last_seen_at: r.last_seen_at,
                app_role: r.app_role,
                org_role: r.org_role,
            })
            .collect(),
    }))
}

#[derive(Debug, Deserialize)]
pub struct EventsQuery {
    #[serde(default = "default_days")]
    pub days: i64,
    #[serde(default)]
    pub event_name: Option<String>,
    #[serde(default = "default_limit")]
    pub limit: i64,
}

#[derive(Debug, Serialize)]
pub struct EventGroupRow {
    pub event_name: String,
    pub count: i64,
    pub last_fired_at: DateTime<FixedOffset>,
}

#[derive(Debug, Serialize)]
pub struct EventOccurrenceRow {
    pub id: Uuid,
    pub event_name: String,
    pub user_email: String,
    pub payload: serde_json::Value,
    pub occurred_at: DateTime<FixedOffset>,
}

#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum EventsResponse {
    Grouped { groups: Vec<EventGroupRow> },
    Occurrences { rows: Vec<EventOccurrenceRow> },
}

/// `GET /api/admin/apps/<app_id>/activity/events`
///
/// Without `event_name`: returns per-event-name counts + last-fired
/// timestamps (the rolled-up Events table). With `event_name`:
/// returns the recent occurrences for that one name (the drill-down).
pub async fn get_events(
    State(sink): State<Arc<dyn UsageSink>>,
    Path(app_id): Path<Uuid>,
    Query(q): Query<EventsQuery>,
) -> Result<Json<EventsResponse>, (StatusCode, String)> {
    let db = establish_connection()
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let cutoff = Utc::now() - chrono::Duration::days(q.days);

    if let Some(name) = q.event_name {
        let rows = usage_reads::event_occurrences(
            Reads {
                db: &db,
                sink: sink.as_ref(),
            },
            app_id,
            &name,
            cutoff,
            q.limit,
        )
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        Ok(Json(EventsResponse::Occurrences {
            rows: rows
                .into_iter()
                .map(|r| EventOccurrenceRow {
                    id: r.id,
                    event_name: r.event_name,
                    user_email: r.user_email,
                    payload: r.payload,
                    occurred_at: r.occurred_at,
                })
                .collect(),
        }))
    } else {
        let groups = usage_reads::event_groups(
            Reads {
                db: &db,
                sink: sink.as_ref(),
            },
            app_id,
            cutoff,
            q.limit,
        )
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        Ok(Json(EventsResponse::Grouped {
            groups: groups
                .into_iter()
                .map(|r| EventGroupRow {
                    event_name: r.event_name,
                    count: r.count,
                    last_fired_at: r.last_fired_at,
                })
                .collect(),
        }))
    }
}

// ── List-level: last_active_at per app ──────────────────────────────────

/// Each app's newest production view, for the list-level "last active"
/// column on the Custom apps admin page. No entry for an app with no views.
/// One read per usage store for the whole page: N+1 would kill the list page
/// for an org with 100+ apps.
pub async fn last_active_at_by_app(
    reads: Reads<'_>,
    apps: &[usage_reads::ReportApp],
) -> Result<HashMap<Uuid, DateTime<FixedOffset>>, sea_orm::DbErr> {
    Ok(usage_reads::last_views(reads, apps, None)
        .await?
        .into_iter()
        .map(|(app_id, last)| (app_id, last.anyone.fixed_offset()))
        .collect())
}
