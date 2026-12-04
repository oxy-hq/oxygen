//! Metric Tree API — tree structure and analysis ops over the semantic model.
//!
//! The tree is built per request from the workspace's semantic model, resolved
//! through the same scan source `execute_semantic_query` uses —
//! `resolve_query_scan_source` (through `resolve_scan`): the compile boundary first, the working copy
//! second. Every route here is `FleetOk`, so reading the working copy directly
//! is not an option: a stateless serve replica has none, and scanning the
//! missing directory failed every call with a flat 500 (oxy-hq/oxygen#878).
//!
//! The pure ops — tree, `sensitivity`, `predict` — need no database access.
//! The query-executing ops (`explain`, `opportunity`) run airlayer's
//! algorithms against a `QueryExecutor` bridged to Oxy's connector: airlayer
//! compiles each `QueryRequest` to SQL, and `run_via_agentic_connector`
//! executes it.

use std::sync::Arc;

use axum::extract::{Json, Path, Query};
use oxy_config::workspace_source::WorkspaceSource;
use uuid::Uuid;

use contracts_authz::WorkspaceRole;
use oxy_airlayer_compat::engine::metric_tree::MetricTree;
use oxy_airlayer_compat::engine::metric_tree_fit::apply_fitted_coefficients;
use oxy_airlayer_compat::engine::metric_tree_ops::{ExplainConfig, ExplainResult};
use oxy_auth::extractor::AuthenticatedUserExtractor;

use crate::metric_exec::{
    MetricTreeError, WithExecutors, baseline_scope_core, instance_scope_filters, load_layer_at,
    resolve_scan, runner, serve_stale,
};
use contracts_authz::workspace_role::EffectiveWorkspaceRole;
use oxy_app_core::preagg_cache_ctx::PreaggCacheCtx;
use oxy_workspace_request::MetricRunnerOptions;
use oxy_workspace_request::SemanticEngineCacheCtx;
use oxy_workspace_request::WithState;
use oxy_workspace_request::workspace_manager::WorkspaceManagerReadOnly;

/// Build the metric tree from an already-resolved scan.
fn load_tree_at(scan: &oxy_config::scan_dir::ScanDir) -> Result<MetricTree, MetricTreeError> {
    let layer = load_layer_at(scan)?;
    Ok(oxy_airlayer_compat::metric_tree::build(&layer))
}

// ── Pure ops: tree, sensitivity, predict ────────────────────────────────────

pub use crate::metric_exec::TreeQuery;

/// `GET .../semantic/metric-tree` — the full tree, or `?root=<id>` subtree.
pub async fn get_metric_tree(
    WithState(WorkspaceManagerReadOnly(workspace_manager), executors): WithExecutors<
        WorkspaceManagerReadOnly,
    >,
    Query(q): Query<TreeQuery>,
) -> Result<Json<MetricTree>, MetricTreeError> {
    let source = resolve_scan(&*executors, &*workspace_manager).await?;
    let tree = load_tree_at(&source.scan)?;
    match q.root {
        Some(root) => oxy_airlayer_compat::metric_tree::subtree(&tree, &root)
            .map(Json)
            .ok_or_else(|| MetricTreeError::NotFound(format!("measure '{root}' not in tree"))),
        None => Ok(Json(tree)),
    }
}

/// `GET .../semantic/metric-tree/{measure_id}/sensitivity` — ranked drivers.
pub async fn get_sensitivity(
    WithState(WorkspaceManagerReadOnly(workspace_manager), executors): WithExecutors<
        WorkspaceManagerReadOnly,
    >,
    Path((_workspace_id, measure_id)): Path<(Uuid, String)>,
) -> Result<Json<oxy_airlayer_compat::engine::metric_tree_ops::SensitivityResult>, MetricTreeError>
{
    let source = resolve_scan(&*executors, &*workspace_manager).await?;
    let tree = load_tree_at(&source.scan)?;
    oxy_airlayer_compat::metric_tree::sensitivity(&tree, &measure_id)
        .map(Json)
        .map_err(|e| MetricTreeError::Op(e.to_string()))
}

/// `POST .../semantic/metric-tree/predict` — propagate hypothetical deltas.
pub async fn post_predict(
    WithState(WorkspaceManagerReadOnly(workspace_manager), executors): WithExecutors<
        WorkspaceManagerReadOnly,
    >,
    Json(req): Json<PredictRequest>,
) -> Result<Json<oxy_airlayer_compat::engine::metric_tree_ops::PredictResult>, MetricTreeError> {
    let source = resolve_scan(&*executors, &*workspace_manager).await?;
    let layer = load_layer_at(&source.scan)?;
    let mut tree = oxy_airlayer_compat::metric_tree::build(&layer);
    // Before propagation: a fitted coefficient has to make the edge behave
    // exactly as a declared one would, or the forecast the user sees would
    // depend on where the number came from.
    apply_fitted_coefficients(&mut tree, &req.coefficients);
    let changes: Vec<(String, f64)> = req
        .changes
        .into_iter()
        .map(|c| (c.measure, c.delta))
        .collect();
    reject_lever_conflicts(&tree, &changes).map_err(MetricTreeError::BadRequest)?;
    match req.values {
        Some(values) => {
            let dialect = predict_dialect(&layer, &source.databases, &tree, &changes);
            oxy_airlayer_compat::metric_tree::predict_with_values(&tree, &changes, &values, dialect)
        }
        None => oxy_airlayer_compat::metric_tree::predict(&tree, &changes),
    }
    .map(Json)
    .map_err(|e| MetricTreeError::Op(e.to_string()))
}

// ── Executor bridge ─────────────────────────────────────────────────────────
//
// The executor closure that compiles airlayer `QueryRequest`s and runs them
// through Oxy's connector pool lives in `oxy-workspace-runtime`'s `metric_tree_runner`
// so both this HTTP handler and the agentic analytics tools route through the
// same code path. This surface reaches it through the metric-executor port's
// factories (`crate::metric_exec`, domain S3-2).

/// Soft cap on how long an explain call can run before the handler bails.
/// Explain can fire 50+ warehouse queries on rich schemas; the UI just
/// shows a spinner the whole time, so failing loud after the cap is
/// kinder than hanging indefinitely.
const EXPLAIN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(45);

/// `POST .../semantic/metric-tree/explain` — period-over-period root cause.
///
/// Goes through `OxyMetricTreeRunner::run_explain` so the HTTP path and
/// the agentic path apply the same dim-pruning policy (the runner strips
/// high-cardinality numeric dims before passing the layer to airlayer).
pub async fn post_explain(
    WithState(WorkspaceManagerReadOnly(workspace_manager), executors): WithExecutors<
        WorkspaceManagerReadOnly,
    >,
    AuthenticatedUserExtractor(user): AuthenticatedUserExtractor,
    EffectiveWorkspaceRole(role): EffectiveWorkspaceRole,
    preagg_ctx: PreaggCacheCtx,
    engine_cache: SemanticEngineCacheCtx,
    Json(req): Json<ExplainRequest>,
) -> Result<Json<ExplainResult>, MetricTreeError> {
    // `source` owns the materialised tempdir — it must outlive `runner`, which
    // re-parses the layer from `scan_path` once per run it performs (in the
    // async `snapshot_for_blocking`, not inside the blocking task).
    let source = resolve_scan(&*executors, &*workspace_manager).await?;
    let renewal_threshold_secs = preagg_ctx.renewal_threshold_secs_or(&*workspace_manager);
    // `source.source_revision` is what `source` actually READ, not the
    // request's pinned revision — those differ on a node that holds a working
    // copy and is pinned to a revision.
    let runner = runner(
        &*executors,
        workspace_manager,
        user.id,
        role,
        MetricRunnerOptions {
            scan: Some(source.scan.clone()),
            engine_cache: Some((engine_cache.cache.clone(), source.source_revision)),
            preagg: serve_stale(preagg_ctx.cache.clone(), renewal_threshold_secs),
        },
    );
    let config = explain_config(req.config);

    let result = tokio::time::timeout(
        EXPLAIN_TIMEOUT,
        runner.run_explain(
            req.target,
            req.time_dimension,
            (req.current_period.0, req.current_period.1),
            (req.previous_period.0, req.previous_period.1),
            vec![],
            config,
        ),
    )
    .await
    .map_err(|_| {
        MetricTreeError::Op(format!(
            "explain timed out after {}s — consider narrowing the target measure or filtering dims",
            EXPLAIN_TIMEOUT.as_secs()
        ))
    })?
    .map_err(|e| MetricTreeError::Op(e.to_string()))?;

    Ok(Json(result))
}

/// Resolve an [`OpportunityRequest`]'s optional instance into the engine scope.
///
/// No instance → an empty scope, i.e. size the whole population.
///
/// An instance that cannot be resolved is an error rather than an ignored
/// scope: silently sizing the population under a request that asked for one
/// instance is how a panel ends up reporting company-wide numbers under an
/// instance header.
fn opportunity_scope(
    layer: &oxy_airlayer_compat::SemanticLayer,
    req: &OpportunityRequest,
) -> Result<Vec<oxy_airlayer_compat::engine::query::QueryFilter>, MetricTreeError> {
    let Some(instance) = req.instance.as_ref() else {
        return Ok(Vec::new());
    };
    instance_scope_filters(layer, &instance.entity, &instance.key).ok_or_else(|| {
        MetricTreeError::NotFound(format!(
            "cannot scope '{}' to '{}': no entity named '{}' in the semantic model",
            req.target, instance.key, instance.entity
        ))
    })
}

/// `POST .../semantic/metric-tree/opportunity` — segment opportunity sizing.
pub async fn post_opportunity(
    WithState(WorkspaceManagerReadOnly(workspace_manager), executors): WithExecutors<
        WorkspaceManagerReadOnly,
    >,
    AuthenticatedUserExtractor(user): AuthenticatedUserExtractor,
    EffectiveWorkspaceRole(role): EffectiveWorkspaceRole,
    preagg_ctx: PreaggCacheCtx,
    Json(req): Json<OpportunityRequest>,
) -> Result<Json<OpportunityResponse>, MetricTreeError> {
    // `source` owns the materialised tempdir; hold it until the layer below is
    // parsed. Nothing inside the blocking task reads it — the executor derives
    // its own (different) pre-aggregation cache root from the workspace manager.
    let source = resolve_scan(&*executors, &*workspace_manager).await?;
    let mut layer = load_layer_at(&source.scan)?;
    // Order is load-bearing. The tree is built from the clean layer: the
    // dispersion measure below is a pass-through, and pass-throughs read as
    // composite nodes, so a tree built after it would sprout an internal
    // `__opp_stddev__…` node into the world-model graph. The engine, by
    // contrast, must be built from the augmented layer — it resolves measure
    // names against its own copy, and would reject a measure it had never seen.
    let tree = oxy_airlayer_compat::metric_tree::build(&layer);
    oxy_airlayer_compat::engine::metric_tree_ops::augment_layer_for_opportunity(
        &mut layer,
        &req.target,
    );
    let scope = opportunity_scope(&layer, &req)?;
    // Resolved here because `layer` and `req` are both moved into the blocking
    // task below. Read from the augmented layer deliberately, but this is not
    // shadow-proof: `augment_layer_for_opportunity` also installs a
    // `MeasureType::Count` companion (`__opp_n__<measure>`) when the target
    // carries `.filters`, and `count_measure_id` — like the engine's own
    // `discover_count_measure` — takes the FIRST `Count` measure on the view.
    // On a view with a natural `count` measure, that one is declared first and
    // wins, so the synthetic companion never shows up here. On a view with NO
    // natural count measure, the synthetic companion becomes the only `Count`
    // found and gets reported as the denominator — naming a measure that
    // doesn't exist on the layer the analyst actually sees.
    let denominator = req
        .target
        .split_once('.')
        .and_then(|(view, _)| count_measure_id(&layer, view));
    let databases = source.databases.clone();
    // Off the same `databases` the executor below queries, so the values its
    // downstream predict reads and the dialect it judges them by agree.
    let dialect =
        oxy_airlayer_compat::predict_dialect(&layer, &databases, &tree, &[req.target.as_str()]);
    // The executor's engine is not cached, and deliberately:
    // `augment_layer_for_opportunity` above rewrote `layer` for this request's
    // target, so it is unique to the request and shares nothing with the
    // workspace's. The factory builds it from `layer` on the blocking thread.
    // A read surface: an opportunity sizing is a display of the data, so a
    // rollup a cycle behind beats a warehouse scan.
    let preagg = serve_stale(
        preagg_ctx.cache.clone(),
        preagg_ctx.renewal_threshold_secs_or(&*workspace_manager),
    );
    // Made here: the executor builds its connectors on a blocking thread, and
    // the factory reads the preview hold and the runtime handle on this task.
    let factory = executors.query_executor_factory(workspace_manager, user.id, role, preagg);

    let result = tokio::task::spawn_blocking(move || {
        let executor = factory(&layer, databases).map_err(MetricTreeError::Op)?;
        oxy_airlayer_compat::engine::metric_tree_ops::opportunity(
            &tree,
            &layer,
            &req.target,
            &req.time_dimension,
            (req.period.0.as_str(), req.period.1.as_str()),
            &scope,
            req.statistic,
            OPPORTUNITY_MIN_SUPPORT,
            dialect,
            &executor,
        )
        .map_err(|e| MetricTreeError::Op(e.to_string()))
    })
    .await
    .map_err(|e| MetricTreeError::Op(format!("opportunity task panicked: {e}")))??;

    // Only "rows" mode divides by the count to form rates; reporting a
    // denominator for a scan that never used one would invite the reader to
    // read `current_value` as a rate when it is a raw measure value.
    let rate_denominator = (result.weight_basis == "rows")
        .then_some(denominator)
        .flatten();
    Ok(Json(OpportunityResponse {
        result,
        rate_denominator,
    }))
}

// ── Baseline (scenario simulation) ──────────────────────────────────────────

// The baseline budget (`BASELINE_TIMEOUT`, its headroom, the query budget and
// the shared deadline) lives beside the executor that spends it, in
// `metric_tree_baseline`.
use oxy_metric_monitoring::metric_tree_baseline::BASELINE_TIMEOUT;

// The domain half — request/response shapes, the baseline reads and notes,
// the unvalued diff — lives in `oxy-metric-monitoring` (lowered with the
// projection); re-exported so every `metric_tree::` path holds.
pub use oxy_metric_monitoring::metric_tree_scenario::{
    BaselineInstance, BaselineReads, BaselineRequest, BaselineResponse, DistributionRequest,
    DrillRequest, DrillResponse, ExplainConfigOverride, ExplainRequest, OPPORTUNITY_MIN_SUPPORT,
    OpportunityInstance, OpportunityRequest, OpportunityResponse, PredictChange, PredictRequest,
    TimeDimensionsResponse, UnvaluedNode, UnvaluedReason, baseline_failure, baseline_note,
    baseline_reads, classify_unvalued, count_measure_id, derive_baseline_period, explain_config,
    predict_dialect, reject_lever_conflicts, target_supports_rate_basis, time_dimensions_of,
};

/// Resolve a [`BaselineRequest`]'s optional instance into the engine scope.
///
/// Mirrors [`opportunity_scope`]: no instance → an empty scope, i.e. value
/// the whole population. An instance that cannot be resolved is an error
/// rather than an ignored scope — silently valuing the whole population
/// under a request that named one instance is how a panel reports
/// company-wide numbers under an instance header.
fn baseline_scope(
    layer: &oxy_airlayer_compat::SemanticLayer,
    req: &BaselineRequest,
) -> Result<Vec<oxy_airlayer_compat::engine::query::QueryFilter>, MetricTreeError> {
    baseline_scope_core(
        layer,
        req.instance
            .as_ref()
            .map(|i| (i.entity.as_str(), i.key.as_str())),
    )
    .map_err(MetricTreeError::NotFound)
}

/// What [`run_baseline_query`] reads with: the layer, the workspace's
/// databases from the same resolved scan, and the instance scope.
struct BaselineInputs {
    layer: oxy_airlayer_compat::SemanticLayer,
    databases: Vec<oxy_airlayer_compat::DatabaseConfig>,
    scope: Vec<oxy_airlayer_compat::engine::query::QueryFilter>,
}

/// Build the executor and run the baseline's per-view value and per-group fit
/// queries (see [`BASELINE_TIMEOUT`]), off the async runtime. Split out of
/// [`post_baseline`] to stay under the file's function-length budget —
/// mirrors the projects/ twin's `run_baseline_query`.
///
/// Unlike [`post_opportunity`], this does not go through
/// `OxyMetricTreeRunner` — the fan-out `baseline_reads` drives isn't part of
/// the `MetricTreeRunner` trait — so the executor is built directly here.
#[allow(clippy::too_many_arguments)]
async fn run_baseline_query(
    WithState(workspace_manager, executors): WithExecutors<Arc<dyn WorkspaceSource>>,
    user_id: Uuid,
    role: WorkspaceRole,
    preagg_ctx: PreaggCacheCtx,
    inputs: BaselineInputs,
    req: &BaselineRequest,
) -> Result<BaselineReads, MetricTreeError> {
    let BaselineInputs {
        layer,
        databases,
        scope,
    } = inputs;
    let tree = oxy_airlayer_compat::metric_tree::build(&layer);
    // A read surface, same as `post_opportunity` above: a baseline is a
    // display of the data, so a rollup a cycle behind beats a warehouse
    // scan across every root in the batch.
    let preagg = serve_stale(
        preagg_ctx.cache.clone(),
        preagg_ctx.renewal_threshold_secs_or(&*workspace_manager),
    );
    // Made here: the executor builds its connectors on a blocking thread.
    let factory = executors.query_executor_factory(workspace_manager, user_id, role, preagg);
    let roots = req.roots.clone();
    let period = req.period.clone();
    let time_dimension = req.time_dimension.clone();

    tokio::time::timeout(
        BASELINE_TIMEOUT,
        tokio::task::spawn_blocking(move || {
            // The engine is built from the request's layer, inside the factory.
            let executor = factory(&layer, databases)?;
            Ok::<_, String>(baseline_reads(
                &tree,
                &layer,
                &roots,
                &time_dimension,
                (period.0.as_str(), period.1.as_str()),
                &scope,
                executor,
            ))
        }),
    )
    .await
    .map_err(|_| {
        MetricTreeError::Op(format!(
            "baseline timed out after {}s — consider narrowing the period or the scope",
            BASELINE_TIMEOUT.as_secs()
        ))
    })?
    .map_err(|e| MetricTreeError::Op(format!("baseline task panicked: {e}")))?
    .map_err(MetricTreeError::Op)
}

/// `POST .../semantic/metric-tree/baseline` — current values for the levers
/// and everything downstream of them.
pub async fn post_baseline(
    WithState(WorkspaceManagerReadOnly(workspace_manager), executors): WithExecutors<
        WorkspaceManagerReadOnly,
    >,
    AuthenticatedUserExtractor(user): AuthenticatedUserExtractor,
    EffectiveWorkspaceRole(role): EffectiveWorkspaceRole,
    preagg_ctx: PreaggCacheCtx,
    Json(req): Json<BaselineRequest>,
) -> Result<Json<BaselineResponse>, MetricTreeError> {
    let source = resolve_scan(&*executors, &*workspace_manager).await?;
    let layer = load_layer_at(&source.scan)?;
    let tree = oxy_airlayer_compat::metric_tree::build(&layer);

    // Reject unknown levers up front: a typo must not read as "this measure
    // has no value", which is a completely different message in the UI.
    for root in &req.roots {
        if !tree.nodes.iter().any(|n| &n.id == root) {
            return Err(MetricTreeError::NotFound(format!(
                "measure '{root}' not in tree"
            )));
        }
    }

    let scope = baseline_scope(&layer, &req)?;

    let reads = run_baseline_query(
        WithState(workspace_manager, executors),
        user.id,
        role,
        preagg_ctx,
        BaselineInputs {
            layer: layer.clone(),
            databases: source.databases.clone(),
            scope,
        },
        &req,
    )
    .await?;

    // Ask the engine WHY rather than inferring it from an empty map: an
    // executor error and an empty window are opposite problems with opposite
    // fixes, and guessing produced a message that told users the wrong one.
    let unvalued = classify_unvalued(
        &tree,
        &req.roots,
        &reads.values,
        &reads.outcome,
        &reads.skipped,
    );

    Ok(Json(BaselineResponse {
        values: reads.values,
        unvalued,
        resolved_period: req.period,
        baseline_note: baseline_note(&reads.outcome, &req.time_dimension, &reads.skipped),
        fitted: reads.fitted,
    }))
}

/// Resolve a [`DrillRequest`]'s optional instance into the engine scope.
///
/// Mirrors [`opportunity_scope`] against `DrillRequest`: no instance → an empty
/// scope (drill the whole population); an instance that cannot be resolved is an
/// error rather than a silently-ignored scope.
fn opportunity_scope_from_drill(
    layer: &oxy_airlayer_compat::SemanticLayer,
    req: &DrillRequest,
) -> Result<Vec<oxy_airlayer_compat::engine::query::QueryFilter>, MetricTreeError> {
    let Some(instance) = req.instance.as_ref() else {
        return Ok(Vec::new());
    };
    instance_scope_filters(layer, &instance.entity, &instance.key).ok_or_else(|| {
        MetricTreeError::NotFound(format!(
            "cannot scope '{}' to '{}': no entity named '{}' in the semantic model",
            req.target, instance.key, instance.entity
        ))
    })
}

/// `POST .../semantic/metric-tree/drill` — recursive gap decomposition.
///
/// Mirrors [`post_opportunity`] with three deltas: the augmented layer is shared
/// via `Arc<RwLock<>>`, the executor rebuilds its engine per query from that
/// shared layer (so the drill's mid-recursion synthetic measures compile), and
/// it calls `opportunity_drill` instead of `opportunity`.
pub async fn post_opportunity_drill(
    WithState(WorkspaceManagerReadOnly(workspace_manager), executors): WithExecutors<
        WorkspaceManagerReadOnly,
    >,
    AuthenticatedUserExtractor(user): AuthenticatedUserExtractor,
    EffectiveWorkspaceRole(role): EffectiveWorkspaceRole,
    preagg_ctx: PreaggCacheCtx,
    Json(req): Json<DrillRequest>,
) -> Result<Json<DrillResponse>, MetricTreeError> {
    // `source` owns the materialised tempdir; hold it until the layer below is
    // parsed. Nothing inside the blocking task reads it — the executor derives
    // its own (different) pre-aggregation cache root from the workspace manager.
    let source = resolve_scan(&*executors, &*workspace_manager).await?;
    let mut clean_layer = load_layer_at(&source.scan)?;
    // Tree from the CLEAN layer (same reason as post_opportunity: augmentation
    // adds pass-through measures that would sprout graph nodes).
    let tree = oxy_airlayer_compat::metric_tree::build(&clean_layer);
    // Augment the ROOT target before sharing — the drill's children augment
    // themselves via dimension_candidates.
    oxy_airlayer_compat::engine::metric_tree_ops::augment_layer_for_opportunity(
        &mut clean_layer,
        &req.target,
    );
    // opportunity_scope + denominator read from the augmented layer, same as
    // post_opportunity.
    let scope = opportunity_scope_from_drill(&clean_layer, &req)?;
    let denominator = req
        .target
        .split_once('.')
        .and_then(|(view, _)| count_measure_id(&clean_layer, view));
    // Read the target's rate-basis eligibility before the layer is moved into
    // the Arc, so the response can gate the rate denominator on rows mode
    // (sum, or an eligible additive composite).
    let target_supports_rate_basis = target_supports_rate_basis(&clean_layer, &req.target);

    let databases = source.databases.clone();
    let dialects = oxy_airlayer_compat::DatasourceDialectMap::from_config_databases(&databases);
    let shared: oxy_airlayer_compat::engine::metric_tree_ops::SharedLayer =
        std::sync::Arc::new(std::sync::RwLock::new(clean_layer));
    // A read surface: an opportunity sizing is a display of the data, so a
    // rollup a cycle behind beats a warehouse scan.
    let preagg = serve_stale(
        preagg_ctx.cache.clone(),
        preagg_ctx.renewal_threshold_secs_or(&*workspace_manager),
    );
    // Made here: the executor builds its connectors on a blocking thread.
    let factory = executors.drill_executor_factory(workspace_manager, user.id, role, preagg);
    let default_config = oxy_airlayer_compat::engine::metric_tree_ops::DrillConfig::default();
    let config = oxy_airlayer_compat::engine::metric_tree_ops::DrillConfig {
        max_depth: req.max_depth.unwrap_or(default_config.max_depth),
        alpha: req.alpha.unwrap_or(default_config.alpha),
        root: req.root.clone(),
        ..default_config
    };

    let shared_for_exec = shared.clone();
    let result = tokio::task::spawn_blocking(move || {
        let executor = factory(shared_for_exec, dialects, databases);
        oxy_airlayer_compat::engine::metric_tree_ops::opportunity_drill(
            &tree,
            &shared,
            &req.target,
            &req.time_dimension,
            (req.period.0.as_str(), req.period.1.as_str()),
            &scope,
            &config,
            req.statistic,
            OPPORTUNITY_MIN_SUPPORT,
            &executor,
        )
    })
    .await
    .map_err(|e| MetricTreeError::Op(format!("drill task panicked: {e}")))?
    .map_err(|e| MetricTreeError::Op(e.to_string()))?;

    // A rate denominator only makes sense when the drill actually formed per-unit
    // rates — i.e. rows mode, which airlayer gates to a `supports_rate_basis`
    // target (a sum, or an eligible additive composite). `opportunity_drill`
    // returns `Some` for any additive root (its dimensions are populated in
    // value_share/equal mode too), so gating on `Some` alone would mislabel a raw
    // value as a rate. Require BOTH a result and a rate-basis target, mirroring
    // `post_opportunity`'s `weight_basis == "rows"` gate.
    let rate_denominator = result
        .as_ref()
        .filter(|_| target_supports_rate_basis)
        .and(denominator);
    Ok(Json(DrillResponse {
        result,
        rate_denominator,
    }))
}

/// `GET .../semantic/metric-tree/time-dimensions` — list valid time
/// dimensions per view. Lets clients (the metric-tree UI in particular)
/// drop hardcoded curated maps and discover what's actually queryable.
pub async fn get_time_dimensions(
    WithState(WorkspaceManagerReadOnly(workspace_manager), executors): WithExecutors<
        WorkspaceManagerReadOnly,
    >,
) -> Result<Json<TimeDimensionsResponse>, MetricTreeError> {
    let source = resolve_scan(&*executors, &*workspace_manager).await?;
    let layer = load_layer_at(&source.scan)?;
    Ok(Json(time_dimensions_of(&layer)))
}

/// `POST .../semantic/metric-tree/distribution` — distribution view of a
/// measure. Returns an `ExplainResult`-shaped payload (so the same client
/// renderers work), but with the baseline auto-derived as the equal-length
/// window immediately before `period`. Callers only specify the period of
/// interest; ignore the delta fields when rendering a pure distribution.
pub async fn post_distribution(
    WithState(WorkspaceManagerReadOnly(workspace_manager), executors): WithExecutors<
        WorkspaceManagerReadOnly,
    >,
    AuthenticatedUserExtractor(user): AuthenticatedUserExtractor,
    EffectiveWorkspaceRole(role): EffectiveWorkspaceRole,
    preagg_ctx: PreaggCacheCtx,
    engine_cache: SemanticEngineCacheCtx,
    Json(req): Json<DistributionRequest>,
) -> Result<Json<ExplainResult>, MetricTreeError> {
    let baseline = derive_baseline_period(&req.period.0, &req.period.1)
        .ok_or_else(|| MetricTreeError::Op("invalid period dates (expected YYYY-MM-DD)".into()))?;

    // `source` owns the materialised tempdir; keep it alive for the whole run.
    let source = resolve_scan(&*executors, &*workspace_manager).await?;
    let renewal_threshold_secs = preagg_ctx.renewal_threshold_secs_or(&*workspace_manager);
    // `source.source_revision` is what `source` actually READ, not the
    // request's pinned revision — those differ on a node that holds a working
    // copy and is pinned to a revision.
    let runner = runner(
        &*executors,
        workspace_manager,
        user.id,
        role,
        MetricRunnerOptions {
            scan: Some(source.scan.clone()),
            engine_cache: Some((engine_cache.cache.clone(), source.source_revision)),
            preagg: serve_stale(preagg_ctx.cache.clone(), renewal_threshold_secs),
        },
    );
    let config = ExplainConfig::default();

    let result = tokio::time::timeout(
        EXPLAIN_TIMEOUT,
        runner.run_explain(
            req.target,
            req.time_dimension,
            (req.period.0.clone(), req.period.1.clone()),
            baseline,
            vec![],
            config,
        ),
    )
    .await
    .map_err(|_| {
        MetricTreeError::Op(format!(
            "distribution timed out after {}s — try narrowing the target measure",
            EXPLAIN_TIMEOUT.as_secs()
        ))
    })?
    .map_err(|e| MetricTreeError::Op(e.to_string()))?;

    Ok(Json(result))
}

#[cfg(test)]
mod tests {

    /// The handler source, excluding this test module — which necessarily
    /// names the very symbols the tests below assert are absent.
    fn handler_src() -> &'static str {
        include_str!("metric_tree.rs")
            .split("\n#[cfg(test)]")
            .next()
            .expect("source splits on its own test-module attribute")
    }

    /// The handlers must resolve their scan root through the compile boundary,
    /// never from the workspace working copy — a stateless serve replica has
    /// none, and reading it there 500'd every metric-tree call on every
    /// workspace (oxy-hq/oxygen#878). `load_layer_sync` is gone, but
    /// `config_manager.semantics_scan_path()` is still one autocomplete away,
    /// and it compiles fine — it just fails in cloud. So guard the shape, in
    /// the spirit of `crates/guards/tests/integration/authz_boundaries.rs`.
    #[test]
    fn handlers_never_scan_the_working_copy() {
        // The scan resolution these handlers call (`resolve_scan`) lives in the
        // shared core in `oxy-workspace-runtime` (`oxy-app`'s until
        // 2026-11-22), so the guard reads it too.
        let core = include_str!("../../workspace-runtime/src/metric_tree_exec.rs");
        assert!(
            !core.contains("semantics_scan_path"),
            "workspace-runtime/src/metric_tree_exec.rs must resolve the scan root via \
             resolve_query_scan_source (compile boundary first)"
        );
        // Since domain S3-2 the handlers reach it through the metric-executor
        // port: this crate's wrapper and `oxy-server`'s adapter, which calls
        // `resolve_query_scan_source`. The guard follows the call down.
        for (name, src) in [
            ("metric_exec.rs", include_str!("metric_exec.rs")),
            (
                "server/src/workspace_metric_executors.rs",
                include_str!("../../server/src/workspace_metric_executors.rs"),
            ),
        ] {
            assert!(
                !src.contains("semantics_scan_path"),
                "{name} must resolve the scan root via resolve_query_scan_source \
                 (compile boundary first)"
            );
        }
        assert!(
            include_str!("../../server/src/workspace_metric_executors.rs")
                .contains("resolve_query_scan_source"),
            "the metric-executor adapter must resolve the scan through \
             resolve_query_scan_source"
        );
        assert!(
            !handler_src().contains("semantics_scan_path"),
            "metric_tree.rs must resolve its scan root via resolve_query_scan_source \
             (compile boundary first), not config_manager.semantics_scan_path()"
        );
    }

    #[test]
    fn both_baseline_surfaces_take_the_budget_from_one_place() {
        // `metric_tree_projection` carried its own `BASELINE_TIMEOUT / 2`. Two
        // handlers hitting the same warehouse with two silently diverging
        // deadlines is exactly what `BASELINE_TIMEOUT` was made `pub(crate)` to
        // prevent, and the fraction escaped that rule by being written out
        // longhand at each call site.
        //
        // Comment lines are skipped, or this gate matches the very prose above
        // that explains why the fraction is gone — the same trap
        // `authz::shared_db_registry` documents. A gate that counts prose is a
        // gate that fires for the wrong reason.
        for (name, src) in [
            ("metric_tree.rs", include_str!("metric_tree.rs")),
            (
                "metric_tree_projection.rs",
                include_str!("metric_tree_projection.rs"),
            ),
            // The projection core, which the customer-app twin shares, spends
            // it too (`run_projection_query`). It lived in workspace-runtime's
            // `metric_tree_exec` until depth E9c, and the guard followed it.
            (
                "metric-monitoring/src/metric_tree_projection_run.rs",
                include_str!("../../metric-monitoring/src/metric_tree_projection_run.rs"),
            ),
            // The domain halves spend the same budget (`baseline_reads`, the
            // projection's per-view read), so the guard follows them down.
            (
                "metric-monitoring/src/metric_tree_scenario.rs",
                include_str!("../../metric-monitoring/src/metric_tree_scenario.rs"),
            ),
            (
                "metric-monitoring/src/metric_tree_projection.rs",
                include_str!("../../metric-monitoring/src/metric_tree_projection.rs"),
            ),
        ] {
            let offender = src
                .split("\n#[cfg(test)]")
                .next()
                .expect("source splits on its own test-module attribute")
                .lines()
                .find(|l| !l.trim_start().starts_with("//") && l.contains("BASELINE_TIMEOUT /"));
            assert_eq!(
                offender, None,
                "{name} re-derives the baseline query budget as a fraction of \
                 BASELINE_TIMEOUT at the call site. It is BASELINE_QUERY_BUDGET, \
                 reached through baseline_query_deadline(), so the two baseline \
                 surfaces cannot be tuned apart."
            );
        }
    }
}
