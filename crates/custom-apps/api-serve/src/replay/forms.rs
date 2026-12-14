//! Form analytics, read from the replay index:
//!
//! - `GET /customer-apps/{org}/{app}/forms`: the forms people used over a
//!   window, with how many sessions started and submitted each.
//! - `GET /customer-apps/{org}/{app}/forms/fields?path=&form=`: one form's
//!   fields: time spent, left blank, come back to, and where people gave up.
//!
//! The recorder reports a field when it is left (`oxy-field`), never its value,
//! and a form when it is submitted (`oxy-form`); `marks` reads both at ingest.
//! Behind the session-insights gate, like the heatmap.

use axum::Json;
use axum::extract::{Path, Query};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use oxy_observability::FormQuery;
use serde::Deserialize;

use super::environment::admitted_environment;
use super::heatmap::screen_of;
use super::read::{DEFAULT_HOURS, MAX_HOURS, admin_gate, insights_or_501};
use crate::insights_http::error_response;

/// The longest form name the recorder sends (`marks::MAX_NAME`).
const MAX_FORM: usize = 80;

#[derive(Deserialize)]
pub struct FormParams {
    hours: Option<u32>,
    environment: Option<String>,
    path: Option<String>,
    form: Option<String>,
}

async fn query_of(
    headers: &HeaderMap,
    org_slug: &str,
    app_slug: &str,
    p: FormParams,
    one_form: bool,
) -> Result<FormQuery, Response> {
    let outcome = admin_gate(headers, org_slug, app_slug).await?;
    let environment = admitted_environment(&outcome, p.environment).await?;
    let (path, form) = if one_form {
        let form = p.form.unwrap_or_default();
        if form.chars().count() > MAX_FORM {
            return Err(error_response(
                StatusCode::BAD_REQUEST,
                "form name too long",
            ));
        }
        (screen_of(p.path.as_deref())?, form)
    } else {
        (String::new(), String::new())
    };
    Ok(FormQuery {
        org_id: outcome.app.org_id.to_string(),
        app_id: outcome.app.id.to_string(),
        environment,
        hours: p.hours.unwrap_or(DEFAULT_HOURS).clamp(1, MAX_HOURS),
        path,
        form,
    })
}

fn failed(app_id: &str, e: impl std::fmt::Display) -> Response {
    tracing::warn!("form analytics failed for app {app_id}: {e}");
    error_response(StatusCode::BAD_GATEWAY, "form query failed")
}

pub async fn forms(
    Path((org_slug, app_slug)): Path<(String, String)>,
    Query(p): Query<FormParams>,
    headers: HeaderMap,
) -> Response {
    let query = match query_of(&headers, &org_slug, &app_slug, p, false).await {
        Ok(q) => q,
        Err(r) => return r,
    };
    let store = match insights_or_501() {
        Ok(s) => s,
        Err(r) => return r,
    };
    match store.replay_forms(&query).await {
        Ok(forms) => {
            let forms: Vec<serde_json::Value> = forms
                .into_iter()
                .map(|f| serde_json::json!({ "path": f.path, "form": f.form, "started": f.started, "submitted": f.submitted }))
                .collect();
            Json(serde_json::json!({ "forms": forms })).into_response()
        }
        Err(e) => failed(&query.app_id, e),
    }
}

pub async fn form_fields(
    Path((org_slug, app_slug)): Path<(String, String)>,
    Query(p): Query<FormParams>,
    headers: HeaderMap,
) -> Response {
    let query = match query_of(&headers, &org_slug, &app_slug, p, true).await {
        Ok(q) => q,
        Err(r) => return r,
    };
    let store = match insights_or_501() {
        Ok(s) => s,
        Err(r) => return r,
    };
    match store.replay_form_fields(&query).await {
        Ok(fields) => {
            let fields: Vec<serde_json::Value> = fields
                .into_iter()
                .map(|f| {
                    serde_json::json!({
                        "field": f.field,
                        "sessions": f.sessions,
                        "medianMs": f.median_ms,
                        "leftBlank": f.left_blank,
                        "refilled": f.refilled,
                        "dropOffs": f.drop_offs,
                        "reachedMs": f.reached_ms,
                    })
                })
                .collect();
            Json(serde_json::json!({ "path": query.path, "form": query.form, "fields": fields }))
                .into_response()
        }
        Err(e) => failed(&query.app_id, e),
    }
}
