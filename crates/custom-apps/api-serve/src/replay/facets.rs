//! `GET /customer-apps/{org}/{app}/replays/facets` — what the session list can
//! be narrowed to over a window: the people, screens, viewport bands, builds
//! and tags recorded, each with how many recordings have it. The console's
//! filter pickers are drawn from it.
//!
//! Behind the same gate as the list (`read::admin_gate`, the environment's
//! second gate for non-production). A person is labelled by email, else by
//! account name ([`super::people`]).

use axum::extract::{Path, Query};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use oxy_observability::ReplayQuery;
use serde::Deserialize;

use super::environment::admitted_environment;
use super::read::{DEFAULT_HOURS, MAX_HOURS, admin_gate, insights_or_501};
use crate::insights_http::error_response;

#[derive(Deserialize)]
pub struct FacetParams {
    hours: Option<u32>,
    environment: Option<String>,
}

pub async fn replay_facets(
    Path((org_slug, app_slug)): Path<(String, String)>,
    Query(p): Query<FacetParams>,
    headers: HeaderMap,
) -> Response {
    let outcome = match admin_gate(&headers, &org_slug, &app_slug).await {
        Ok(o) => o,
        Err(r) => return r,
    };
    let environment = match admitted_environment(&outcome, p.environment).await {
        Ok(e) => e,
        Err(r) => return r,
    };
    let store = match insights_or_501() {
        Ok(s) => s,
        Err(r) => return r,
    };
    let query = ReplayQuery {
        org_id: outcome.app.org_id.to_string(),
        app_id: outcome.app.id.to_string(),
        environment,
        hours: p.hours.unwrap_or(DEFAULT_HOURS).clamp(1, MAX_HOURS),
        ..Default::default()
    };
    match store.replay_facets(&query).await {
        Ok(f) => super::people::facets_response(f).await,
        Err(e) => {
            tracing::warn!("replay facets failed for app {}: {e}", query.app_id);
            error_response(StatusCode::BAD_GATEWAY, "replay query failed")
        }
    }
}
