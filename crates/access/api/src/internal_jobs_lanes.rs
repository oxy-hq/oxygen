//! `/admin/internal-jobs/lanes` — how full each queue lane is, and the caps on it.
//!
//! A lane is a named group of run kinds (`agentic_core::lane`). An operator may cap
//! how many runs of a lane are in flight across the fleet, and how many of those one
//! workspace may hold (`oxy_airconductor::crud::lanes`). The list shows every lane of
//! the process's map, so a lane nobody has touched still reads as zeros and no limit.
//!
//! A limit holds back every tenant's work at once, so the write refuses a bounded
//! grant exactly as the pause routes do. The read follows the pause list.

use std::sync::Arc;

use agentic_core::lane::{LaneLimit, LaneMap};
use axum::extract::Path;
use axum::http::StatusCode;
use axum::response::Response;
use axum::{Extension, Json};
use chrono::{DateTime, Utc};
use oxy_airconductor::crud::lanes::{
    LaneLimitRow, LaneStat, lane_stats, list_lane_limits, set_lane_limit,
};
use sea_orm::DatabaseConnection;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::internal_jobs_audit::QUEUE_LANE_LIMIT_SET;
use super::internal_jobs_reach::deny_out_of_scope_fleet;
use oxy_access::staff::admin_scope::AdminScope;
use oxy_surface_core::admin_db::{connect, db_err, error_body};
use oxy_surface_core::audit::{AuditEntry, RequestActor, record_best_effort};

const MIN_REASON: usize = 3;
const MAX_REASON: usize = 500;
const MAX_IN_FLIGHT_CEILING: i64 = 100_000;

/// One lane: what it holds, how full it is, and the limit on it.
#[derive(Debug, Serialize, PartialEq)]
pub struct LaneDto {
    pub lane: String,
    /// The run kinds placed in the lane. Empty for `default`, which holds every kind
    /// not listed elsewhere.
    pub kinds: Vec<String>,
    pub in_flight: u32,
    pub waiting: u32,
    pub oldest_wait_secs: u64,
    pub max_in_flight: Option<i32>,
    pub max_in_flight_per_workspace: Option<i32>,
    /// `""` when the lane has no limit row.
    pub reason: String,
    pub updated_by: Option<String>,
    pub updated_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Serialize)]
pub struct LanesResponse {
    pub lanes: Vec<LaneDto>,
}

/// The lanes of `map`, in name order, each joined with its stats and its limit row.
fn build_lanes(map: &LaneMap, stats: &[LaneStat], rows: &[LaneLimitRow]) -> Vec<LaneDto> {
    map.lanes()
        .into_iter()
        .map(|lane| {
            let stat = stats.iter().find(|s| s.lane == lane);
            let row = rows.iter().find(|r| r.lane == lane);
            LaneDto {
                lane: lane.to_string(),
                kinds: map.kinds_of(lane).into_iter().map(str::to_string).collect(),
                in_flight: stat.map_or(0, |s| s.in_flight),
                waiting: stat.map_or(0, |s| s.waiting),
                oldest_wait_secs: stat.map_or(0, |s| s.oldest_wait_secs),
                max_in_flight: row.and_then(|r| r.max_in_flight),
                max_in_flight_per_workspace: row.and_then(|r| r.max_in_flight_per_workspace),
                reason: row.map_or_else(String::new, |r| r.reason.clone()),
                updated_by: row.and_then(|r| r.updated_by.clone()),
                updated_at: row.map(|r| r.updated_at),
            }
        })
        .collect()
}

async fn fetch_lanes(db: &DatabaseConnection, map: &LaneMap) -> Result<Vec<LaneDto>, Response> {
    let stats = lane_stats(db, map).await.map_err(db_err)?;
    let rows = list_lane_limits(db).await.map_err(db_err)?;
    Ok(build_lanes(map, &stats, &rows))
}

// GET /lanes

/// Every lane, with its load and its limit.
pub async fn list_lanes(
    scope: AdminScope,
    Extension(map): Extension<Arc<LaneMap>>,
) -> Result<Json<LanesResponse>, Response> {
    deny_out_of_scope_fleet(&scope)?;
    let db = connect(&oxy_platform::ProcessPlatformDb).await?;
    let lanes = fetch_lanes(&db, &map).await?;
    Ok(Json(LanesResponse { lanes }))
}

// PUT /lanes/{lane}

#[derive(Debug, Deserialize)]
pub struct LaneLimitBody {
    pub max_in_flight: Option<i64>,
    pub max_in_flight_per_workspace: Option<i64>,
    pub reason: String,
}

/// A request that passed every check that needs no database.
#[derive(Debug, PartialEq)]
pub(super) struct ValidLimit {
    pub limit: LaneLimit,
    pub reason: String,
}

fn invalid(code: &'static str, message: String) -> Response {
    error_body(StatusCode::BAD_REQUEST, code, Some(message))
}

/// `value` as a count within `min..=MAX_IN_FLIGHT_CEILING`, or `None` for none.
fn bounded(value: Option<i64>, min: i64) -> Result<Option<u32>, ()> {
    match value {
        None => Ok(None),
        Some(n) if (min..=MAX_IN_FLIGHT_CEILING).contains(&n) => Ok(Some(n as u32)),
        Some(_) => Err(()),
    }
}

/// Every check that needs no database. `Err` is the code and message of the `400`.
pub(super) fn validate_limit(body: &LaneLimitBody) -> Result<ValidLimit, (&'static str, String)> {
    let max_in_flight = bounded(body.max_in_flight, 0).map_err(|()| {
        (
            "invalid_max_in_flight",
            format!("max_in_flight must be 0 to {MAX_IN_FLIGHT_CEILING}, or null for no limit"),
        )
    })?;
    let per_workspace = bounded(body.max_in_flight_per_workspace, 1).map_err(|()| {
        (
            "invalid_max_in_flight_per_workspace",
            format!(
                "max_in_flight_per_workspace must be 1 to {MAX_IN_FLIGHT_CEILING}, or null for no limit"
            ),
        )
    })?;
    let reason = body.reason.trim();
    let len = reason.chars().count();
    if !(MIN_REASON..=MAX_REASON).contains(&len) {
        return Err((
            "invalid_reason",
            format!("reason must be {MIN_REASON} to {MAX_REASON} characters"),
        ));
    }
    Ok(ValidLimit {
        limit: LaneLimit {
            max_in_flight,
            max_in_flight_per_workspace: per_workspace,
        },
        reason: reason.to_string(),
    })
}

fn limit_json(limit: &LaneLimit) -> serde_json::Value {
    json!({
        "max_in_flight": limit.max_in_flight,
        "max_in_flight_per_workspace": limit.max_in_flight_per_workspace,
    })
}

/// Set, change or lift the limit on one lane. Both numbers null lifts it.
pub async fn put_lane_limit(
    scope: AdminScope,
    actor: RequestActor,
    Extension(map): Extension<Arc<LaneMap>>,
    Path(lane): Path<String>,
    Json(body): Json<LaneLimitBody>,
) -> Result<Json<LaneDto>, Response> {
    deny_out_of_scope_fleet(&scope)?;
    if !map.has_lane(&lane) {
        return Err(invalid("unknown_lane", format!("'{lane}' is not a lane")));
    }
    let valid = validate_limit(&body).map_err(|(code, message)| invalid(code, message))?;
    let db = connect(&oxy_platform::ProcessPlatformDb).await?;
    let before = set_lane_limit(&db, &lane, valid.limit, &valid.reason, Some(actor.label()))
        .await
        .map_err(db_err)?;

    let entry = AuditEntry::for_request(&actor, QUEUE_LANE_LIMIT_SET)
        .target("queue_lane", lane.clone(), lane.clone())
        .reason(valid.reason.clone())
        .metadata(json!({
            "lane": lane,
            "before": limit_json(&before),
            "after": limit_json(&valid.limit),
            "reason": valid.reason,
        }));
    record_best_effort(&db, entry).await;

    let dto = fetch_lanes(&db, &map)
        .await?
        .into_iter()
        .find(|l| l.lane == lane);
    dto.map(Json).ok_or_else(|| {
        error_body(
            StatusCode::INTERNAL_SERVER_ERROR,
            "db_error",
            Some("the limit was written but the lane could not be read back".into()),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(max: Option<i64>, per_ws: Option<i64>, reason: &str) -> LaneLimitBody {
        LaneLimitBody {
            max_in_flight: max,
            max_in_flight_per_workspace: per_ws,
            reason: reason.into(),
        }
    }

    fn code(b: &LaneLimitBody) -> &'static str {
        validate_limit(b).unwrap_err().0
    }

    #[test]
    fn both_numbers_null_is_a_lift_and_still_needs_a_reason() {
        let ok = validate_limit(&body(None, None, "  lifted  ")).unwrap();
        assert_eq!(ok.limit, LaneLimit::default());
        assert_eq!(ok.reason, "lifted");
        assert_eq!(code(&body(None, None, "ab")), "invalid_reason");
    }

    #[test]
    fn the_bounds_are_the_tables_checks() {
        assert!(validate_limit(&body(Some(0), Some(1), "closed")).is_ok());
        assert!(validate_limit(&body(Some(100_000), Some(100_000), "wide")).is_ok());
        assert_eq!(
            code(&body(Some(-1), None, "reason")),
            "invalid_max_in_flight"
        );
        assert_eq!(
            code(&body(Some(100_001), None, "reason")),
            "invalid_max_in_flight"
        );
        assert_eq!(
            code(&body(None, Some(0), "reason")),
            "invalid_max_in_flight_per_workspace"
        );
        assert_eq!(
            code(&body(None, Some(100_001), "reason")),
            "invalid_max_in_flight_per_workspace"
        );
    }

    #[test]
    fn the_reason_is_trimmed_and_bounded() {
        assert!(validate_limit(&body(Some(1), None, &"x".repeat(500))).is_ok());
        assert_eq!(
            code(&body(Some(1), None, &"x".repeat(501))),
            "invalid_reason"
        );
    }

    #[test]
    fn every_lane_of_the_map_is_listed_with_its_stats_and_limit() {
        let map = LaneMap::new(&[("heavy", &["airway"]), ("sandbox", &["isolation_agent"])]);
        let stats = vec![LaneStat {
            lane: "sandbox".into(),
            in_flight: 3,
            waiting: 12,
            oldest_wait_secs: 84,
        }];
        let at = Utc::now();
        let rows = vec![LaneLimitRow {
            lane: "sandbox".into(),
            max_in_flight: Some(12),
            max_in_flight_per_workspace: None,
            reason: "pool holds 12".into(),
            updated_by: Some("someone@example.com".into()),
            updated_at: at,
        }];
        let lanes = build_lanes(&map, &stats, &rows);
        let names: Vec<_> = lanes.iter().map(|l| l.lane.as_str()).collect();
        assert_eq!(names, ["default", "heavy", "sandbox"]);
        assert!(lanes[0].kinds.is_empty());
        assert_eq!(lanes[1].kinds, ["airway"]);
        assert_eq!(lanes[1].max_in_flight, None);
        assert_eq!(lanes[1].updated_at, None);
        assert_eq!(lanes[1].reason, "");
        assert_eq!(lanes[2].in_flight, 3);
        assert_eq!(lanes[2].waiting, 12);
        assert_eq!(lanes[2].oldest_wait_secs, 84);
        assert_eq!(lanes[2].max_in_flight, Some(12));
        assert_eq!(lanes[2].updated_at, Some(at));
    }
}
