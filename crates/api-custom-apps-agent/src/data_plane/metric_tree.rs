//! `/api/projects/{project_id}/semantic/metric-tree*` — metric-tree
//! analysis ops for customer-app bundles (drivers / what-if / RCA /
//! opportunity sizing).
//!
//! These mirror the IDE's workspace-scoped `/semantic/metric-tree*`
//! handlers (`oxy-api-metric-monitoring`'s `metric_tree`) but enter through the
//! customer-app gate and load the semantic model from the compile boundary
//! (`oxy_workspace_runtime::semantic_boundary`) rather than the workspace FS.
//! Request / response shapes are the exact same types the IDE endpoints use —
//! `oxy_metric_monitoring::metric_tree_scenario` — so the SDK and the IDE
//! never drift.
//!
//! The scenario projection is the same surface, in the sibling module
//! [`super::metric_tree_projection`] — split out only for file size.
//!
//! **Every route here is FleetOk** (`public_route_roles`), as it was under
//! `route_fleet` in `oxy-app`. The scan resolves through the compile boundary,
//! and the query-executing ops (explain, opportunity, distribution, baseline)
//! need only the workspace's config and secrets to build a connector, so any
//! replica answers them. The boundary guard is held for the whole request so
//! the materialised tempdir outlives the run.
//!
//! **Sentry.** Moved out of `oxy-app` on 2026-11-14. This module's path
//! contains `custom_apps`, so `drop_log` keeps its lines out of every Sentry
//! surface; in `oxy-app` they were shaped (level and location, no text). See
//! [`super`].

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use entity::workspace_members::WorkspaceRole;
use uuid::Uuid;

use crate::CustomAppsAgentState;
use crate::custom_apps_gates::enter_semantic_boundary;
use oxy_airlayer_compat::query::rollup_freshness::RollupFreshness;
use oxy_app_core::preagg_cache_ctx::PreaggCacheCtx;
use oxy_app_core::sub_states::SemanticCaches;
use oxy_workspace_request::custom_app_http::{err_with_code, parse_versioned_body, wants_refresh};
use oxy_workspace_runtime::metric_tree_exec::{TreeQuery, baseline_scope_core};
use oxy_workspace_runtime::metric_tree_runner::{
    OxyMetricTreeRunner, RunnerPreagg, build_query_executor,
};
use oxy_workspace_runtime::semantic_boundary::{
    SemanticBoundary, cache_lookup, cache_store, load_layer,
};
// `BASELINE_TIMEOUT` is THE workspace handler's constant, not a copy of it:
// both surfaces query the same warehouse, so the deadline is one number in
// one place rather than two that can be tuned apart.
use oxy_metric_monitoring::metric_tree_baseline::BASELINE_TIMEOUT;
use oxy_metric_monitoring::metric_tree_scenario::{
    self as mt, DistributionRequest, ExplainRequest, OpportunityRequest, PredictRequest,
    time_dimensions_of,
};

/// Soft cap on explain/distribution — matches the workspace handler. A rich
/// schema can fire 50+ warehouse queries; failing loud beats hanging.
const EXPLAIN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(45);

/// Enter the boundary and parse the layer — the pure-op prelude.
async fn boundary_with_layer(
    headers: &HeaderMap,
    project_id: Uuid,
    ports: &oxy_workspace_runtime::runtime_host::RuntimeHost,
) -> Result<(SemanticBoundary, oxy_airlayer_compat::SemanticLayer), Response> {
    let boundary = enter_semantic_boundary(headers, project_id, ports).await?;
    let layer = load_layer(boundary.scan.clone()).await?;
    Ok((boundary, layer))
}

/// Build a read-only runner pinned to the boundary's materialised scan path.
/// The caller must keep `boundary` alive for the whole run (tempdir guard).
///
/// The rollup short-circuit is attached here rather than at each call site so
/// every query-executing op on this surface answers from the same tier as its
/// IDE twin in `oxy-api-metric-monitoring`'s `metric_tree` — the two render the same
/// analysis, and a bundle reading a measure the IDE serves from a rollup should
/// not silently pay for a warehouse scan. These ops are FleetOk
/// (`public_route_roles`), so any replica may run them, and the Layer-1 cache
/// may be cold on the one that does; `preagg_context` and `try_resolve_preagg`
/// both fall through to the warehouse when this node has no cache or no
/// covering rollup.
///
/// The threshold resolves from THIS workspace's own
/// `pre_aggregations.refresh_worker.renewal_threshold` when the process carries
/// no global value — same rule as `workspace_context` and `semantic_query`, so
/// the read side and the rebuild side never disagree about one setting.
fn runner_for(boundary: &SemanticBoundary, caches: &SemanticCaches) -> OxyMetricTreeRunner {
    let workspace_manager = boundary.proj_ctx.workspace_manager();
    let preagg_ctx = PreaggCacheCtx {
        cache: caches.preagg_cache.clone(),
        renewal_threshold_secs: caches.preagg_renewal_threshold_secs,
    };
    let renewal_threshold_secs = preagg_ctx.renewal_threshold_secs_or(workspace_manager);
    OxyMetricTreeRunner::new(
        workspace_manager.into_read_only(),
        boundary.user_id,
        WorkspaceRole::Viewer,
        boundary.proj_ctx.runtime_host().connect_ports(),
    )
    .with_scan(boundary.scan.clone())
    .with_preagg(preagg_ctx.cache, renewal_threshold_secs)
}

// ── Pure ops ────────────────────────────────────────────────────────────────

/// `GET .../metric-tree` — the full tree or `?root=<id>` subtree.
pub async fn get_metric_tree(
    State(state): State<CustomAppsAgentState>,
    Path(project_id): Path<Uuid>,
    Query(q): Query<TreeQuery>,
    uri: Uri,
    headers: HeaderMap,
) -> Response {
    // Gate first, THEN read the cache: a cached hit must never bypass the
    // customer-app authorization gates.
    let boundary = match enter_semantic_boundary(&headers, project_id, &state.runtime).await {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let key = q.root.clone().unwrap_or_default();
    if let Some(hit) = cache_lookup(&boundary, "mt-tree", &key, wants_refresh(uri.query())) {
        return hit;
    }
    let layer = match load_layer(boundary.scan.clone()).await {
        Ok(l) => l,
        Err(resp) => return resp,
    };
    let tree = oxy_airlayer_compat::metric_tree::build(&layer);
    let out = match q.root {
        Some(root) => match oxy_airlayer_compat::metric_tree::subtree(&tree, &root) {
            Some(sub) => sub,
            None => {
                return err_with_code(
                    StatusCode::NOT_FOUND,
                    format!("measure '{root}' not in tree"),
                    "measure_not_found",
                );
            }
        },
        None => tree,
    };
    cache_store(&boundary, "mt-tree", &key, &out)
}

/// `GET .../metric-tree/{measure_id}/sensitivity` — ranked drivers.
pub async fn get_sensitivity(
    State(state): State<CustomAppsAgentState>,
    Path((project_id, measure_id)): Path<(Uuid, String)>,
    uri: Uri,
    headers: HeaderMap,
) -> Response {
    // Gate before cache read (authorization must gate cached hits too).
    let boundary = match enter_semantic_boundary(&headers, project_id, &state.runtime).await {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    if let Some(hit) = cache_lookup(
        &boundary,
        "mt-sens",
        &measure_id,
        wants_refresh(uri.query()),
    ) {
        return hit;
    }
    let layer = match load_layer(boundary.scan.clone()).await {
        Ok(l) => l,
        Err(resp) => return resp,
    };
    let tree = oxy_airlayer_compat::metric_tree::build(&layer);
    match oxy_airlayer_compat::metric_tree::sensitivity(&tree, &measure_id) {
        Ok(res) => cache_store(&boundary, "mt-sens", &measure_id, &res),
        Err(e) => err_with_code(StatusCode::BAD_REQUEST, e.to_string(), "sensitivity_failed"),
    }
}

/// `POST .../metric-tree/predict` — propagate hypothetical deltas.
pub async fn post_predict(
    State(state): State<CustomAppsAgentState>,
    Path(project_id): Path<Uuid>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    // `boundary` (the tempdir guard) is held until the layer is parsed;
    // `predict` then operates on the in-memory tree. It is kept for its
    // project context, which names the databases the dialect is read off.
    let (boundary, layer) = match boundary_with_layer(&headers, project_id, &state.runtime).await {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let req: PredictRequest = match parse_versioned_body(&body) {
        Ok(r) => r,
        Err(resp) => return resp,
    };
    let mut tree = oxy_airlayer_compat::metric_tree::build(&layer);
    // A fitted coefficient must behave exactly as a declared one, so this
    // lands before propagation — same ordering as the workspace twin.
    oxy_airlayer_compat::engine::metric_tree_fit::apply_fitted_coefficients(
        &mut tree,
        &req.coefficients,
    );
    let changes: Vec<(String, f64)> = req
        .changes
        .into_iter()
        .map(|c| (c.measure, c.delta))
        .collect();
    // Same enforcement as the workspace twin's `post_predict`, and for the
    // same reason: a custom app's Oxy Function or a scheduled run hits this
    // route with no browser client in front of it to run `leverConflicts.ts`
    // first, so refusing an ambiguous pinned-lever pair has to happen here
    // rather than being assumed from the UI.
    if let Err(message) = mt::reject_lever_conflicts(&tree, &changes) {
        return err_with_code(StatusCode::BAD_REQUEST, message, "lever_conflict");
    }
    let result = match req.values {
        Some(values) => {
            // Same databases the baseline read queried for `values`; on a serve
            // replica with no working copy the list is empty, so this is `None`
            // and predict takes the conservative path.
            let databases =
                OxyMetricTreeRunner::list_databases_sync(boundary.proj_ctx.workspace_manager());
            let dialect = mt::predict_dialect(&layer, &databases, &tree, &changes);
            oxy_airlayer_compat::metric_tree::predict_with_values(&tree, &changes, &values, dialect)
        }
        None => oxy_airlayer_compat::metric_tree::predict(&tree, &changes),
    };
    match result {
        Ok(res) => axum::Json(res).into_response(),
        Err(e) => err_with_code(StatusCode::BAD_REQUEST, e.to_string(), "predict_failed"),
    }
}

/// `GET .../metric-tree/time-dimensions` — valid time dims per view.
pub async fn get_time_dimensions(
    State(state): State<CustomAppsAgentState>,
    Path(project_id): Path<Uuid>,
    headers: HeaderMap,
) -> Response {
    let (_boundary, layer) = match boundary_with_layer(&headers, project_id, &state.runtime).await {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    axum::Json(time_dimensions_of(&layer)).into_response()
}

// ── Query-executing ops ──────────────────────────────────────────────────────

/// `POST .../metric-tree/explain` — period-over-period root cause.
pub async fn post_explain(
    Path(project_id): Path<Uuid>,
    uri: Uri,
    headers: HeaderMap,
    State(state): State<CustomAppsAgentState>,
    body: axum::body::Bytes,
) -> Response {
    use oxy_airlayer_compat::MetricTreeRunner as _;
    // Gate before cache read so a cached hit can't bypass authorization.
    let boundary = match enter_semantic_boundary(&headers, project_id, &state.runtime).await {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let key = String::from_utf8_lossy(&body).into_owned();
    if let Some(hit) = cache_lookup(&boundary, "mt-explain", &key, wants_refresh(uri.query())) {
        return hit;
    }
    let req: ExplainRequest = match parse_versioned_body(&body) {
        Ok(r) => r,
        Err(resp) => return resp,
    };
    let runner = runner_for(&boundary, &state.caches);
    let config = mt::explain_config(req.config);
    let result = tokio::time::timeout(
        EXPLAIN_TIMEOUT,
        runner.run_explain(
            req.target,
            req.time_dimension,
            (req.current_period.0, req.current_period.1),
            (req.previous_period.0, req.previous_period.1),
            // Population-wide: this surface has no segment scope of its own.
            vec![],
            config,
        ),
    )
    .await;
    match result {
        Ok(Ok(r)) => cache_store(&boundary, "mt-explain", &key, &r),
        Ok(Err(e)) => err_with_code(StatusCode::BAD_REQUEST, e.to_string(), "explain_failed"),
        Err(_) => err_with_code(
            StatusCode::GATEWAY_TIMEOUT,
            format!(
                "explain timed out after {}s — narrow the target measure",
                EXPLAIN_TIMEOUT.as_secs()
            ),
            "explain_timeout",
        ),
    }
}

/// `POST .../metric-tree/opportunity` — segment opportunity sizing.
pub async fn post_opportunity(
    Path(project_id): Path<Uuid>,
    uri: Uri,
    headers: HeaderMap,
    State(state): State<CustomAppsAgentState>,
    body: axum::body::Bytes,
) -> Response {
    use oxy_airlayer_compat::MetricTreeRunner as _;
    // Gate before cache read so a cached hit can't bypass authorization.
    let boundary = match enter_semantic_boundary(&headers, project_id, &state.runtime).await {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let key = String::from_utf8_lossy(&body).into_owned();
    if let Some(hit) = cache_lookup(&boundary, "mt-opp", &key, wants_refresh(uri.query())) {
        return hit;
    }
    let req: OpportunityRequest = match parse_versioned_body(&body) {
        Ok(r) => r,
        Err(resp) => return resp,
    };
    // This surface sizes across the population; only the world-model instance
    // panel scopes a scan, and it does not come through here. Refuse rather than
    // drop the scope on the floor — silently returning population numbers to a
    // caller that asked about one instance is worse than saying no.
    if req.instance.is_some() {
        return err_with_code(
            StatusCode::BAD_REQUEST,
            "instance-scoped opportunity sizing is not available on this endpoint".to_string(),
            "opportunity_instance_unsupported",
        );
    }
    let runner = runner_for(&boundary, &state.caches);
    match runner
        .run_opportunity(
            req.target,
            req.time_dimension,
            (req.period.0, req.period.1),
            req.statistic,
        )
        .await
    {
        Ok(r) => cache_store(&boundary, "mt-opp", &key, &r),
        Err(e) => err_with_code(StatusCode::BAD_REQUEST, e.to_string(), "opportunity_failed"),
    }
}

/// `POST .../metric-tree/distribution` — single-period distribution
/// (explain against an auto-derived immediately-prior baseline).
pub async fn post_distribution(
    Path(project_id): Path<Uuid>,
    uri: Uri,
    headers: HeaderMap,
    State(state): State<CustomAppsAgentState>,
    body: axum::body::Bytes,
) -> Response {
    use oxy_airlayer_compat::MetricTreeRunner as _;
    // Gate before cache read so a cached hit can't bypass authorization.
    let boundary = match enter_semantic_boundary(&headers, project_id, &state.runtime).await {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let key = String::from_utf8_lossy(&body).into_owned();
    if let Some(hit) = cache_lookup(&boundary, "mt-dist", &key, wants_refresh(uri.query())) {
        return hit;
    }
    let req: DistributionRequest = match parse_versioned_body(&body) {
        Ok(r) => r,
        Err(resp) => return resp,
    };
    let baseline = match mt::derive_baseline_period(&req.period.0, &req.period.1) {
        Some(b) => b,
        None => {
            return err_with_code(
                StatusCode::BAD_REQUEST,
                "invalid period dates (expected YYYY-MM-DD)",
                "invalid_period",
            );
        }
    };
    let runner = runner_for(&boundary, &state.caches);
    let result = tokio::time::timeout(
        EXPLAIN_TIMEOUT,
        runner.run_explain(
            req.target,
            req.time_dimension,
            (req.period.0.clone(), req.period.1.clone()),
            baseline,
            // Population-wide: this surface has no segment scope of its own.
            vec![],
            Default::default(),
        ),
    )
    .await;
    match result {
        Ok(Ok(r)) => cache_store(&boundary, "mt-dist", &key, &r),
        Ok(Err(e)) => err_with_code(
            StatusCode::BAD_REQUEST,
            e.to_string(),
            "distribution_failed",
        ),
        Err(_) => err_with_code(
            StatusCode::GATEWAY_TIMEOUT,
            format!(
                "distribution timed out after {}s",
                EXPLAIN_TIMEOUT.as_secs()
            ),
            "distribution_timeout",
        ),
    }
}

// ── Baseline (scenario simulation) ──────────────────────────────────────────

/// Resolve `req.instance` into an engine scope, `Response`-erroring instead
/// of `MetricTreeError`. Mirrors the workspace handler's inline scope
/// resolution in `oxy_api_metric_monitoring::metric_tree::post_baseline` — same
/// rule: an instance that cannot be resolved is an error, never a silently
/// dropped scope.
fn baseline_scope(
    layer: &oxy_airlayer_compat::SemanticLayer,
    req: &mt::BaselineRequest,
) -> Result<Vec<oxy_airlayer_compat::engine::query::QueryFilter>, Response> {
    baseline_scope_core(
        layer,
        req.instance
            .as_ref()
            .map(|i| (i.entity.as_str(), i.key.as_str())),
    )
    .map_err(|message| {
        err_with_code(
            StatusCode::NOT_FOUND,
            message,
            "baseline_instance_not_found",
        )
    })
}

/// Build the executor and run the baseline's per-view value and per-group fit
/// queries (see `mt::BASELINE_TIMEOUT`), off the async runtime. Split out of
/// [`post_baseline`] to stay under the file's function-length budget.
///
/// Unlike the other query-executing ops on this surface, this does not go
/// through `OxyMetricTreeRunner` — the fan-out `mt::baseline_reads` drives
/// isn't part of the `MetricTreeRunner` trait — so the executor is built
/// directly here, the same way the workspace handler's `post_baseline` does.
async fn run_baseline_query(
    boundary: &SemanticBoundary,
    layer: oxy_airlayer_compat::SemanticLayer,
    req: &mt::BaselineRequest,
    scope: Vec<oxy_airlayer_compat::engine::query::QueryFilter>,
) -> Result<mt::BaselineReads, Response> {
    let databases = OxyMetricTreeRunner::list_databases_sync(boundary.proj_ctx.workspace_manager());
    let engine = std::sync::Arc::new(
        oxy_airlayer_compat::SemanticEngine::from_semantic_layer(
            layer.clone(),
            oxy_airlayer_compat::DatasourceDialectMap::from_config_databases(&databases),
        )
        .map_err(|e| {
            err_with_code(
                StatusCode::INTERNAL_SERVER_ERROR,
                e.to_string(),
                "baseline_engine_build_failed",
            )
        })?,
    );
    let tree = oxy_airlayer_compat::metric_tree::build(&layer);
    // `build_query_executor` asks for the read-only capability: it needs the
    // workspace id, config and secrets, never the disk. Downgrading here is
    // what states that, rather than handing it a working copy it must not use.
    let workspace_manager = boundary.proj_ctx.workspace_manager().into_read_only();
    let user_id = boundary.user_id;
    let handle = tokio::runtime::Handle::current();
    // Read here: the executor builds its connectors on a blocking thread.
    let connect = oxy_workspace_runtime::connector::ConnectPolicy::new(
        oxy_workspace_runtime::write_hold::active(),
        boundary.proj_ctx.runtime_host().connect_ports(),
    );
    // This surface pins the layer to the compile-boundary tempdir and carries
    // no pre-aggregation cache of its own, so the short-circuit is off and the
    // other two fields are inert; `freshness` is stated anyway so a later
    // caller that DOES attach a cache inherits the read-surface posture.
    let preagg = RunnerPreagg {
        cache: None,
        renewal_threshold_secs: 120,
        freshness: RollupFreshness::ServeStale,
    };
    let roots = req.roots.clone();
    let period = req.period.clone();
    let time_dimension = req.time_dimension.clone();

    // Sentry hubs are per thread: carry the request's onto the blocking pool,
    // so a warehouse error or a panic in the baseline reads is captured under
    // the custom-app surface tag (`middlewares::sentry_surface`), not on the
    // pool thread's bare hub — this request entered the gate through
    // `enter_semantic_boundary`, and the tag lives on the hub it tagged.
    let hub = sentry::Hub::current();
    tokio::time::timeout(
        BASELINE_TIMEOUT,
        tokio::task::spawn_blocking(move || {
            sentry::Hub::run(hub, || {
                let executor = build_query_executor(
                    engine,
                    databases,
                    workspace_manager,
                    user_id,
                    // Customer-app requests carry no workspace role of their
                    // own to read through; Viewer matches `runner_for`'s
                    // read-only posture for this surface.
                    WorkspaceRole::Viewer,
                    handle,
                    preagg,
                    connect,
                );
                mt::baseline_reads(
                    &tree,
                    &layer,
                    &roots,
                    &time_dimension,
                    (period.0.as_str(), period.1.as_str()),
                    &scope,
                    executor,
                )
            })
        }),
    )
    .await
    .map_err(|_| {
        err_with_code(
            StatusCode::GATEWAY_TIMEOUT,
            format!(
                "baseline timed out after {}s — narrow the period or the scope",
                BASELINE_TIMEOUT.as_secs()
            ),
            "baseline_timeout",
        )
    })?
    .map_err(|e| {
        err_with_code(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("baseline task panicked: {e}"),
            "baseline_task_panicked",
        )
    })
}

/// Validate the request's lever roots against the tree, and resolve its
/// scope. Split out of [`post_baseline`] to stay under the file's
/// function-length budget now that the cache lookup/store adds to it.
fn validate_and_scope(
    layer: &oxy_airlayer_compat::SemanticLayer,
    tree: &oxy_airlayer_compat::engine::metric_tree::MetricTree,
    req: &mt::BaselineRequest,
) -> Result<Vec<oxy_airlayer_compat::engine::query::QueryFilter>, Response> {
    // Reject unknown levers up front: a typo must not read as "this measure
    // has no value", a completely different message in the UI.
    for root in &req.roots {
        if !tree.nodes.iter().any(|n| &n.id == root) {
            return Err(err_with_code(
                StatusCode::NOT_FOUND,
                format!("measure '{root}' not in tree"),
                "measure_not_found",
            ));
        }
    }
    baseline_scope(layer, req)
}

/// `POST .../metric-tree/baseline` — current values for the levers and
/// everything downstream of them.
pub async fn post_baseline(
    State(state): State<CustomAppsAgentState>,
    Path(project_id): Path<Uuid>,
    uri: Uri,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    // Gate before cache read so a cached hit can't bypass authorization.
    let boundary = match enter_semantic_boundary(&headers, project_id, &state.runtime).await {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let key = String::from_utf8_lossy(&body).into_owned();
    if let Some(hit) = cache_lookup(&boundary, "mt-baseline", &key, wants_refresh(uri.query())) {
        return hit;
    }
    let req: mt::BaselineRequest = match parse_versioned_body(&body) {
        Ok(r) => r,
        Err(resp) => return resp,
    };
    let layer = match load_layer(boundary.scan.clone()).await {
        Ok(l) => l,
        Err(resp) => return resp,
    };
    let tree = oxy_airlayer_compat::metric_tree::build(&layer);

    let scope = match validate_and_scope(&layer, &tree, &req) {
        Ok(s) => s,
        Err(resp) => return resp,
    };

    let reads = match run_baseline_query(&boundary, layer.clone(), &req, scope).await {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let failure = mt::baseline_failure(&reads);

    // Ask the engine WHY rather than inferring it from an empty map — an
    // executor error and an empty window need opposite fixes.
    let unvalued = mt::classify_unvalued(
        &tree,
        &req.roots,
        &reads.values,
        &reads.outcome,
        &reads.skipped,
    );

    let body = mt::BaselineResponse {
        values: reads.values,
        unvalued,
        resolved_period: req.period,
        baseline_note: mt::baseline_note(&reads.outcome, &req.time_dimension, &reads.skipped),
        fitted: reads.fitted,
    };

    // A warehouse that was down when this ran is not a fact about the
    // workspace, and caching it means `?refresh` is the only way back — every
    // sibling op on this router stores on `Ok` only. The failure still
    // *responds*, with its note; it just doesn't get remembered.
    if let Some(e) = failure {
        tracing::warn!(
            error = %e,
            project_id = %boundary.project_id(),
            "metric-tree baseline query failed; responding without caching"
        );
        return axum::Json(body).into_response();
    }

    cache_store(&boundary, "mt-baseline", &key, &body)
}
