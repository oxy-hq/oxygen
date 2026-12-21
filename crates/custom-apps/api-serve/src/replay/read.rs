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
use serde::Deserialize;
use uuid::Uuid;

use super::environment::admitted_environment;
use super::score::ReplaySummaryResponse;
use crate::custom_apps_gate_auth::authenticate_and_authorize;
use crate::insights_http::{error_response, store_or_501};
use oxy_custom_apps::authenticate::{AuthOutcome, require_app_admin};
use oxy_observability::{AppKey, SessionInsightsStore};
use oxy_observability::{ReplayQuery, ReplaySummary};

/// Retention is 30 days, so nothing older exists to list.
pub(super) const MAX_HOURS: u32 = 24 * 30;
pub(super) const DEFAULT_HOURS: u32 = 24 * 7;
const MAX_LIMIT: u32 = 200;
const DEFAULT_LIMIT: u32 = 50;
/// How far back a live view's next read looks, for the summary and the chunks
/// landed since its last read. The first read looks back the whole retention
/// ([`ReadMode::LiveFirst`]): a page can stay open far longer than this, and
/// its first chunk holds the one full snapshot the player starts from.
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
    /// `1`: only recordings someone had trouble in, narrowed before `limit`.
    /// A number because the console sends `problems=1`, which a `bool` query
    /// field refuses.
    problems: Option<u8>,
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
        problems: q.problems == Some(1),
    })
}

/// The gate, then the list read the caller asked for.
async fn list_query_of(
    headers: &HeaderMap,
    org_slug: &str,
    app_slug: &str,
    q: ListQuery,
) -> Result<ReplayQuery, Response> {
    let outcome = admin_gate(headers, org_slug, app_slug).await?;
    let environment = admitted_environment(&outcome, q.environment.clone()).await?;
    list_query(&outcome, environment, q)
}

pub async fn list_replays(
    Path((org_slug, app_slug)): Path<(String, String)>,
    Query(q): Query<ListQuery>,
    headers: HeaderMap,
) -> Response {
    let query = match list_query_of(&headers, &org_slug, &app_slug, q).await {
        Ok(query) => query,
        Err(r) => return r,
    };
    let store = match insights_or_501() {
        Ok(s) => s,
        Err(r) => return r,
    };
    match store.list_replays(&query).await {
        Ok(rows) => super::people::list_response(rows).await,
        Err(e) => {
            tracing::warn!("replay list failed for app {}: {e}", query.app_id);
            error_response(StatusCode::BAD_GATEWAY, "replay query failed")
        }
    }
}

/// What one read of a recording is for, which decides how far back it looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReadMode {
    /// Played from its start: the whole retention, every chunk.
    Replay,
    /// A live view's first read: the whole recording, so its first chunk (the
    /// one full snapshot) is there however long the page has been open.
    LiveFirst,
    /// A live view's next read: the chunks after `since_seq` that landed from
    /// `landed_after_ms` on, [`LIVE_HOURS`] back.
    LivePoll {
        since_seq: u32,
        landed_after_ms: i64,
    },
}

impl ReadMode {
    fn of(q: &PlayQuery, now_ms: i64) -> Self {
        match (q.since_seq, q.live.unwrap_or(false)) {
            (Some(since_seq), _) => Self::LivePoll {
                since_seq,
                landed_after_ms: now_ms - i64::from(LIVE_HOURS) * 3_600_000,
            },
            (None, true) => Self::LiveFirst,
            (None, false) => Self::Replay,
        }
    }

    /// A live read stops at a chunk not there yet (`super::playback`).
    fn live(self) -> bool {
        self != Self::Replay
    }

    fn since(self) -> Option<u32> {
        match self {
            Self::LivePoll { since_seq, .. } => Some(since_seq),
            _ => None,
        }
    }

    /// The window the recording's summary is read over.
    fn summary_hours(self) -> u32 {
        match self {
            Self::LivePoll { .. } => LIVE_HOURS,
            Self::Replay | Self::LiveFirst => MAX_HOURS,
        }
    }

    /// Whether the answer names the person (one read of `users`). A live
    /// view's polls, every few seconds, do not: its first read did.
    fn names_person(self) -> bool {
        !matches!(self, Self::LivePoll { .. })
    }

    /// The bound on when a chunk was indexed, if any.
    fn landed_after(self) -> Option<i64> {
        match self {
            Self::LivePoll {
                landed_after_ms, ..
            } => Some(landed_after_ms),
            Self::Replay | Self::LiveFirst => None,
        }
    }
}

pub async fn get_replay(
    Path((org_slug, app_slug, recording_id)): Path<(String, String, String)>,
    Query(q): Query<PlayQuery>,
    headers: HeaderMap,
) -> Response {
    let now_ms = chrono::Utc::now().timestamp_millis();
    let mode = ReadMode::of(&q, now_ms);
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
    let (summary, chunks) = match recording_of(&outcome, environment, &recording_id, mode).await {
        Ok(found) => found,
        Err(r) => return r,
    };
    let playback = super::playback::read(&chunks, mode.since(), mode.live(), now_ms).await;
    let summary: ReplaySummaryResponse = if mode.names_person() {
        super::people::one_named(summary).await
    } else {
        summary.into()
    };
    Json(serde_json::json!({
        "replay": summary,
        "events": playback.events,
        "missingChunks": playback.missing,
        "truncated": playback.truncated,
        "lastSeq": playback.last_seq,
    }))
    .into_response()
}

/// One recording's summary and chunk list, as far back as `mode` reads.
async fn recording_of(
    outcome: &AuthOutcome,
    environment: String,
    recording_id: &str,
    mode: ReadMode,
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
        hours: mode.summary_hours(),
        limit: 1,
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
    let chunks = store
        .get_replay_chunks(app, recording_id, mode.landed_after())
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
    match super::forget::forget_user(store, &outcome, &user_id).await {
        Ok(pass) => super::forget::answer_of(pass),
        Err(r) => r,
    }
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

    fn play(since_seq: Option<u32>, live: Option<bool>) -> PlayQuery {
        PlayQuery {
            environment: None,
            since_seq,
            live,
        }
    }

    /// A page opened at 08:00 and watched live at 12:00: the first read takes
    /// the whole recording, so its first chunk (the one full snapshot) is
    /// there; the reads after it take what landed in the last three hours.
    #[test]
    fn a_live_views_first_read_is_unbounded_and_its_polls_are_not() {
        const NOW: i64 = 1_800_000_000_000;
        let first = ReadMode::of(&play(None, Some(true)), NOW);
        assert_eq!(first, ReadMode::LiveFirst);
        assert_eq!(
            (first.landed_after(), first.summary_hours(), first.live()),
            (None, MAX_HOURS, true)
        );
        let poll = ReadMode::of(&play(Some(207), Some(true)), NOW);
        assert_eq!(poll.landed_after(), Some(NOW - 3 * 3_600_000));
        assert_eq!(
            (poll.since(), poll.summary_hours()),
            (Some(207), LIVE_HOURS)
        );
        let implied = ReadMode::of(&play(Some(4), None), NOW);
        assert!(implied.live(), "since_seq implies a live read");
        let replay = ReadMode::of(&play(None, None), NOW);
        assert_eq!(
            (replay.landed_after(), replay.since(), replay.live()),
            (None, None, false)
        );
    }

    /// The player and a live view's first read name the person, as the list
    /// row does, so the player's title and a privacy delete's confirmation say
    /// who it is (#12); the polls after it do not read `users` again.
    #[test]
    fn a_recording_is_named_except_on_a_live_poll() {
        const NOW: i64 = 1_800_000_000_000;
        let named = |since, live| ReadMode::of(&play(since, live), NOW).names_person();
        assert!(named(None, None), "the player");
        assert!(named(None, Some(true)), "a live view's first read");
        assert!(!named(Some(4), Some(true)), "a live poll");
    }

    /// The console sends `problems=1`; a `bool` field would answer that 400.
    #[test]
    fn problems_is_read_from_a_one() {
        let parse = |qs: &str| {
            axum::extract::Query::<ListQuery>::try_from_uri(
                &format!("http://h/?{qs}").parse().unwrap(),
            )
            .map(|q| q.0.problems == Some(1))
        };
        assert_eq!(parse("problems=1").ok(), Some(true));
        assert_eq!(parse("hours=24").ok(), Some(false));
        assert_eq!(parse("problems=0").ok(), Some(false));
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
