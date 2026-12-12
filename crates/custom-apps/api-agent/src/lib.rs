//! Custom Apps data plane and agent surface: what a bundle reads and asks
//! through the SDK, same-origin, behind the customer-app gate.
//!
//! - [`data_plane`]: `POST /projects/{project_id}/query` and
//!   `/semantic-query`, `/boot` (a first screen's reads of both in one
//!   request, streamed back as NDJSON), and the metric tree's analysis twins
//!   (`/semantic/metric-tree*`), with the result caches keyed `project_id`
//!   first and read after the gate (`oxy-customer-apps-perf`).
//! - [`agent_ask`], [`agent_ask_staging`], [`agent_run_stream`]: the one-shot
//!   agent ask (queued, or held on a staging host), its cancel, and the run's
//!   SSE stream.
//! - [`automation_run`]: an automation run's start, poll and cancel, the
//!   queued executor and the TTL sweep.
//! - [`custom_apps_threads`]: the bundle's chat history for the SDK Ask dock.
//! - [`custom_apps_gates`]: the gate chain these routes enter by, stated here
//!   (see its module docs for why it is a twin).
//!
//! Cut out of `oxy-api-custom-apps` (its `agent` group) in domain CA3
//! (2026-12-02), the first of that crate's pieces, so an edit here no longer
//! recompiles the ~120k lines of the rest. A sibling: it names the custom-app
//! core (`oxy-custom-apps`) and the tier-2 crates the gate and the runtime host
//! compose, never `oxy-api-custom-apps`; the `app.staging.held` writer it
//! records held asks and automation runs through arrives as a port
//! ([`CustomAppsAgentState::held`]). The three sandbox-agent-token modules that
//! sat in the same group (`custom_apps_agent_built`, `custom_apps_agent_refusal`,
//! `app_function_agent`) stayed in `oxy-api-custom-apps`, with the console,
//! publish and the function executor that use them.
//!
//! Mounted by the `oxy-server` composition root on `SurfaceSeams::public` (its
//! `driver_seams`, since the ask's start needs the driver ports), with
//! [`route_roles`] among the public seam's declarations, [`openapi`] in the
//! served document, and the executors and the sweep built from the items
//! below (`drivers::driver_tasks`, `custom_apps_seams`).
//!
//! **Sentry.** The crate's name carries the `custom_apps` marker, so barrier 1
//! and `drop_log` (`oxy_telemetry::sentry_filter`) keep every line it writes
//! out of every Sentry surface, as they did at `oxy_api_custom_apps::agent::*`.

// The ask's and the automation run's chained futures exceed the default
// type-layout query depth of 128, as they did in `oxy-api-custom-apps`.
#![recursion_limit = "256"]

pub mod agent_ask;
pub mod agent_ask_staging;
pub mod agent_run_stream;
pub mod automation_run;
pub mod custom_apps_gates;
pub mod custom_apps_threads;
pub mod data_plane;
pub mod ports;

use agentic_core::run_queue::RunQueue;
use agentic_runtime::drivers::AgenticDrivers;
use axum::Router;
use axum::routing::{get, post};
use std::sync::Arc;

use oxy_custom_apps::staging_held::HeldLog;
use oxy_shared::domain::tenancy::TenancyMembership;
use oxy_shared::fleet_role::{RouteRole, RouteRoleDecl};
use oxy_surface_core::sub_states::SemanticCaches;
use sea_orm::DatabaseTransaction;
use tower_http::compression::predicate::{And, DefaultPredicate, Predicate};
use tower_http::compression::{CompressionLayer, CompressionLevel};

const FLEET: RouteRole = RouteRole::FleetOk;

const fn fleet(path: &'static str) -> RouteRoleDecl {
    RouteRoleDecl {
        method: "*",
        path,
        role: FLEET,
    }
}

/// This surface's router state (domain S1): exactly the pieces of router
/// state its handlers read, and the ports its routes are built with. Built by
/// `oxy-server` at the mount (`driver_seams::custom_apps_agent_state`) and
/// applied inside [`routes`], so the handlers' code is generated in this crate
/// and no router here names the composition root's state.
#[derive(Clone)]
pub struct CustomAppsAgentState {
    /// What this surface reads the workspace runtime through (domain S3-7):
    /// the semantic boundary, the gated caller's project context (which an
    /// ask and an automation run are started on), the rollup short-circuit,
    /// the result cache and the lazy compile a missed revision is queued
    /// through (`oxy-server`'s `surface_contexts::custom_apps_agent`; the
    /// runtime host itself until CA-d3).
    pub workspaces: Arc<dyn ports::AgentWorkspaces>,
    /// The metric-tree twins' runner and executors: the shared metric-executor
    /// port the IDE twins in `oxy-api-metric-monitoring` read through.
    pub executors: Arc<dyn oxy_workspace_request::WorkspaceMetricExecutors>,
    /// The pre-aggregation refresh-key cache and its renewal threshold, and
    /// the parsed-layer and compiled-engine caches `/semantic-query` and the
    /// metric tree's twins hand their executors.
    pub caches: SemanticCaches,
    /// The shared agentic state the ask, its cancel and run stream, the
    /// automation run and the thread history read; each answers 503 on `None`,
    /// as it always did.
    pub agentic: Option<Arc<agentic_runtime::agentic_state::AgenticState>>,
    /// The kernel's org-membership port the viewer's reach is asked through
    /// (`/semantic-query`'s reach scope).
    pub tenancy: Arc<dyn TenancyMembership>,
    /// The one `app.staging.held` writer (`oxy_custom_apps_host::staging_held`),
    /// which a held ask's statements and a held or preview automation start
    /// are recorded through. Required: a router built without it does not
    /// compile.
    pub held: &'static dyn HeldLog,
    /// The kernel `RunQueue` port (domain R7) a live automation run's task
    /// is submitted through (`oxy-server`'s `runtime_host::run_queue`).
    pub run_queue: Arc<dyn RunQueue<DatabaseTransaction>>,
    /// The workspace preview queue a `workspace-actions: preview` automation
    /// run is registered on and started through (`oxy-server`'s
    /// `surface_contexts::custom_apps_agent_preview_runs::EnvironmentPreviewRunsAdapter`).
    pub preview_runs: Arc<dyn ports::EnvironmentPreviewRuns>,
}

/// Every route this crate serves, at the `/api` root of the public seam,
/// with `state` applied.
///
/// They authenticate inline at the customer-app gate (a session cookie or an
/// API key), so they sit beside the public tree rather than under the
/// workspace middleware, with no auth layer of their own. `drivers` starts the
/// one-shot ask (`agent_ask::start_ask_with`): `oxy-server` builds this router
/// once it has them (its `driver_seams`, depth agentic-4 B3).
pub fn routes(drivers: &AgenticDrivers, state: CustomAppsAgentState) -> Router {
    surface_routes(drivers, state.held).with_state(state)
}

/// [`routes`] before its state is applied.
fn surface_routes(
    drivers: &AgenticDrivers,
    held: &'static dyn HeldLog,
) -> Router<CustomAppsAgentState> {
    Router::new()
        .merge(data_plane_routes())
        .merge(agent_routes(drivers, held))
}

/// Compress a response only when it succeeded.
///
/// An error body stays identity so the outer router's
/// `oxy_telemetry::http_trace::record_error_body` can still read it: that
/// middleware skips any body without an exact size, which is every compressed
/// one, and the request span would lose `error.message`. Error bodies are
/// small; nothing is lost by sending them raw.
#[derive(Clone, Copy)]
struct SuccessOnly;

impl Predicate for SuccessOnly {
    fn should_compress<B>(&self, response: &axum::http::Response<B>) -> bool
    where
        B: axum::body::HttpBody,
    {
        response.status().is_success()
    }
}

/// The data plane's response compression: br + gzip over `DefaultPredicate`
/// (no tiny bodies, no already-encoded ones, no `text/event-stream`), for
/// successful responses only ([`SuccessOnly`]).
///
/// The columnar JSON of a 10k-row result compresses 5-10x, and these routes
/// are mounted outside the `/customer-apps` layer, so they went out raw. The
/// level is `Fastest` because this is per-request compression of a dynamic
/// body, with no memoised copy to amortise it over: brotli's default quality
/// would spend tens of ms of CPU per response for a few percent more ratio.
/// The layer sets `Vary: accept-encoding` itself. Applied to
/// [`data_plane_routes`] only: [`agent_routes`] carries SSE and must stay off it.
fn data_plane_compression() -> CompressionLayer<And<DefaultPredicate, SuccessOnly>> {
    CompressionLayer::new()
        .quality(CompressionLevel::Fastest)
        .compress_when(DefaultPredicate::new().and(SuccessOnly))
}

/// The data plane's query routes and the metric tree's twins (`data_plane`).
/// Every one answers a complete JSON body except `/boot`, whose NDJSON stream
/// the layer compresses and flushes line by line, so the whole router is
/// compressed.
fn data_plane_routes() -> Router<CustomAppsAgentState> {
    Router::new()
        // The data plane's query routes (`data_plane`): SQL and semantic
        // queries against the project's databases. Auth is inline (session
        // cookie or API key) at the customer-app gate, so they sit beside the
        // public tree rather than under the workspace middleware.
        .route(
            "/projects/{project_id}/query",
            post(data_plane::query::run_query),
        )
        .route(
            "/projects/{project_id}/semantic-query",
            post(data_plane::semantic_query::run_semantic_query),
        )
        // NDJSON, streamed through the compression below on purpose: the
        // encoder flushes each time the stream waits for its next line
        // (`data_plane::boot`, and `compression_tests` here).
        .route(
            "/projects/{project_id}/boot",
            post(data_plane::boot::run_boot),
        )
        // The metric tree's analysis ops for bundles (`data_plane::metric_tree*`)
        // — drivers / what-if / RCA / opportunity sizing / the scenario
        // projection. Same airlayer analyses as the IDE's workspace
        // `/semantic/metric-tree*` routes, entered through the semantic
        // boundary and loading the layer from the compile boundary. SDK:
        // `useMetricTree` / `useSensitivity` / `usePredict` / `useExplain` /
        // `useOpportunity` / `useDistribution` / `useTimeDimensions` /
        // `useBaseline` / `useProjection`.
        .route(
            "/projects/{project_id}/semantic/metric-tree",
            get(data_plane::metric_tree::get_metric_tree),
        )
        .route(
            "/projects/{project_id}/semantic/metric-tree/{measure_id}/sensitivity",
            get(data_plane::metric_tree::get_sensitivity),
        )
        .route(
            "/projects/{project_id}/semantic/metric-tree/predict",
            post(data_plane::metric_tree::post_predict),
        )
        .route(
            "/projects/{project_id}/semantic/metric-tree/explain",
            post(data_plane::metric_tree::post_explain),
        )
        .route(
            "/projects/{project_id}/semantic/metric-tree/opportunity",
            post(data_plane::metric_tree::post_opportunity),
        )
        .route(
            "/projects/{project_id}/semantic/metric-tree/time-dimensions",
            get(data_plane::metric_tree::get_time_dimensions),
        )
        .route(
            "/projects/{project_id}/semantic/metric-tree/baseline",
            post(data_plane::metric_tree::post_baseline),
        )
        .route(
            "/projects/{project_id}/semantic/metric-tree/distribution",
            post(data_plane::metric_tree::post_distribution),
        )
        .route(
            "/projects/{project_id}/semantic/metric-tree/projection",
            post(data_plane::metric_tree_projection::post_projection),
        )
        .layer(data_plane_compression())
}

/// The one-shot ask, its cancel and run stream, the automation run and the
/// bundle's thread history, over the driver ports and the held-row writer.
fn agent_routes(
    drivers: &AgenticDrivers,
    held: &'static dyn HeldLog,
) -> Router<CustomAppsAgentState> {
    Router::new()
        // The one-shot ask (`agent_ask`): the start queues an analytics run
        // and answers 202 (or 200, settled within `wait_seconds`); the bundle
        // reads its events from `…/agents/runs/{run_id}/events`. No poll
        // endpoint: the SDK consolidated on that SSE stream. The executor
        // that drives a queued ask is registered by `oxy-server` with the
        // driver ports (`drivers::driver_tasks`). Its start takes the analytics
        // driver port and the held-row writer in a closure, never an
        // `Extension`, so a route mounted without either does not compile.
        .route(
            "/projects/{project_id}/agents/{agent_id}/asks",
            post(agent_ask::start_ask_with(drivers.analytics.clone(), held)),
        )
        .route(
            "/projects/{project_id}/agents/asks/{run_id}/cancel",
            post(agent_ask::cancel_ask_with(held)),
        )
        // The agent-run SSE stream (`agent_run_stream`): an ask's events in
        // real time, for the SDK's `useAgentRun`. Gated once at connect, woken
        // by the run-events NOTIFY.
        .route(
            "/projects/{project_id}/agents/runs/{run_id}/events",
            get(agent_run_stream::stream_agent_run),
        )
        // The automation run (`automation_run`): the start queues one
        // `TaskScope::Global` task and answers 202, the poll reads the run's
        // row, the cancel closes it. The executor that drives a queued run and
        // the rows' TTL sweep arrive through `SurfaceSeams::{tasks,background}`.
        .route(
            "/projects/{project_id}/procedures/{procedure_id}/runs",
            post(automation_run::start_automation_run_with(held)),
        )
        .route(
            "/projects/{project_id}/procedures/runs/{run_id}",
            get(automation_run::poll_automation_run),
        )
        .route(
            "/projects/{project_id}/procedures/runs/{run_id}/cancel",
            post(automation_run::cancel_automation_run),
        )
        // Bundle chat history for the SDK Ask dock. `/threads` lists the viewer's
        // threads; `/threads/{id}` rebuilds a transcript for restore.
        .route(
            "/projects/{project_id}/threads",
            get(custom_apps_threads::list_threads),
        )
        .route(
            "/projects/{project_id}/threads/{thread_id}",
            get(custom_apps_threads::get_thread_transcript),
        )
}

/// The data plane's documented operations, merged into the served OpenAPI
/// document by `build_openapi_doc` through `SurfaceSeams::openapi`. They are
/// what an agent builds a request for (`oxyc schema /projects/{id}/query`).
pub fn openapi() -> utoipa::openapi::OpenApi {
    utoipa_axum::router::OpenApiRouter::<CustomAppsAgentState>::new()
        .routes(utoipa_axum::routes!(data_plane::query::run_query))
        .routes(utoipa_axum::routes!(
            data_plane::semantic_query::run_semantic_query
        ))
        .routes(utoipa_axum::routes!(data_plane::boot::run_boot))
        .into_openapi()
}

/// Every route [`routes`] mounts, and which pod may serve it. All FleetOk: the
/// query routes and the metric tree's twins read the compiled revision and the
/// warehouse, the ask and the automation run queue their work (a driver
/// anywhere on the fleet claims it) and read Postgres, and the run stream is
/// woken by the run-events NOTIFY every replica `LISTEN`s — no working copy.
/// Declared explicitly because the type gate `RoleRouter::route_fleet`
/// provides does not reach across the crate line. Paths are absolute: the
/// public seam merges this crate at the `/api` root.
pub fn route_roles() -> &'static [RouteRoleDecl] {
    const ROLES: &[RouteRoleDecl] = &[
        fleet("/projects/{project_id}/query"),
        fleet("/projects/{project_id}/semantic-query"),
        fleet("/projects/{project_id}/boot"),
        fleet("/projects/{project_id}/semantic/metric-tree"),
        fleet("/projects/{project_id}/semantic/metric-tree/{measure_id}/sensitivity"),
        fleet("/projects/{project_id}/semantic/metric-tree/predict"),
        fleet("/projects/{project_id}/semantic/metric-tree/explain"),
        fleet("/projects/{project_id}/semantic/metric-tree/opportunity"),
        fleet("/projects/{project_id}/semantic/metric-tree/time-dimensions"),
        fleet("/projects/{project_id}/semantic/metric-tree/baseline"),
        fleet("/projects/{project_id}/semantic/metric-tree/distribution"),
        fleet("/projects/{project_id}/semantic/metric-tree/projection"),
        fleet("/projects/{project_id}/agents/{agent_id}/asks"),
        fleet("/projects/{project_id}/agents/asks/{run_id}/cancel"),
        fleet("/projects/{project_id}/agents/runs/{run_id}/events"),
        fleet("/projects/{project_id}/procedures/{procedure_id}/runs"),
        fleet("/projects/{project_id}/procedures/runs/{run_id}"),
        fleet("/projects/{project_id}/procedures/runs/{run_id}/cancel"),
        fleet("/projects/{project_id}/threads"),
        fleet("/projects/{project_id}/threads/{thread_id}"),
    ];
    ROLES
}

// Last in the file on purpose: `oxy-route-catalog`'s build script reads a file only up to
// its first `#[cfg(test)]`, and the route builders above must be in what it reads.

#[cfg(test)]
mod compression_tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, header};
    use axum::routing::get;
    use tower::ServiceExt;

    /// A large JSON body is brotli-compressed on request, with `Vary`, and
    /// goes out as identity without `Accept-Encoding`.
    #[tokio::test]
    async fn data_plane_json_is_compressed_with_vary() {
        let body = format!("[{}]", "{\"a\":1,\"b\":\"row\"},".repeat(2000));
        let app = Router::new()
            .route(
                "/q",
                get(move || {
                    let body = body.clone();
                    async move { ([(header::CONTENT_TYPE, "application/json")], body) }
                }),
            )
            .layer(data_plane_compression());
        let get_with = |accept: Option<&'static str>| {
            let app = app.clone();
            async move {
                let mut req = Request::get("/q");
                if let Some(a) = accept {
                    req = req.header(header::ACCEPT_ENCODING, a);
                }
                app.oneshot(req.body(Body::empty()).unwrap()).await.unwrap()
            }
        };
        let br = get_with(Some("br")).await;
        assert_eq!(br.headers()[header::CONTENT_ENCODING], "br");
        assert!(
            br.headers()[header::VARY]
                .to_str()
                .unwrap()
                .to_ascii_lowercase()
                .contains("accept-encoding")
        );
        let plain = get_with(None).await;
        assert!(plain.headers().get(header::CONTENT_ENCODING).is_none());
    }

    /// A failed query's body goes out identity, with its exact size, so the
    /// outer `record_error_body` can still put its message on the request span.
    #[tokio::test]
    async fn data_plane_error_bodies_are_not_compressed() {
        use axum::body::HttpBody as _;
        use axum::http::StatusCode;

        let body = format!("{{\"message\":\"{}\"}}", "x".repeat(4096));
        let len = body.len() as u64;
        let app = Router::new()
            .route(
                "/q",
                get(move || {
                    let body = body.clone();
                    async move {
                        (
                            StatusCode::INTERNAL_SERVER_ERROR,
                            [(header::CONTENT_TYPE, "application/json")],
                            body,
                        )
                    }
                }),
            )
            .layer(data_plane_compression());
        let req = Request::get("/q")
            .header(header::ACCEPT_ENCODING, "br, gzip")
            .body(Body::empty())
            .unwrap();
        let res = app.oneshot(req).await.unwrap();
        assert!(res.headers().get(header::CONTENT_ENCODING).is_none());
        assert_eq!(res.body().size_hint().exact(), Some(len));
    }

    /// A partial stream's decoder: what the client has been able to read so
    /// far.
    enum Decoder {
        Gzip(flate2::write::GzDecoder<Vec<u8>>),
        Br(Box<brotli::DecompressorWriter<Vec<u8>>>),
    }

    impl Decoder {
        fn new(encoding: &str) -> Self {
            match encoding {
                "gzip" => Self::Gzip(flate2::write::GzDecoder::new(Vec::new())),
                _ => Self::Br(Box::new(brotli::DecompressorWriter::new(Vec::new(), 4096))),
            }
        }

        fn push(&mut self, chunk: &[u8]) {
            let writer: &mut dyn std::io::Write = match self {
                Self::Gzip(d) => d,
                Self::Br(d) => d.as_mut(),
            };
            writer.write_all(chunk).unwrap();
            writer.flush().unwrap();
        }

        fn decoded(&self) -> &[u8] {
            match self {
                Self::Gzip(d) => d.get_ref(),
                Self::Br(d) => d.get_ref(),
            }
        }
    }

    /// A data-plane route answering NDJSON as fast as the test sends lines:
    /// the sender, and the router behind `data_plane_compression()`. Fused,
    /// because the encoder polls the body once more after it ends.
    fn streaming_route() -> (tokio::sync::mpsc::UnboundedSender<bytes::Bytes>, Router) {
        use futures::StreamExt as _;

        let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<bytes::Bytes>();
        let rx = Arc::new(std::sync::Mutex::new(Some(rx)));
        let handler = move || {
            let rx = rx.lock().unwrap().take().expect("one request");
            let lines = futures::stream::unfold(rx, |mut rx| async move {
                let line = rx.recv().await?;
                Some((Ok::<_, std::convert::Infallible>(line), rx))
            })
            .fuse();
            async move {
                (
                    [(header::CONTENT_TYPE, data_plane::boot::NDJSON)],
                    Body::from_stream(lines),
                )
            }
        };
        let app = Router::new()
            .route("/boot", get(handler))
            .layer(data_plane_compression());
        (tx, app)
    }

    const FIRST: &str = "{\"id\":\"fast\",\"status\":200,\"body\":{\"rows\":[[1]]}}\n";
    const SECOND: &str = "{\"id\":\"slow\",\"status\":400,\"body\":{\"message\":\"no\"}}\n";

    /// `/boot`'s NDJSON rides the compressed router because the encoder
    /// flushes whenever the body waits for its next line: line one decodes on
    /// the client before line two exists. Were it buffered, a first screen
    /// would wait for its slowest query, which `/boot` exists to avoid. The
    /// timeout only turns a buffering encoder's hang into a failure.
    #[tokio::test]
    async fn ndjson_lines_leave_compressed_as_they_are_written() {
        use futures::StreamExt as _;

        for encoding in ["gzip", "br"] {
            let (tx, app) = streaming_route();
            let req = Request::get("/boot")
                .header(header::ACCEPT_ENCODING, encoding)
                .body(Body::empty())
                .unwrap();
            let res = app.oneshot(req).await.unwrap();
            assert_eq!(res.headers()[header::CONTENT_ENCODING], encoding);
            let mut body = res.into_body().into_data_stream();
            let mut decoder = Decoder::new(encoding);

            tx.send(bytes::Bytes::from_static(FIRST.as_bytes()))
                .unwrap();
            let line_one = async {
                while decoder.decoded().len() < FIRST.len() {
                    let chunk = body.next().await.expect("the body outlives line one");
                    decoder.push(&chunk.unwrap());
                }
            };
            tokio::time::timeout(std::time::Duration::from_secs(10), line_one)
                .await
                .unwrap_or_else(|_| panic!("{encoding}: line one never left before line two"));
            assert_eq!(decoder.decoded(), FIRST.as_bytes(), "{encoding}");

            tx.send(bytes::Bytes::from_static(SECOND.as_bytes()))
                .unwrap();
            drop(tx);
            while let Some(chunk) = body.next().await {
                decoder.push(&chunk.unwrap());
            }
            let both = format!("{FIRST}{SECOND}");
            assert_eq!(decoder.decoded(), both.as_bytes(), "{encoding}");
        }
    }
}

#[cfg(test)]
#[path = "../../../tooling/test-utils/harness/durable_run_queue.rs"]
mod durable_run_queue;

/// The shared in-source DB harness (`oxy_test_utils::db`), for the automation run's
/// executor and heartbeat tests (`test_db`: the central and runtime migrators
/// against `OXY_DATABASE_URL`, one lock key per shared row).
#[cfg(test)]
mod test_support {
    /// [`oxy_test_utils::db::test_db`] with the runtime migrator.
    pub(crate) async fn test_db() -> Option<sea_orm::DatabaseConnection> {
        oxy_test_utils::db::test_db::<agentic_runtime::migration::RuntimeMigrator>().await
    }
}
