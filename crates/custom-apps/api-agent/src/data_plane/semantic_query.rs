//! `POST /api/projects/{project_id}/semantic-query` — semantic-model
//! proxy for custom-app bundles.
//!
//! Bundle authors stop hand-rolling raw SQL against view-defined
//! measures. Instead they reference the topic + dimensions + measures
//! and let airlayer compile to dialect-specific SQL. When the data
//! team refactors the SQL behind a measure, the bundle picks up the
//! change without an edit.
//!
//! Pipeline:
//!   1. Shared custom-app gates (auth → origin → workspace → org).
//!   2. Versioned body parse (`v: 1` honored; absent = v1 backcompat).
//!   3. Airlayer compile via `oxy_airlayer_compat::query::resolve_and_compile` —
//!      same code path the IDE's `/semantic/compile` uses, so bundles
//!      stay in lockstep with what the rest of oxy renders.
//!   4. Execute through the same connector layer as `/query` (row cap,
//!      typed-stream conversion).
//!
//! Body shape matches `oxy_airlayer_compat::query::SemanticQueryConfig`:
//! `{ topic, dimensions[], measures[], filters[], time_dimensions[],
//!    orders[], limit?, offset? }`. We deliberately reuse the existing
//! type rather than declare a parallel one — keeping the bundle's
//! semantic-query shape identical to the IDE's prevents the surface
//! from drifting.

use std::sync::Arc;

use agentic_connector::{ConnectorError, DatabaseConnector};
use axum::extract::{Path, Query as AxumQuery, State};
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::Response;
use oxy_airlayer_compat::query::compile::{CompiledQuery, PreaggContext, PreaggSource};
use oxy_airlayer_compat::query::config::SemanticQueryConfig;
use oxy_airlayer_compat::{DatabaseConfig, SemanticLayer};
use oxy_config::scan_dir::ScanDir;
use oxy_surface_core::operating_graph::binding::ScopeError;
use oxy_surface_core::operating_graph::reach::Reach;
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use tracing::{error, instrument, warn};
use utoipa::ToSchema;
use uuid::Uuid;

use super::admitted::{Admitted, ResultKey, connector_for};
use super::query::{QueryResponse, json_body, json_objects_to_table};
use super::rollup_source::redact_parquet_sources;
use crate::CustomAppsAgentState;
use crate::custom_apps_gates::check_custom_app_read_gates;
use crate::ports::{AgentContext, Flight};
use agentic_connector::typed_rows::typed_stream_to_json_objects;
use oxy_shared::pin_scope::scope_for;
// `{ message, code? }`, the envelope this endpoint has always answered errors in.
use oxy_workspace_request::custom_app_http::{
    err, err_with_code, parse_versioned_body, wants_refresh,
};

const MAX_ROWS: usize = 10_000;

#[derive(Debug, Deserialize, Default)]
pub struct DebugQuery {
    /// When `1`, response includes the compiled SQL string. Off by
    /// default so production responses don't leak warehouse SQL
    /// shape to the browser (compile output may include column
    /// expressions that an operator hasn't seen). Bundle authors
    /// flip this on while debugging. When a rollup answered, the SQL
    /// is the rollup's re-aggregation. Either way its
    /// `read_parquet(...)` arguments are redacted — see
    /// `redact_parquet_sources`; that also applies to the warehouse
    /// path, whose compiled SQL can legitimately contain one when the
    /// view is backed by DuckDB or airhouse.
    #[serde(default)]
    debug: Option<u8>,
}

/// Customer-app `/semantic-query` response. Extends `QueryResponse`
/// with an optional `sql` field that's only populated when
/// `?debug=1` is passed.
/// Named explicitly for the same reason `data.rs`'s enum is: two types share
/// this Rust ident, and a component name is derived from the ident.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = SemanticQueryResult)]
pub struct SemanticQueryResponse {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<JsonValue>>,
    pub truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sql: Option<String>,
}

/// Query the semantic layer: measures and dimensions rather than SQL.
///
/// The body is `SemanticQueryConfig` from `agentic-semantic`, whose filter
/// operators are a tagged enum and are the part nobody guesses right. They are
/// spelled out in the example below and are, in full: `eq`, `neq`, `gt`, `gte`,
/// `lt`, `lte`, `in`, `not_in`, `in_date_range`, `not_in_date_range`,
/// `contains`, `not_contains`, `starts_with`, `ends_with`, `set`, `not_set`.
///
/// **Documented by EXAMPLE, not by schema, and deliberately.** The body type
/// lives in `crates/agentic/semantic` — a domain crate — and deriving
/// `ToSchema` across it would put utoipa, a transport concern, into the
/// domain layer and then into everything that depends on it, for eight nested
/// types. An example is also the more useful artefact for the caller this
/// endpoint is documented for: it is copy-and-edit rather than assemble-from-
/// grammar. The cost is that the example can drift from the type, which a
/// schema could not — if you change `SemanticQueryConfig`, change this too.
///
/// `?debug=1` adds the compiled `sql` to the response. Off by default so a
/// production response does not leak warehouse SQL shape.
#[utoipa::path(
    method(post),
    path = "/projects/{project_id}/semantic-query",
    params(
        ("project_id" = Uuid, Path, description = "Project UUID"),
        ("debug" = Option<u8>, Query, description = "`1` adds the compiled SQL to the response")
    ),
    request_body(
        content = Object,
        description = "SemanticQueryConfig — `topic` plus any of `measures`, `dimensions`, `time_dimensions`, `filters`, `orders`, `limit`, `offset`",
        example = json!({
            "topic": "orders",
            "measures": ["orders.count", "orders.revenue"],
            "dimensions": ["orders.status"],
            "time_dimensions": [{"dimension": "orders.created_at", "granularity": "day"}],
            "filters": [{"field": "orders.status", "op": "in", "values": ["paid", "shipped"]}],
            "orders": [{"field": "orders.revenue", "direction": "desc"}],
            "limit": 100
        })
    ),
    responses(
        (status = OK, description = "Columnar result set; `sql` present only with `?debug=1`", body = SemanticQueryResponse, content_type = "application/json"),
        (status = BAD_REQUEST, description = "Body failed validation, or the topic/measure does not exist in the semantic layer"),
        (status = FORBIDDEN, description = "Origin check or org membership failed")
    ),
    security(
        ("BearerAuth" = [])
    )
)]
#[instrument(skip_all, fields(project_id = %project_id))]
pub async fn run_semantic_query(
    Path(project_id): Path<Uuid>,
    AxumQuery(debug): AxumQuery<DebugQuery>,
    State(state): State<CustomAppsAgentState>,
    uri: Uri,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    // 1. Shared gates.
    let gate = match check_custom_app_read_gates(&headers, project_id).await {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    let admitted = Admitted::new(state, gate, project_id);
    let opts = SemanticOpts {
        include_sql: matches!(debug.debug, Some(1)),
        refresh: wants_refresh(uri.query()),
    };
    answer_semantic(&admitted, &body, opts).await
}

/// What the single endpoint reads off its query string. A `/boot` item has
/// neither: no `?debug`, no `?refresh`.
#[derive(Clone, Copy, Default)]
pub(crate) struct SemanticOpts {
    /// `?debug=1`: answer with the compiled `sql` too.
    pub(crate) include_sql: bool,
    /// `?refresh`: skip the result cache's read and wait (the answer is
    /// still stored).
    pub(crate) refresh: bool,
}

/// `/semantic-query`'s answer to `body` for a request the gate already
/// admitted: exactly the response the endpoint gives, success or error.
/// `/boot` runs each of its `semantic` items through here, so an item and the
/// single request share every rule below and, for the same body text, the
/// same cache entry.
pub(crate) async fn answer_semantic(
    admitted: &Admitted,
    body: &[u8],
    opts: SemanticOpts,
) -> Response {
    match semantic_answer(admitted, body, opts).await {
        Ok(answer) | Err(answer) => answer,
    }
}

async fn semantic_answer(
    admitted: &Admitted,
    body: &[u8],
    opts: SemanticOpts,
) -> Result<Response, Response> {
    // 2. Parse versioned body.
    let mut req: SemanticQueryConfig = parse_versioned_body(body)?;
    // 2b. `scope: "reach"`, decided per viewer and folded into the cache key
    //     below, so two viewers with different reach never share an entry.
    let viewer_reach = match requested_scope(body)? {
        Some(app) => Some(admitted.reach(app).await),
        None => None,
    };

    // 3. Body validation. The compile step would also reject these
    //    but we want sharper error codes the SDK can pattern-match.
    validate_selection(&req)?;

    // 3b. Result cache read-through. Gates and body validation must run
    //     first (above), so malformed bodies still 400 and unauthenticated
    //     callers still 401/403. `?refresh` bypasses the cache to force a
    //     warehouse round-trip.
    let key = result_key(
        body,
        viewer_reach.as_ref(),
        opts.include_sql,
        admitted.gate.staging_pin(),
    );
    // Held (a local) until after the cache write at the end, and dropped on
    // every early return, so concurrent identical queries wait for this one.
    let _flight = match admitted.flight(&key, opts.refresh).await {
        Flight::Hit(body) => return Ok(json_body(body)),
        lead_or_run => lead_or_run,
    };

    // 4. Build workspace context — needed for the semantic scan path
    //    and the database connector.
    let proj_ctx = admitted.context().await?;

    // 5. Compile via airlayer, against the scan this request resolved.
    let plan = compile_plan(
        admitted,
        &*proj_ctx,
        semantic_scan(admitted, &*proj_ctx).await?,
    );

    // 5a. Pin a scoped query to the viewer's reach before it compiles.
    let scoped_layer = match &viewer_reach {
        Some(reach) => Some(scope_to_reach(admitted, reach, &plan, &mut req).await?),
        None => None,
    };
    let compiled = compile(admitted, plan, req, scoped_layer).await?;

    // 6–7. Read the rollup when one covered the request, else the warehouse.
    let rows = read_compiled(&*proj_ctx, compiled).await?;
    Ok(admitted.store(&key, &rows.answer(opts.include_sql), "semantic"))
}

/// `scope: "reach"` — oxy's, not the query's. Read off the raw body (the
/// config ignores keys it does not know). `Some(app)` asks for the viewer's
/// reach in `app` (`None` when the body names no app); any other scope is the
/// caller's 400.
fn requested_scope(body: &[u8]) -> Result<Option<Option<Uuid>>, Response> {
    let raw = serde_json::from_slice::<JsonValue>(body).ok();
    let field = |name: &str| {
        raw.as_ref()
            .and_then(|v| v.get(name))
            .and_then(JsonValue::as_str)
    };
    match field("scope") {
        None | Some("") => Ok(None),
        Some("reach") => Ok(Some(field("app").and_then(|a| a.parse().ok()))),
        Some(other) => Err(err_with_code(
            StatusCode::BAD_REQUEST,
            format!("unknown scope `{other}`; the one scope is `reach`"),
            "semantic_scope_unknown",
        )),
    }
}

/// The apps a semantic `body` asks the viewer's reach in, for `/boot` to read
/// before any item runs: none for an unscoped body, and none for one whose
/// scope is refused (that item answers its own 400).
pub(crate) fn reach_app(body: &[u8]) -> Option<Option<Uuid>> {
    requested_scope(body).ok().flatten()
}

fn validate_selection(req: &SemanticQueryConfig) -> Result<(), Response> {
    if req.topic.as_deref().unwrap_or("").trim().is_empty() {
        return Err(err_with_code(
            StatusCode::BAD_REQUEST,
            "`topic` is required",
            "semantic_topic_missing",
        ));
    }
    if req.dimensions.is_empty() && req.measures.is_empty() && req.time_dimensions.is_empty() {
        return Err(err_with_code(
            StatusCode::BAD_REQUEST,
            "at least one of dimensions, measures, or time_dimensions must be non-empty",
            "semantic_selection_empty",
        ));
    }
    Ok(())
}

/// Where a semantic answer is cached. Keyed on the raw request body, so any
/// change in topic/dimensions/measures/filters is a miss, plus the viewer's
/// reach when the body is scoped to it.
fn result_key(
    body: &[u8],
    reach: Option<&Reach>,
    include_sql: bool,
    staging_pin: Option<Uuid>,
) -> ResultKey {
    let body = String::from_utf8_lossy(body);
    let key = match reach {
        None => body.into_owned(),
        Some(reach) => format!(
            "{body}\n#reach:{}:{}",
            reach.everywhere,
            reach
                .locations
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(",")
        ),
    };
    ResultKey {
        // `?debug=1` populates the compiled `sql` in the response body, so a
        // debug response must never share a cache entry with a plain one —
        // otherwise a plain caller could read a cached debug body (leaking the
        // compiled warehouse SQL, which DebugQuery deliberately withholds), or
        // a debug caller could read a plain body missing its `sql`. Namespace
        // by the flag so the two never collide.
        ns: if include_sql {
            "semantic-debug"
        } else {
            "semantic"
        },
        scope: scope_for(staging_pin),
        key,
    }
}

/// The scan the compile reads.
///
/// When the compile boundary is enabled, scan the promoted revision's
/// semantic_views / semantic_topics rows instead of the workspace dir. They
/// are materialised into a tempdir once per revision per process and cached
/// (`oxy_config_loader::config::scan`); this handle keeps that tempdir alive until the
/// request is done.
async fn semantic_scan(
    admitted: &Admitted,
    proj_ctx: &dyn AgentContext,
) -> Result<ScanDir, Response> {
    let materialised = match proj_ctx.source().scan_dir().await {
        Ok(scan) => Some(scan),
        Err(e) => {
            tracing::warn!(
                project_id = %admitted.project_id,
                error = %e,
                "semantic scan: no scan directory available"
            );
            None
        }
    };
    // Stateless-fleet guard: on a serve replica there is no working copy, so
    // the FS fallback below (`semantics_scan_path()`) points at a directory
    // that doesn't exist — airlayer would compile against an empty dir and
    // return a misleading empty/500 result. Refuse the FS scan and return the
    // SAME NeedsRecompile contract the `workspace_context` middleware
    // established: a 503 with the `X-Oxy-Needs-Recompile` header (the FE's
    // retry signal) AND a deduped lazy compile. This path is reachable when
    // the compiled CONFIG is valid (so the middleware didn't short-circuit)
    // but the semantic materialisation is empty/failed, so the middleware's
    // own enqueue wouldn't have fired. (`materialise_semantic_scan` downgrades
    // real DB errors to `None`, so this also covers the transient-DB case — a
    // 503 retry is the right behavior there too.)
    // The predicate is the manager's, not `role == Serve`: a Worker is equally
    // diskless and fell straight through to a scan path that is not there.
    if materialised.is_none() && !proj_ctx.source().can_read_disk() {
        return Err(needs_recompile(admitted).await);
    }
    Ok(materialised.unwrap_or_else(|| proj_ctx.working_copy_scan()))
}

/// The stateless-fleet refusal: a deduped lazy compile, then the 503 whose
/// `X-Oxy-Needs-Recompile` header is the FE's retry signal.
async fn needs_recompile(admitted: &Admitted) -> Response {
    let project_id = admitted.project_id;
    enqueue_lazy_compile(&*admitted.state.workspaces, project_id).await;
    let mut response = err_with_code(
        StatusCode::SERVICE_UNAVAILABLE,
        format!(
            "workspace {project_id} has no compiled semantic model available on this \
             stateless replica; a (re)compile has been enqueued — retry shortly"
        ),
        "semantic_needs_recompile",
    );
    if let Ok(val) = axum::http::HeaderValue::from_str(&project_id.to_string()) {
        response.headers_mut().insert("x-oxy-needs-recompile", val);
    }
    response
}

/// What the compile reads besides the query.
struct CompilePlan {
    scan: ScanDir,
    /// The source the scan actually read, which the engine cache keys on.
    source_revision: Option<Uuid>,
    databases: Vec<DatabaseConfig>,
    /// The rollup short-circuit, when this request may take one.
    preagg: Option<PreaggContext>,
}

fn compile_plan(admitted: &Admitted, proj_ctx: &dyn AgentContext, scan: ScanDir) -> CompilePlan {
    // The engine cache keys on the source that was actually read, so derive it
    // from the scan itself: `is_compiled()` distinguishes a compiled revision
    // from the working copy, which `revision_id()` cannot.
    let source_revision = if scan.is_compiled() {
        proj_ctx.source().revision_id()
    } else {
        None
    };
    let databases = proj_ctx
        .source()
        .list_databases()
        .iter()
        // `dialect()`, not `database_type.to_string()`. The two agree for most
        // databases and diverge for exactly the ones that matter: `airhouse` and
        // `airhouse_managed` both speak DuckDB, and `motherduck` does too. Feed
        // airlayer the raw type name instead and `Dialect::from_str` returns
        // None for it, which is not inert — the datasource is dropped from the
        // dialect map and `resolve` silently falls back to the map default,
        // i.e. whichever database happens to be listed first in config.yml. A
        // workspace running airhouse alongside ClickHouse then gets ClickHouse
        // SQL compiled for its DuckDB views, and step 7 below dutifully routes
        // that SQL to the airhouse connector.
        .map(|db| oxy_airlayer_compat::database_config(db.name.clone(), db.dialect()))
        .collect();
    CompilePlan {
        scan,
        source_revision,
        databases,
        preagg: rollups(admitted, proj_ctx),
    }
}

/// 5b. The rollup short-circuit.
///
/// This route is `route_fleet` (`router/public.rs`), so any replica may
/// answer it, and the short-circuit is simply inert on one whose process
/// holds no preagg cache or rollup Parquet. Nothing here forces a rollup:
/// `preagg_context` yields `None` when the process has no cache (the
/// internal API router, or no workspace path), and `try_resolve_preagg`
/// yields `None` when no rollup covers the request or the manifest is
/// stale. Both fall through to the warehouse path below.
///
/// The threshold is resolved from THIS workspace's own
/// `pre_aggregations.refresh_worker.renewal_threshold` when the process
/// carries no global value, matching what `workspace_context` does for the
/// IDE — the read side and the rebuild side must resolve one setting, or a
/// workspace configuring `10m` silently gets 120s on every query.
///
/// Not under a staging pin. Rollups are built from the PROMOTED model and
/// matched by `(view, rollup, rollup_hash)`; a branch that changes a view's
/// SQL but not its rollup declaration would be answered from a rollup of
/// the old model, under a badge that is honest about the tier and wrong
/// about the model. Staging compiles to warehouse SQL: slower, always right.
fn rollups(admitted: &Admitted, proj_ctx: &dyn AgentContext) -> Option<PreaggContext> {
    let state = &admitted.state;
    let preagg_ctx = oxy_surface_core::preagg_cache_ctx::PreaggCacheCtx {
        cache: state.caches.preagg_cache.clone(),
        renewal_threshold_secs: state.caches.preagg_renewal_threshold_secs,
    };
    if admitted.gate.staging_pin().is_some() {
        return None;
    }
    state.workspaces.preagg_context(
        admitted.project_id,
        preagg_ctx.cache.clone(),
        Some(preagg_ctx.renewal_threshold_secs_or(&*proj_ctx.source())),
        // A read surface: the route badges its answer **Pre-aggregated**, so a
        // rollup a cycle behind is a labelled number, not a wrong one.
        oxy_airlayer_compat::query::rollup_freshness::RollupFreshness::ServeStale,
    )
}

/// Pin a scoped query to the viewer's reach before it compiles. The layer
/// comes from the process cache the workspace handlers share — keyed on the
/// source this request actually read — and is handed to the compile, so a
/// scoped request walks the model at most once, and only on a cache miss.
async fn scope_to_reach(
    admitted: &Admitted,
    reach: &Reach,
    plan: &CompilePlan,
    req: &mut SemanticQueryConfig,
) -> Result<Arc<SemanticLayer>, Response> {
    let layers = oxy_workspace_request::SemanticLayerCacheCtx {
        cache: admitted.state.caches.semantic_layer_cache.clone(),
        workspace_id: admitted.project_id,
        engine_cache: admitted.state.caches.semantic_engine_cache.clone(),
    };
    let layer = layers
        .get_or_load(plan.source_revision, plan.scan.clone())
        .await
        .map_err(|e| {
            err_with_code(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("semantic layer failed to load: {e}"),
                "semantic_layer_load_failed",
            )
        })?;
    let gate = &admitted.gate;
    oxy_surface_core::operating_graph::binding::apply_reach_scope(
        &gate.db,
        gate.org_id,
        &layer,
        reach,
        req,
    )
    .await
    .map_err(|e| {
        let (status, code) = match &e {
            ScopeError::NoBoundView => (StatusCode::BAD_REQUEST, "semantic_scope_unbound"),
            ScopeError::Db(_) => (StatusCode::INTERNAL_SERVER_ERROR, "semantic_scope_failed"),
        };
        err_with_code(status, e.to_string(), code)
    })?;
    Ok(layer)
}

/// Compile `req` via airlayer. Off-thread because compile is blocking-CPU
/// work (parses every .view.yml / .topic.yml under the scan path); same
/// pattern the IDE handler uses.
async fn compile(
    admitted: &Admitted,
    plan: CompilePlan,
    req: SemanticQueryConfig,
    scoped_layer: Option<Arc<SemanticLayer>>,
) -> Result<CompiledQuery, Response> {
    // The custom-app data plane is the highest-QPS semantic surface there is,
    // and it was rebuilding the join graph on every request. Keyed on the
    // revision this request resolved, so a bundle reading a promoted revision
    // never shares an entry with an IDE reader on the working copy.
    let engine_cache = admitted.state.caches.semantic_engine_cache.clone();
    // Keyed on the source the scan actually read. `revision_id()` reports the
    // revision the request is PINNED to and is `Some` even on a node reading
    // its own working copy, so keying by it would let this plane share an
    // engine with the IDE's working-copy readers.
    let engine_key = oxy_airlayer_compat::EngineKey::for_source(
        admitted.project_id,
        plan.source_revision,
        &plan.databases,
    );
    // The layer a scoped request already holds is handed to the compile only
    // when the engine cache has nothing under this key — that is the one case
    // the compile would otherwise walk the model again, and cloning a whole
    // layer for a hit that never reads it is the cost the cache exists to
    // avoid.
    let pre_loaded_layer = scoped_layer
        .filter(|_| engine_cache.lookup(&engine_key).is_none())
        .map(|layer| (*layer).clone());
    // Sentry hubs are per thread: carry the request's onto the blocking pool,
    // so a panic in the compile is captured under the custom-app surface tag
    // (`middlewares::sentry_surface`) and not on the pool thread's bare hub.
    let hub = sentry::Hub::current();
    let compiled = tokio::task::spawn_blocking(move || {
        sentry::Hub::run(hub, || {
            oxy_airlayer_compat::query::compile::resolve_and_compile_cached(
                &engine_cache,
                engine_key,
                &oxy_airlayer_compat::layer_source::LayerSource::from_parts(
                    plan.scan.directory(),
                    plan.scan.compiled_yaml(),
                ),
                &plan.databases,
                &req,
                plan.preagg.as_ref(),
                pre_loaded_layer,
            )
        })
    })
    .await;
    match compiled {
        Ok(Ok(c)) => Ok(c),
        Ok(Err(e)) => {
            // Airlayer compile errors are caller-input problems —
            // unknown topic, dimension typo, malformed filter. Map
            // to 400 with the airlayer message in the detail so the
            // bundle author sees exactly what to fix.
            warn!(error = %e, "semantic-query compile failed");
            Err(err_with_code(
                StatusCode::BAD_REQUEST,
                e.to_string(),
                "semantic_compile_failed",
            ))
        }
        Err(e) => {
            error!("semantic compile task panicked: {e}");
            Err(err(
                StatusCode::INTERNAL_SERVER_ERROR,
                "semantic compile task panicked",
            ))
        }
    }
}

/// The rows a compiled query answered with, before they are shaped for the
/// bundle, and the SQL that produced them (pre-wrap).
struct Rows {
    columns: Vec<String>,
    rows: Vec<Vec<JsonValue>>,
    truncated: bool,
    executed_sql: String,
}

impl Rows {
    fn answer(self, include_sql: bool) -> SemanticQueryResponse {
        // Airlayer emits column aliases as `view__member` (dot in the
        // member path → double underscore in the result column).
        // Bundle authors think in member names (`store_id`,
        // `total_store_sales`), not view-prefixed names. Strip the
        // `view__` prefix when doing so doesn't introduce a collision
        // with another column in the same row. Multi-view queries that
        // would collide keep the qualified form so the bundle never sees
        // ambiguous data.
        //
        // Applied to BOTH paths on purpose. `generate_reagg_sql` aliases its
        // projection the same `view__member` way the warehouse SQL does, and a
        // bundle must not see its row keys change depending on whether a rollup
        // happened to cover the request — that break would be silent and
        // intermittent.
        let (columns, rows) = strip_view_prefix(self.columns, self.rows);
        SemanticQueryResponse {
            columns,
            rows,
            truncated: self.truncated,
            // Under `?debug=1` this is the compiled SQL — the rollup's
            // re-aggregation when one served the request, the warehouse SQL
            // otherwise. Both are pre-wrap: neither carries the outer
            // `LIMIT MAX_ROWS + 1` that actually executed, so the transport is
            // invisible on both paths rather than one. A caller comparing the two
            // is the only way to tell from outside that a rollup answered.
            sql: include_sql.then(|| redact_parquet_sources(&self.executed_sql)),
        }
    }
}

/// 6. Read the rollup when one covered the request; 7. execute on the
/// warehouse otherwise.
///
/// A rollup that won't read is not a failed query: the same question has a
/// warehouse answer, and the `Preaggregation` variant carries the SQL for
/// it. Surfacing the DuckDB/HTTP error instead would turn a routine state —
/// a manifest listing a rollup whose object hasn't been mirrored to this
/// node yet — into a 500 on exactly the nodes the blob tier exists to
/// serve. Same posture as the IDE's `/semantic` route.
async fn read_compiled(
    proj_ctx: &dyn AgentContext,
    compiled: CompiledQuery,
) -> Result<Rows, Response> {
    let (sql, database_name) = match compiled {
        CompiledQuery::Warehouse { sql, database_name } => (sql, database_name),
        CompiledQuery::Preaggregation {
            preagg_sql,
            source,
            warehouse_sql,
            warehouse_database,
        } => {
            if let Some(rows) = read_rollup(preagg_sql, source).await {
                return Ok(rows);
            }
            (warehouse_sql, warehouse_database)
        }
    };
    // 7. The warehouse branch keeps the outer-LIMIT wrap `/query` uses so a
    //    semantic query producing millions of rows still respects the row
    //    cap; the rollup branch caps in `preagg_columns_and_rows` for the
    //    same reason, so a bundle sees one row ceiling however the question
    //    was answered.
    //
    // Resolve connector for the database the topic compiled against.
    // airlayer's resolver may pick a different db than the project's
    // default if the topic's first view declares `datasource:` — honor
    // that decision. Only reached on the warehouse path: a rollup read
    // never needs a warehouse connection.
    let connector = connector_for(proj_ctx, &database_name).await?;
    // `MAX_ROWS + 1` for the same reason the rollup branch uses it:
    // asking for one row past the cap makes `truncated` exact instead
    // of a `len() == MAX_ROWS` guess that fires on a result which
    // happens to be exactly MAX_ROWS rows. Both paths now answer the
    // question the same way.
    let limited_sql = wrap_with_limit(&sql, MAX_ROWS + 1);
    let response = execute_compiled_sql(connector, &limited_sql).await?;
    Ok(Rows {
        columns: response.columns,
        rows: response.rows,
        truncated: response.truncated,
        executed_sql: sql,
    })
}

/// The rollup's rows for `preagg_sql`, or `None` when the read failed and
/// the warehouse should answer instead.
async fn read_rollup(preagg_sql: String, source: PreaggSource) -> Option<Rows> {
    // Push the row cap into the rollup SQL the same way the warehouse
    // branch does. Without it DuckDB drains every row of a
    // high-cardinality `group_by` and builds a `serde_json::Value` per
    // cell before `preagg_columns_and_rows` throws the excess away —
    // and this connection holds a bounded `memory_limit` shared by
    // every read (`oxy_duckdb_limits`), so a wide result spills or
    // fails on memory the cap never needed.
    // `MAX_ROWS + 1` so the overflow is still visible as `truncated`.
    let read_sql = wrap_with_limit(&preagg_sql, MAX_ROWS + 1);
    let remote = source.is_remote();
    // The request's hub, not the blocking pool's — as for the compile.
    let hub = sentry::Hub::current();
    let read = tokio::task::spawn_blocking(move || {
        sentry::Hub::run(hub, || {
            agentic_connector::rollup::execute_preagg_sql(
                &read_sql,
                super::rollup_source::rollup_source(&source),
            )
        })
    })
    .await;
    match read {
        Ok(Ok(value)) => {
            let (columns, rows, truncated) = preagg_columns_and_rows(value, MAX_ROWS);
            // `?debug=1` gets the SQL *without* the wrap, matching what the
            // warehouse branch returns. The wrapper is transport, and showing
            // it on one path only would be a second incidental tell for which
            // path answered.
            Some(Rows {
                columns,
                rows,
                truncated,
                executed_sql: preagg_sql,
            })
        }
        Ok(Err(e)) => {
            warn!(
                remote,
                error = %e,
                "preagg rollup read failed; answering from the warehouse instead"
            );
            None
        }
        Err(e) => {
            warn!(
                error = %e,
                "preagg task panicked; answering from the warehouse instead"
            );
            None
        }
    }
}

/// Reshape `execute_preagg_sql`'s result into the bundle's row-major form.
///
/// DuckDB hands back `{ "columns": [...], "rows": [ { col: value, ... } ] }`;
/// this route answers with `columns` plus positional `Vec<Vec<JsonValue>>`.
/// Values keep their JSON types — a number stays a number — unlike the IDE's
/// stringified table, because a bundle reads these straight into TypeScript.
///
/// `max_rows` is applied here rather than left to the rollup's own size: the
/// warehouse path wraps its SQL in `LIMIT MAX_ROWS + 1` and drops the overflow
/// row, and a bundle that got 50k rows from a rollup and 10k from the warehouse
/// for the same question would be reading the transport, not the data. Both
/// paths fetch one row past the cap, so `truncated` is exact on both.
fn preagg_columns_and_rows(
    value: JsonValue,
    max_rows: usize,
) -> (Vec<String>, Vec<Vec<JsonValue>>, bool) {
    let columns: Vec<String> = value
        .get("columns")
        .and_then(|c| c.as_array())
        .map(|arr| {
            arr.iter()
                .map(|v| v.as_str().unwrap_or_default().to_string())
                .collect()
        })
        .unwrap_or_default();

    let all = value.get("rows").and_then(|r| r.as_array());
    let total = all.map(|a| a.len()).unwrap_or(0);
    let truncated = total > max_rows;

    let rows = all
        .map(|arr| {
            arr.iter()
                .take(max_rows)
                .map(|row| {
                    columns
                        .iter()
                        // A column the row object lacks is null, not a gap:
                        // the positional form has no way to say "absent", and
                        // a short row would desync every column after it.
                        .map(|col| row.get(col).cloned().unwrap_or(JsonValue::Null))
                        .collect()
                })
                .collect()
        })
        .unwrap_or_default();

    (columns, rows, truncated)
}

/// Rewrite columns that look like `view__member` to bare `member`,
/// unless renaming would collide with another column. Bundle author
/// gets `row.store_id` instead of `row.store_performance__store_id`
/// in the common single-view case; multi-view collisions keep the
/// qualified form. Rows are remapped in lockstep so column index
/// invariants stay intact.
fn strip_view_prefix(
    columns: Vec<String>,
    rows: Vec<Vec<JsonValue>>,
) -> (Vec<String>, Vec<Vec<JsonValue>>) {
    // First pass: count how many times each candidate bare name
    // would appear. A bare name with >1 contributor means at least
    // two columns would collide — keep both qualified.
    let mut bare_counts: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for col in &columns {
        let bare = bare_member_name(col).unwrap_or(col.as_str());
        *bare_counts.entry(bare).or_insert(0) += 1;
    }

    let new_columns: Vec<String> = columns
        .iter()
        .map(|col| match bare_member_name(col) {
            Some(bare) if bare_counts.get(bare).copied().unwrap_or(0) == 1 => bare.to_string(),
            _ => col.clone(),
        })
        .collect();
    (new_columns, rows)
}

/// Parse an airlayer column alias of the form `view__member` and
/// return the `member` part. Returns `None` when the column doesn't
/// match the pattern (e.g. it was already bare, or contains multiple
/// `__` segments — which airlayer doesn't produce, but we're
/// defensive).
fn bare_member_name(col: &str) -> Option<&str> {
    let (_view, member) = col.split_once("__")?;
    // If the member half itself contains `__`, abort the strip —
    // the column shape doesn't match the expected `view__member`
    // layout and we'd be guessing.
    if member.contains("__") {
        return None;
    }
    Some(member)
}

pub(crate) use oxy_surface_core::semantic_limit::wrap_with_limit;

/// Apply the row cap to a warehouse result and say whether anything was cut.
///
/// The caller wraps in `LIMIT MAX_ROWS + 1`, so an extra row is evidence, not
/// payload: drop it before answering. `connector_truncated` is ORed in because
/// the connector's byte/row backstop can stop *below* `MAX_ROWS` on wide rows,
/// which the length check alone would miss.
///
/// Split out from `execute_compiled_sql` so the warehouse half of this route's
/// row-cap parity is testable without a connector — the rollup half is tested
/// through `preagg_columns_and_rows`.
fn cap_and_flag(mut objects: Vec<JsonValue>, connector_truncated: bool) -> (Vec<JsonValue>, bool) {
    let truncated = objects.len() > MAX_ROWS || connector_truncated;
    objects.truncate(MAX_ROWS);
    (objects, truncated)
}

async fn execute_compiled_sql(
    connector: Arc<dyn DatabaseConnector>,
    sql: &str,
) -> Result<QueryResponse, Response> {
    let stream = match connector.execute_query_full(sql).await {
        Ok(s) => s,
        Err(ConnectorError::QueryFailed(detail)) => {
            warn!(detail = ?detail.message, code = ?detail.code, "semantic-query: warehouse query failed");
            return Err(super::query::query_failed_response(
                &detail,
                "semantic query failed; see server logs for details",
            ));
        }
        Err(ConnectorError::ConnectionError(msg)) => {
            error!(msg = ?msg, "semantic-query: warehouse connection failed");
            return Err(err(StatusCode::BAD_GATEWAY, "warehouse connection failed"));
        }
        Err(ConnectorError::Other(msg)) => {
            error!(msg = ?msg, "semantic-query: execution error");
            return Err(err(
                StatusCode::INTERNAL_SERVER_ERROR,
                "semantic query execution failed",
            ));
        }
    };

    let (objects, connector_truncated) = match typed_stream_to_json_objects(stream).await {
        Ok(rows) => rows,
        Err(e) => {
            error!("row conversion failed: {e}");
            return Err(err(
                StatusCode::INTERNAL_SERVER_ERROR,
                "failed to convert query results",
            ));
        }
    };

    let (objects, truncated) = cap_and_flag(objects, connector_truncated);
    Ok(json_objects_to_table(objects, truncated))
}

/// Queue a deduped lazy compile of `project_id` through the runtime host's
/// compile ports, for the stateless-fleet refusal above. A connect failure
/// skips the enqueue: the 503 it answers with is the retry signal either way.
async fn enqueue_lazy_compile(
    workspaces: &dyn crate::ports::AgentWorkspaces,
    project_id: uuid::Uuid,
) {
    if let Ok(db) = oxy_platform::db::establish_connection().await {
        workspaces.request_lazy_compile(&db, project_id).await;
    }
}

#[cfg(test)]
#[path = "semantic_query_tests.rs"]
mod tests;
