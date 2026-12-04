//! Shared prelude for customer-app semantic-analysis endpoints
//! (`metric-tree` + `world-model`).
//!
//! Both surfaces run the same dance before they can touch the semantic
//! model: pass the customer-app gate chain, build the project context, and
//! resolve a semantic-model scan directory. The gate runs in the surface (its
//! `enter_semantic_boundary`, which calls `check_custom_app_gates` and then
//! [`open_semantic_boundary`] with the gate's answer); the rest is here. On the stateless serve fleet —
//! where customer apps actually run — the workspace FS scan path does not
//! exist, so the layer must be materialised from the compile boundary
//! (Postgres `semantic_views` / `semantic_topics` rows) into a tempdir.
//! This mirrors the `semantic_query.rs` prelude verbatim, including the
//! `X-Oxy-Needs-Recompile` 503 contract when the boundary isn't populated.
//!
//! Extracted so the metric-tree and world-model handler modules don't each
//! reimplement (and drift on) the gate + boundary logic. Both sets of twins
//! live in surface crates now — the world-model and cohort twins in
//! `oxy-api-world-model`, the metric-tree twins in `oxy-api-custom-apps`
//! (2026-11-14) — and import it from here (through the prelude's
//! `custom_app_semantic` until decompose R1). It is not in a surface because it
//! builds an `OxyProjectContext`, and a surface may not import another surface.
//!
//! Down from `oxy-app`'s `server::api::projects::semantic_boundary` on
//! 2026-11-22 (W6a), re-exported there. Deliberately not under a
//! `custom_apps*` module: `oxy_telemetry::sentry_filter` would drop its lines
//! by that marker, where at the old path they were kept (and, as data plane,
//! shaped in Sentry Logs, which `oxy_workspace_runtime::semantic_boundary`'s
//! own row in `DATA_PLANE_MODULE_PREFIXES` keeps).

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use uuid::Uuid;

use crate::custom_apps_gates::{GatedCaller, GatedCallerExt};
use crate::project_ctx::OxyProjectContext;
use oxy_airlayer_compat::{LoadLayer, layer_source::LayerSource};
use oxy_config::scan_dir::ScanDir;

#[derive(Serialize)]
struct ApiErr {
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    code: Option<&'static str>,
}

/// `{ message }` JSON error — same envelope the other customer-app
/// endpoints use, so the SDK renders errors uniformly.
pub fn err(status: StatusCode, msg: impl Into<String>) -> Response {
    (
        status,
        Json(ApiErr {
            message: msg.into(),
            code: None,
        }),
    )
        .into_response()
}

/// `{ message, code }` JSON error — `code` lets the SDK pattern-match.
pub fn err_with_code(status: StatusCode, msg: impl Into<String>, code: &'static str) -> Response {
    (
        status,
        Json(ApiErr {
            message: msg.into(),
            code: Some(code),
        }),
    )
        .into_response()
}

/// Everything a semantic-analysis handler needs after the shared prelude:
/// who the gate admitted (the caller and the staging pin, as plain fields),
/// the per-request project context, and the resolved scan (the compiled
/// revision's files on a serve replica, the working copy's directory where one
/// is held). The gate's own `CustomAppContext` stays with the surface that ran
/// the gate.
pub struct SemanticBoundary {
    project_id: Uuid,
    /// The authenticated caller the gate admitted.
    pub user_id: Uuid,
    /// The staging revision the request is pinned to; `None` on live. It picks
    /// the result-cache partition ([`cache_lookup`], [`cache_store`]).
    pub staging_pin: Option<Uuid>,
    pub proj_ctx: OxyProjectContext,
    pub scan: ScanDir,
}

impl SemanticBoundary {
    pub fn project_id(&self) -> Uuid {
        self.project_id
    }
}

/// Build the project context for a caller the gate has admitted, and resolve
/// the semantic-model scan directory (compile boundary first, FS fallback).
/// The surface runs the gate first (its `enter_semantic_boundary`), so a
/// request reaches this only after auth and before its body is parsed.
///
/// On a stateless serve replica with no materialised layer, returns the same
/// `503 + X-Oxy-Needs-Recompile` contract as `semantic_query.rs` (and
/// enqueues a lazy recompile) so the SDK's retry path kicks in rather than
/// the handler compiling against an empty directory.
pub async fn open_semantic_boundary(
    caller: GatedCaller<'_>,
    host: &crate::runtime_host::RuntimeHost,
) -> Result<SemanticBoundary, Response> {
    let project_id = caller.project_id();

    // 1. The gates (auth → origin → workspace → org membership) ran in the
    //    surface; `caller` is their answer.
    // 2. Per-request project context (WorkspaceManager + subject).
    let proj_ctx = caller.build_project_context(host).await?;

    // 3. Resolve the scan directory.
    let materialised = match proj_ctx.workspace_manager().scan_dir().await {
        Ok(scan) => Some(scan),
        Err(e) => {
            tracing::warn!(
                project_id = %project_id,
                error = %e,
                "semantic-analysis: no scan directory available"
            );
            None
        }
    };

    let scan = match materialised {
        Some(m) => m,
        None => {
            // Stateless-fleet guard: no working copy, so the FS fallback
            // points at a non-existent dir. Return the NeedsRecompile contract
            // and enqueue a lazy compile instead of parsing an empty layer.
            //
            // Asks the manager, not `role == Serve` — a Worker is equally
            // diskless and fell straight through.
            if !proj_ctx.workspace_manager().can_read_disk() {
                if let Ok(db) = oxy_platform::db::establish_connection().await {
                    host.request_lazy_compile(&db, project_id).await;
                }
                let mut response = err_with_code(
                    StatusCode::SERVICE_UNAVAILABLE,
                    format!(
                        "workspace {project_id} has no compiled semantic model available on \
                         this stateless replica; a (re)compile has been enqueued — retry shortly"
                    ),
                    "semantic_needs_recompile",
                );
                if let Ok(val) = axum::http::HeaderValue::from_str(&project_id.to_string()) {
                    response.headers_mut().insert("x-oxy-needs-recompile", val);
                }
                return Err(response);
            }
            ScanDir::Real(
                proj_ctx
                    .workspace_manager()
                    .semantics_scan_path()
                    .to_path_buf(),
            )
        }
    };

    Ok(SemanticBoundary {
        project_id,
        user_id: caller.user_id(),
        staging_pin: caller.staging_pin(),
        proj_ctx,
        scan,
    })
}

/// Parse the airlayer semantic model from a scan, off the async runtime
/// (it's blocking CPU work that parses every `.view.yml`/`.topic.yml`).
pub async fn load_layer(scan: ScanDir) -> Result<oxy_airlayer_compat::SemanticLayer, Response> {
    // Sentry hubs are per thread: carry the request's onto the blocking pool so
    // a panic while parsing the model is captured under the custom-app surface
    // tag (`middlewares::sentry_surface`), not on the pool thread's bare hub.
    let hub = sentry::Hub::current();
    match tokio::task::spawn_blocking(move || {
        sentry::Hub::run(hub, || {
            LayerSource::from_parts(scan.directory(), scan.compiled_yaml()).load_layer()
        })
    })
    .await
    {
        Ok(Ok(layer)) => Ok(layer),
        Ok(Err(e)) => Err(err_with_code(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("failed to load semantic model: {e}"),
            "semantic_layer_load_failed",
        )),
        Err(e) => Err(err(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("semantic model load task panicked: {e}"),
        )),
    }
}

/// Parse the `?refresh` flag from the raw query string (present, or
/// `refresh=…`) — the cache-bypass convention shared with `semantic_query.rs`.
pub fn wants_refresh(query: Option<&str>) -> bool {
    query
        .map(|q| {
            q.split('&')
                .any(|kv| kv == "refresh" || kv.starts_with("refresh="))
        })
        .unwrap_or(false)
}

/// Return a cached JSON body for `(project_id, ns, key)` unless `refresh`.
/// Project-scoped (`project_id` first) per the customer-apps-perf contract —
/// the multi-tenant isolation boundary.
///
/// A staging request pinned to a semantic revision reads and writes its own
/// partition (`db` = the pin), so a branch's answer never serves live, and
/// live's never answers staging.
pub fn cache_lookup(
    boundary: &SemanticBoundary,
    ns: &'static str,
    key: &str,
    refresh: bool,
) -> Option<Response> {
    if refresh {
        return None;
    }
    let scope = crate::result_cache::scope_for(boundary.staging_pin);
    crate::result_cache::get(boundary.project_id(), ns, &scope, key).map(|arc| {
        (
            [(axum::http::header::CONTENT_TYPE, "application/json")],
            (*arc).clone(),
        )
            .into_response()
    })
}

/// Serialize `value`, store it under `(project_id, ns, key)`, and respond
/// with the JSON body. Only successful responses reach here — errors are
/// never cached.
pub fn cache_store<T: Serialize>(
    boundary: &SemanticBoundary,
    ns: &'static str,
    key: &str,
    value: &T,
) -> Response {
    match serde_json::to_vec(value) {
        Ok(bytes) => cache_store_bytes(boundary, ns, key, bytes),
        Err(e) => {
            tracing::error!("semantic-analysis serialize failed: {e}");
            Json(value).into_response()
        }
    }
}

/// [`cache_store`] for a body already serialized: store it under
/// `(project_id, ns, key)` and respond with it. For a caller that serializes
/// itself (a surface reaching this through its port, domain S3-3d).
pub fn cache_store_bytes(
    boundary: &SemanticBoundary,
    ns: &'static str,
    key: &str,
    bytes: Vec<u8>,
) -> Response {
    let arc = std::sync::Arc::new(bytes);
    let scope = crate::result_cache::scope_for(boundary.staging_pin);
    crate::result_cache::put(boundary.project_id(), ns, &scope, key, arc.clone());
    (
        [(axum::http::header::CONTENT_TYPE, "application/json")],
        (*arc).clone(),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::wants_refresh;

    #[test]
    fn refresh_absent_is_false() {
        assert!(!wants_refresh(None));
        assert!(!wants_refresh(Some("")));
        assert!(!wants_refresh(Some("root=orders.net_revenue&limit=50")));
    }

    #[test]
    fn refresh_bare_flag_is_true() {
        assert!(wants_refresh(Some("refresh")));
        assert!(wants_refresh(Some("limit=50&refresh")));
    }

    #[test]
    fn refresh_with_value_is_true() {
        assert!(wants_refresh(Some("refresh=1")));
        assert!(wants_refresh(Some("root=x&refresh=true")));
    }

    #[test]
    fn refresh_substring_is_not_matched() {
        // A param whose name merely contains "refresh" must not trip the flag.
        assert!(!wants_refresh(Some("auto_refresh=1")));
        assert!(!wants_refresh(Some("refreshed=1")));
    }
}
