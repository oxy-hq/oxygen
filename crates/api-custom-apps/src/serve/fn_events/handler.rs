//! H6: `GET …/__oxy/fn-events`, the read plane's invalidation stream for one
//! app's environment (`read_plane::wire::EVENTS_PATH`).
//!
//! Answered in the platform-reserved namespace (`serve::reserved`), after the
//! app's own gate: whoever can load the bundle can hold the stream, and
//! nobody else. FleetOk: fed through `LISTEN`, so any serve replica answers.
//! Only for an org the `fn_read_plane` flag serves: for any other the path is
//! the unknown reserved name it was before the read plane, a `404`.
//!
//! The tags are `dep_tag`s under the org's tag key, derived from the
//! deployment's master key (`read_plane_tag::tag_key`), the same on every
//! process: the replica that answered a call and named its tags
//! (`x-oxy-fn-deps`) and the one holding this stream name a relation alike.

use std::time::Duration;

use axum::Json;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use oxy_custom_apps_data::read_plane_tag::tag_key;
use serde_json::json;

use super::listener;
use super::stream::{FnEvents, Target};
use oxy_custom_apps_runtime::read_plane::ReadPlaneMode;

/// How long a new stream waits for this process's listener to be attached.
pub const ATTACH_TIMEOUT: Duration = Duration::from_secs(5);

/// The header an `EventSource` reconnect carries.
const LAST_EVENT_ID: &str = "last-event-id";

/// The `error` of the `503` a process without an attached listener answers.
pub const UNAVAILABLE_ERROR: &str = "fn_events_unavailable";

/// The mode the `fn_read_plane` flag serves `org_id`, from this process's
/// flag cache (`ReadPlaneMode::of_org` until custom-apps split C7-prep moved
/// the mode down to `oxy-custom-apps-runtime`, which does not read flags).
fn mode_of_org(org_id: uuid::Uuid) -> ReadPlaneMode {
    ReadPlaneMode::from_variant(oxy_feature_flags::variant(
        oxy_feature_flags::FN_READ_PLANE,
        &oxy_feature_flags::FlagContext::org(org_id),
    ))
}

/// Open the stream of `app` in `environment` (its name). `404` when the read
/// plane is off for the app's org; `503` when this process is not listening:
/// a stream that could miss an invalidation would let the browser keep a
/// stale result.
pub async fn open(app: &entity::apps::Model, environment: &str, headers: &HeaderMap) -> Response {
    if mode_of_org(app.org_id) == ReadPlaneMode::Off {
        return crate::client::reserved_not_found();
    }
    let link = match listener::attached(ATTACH_TIMEOUT).await {
        Ok(link) => link,
        Err(e) => {
            tracing::warn!(app_id = %app.id, error = %e, "fn-events: no read plane listener");
            return unavailable();
        }
    };
    let target = Target {
        app_id: app.id,
        project_id: app.project_id,
        environment: environment.to_string(),
        key: tag_key(&crate::master_key(), app.org_id),
    };
    let resumed = headers.contains_key(LAST_EVENT_ID);
    FnEvents::open(target, link, resumed, listener::shutdown_signal()).into_sse()
}

fn unavailable() -> Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        [
            (header::CACHE_CONTROL, "no-store"),
            (header::RETRY_AFTER, "5"),
        ],
        Json(json!({ "error": UNAVAILABLE_ERROR })),
    )
        .into_response()
}
