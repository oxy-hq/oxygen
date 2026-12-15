//! `GET /api/frontline/device`: what a browser is told about the kiosk its
//! cookie names. The kiosk lifecycle itself is [`super::frontline_devices`],
//! which re-exports [`device_status`]; this sits in a file of its own so that
//! module stays within its recorded size (`.bca-baseline.toml`).

use axum::Json;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use entity::{locations, organizations};
use oxy_platform::db::establish_connection;
use oxy_surface_core::session::{is_request_secure, session_cookie_user_id};
use sea_orm::{DatabaseConnection, DbErr, EntityTrait};
use tracing::warn;

use super::frontline_devices::{BoundDevice, bound_device, json_error, no_store};
use super::frontline_kiosk_cookie::{
    append_set_cookies, carries_kiosk_hint, kiosk_cookie_parts, kiosk_hint_cookie,
    set_cookie_values,
};

/// `GET /api/frontline/device` — public. Tells a browser whether it is an
/// enrolled kiosk: the kiosk's own `id`, its org, its name and place, the app
/// it opens and how long it may sit idle. The login page reads it to offer crew
/// sign-in, `/kiosk` to manage the tablet, Settings → Crew to mark "This
/// browser", and the web app's kiosk sign-out check to compare sessions.
///
/// `{"bound": false}` for a browser with no kiosk cookie — answered without
/// touching the database, so an outage cannot reach it — and for one whose
/// cookie is malformed, forged, revoked or stale. **503** when a browser holds
/// a kiosk cookie the database could not look up: that answer is unknown, and
/// a client treats unknown as "change nothing", where `{"bound": false}` would
/// switch its sign-out check off. A bound answer also hands a kiosk that lacks
/// it the page-readable hint cookie — every kiosk bound before the hint existed
/// acquires it on its next probe.
pub async fn device_status(headers: HeaderMap) -> Response {
    let mut resp = device_status_body(&headers).await;
    no_store(&mut resp);
    resp
}

async fn device_status_body(headers: &HeaderMap) -> Response {
    let unbound = || Json(serde_json::json!({ "bound": false })).into_response();
    if kiosk_cookie_parts(headers).is_none() {
        return unbound();
    }
    let db = match establish_connection().await {
        Ok(db) => db,
        Err(e) => return probe_unavailable(&e),
    };
    match bound_status(&db, headers).await {
        Ok(Some(body)) => {
            let mut resp = Json(body).into_response();
            if !carries_kiosk_hint(headers) {
                give_kiosk_hint(&mut resp, is_request_secure(headers));
            }
            resp
        }
        Ok(None) => unbound(),
        Err(e) => probe_unavailable(&e),
    }
}

fn probe_unavailable(error: &dyn std::fmt::Display) -> Response {
    warn!(error = %error, "kiosk probe could not look the kiosk up; answering 503, not unbound");
    json_error(
        StatusCode::SERVICE_UNAVAILABLE,
        "could not check this kiosk right now",
    )
}

/// Best-effort: a probe that cannot set the hint still answers, and the web
/// app's own flag still covers the origins that ran a probe.
fn give_kiosk_hint(resp: &mut Response, secure: bool) {
    match set_cookie_values(&[kiosk_hint_cookie(secure)]) {
        Some(values) => append_set_cookies(resp, values),
        None => warn!("kiosk hint cookie rejected — check OXY_SESSION_COOKIE_DOMAIN"),
    }
}

/// The bound kiosk's status body, `None` when the cookie names no live kiosk
/// (or its org is gone), `Err` when the database could not say.
async fn bound_status(
    db: &DatabaseConnection,
    headers: &HeaderMap,
) -> Result<Option<serde_json::Value>, DbErr> {
    let Some(device) = bound_device(db, headers).await? else {
        return Ok(None);
    };
    let Some(org) = organizations::Entity::find_by_id(device.org_id)
        .one(db)
        .await?
    else {
        return Ok(None);
    };
    // The place, by name, so the login page can say "Front counter · Clovis".
    // Cosmetic, so a failed read is no place rather than no answer.
    let location = match device.location_id {
        Some(id) => locations::Entity::find_by_id(id)
            .one(db)
            .await
            .ok()
            .flatten()
            .map(|l| serde_json::json!({ "id": l.id, "name": l.name })),
        None => None,
    };
    // Whose session the tablet's cookie carries, read and never renewed. The
    // web app on a kiosk compares it with the account it holds a token for.
    let session_user_id = session_cookie_user_id(&crate::session_authn(), headers).await;
    Ok(Some(bound_status_json(
        &device,
        &org,
        location,
        session_user_id,
    )))
}

/// The body a bound kiosk is told about itself.
///
/// `id` is the kiosk's own row id. Harmless to hand the device that proved it
/// holds the row's secret — it is the one browser that already knows which
/// kiosk it is — and it is what lets Settings → Crew mark the row "This
/// browser". Not a credential: every write keyed on it is org-admin gated.
///
/// `sessionUserId` is the user id in this browser's own `oxy_session` cookie,
/// or null when it holds none the server would accept. A kiosk's web app keeps
/// an admin's bearer token in `localStorage`, and a sign-out that happens
/// outside the web app (a custom app's `GET /api/logout`) clears only the
/// cookie; this is how the web app learns the token has outlived it. It tells
/// the browser nothing it does not already hold.
pub(crate) fn bound_status_json(
    device: &BoundDevice,
    org: &organizations::Model,
    location: Option<serde_json::Value>,
    session_user_id: Option<String>,
) -> serde_json::Value {
    serde_json::json!({
        "bound": true,
        "id": device.id,
        "org": org.slug,
        "orgName": org.name,
        "device": device.name,
        "returnTo": device.return_to,
        "location": location,
        // What the app in crew mode arms its own idle timer with. Always
        // present, so a client never has to carry a copy of the default.
        "idleTimeoutSeconds": device.idle_timeout_seconds,
        "sessionUserId": session_user_id,
    })
}
