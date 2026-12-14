//! The admin side of session replay: list recordings, play one, delete one
//! viewer's.
//!
//! - `GET    /customer-apps/{org}/{app}/replays`
//! - `GET    /customer-apps/{org}/{app}/replays/{recording_id}`
//! - `DELETE /customer-apps/{org}/{app}/replays?user_id=…`
//!
//! Behind the same gate as client errors (`logs::get_errors`): signed in, able
//! to open the app, and **an admin of it** (`Ring::AppAdmin`). A member who can
//! open the app cannot watch anyone, themselves included. Sandbox agent tokens
//! are refused, as on every observability read.

use axum::Json;
use axum::extract::{Path, Query};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::environment::admitted_environment;
use crate::custom_apps_gate_auth::authenticate_and_authorize;
use crate::insights_http::{error_response, store_or_501};
use oxy_custom_apps::authenticate::{AuthOutcome, require_app_admin};
use oxy_custom_apps::storage::replays;
use oxy_observability::{AppKey, SessionInsightsStore};
use oxy_observability::{ReplayQuery, ReplaySummary};

/// Retention is 30 days, so nothing older exists to list.
pub(super) const MAX_HOURS: u32 = 24 * 30;
pub(super) const DEFAULT_HOURS: u32 = 24 * 7;
const MAX_LIMIT: u32 = 200;
const DEFAULT_LIMIT: u32 = 50;
/// A live recording began within its two-hour cap: how far back a live read
/// looks for it, and for its chunks.
const LIVE_HOURS: u32 = 3;

#[derive(Deserialize)]
pub struct ListQuery {
    hours: Option<u32>,
    limit: Option<u32>,
    /// `production` (the default), `staging` or `dev-<handle>`.
    environment: Option<String>,
    /// One viewer's recordings only.
    user_id: Option<String>,
    /// Only recordings that reached this screen.
    path: Option<String>,
    /// `phone`, `tablet` or `desk`: the band the recording's viewport was in.
    device: Option<String>,
    /// One build's recordings (its row id).
    build_id: Option<String>,
    /// Only recordings the app tagged `key=value`.
    tag: Option<String>,
}

#[derive(Deserialize)]
pub struct PlayQuery {
    environment: Option<String>,
    /// Only chunks after this one: how a live view takes what arrived since
    /// its last read.
    since_seq: Option<u32>,
    /// A live view's read: an unbroken run, stopping at a chunk not there yet
    /// (`replay::playback`). Implied by `since_seq`.
    live: Option<bool>,
}

#[derive(Deserialize)]
pub struct DeleteQuery {
    user_id: String,
}

/// One recording in a list.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplaySummaryResponse {
    recording_id: String,
    session_id: String,
    user_id: String,
    user_email: String,
    environment: String,
    build_id: String,
    started_at: String,
    ended_at: String,
    duration_ms: u64,
    chunks: u64,
    bytes: u64,
    events: u64,
    clicks: u64,
    rage_clicks: u64,
    errors: u64,
    network_errors: u64,
    navigations: u64,
    dead_clicks: u64,
    /// 0–100: how much this session is worth watching (`score`).
    score: u32,
    /// What the score is for, in a few words. Empty for a smooth session.
    reason: String,
    paths: Vec<String>,
    user_agent: String,
    viewport_width: u32,
    /// The address the page connected from; empty when none was recorded.
    ip: String,
    /// What the app tagged the session with, each `key=value`.
    tags: Vec<String>,
}

impl From<ReplaySummary> for ReplaySummaryResponse {
    fn from(s: ReplaySummary) -> Self {
        let (score, reason) = score_of(&s);
        Self {
            recording_id: s.recording_id,
            session_id: s.session_id,
            user_id: s.user_id,
            user_email: s.user_email,
            environment: s.environment,
            build_id: s.build_id,
            started_at: s.started_at,
            ended_at: s.ended_at,
            duration_ms: s.duration_ms,
            chunks: s.chunks,
            bytes: s.bytes,
            events: s.events,
            clicks: s.clicks,
            rage_clicks: s.rage_clicks,
            errors: s.errors,
            network_errors: s.network_errors,
            navigations: s.navigations,
            dead_clicks: s.dead_clicks,
            score,
            reason,
            paths: s.paths,
            user_agent: s.user_agent,
            viewport_width: s.viewport_width,
            ip: s.ip,
            tags: s.tags,
        }
    }
}

/// The session-insights store, or the 501 that says this deployment keeps no
/// recordings (no observability store).
pub(crate) fn insights_or_501() -> Result<&'static dyn SessionInsightsStore, Response> {
    store_or_501()?.session_insights().ok_or_else(|| {
        error_response(
            StatusCode::NOT_IMPLEMENTED,
            "session capture needs the observability store (OXY_OBSERVABILITY_BACKEND)",
        )
    })
}

/// How much a session is worth watching, 0–100, and why: rage clicks weigh
/// most (someone fighting the app), then errors, failed requests and dead
/// clicks. The weights are a ranking, not a measurement; the list sorts by
/// them and the console says what each number is for.
pub fn score_of(s: &ReplaySummary) -> (u32, String) {
    let parts = [
        (s.rage_clicks, 25, "rage click", "rage clicks"),
        (s.errors, 15, "error", "errors"),
        (s.network_errors, 10, "failed request", "failed requests"),
        (s.dead_clicks, 8, "dead click", "dead clicks"),
    ];
    let score = parts
        .iter()
        .map(|(n, w, _, _)| n.saturating_mul(*w))
        .sum::<u64>()
        .min(100) as u32;
    let reason = parts
        .iter()
        .filter(|(n, ..)| *n > 0)
        .max_by_key(|(n, w, ..)| n.saturating_mul(*w))
        .map(|(n, _, one, many)| format!("{n} {}", if *n == 1 { one } else { many }))
        .unwrap_or_default();
    (score, reason)
}

/// The gate every route here passes. Syntax checks on the caller's values come
/// after it, so a malformed id says nothing to someone the gate turns away.
pub(crate) async fn admin_gate(
    headers: &HeaderMap,
    org_slug: &str,
    app_slug: &str,
) -> Result<AuthOutcome, Response> {
    let outcome = authenticate_and_authorize(
        headers,
        org_slug,
        app_slug,
        oxy_authn::token::SandboxAgent::Refuse,
    )
    .await
    .map_err(|status| error_response(status, "not permitted"))?;
    require_app_admin(&outcome, &crate::custom_apps_gate_auth::platform_database())
        .await
        .map_err(|status| error_response(status, "app-admin required"))?;
    Ok(outcome)
}

/// An environment name as the serve path spells one, or a 400.
pub(crate) fn environment_of(raw: Option<String>) -> Result<String, Response> {
    let env = raw.unwrap_or_default();
    let valid = env.len() <= 64
        && env
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if valid {
        Ok(env)
    } else {
        Err(error_response(
            StatusCode::BAD_REQUEST,
            "invalid environment",
        ))
    }
}

fn uuid_of(raw: &str, what: &str) -> Result<String, Response> {
    Uuid::parse_str(raw)
        .map(|u| u.to_string())
        .map_err(|_| error_response(StatusCode::BAD_REQUEST, &format!("invalid {what}")))
}

/// A build id as the recorder sends one (`__OXY_APP__.buildId`), or a 400.
fn build_of(raw: &str) -> Result<String, Response> {
    let ok = raw.len() <= 64 && raw.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    ok.then(|| raw.to_string())
        .ok_or_else(|| error_response(StatusCode::BAD_REQUEST, "invalid build_id"))
}

/// A tag as `marks` stores one (`key=value`), or a 400.
fn tag_of(raw: &str) -> Result<String, Response> {
    let ok = raw.split_once('=').is_some_and(|(key, value)| {
        super::marks::is_tag_key(key) && value.chars().count() <= super::marks::MAX_TAG_VALUE
    });
    ok.then(|| raw.to_string())
        .ok_or_else(|| error_response(StatusCode::BAD_REQUEST, "tag must be key=value"))
}

/// The list read `q` asks for, each filter checked; an absent one is no filter.
fn list_query(
    outcome: &AuthOutcome,
    environment: String,
    q: ListQuery,
) -> Result<ReplayQuery, Response> {
    let user_id = q
        .user_id
        .as_deref()
        .map_or(Ok(String::new()), |u| uuid_of(u, "user_id"))?;
    let path = match q.path.as_deref() {
        Some(p) => super::heatmap::screen_of(Some(p))?,
        None => String::new(),
    };
    Ok(ReplayQuery {
        org_id: outcome.app.org_id.to_string(),
        app_id: outcome.app.id.to_string(),
        environment,
        hours: q.hours.unwrap_or(DEFAULT_HOURS).clamp(1, MAX_HOURS),
        limit: q.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT),
        user_id,
        recording_id: String::new(),
        path,
        band: super::heatmap::band_of(q.device.as_deref())?,
        build_id: q.build_id.as_deref().map_or(Ok(String::new()), build_of)?,
        tag: q.tag.as_deref().map_or(Ok(String::new()), tag_of)?,
    })
}

pub async fn list_replays(
    Path((org_slug, app_slug)): Path<(String, String)>,
    Query(q): Query<ListQuery>,
    headers: HeaderMap,
) -> Response {
    let outcome = match admin_gate(&headers, &org_slug, &app_slug).await {
        Ok(o) => o,
        Err(r) => return r,
    };
    let environment = match admitted_environment(&outcome, q.environment.clone()).await {
        Ok(e) => e,
        Err(r) => return r,
    };
    let store = match insights_or_501() {
        Ok(s) => s,
        Err(r) => return r,
    };
    let query = match list_query(&outcome, environment, q) {
        Ok(query) => query,
        Err(r) => return r,
    };
    match store.list_replays(&query).await {
        Ok(rows) => {
            let replays: Vec<ReplaySummaryResponse> = rows.into_iter().map(Into::into).collect();
            (
                StatusCode::OK,
                Json(serde_json::json!({ "replays": replays })),
            )
                .into_response()
        }
        Err(e) => {
            tracing::warn!("replay list failed for app {}: {e}", outcome.app.id);
            error_response(StatusCode::BAD_GATEWAY, "replay query failed")
        }
    }
}

pub async fn get_replay(
    Path((org_slug, app_slug, recording_id)): Path<(String, String, String)>,
    Query(q): Query<PlayQuery>,
    headers: HeaderMap,
) -> Response {
    let outcome = match admin_gate(&headers, &org_slug, &app_slug).await {
        Ok(o) => o,
        Err(r) => return r,
    };
    let environment = match admitted_environment(&outcome, q.environment).await {
        Ok(e) => e,
        Err(r) => return r,
    };
    let recording_id = match uuid_of(&recording_id, "recording id") {
        Ok(r) => r,
        Err(r) => return r,
    };
    let live = q.live.unwrap_or(false) || q.since_seq.is_some();
    let now_ms = chrono::Utc::now().timestamp_millis();
    let (summary, chunks) =
        match recording_of(&outcome, environment, &recording_id, live, now_ms).await {
            Ok(found) => found,
            Err(r) => return r,
        };
    let playback = super::playback::read(&chunks, q.since_seq, live, now_ms).await;
    let summary: ReplaySummaryResponse = summary.into();
    Json(serde_json::json!({
        "replay": summary,
        "events": playback.events,
        "missingChunks": playback.missing,
        "truncated": playback.truncated,
        "lastSeq": playback.last_seq,
    }))
    .into_response()
}

/// One recording's summary and chunk list. A live read looks back
/// [`LIVE_HOURS`] for both; any other, the whole retention.
async fn recording_of(
    outcome: &AuthOutcome,
    environment: String,
    recording_id: &str,
    live: bool,
    now_ms: i64,
) -> Result<(ReplaySummary, Vec<oxy_observability::ReplayChunkRef>), Response> {
    let store = insights_or_501()?;
    let (org_id, app_id) = (outcome.app.org_id.to_string(), outcome.app.id.to_string());
    let failed = |what: &str, e: oxy_shared::errors::OxyError| {
        tracing::warn!("replay {what} failed for app {}: {e}", outcome.app.id);
        error_response(StatusCode::BAD_GATEWAY, "replay query failed")
    };
    let query = ReplayQuery {
        org_id: org_id.clone(),
        app_id: app_id.clone(),
        environment,
        hours: if live { LIVE_HOURS } else { MAX_HOURS },
        limit: 1,
        user_id: String::new(),
        recording_id: recording_id.to_string(),
        ..Default::default()
    };
    let mut rows = store
        .list_replays(&query)
        .await
        .map_err(|e| failed("summary", e))?;
    if rows.is_empty() {
        return Err(error_response(StatusCode::NOT_FOUND, "recording not found"));
    }
    let app = AppKey {
        org_id: &org_id,
        app_id: &app_id,
    };
    let landed_after = live.then(|| now_ms - i64::from(LIVE_HOURS) * 3_600_000);
    let chunks = store
        .get_replay_chunks(app, recording_id, landed_after)
        .await
        .map_err(|e| failed("chunks", e))?;
    Ok((rows.remove(0), chunks))
}

/// Delete every recording one viewer produced in this app, in every environment:
/// the model's notes about them first, then their bytes, then the index rows that
/// named them, then any chunk that landed meanwhile (`super::forget` holds why),
/// and queues the pass for rows still on their way (`super::forget_task`).
/// A privacy request, so it is the app's admins' to make, like every other read here.
pub async fn delete_user_replays(
    Path((org_slug, app_slug)): Path<(String, String)>,
    Query(q): Query<DeleteQuery>,
    headers: HeaderMap,
) -> Response {
    let outcome = match admin_gate(&headers, &org_slug, &app_slug).await {
        Ok(o) => o,
        Err(r) => return r,
    };
    let user_id = match uuid_of(&q.user_id, "user_id") {
        Ok(u) => u,
        Err(r) => return r,
    };
    let store = match insights_or_501() {
        Ok(s) => s,
        Err(r) => return r,
    };
    let (org_id, app_id) = (outcome.app.org_id.to_string(), outcome.app.id.to_string());
    let keys = match store
        .replay_keys_for_user(
            AppKey {
                org_id: &org_id,
                app_id: &app_id,
            },
            &user_id,
            None,
        )
        .await
    {
        Ok(k) => k,
        Err(e) => {
            tracing::warn!("replay keys failed for app {}: {e}", outcome.app.id);
            return error_response(StatusCode::BAD_GATEWAY, "replay query failed");
        }
    };
    let app = AppKey {
        org_id: &org_id,
        app_id: &app_id,
    };
    if let Err(r) = super::forget::forget_notes(store, app, &keys).await {
        return r;
    }
    if let Err(e) = replays::delete_chunks(&keys).await {
        tracing::warn!("replay delete failed for app {}: {e}", outcome.app.id);
        return error_response(StatusCode::BAD_GATEWAY, "recordings could not be deleted");
    }
    if let Err(r) = super::forget::finish_first_pass(store, &outcome.app, &user_id, &keys).await {
        return r;
    }
    tracing::info!(
        app_id = %outcome.app.id,
        by = %outcome.user_id,
        chunks = keys.len(),
        "session recordings of one viewer deleted"
    );
    Json(serde_json::json!({ "deletedChunks": keys.len() })).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_environment_is_spelled_as_the_serve_path_spells_one() {
        assert_eq!(environment_of(None).ok().as_deref(), Some(""));
        assert_eq!(
            environment_of(Some("dev-mars".into())).ok().as_deref(),
            Some("dev-mars")
        );
        assert!(environment_of(Some("Prod".into())).is_err());
        assert!(environment_of(Some("x' OR 1=1".into())).is_err());
    }

    #[test]
    fn a_smooth_session_scores_zero_and_rage_outranks_the_rest() {
        assert_eq!(score_of(&ReplaySummary::default()), (0, String::new()));
        let s = ReplaySummary {
            rage_clicks: 1,
            errors: 1,
            dead_clicks: 2,
            ..Default::default()
        };
        assert_eq!(score_of(&s), (56, "1 rage click".to_string()));
        let many = ReplaySummary {
            errors: 9,
            ..Default::default()
        };
        assert_eq!(
            score_of(&many),
            (100, "9 errors".to_string()),
            "capped at 100"
        );
    }

    #[test]
    fn ids_must_be_uuids() {
        assert!(uuid_of("not-a-uuid", "user_id").is_err());
        let id = Uuid::new_v4().to_string();
        assert_eq!(uuid_of(&id, "user_id").ok(), Some(id));
    }

    #[test]
    fn a_tag_filter_is_key_value_and_a_build_an_id() {
        assert_eq!(tag_of("store=7").ok(), Some("store=7".to_string()));
        assert_eq!(tag_of("note=a=b").ok(), Some("note=a=b".to_string()));
        assert!(tag_of("store").is_err());
        assert!(tag_of("bad key=1").is_err());
        assert!(tag_of(&format!("k={}", "x".repeat(101))).is_err());
        assert!(build_of("fb59cc87-33a3-40f3-bde8-e651e55e6690").is_ok());
        assert!(build_of("b' OR 1=1").is_err());
    }
}
