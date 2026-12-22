//! The write routes over HTTP (`POST …/predictions`, `…/decisions`, `…/rescore`): the real
//! router from `oxy_api_airdynamic::routes`, nested under `/api/{workspace_id}` as `oxy-server`
//! nests it, over a fresh Postgres, the DuckDB stand-in for Airhouse (or one with none) and
//! the real task queue. The workspace middleware is stood in for by a layer that hands each
//! request a persona's `EffectiveWorkspaceRole`, which is all the guards read when the
//! workspace row is absent (the model's half is `oxy-access`' differential).

mod builds;
mod read;

use crate::control::support::{self, Definition};
use crate::duckdb_airhouse::DuckDbAirhouse;
use async_trait::async_trait;
use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::response::Response;
use entity::platform_db::{ConnectFuture, PlatformDb};
use oxy_airdynamic::ports::control::Clock;
use oxy_airdynamic_wire::world::{parse_world, schema_hash};
use oxy_api_airdynamic::{AirdynamicState, AirhouseSql, StoreError};
use oxy_authz::workspace_role::EffectiveWorkspaceRole;
use oxy_authz::{Caller, WorkspaceRole};
use oxy_decision_wire::listing::Listing;
use oxy_shared::errors::OxyError;
use oxy_surface_core::decision_ports::{AppCaller, DecisionApps, ViewerStanding};
use sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, DbErr, Statement};
use sea_orm_migration::MigratorTrait;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tower::ServiceExt;
use uuid::Uuid;

const WORLD: &str = "toy";
const DAY_US: i64 = 86_400_000_000;
const HOUR_US: i64 = 3_600_000_000;
/// When the test's producer issues its forecasts, and the clock's reading.
const ISSUED: i64 = 100 * DAY_US + 12 * HOUR_US;

/// The toy world: one push producer of `units`, one declared action, `sales.price`, and a
/// target `weighted` that declares a `value_weight` (for the VWE reads).
const YAML: &str = r#"
name: toy
observe: exact
stages:
  - name: daily
    grain: { entity: stores.store, time: sales.day, step: day }
    action: [sales.price]
targets:
  - { name: units, stage: daily, actual: sales.units, support: [0, .inf] }
  - { name: weighted, stage: daily, actual: sales.units, support: [0, .inf], value_weight: sales.margin }
producers:
  - { name: pusher, source: push, targets: [units] }
scoring:
  schedule: "0 5 * * *"
  observation_lag: 1d
  settle_after: 2d
  references: [zero]
  horizons: [1]
  coverage: [0.8]
"#;

struct FixedClock;

impl Clock for FixedClock {
    fn now_us(&self) -> i64 {
        ISSUED
    }
}

/// The platform database port over the test's database; the master-key operations are
/// never reached by these routes. `score_run` reads its runs back through the routes with it.
pub(crate) struct TestPlatform(pub(crate) DatabaseConnection);

impl PlatformDb for TestPlatform {
    type Error = OxyError;

    fn connect(&self) -> ConnectFuture<'_, OxyError> {
        let db = self.0.clone();
        Box::pin(async move { Ok(db) })
    }
    fn master_key_text_for_signing(&self) -> Option<String> {
        None
    }
    fn seal(&self, _: &[u8]) -> Result<Vec<u8>, OxyError> {
        Err(OxyError::RuntimeError("no master key in this test".into()))
    }
    fn open(&self, _: &[u8]) -> Result<Vec<u8>, OxyError> {
        Err(OxyError::RuntimeError("no master key in this test".into()))
    }
    fn seal_bound(&self, _: &[u8], _: &[u8]) -> Result<Vec<u8>, OxyError> {
        Err(OxyError::RuntimeError("no master key in this test".into()))
    }
    fn open_bound(&self, _: &[u8], _: &[u8]) -> Result<Vec<u8>, OxyError> {
        Err(OxyError::RuntimeError("no master key in this test".into()))
    }
}

/// The custom-app domain's side of a build: whether the caller may publish (switchable) and
/// what was put in the build store. Nothing else is called by these routes.
#[derive(Default)]
pub(crate) struct TestApps {
    pub(crate) may_publish: AtomicBool,
    pub(crate) puts: Mutex<Vec<(Uuid, String)>>,
}

impl TestApps {
    /// One that answers `may_publish` with `may`.
    pub(crate) fn publishing(may: bool) -> Arc<Self> {
        let apps = Self::default();
        apps.may_publish.store(may, Ordering::SeqCst);
        Arc::new(apps)
    }
}

#[async_trait]
impl DecisionApps for TestApps {
    async fn gate(&self, _: &HeaderMap, _: Uuid) -> Result<AppCaller, Response> {
        unreachable!("the Airdynamic routes open no app")
    }
    async fn may_publish(&self, _: &DatabaseConnection, _: &Caller, _: Uuid) -> bool {
        self.may_publish.load(Ordering::SeqCst)
    }
    async fn may_open(
        &self,
        _: &DatabaseConnection,
        _: &Caller,
        _: &entity::apps::Model,
    ) -> Result<bool, DbErr> {
        unreachable!("the Airdynamic routes open no app")
    }
    async fn may_open_non_production(&self, _: &Caller, _: &entity::apps::Model) -> bool {
        unreachable!("the Airdynamic routes open no app")
    }
    fn is_valid_build_id(&self, _: &str) -> bool {
        unreachable!("a world build's id is its row's UUID")
    }
    async fn put_build(
        &self,
        app_id: Uuid,
        build_id: &str,
        _: Vec<(String, Vec<u8>)>,
    ) -> Result<String, String> {
        let mut puts = self.puts.lock().unwrap();
        puts.push((app_id, build_id.to_owned()));
        Ok(format!("builds/{app_id}/{build_id}"))
    }
    async fn delete_build(&self, _: Uuid, _: &str) -> Result<(), String> {
        unreachable!("nothing is deleted")
    }
    async fn listings(
        &self,
        _: &DatabaseConnection,
        _: Uuid,
        _: &str,
    ) -> Result<BTreeMap<String, Vec<Listing>>, DbErr> {
        unreachable!("no listings")
    }
    async fn viewer_standing(
        &self,
        _: &DatabaseConnection,
        _: Uuid,
        _: &Caller,
        _: Uuid,
        _: Option<Uuid>,
    ) -> ViewerStanding {
        unreachable!("no viewers")
    }
}

/// A workspace with no Airhouse tenant: every call answers so, as `LiveAirhouse` does.
struct NoAirhouse;

#[async_trait]
impl AirhouseSql for NoAirhouse {
    async fn ensure(&self, _: Uuid) -> Result<(), StoreError> {
        Err(StoreError::NoAirhouse)
    }
    async fn exec(&self, _: Uuid, _: &str) -> Result<(), StoreError> {
        Err(StoreError::NoAirhouse)
    }
    async fn query(&self, _: Uuid, _: &str) -> Result<Vec<Vec<Option<String>>>, StoreError> {
        Err(StoreError::NoAirhouse)
    }
    async fn query_routes(&self, _: Uuid, _: &str) -> Result<Vec<Vec<Option<String>>>, StoreError> {
        Err(StoreError::NoAirhouse)
    }
}

/// What the workspace serves.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Setup {
    /// A promoted revision with the toy world compiled.
    Compiled,
    /// The same, but the row's `schema_hash` is not what this binary computes.
    Drifted,
    /// No promoted revision.
    NotPromoted,
}

struct Api {
    db: DatabaseConnection,
    ws: Uuid,
    /// The promoted revision, when the setup promotes one.
    rev: Option<Uuid>,
    duck: Arc<DuckDbAirhouse>,
    sql: Arc<dyn AirhouseSql>,
}

struct Answer {
    status: StatusCode,
    headers: HeaderMap,
    body: Value,
}

impl Api {
    /// A workspace serving a revision with the toy world compiled, over DuckDB.
    async fn new() -> Self {
        Self::over(None, Setup::Compiled).await
    }

    async fn over(sql: Option<Arc<dyn AirhouseSql>>, setup: Setup) -> Self {
        let db = support::db().await;
        agentic_runtime::migration::RuntimeMigrator::up(&db, None)
            .await
            .expect("runtime migrator");
        let ws = Uuid::new_v4();
        let mut promoted = None;
        if setup != Setup::NotPromoted {
            let rev = support::promoted(&db, ws).await;
            promoted = Some(rev);
            let hash = schema_hash(&parse_world(YAML).expect("the test world parses"));
            let d = Definition {
                ws,
                rev,
                world: WORLD,
                source: YAML,
                schema_hash: match setup {
                    Setup::Drifted => hex::encode([0u8; 16]),
                    _ => hex::encode(hash),
                },
            };
            support::define(&db, d).await;
        } else {
            support::workspace(&db, ws).await;
        }
        let duck = Arc::new(DuckDbAirhouse::new());
        let sql = sql.unwrap_or_else(|| duck.clone());
        Self {
            db,
            ws,
            rev: promoted,
            duck,
            sql,
        }
    }

    fn router(&self, role: WorkspaceRole) -> Router {
        let state = AirdynamicState {
            platform: Arc::new(TestPlatform(self.db.clone())),
            queue: Arc::new(oxy_airconductor::task_queue::DurableTaskQueue),
            airhouse: self.sql.clone(),
            clock: Arc::new(FixedClock),
            apps: TestApps::publishing(false),
        };
        Router::new()
            .nest("/api/{workspace_id}", oxy_api_airdynamic::routes(state))
            .layer(axum::middleware::from_fn(
                move |mut req: Request<Body>, next: axum::middleware::Next| {
                    req.extensions_mut()
                        .insert(EffectiveWorkspaceRole(role.clone()));
                    next.run(req)
                },
            ))
    }

    async fn send(&self, role: WorkspaceRole, path: &str, body: Body) -> Answer {
        let req = Request::builder()
            .method(Method::POST)
            .uri(format!("/api/{}/airdynamic/worlds/{path}", self.ws))
            .header("content-type", "application/json")
            .body(body)
            .unwrap();
        self.answer(self.router(role), req).await
    }

    /// `GET /api/{ws}/airdynamic/worlds{path}` as `role`.
    async fn get(&self, role: WorkspaceRole, path: &str) -> Answer {
        let req = Request::builder()
            .method(Method::GET)
            .uri(format!("/api/{}/airdynamic/worlds{path}", self.ws))
            .body(Body::empty())
            .unwrap();
        self.answer(self.router(role), req).await
    }

    async fn answer(&self, router: Router, req: Request<Body>) -> Answer {
        let res = router.oneshot(req).await.expect("oneshot");
        let status = res.status();
        let headers = res.headers().clone();
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .expect("body");
        let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        Answer {
            status,
            headers,
            body,
        }
    }

    async fn post(&self, role: WorkspaceRole, path: &str, body: &Value) -> Answer {
        self.send(role, path, Body::from(body.to_string())).await
    }

    fn duck(&self, sql: &str) -> Vec<Vec<Option<String>>> {
        self.duck
            .query_now(sql)
            .unwrap_or_else(|e| panic!("{sql}: {e:?}"))
    }

    async fn queued(&self, task_id: &str) -> (String, Value) {
        let row = self
            .db
            .query_one_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "SELECT spec ->> 'kind' AS kind, (spec -> 'payload')::text AS payload \
                 FROM agentic_task_queue WHERE task_id = $1",
                [task_id.into()],
            ))
            .await
            .expect("read the queue")
            .expect("the task is queued");
        let payload: String = row.try_get("", "payload").unwrap();
        (
            row.try_get("", "kind").unwrap(),
            serde_json::from_str(&payload).unwrap(),
        )
    }
}

/// `n` of the pusher's `units` forecasts at t = 101, issued the day before, one per entity.
fn predictions(n: usize) -> Value {
    json!({
        "producer": "pusher",
        "target": vec!["units"; n],
        "entity": (0..n).map(|i| format!("e{i}")).collect::<Vec<_>>(),
        "t": vec![101; n],
        "issued_at": vec![ISSUED; n],
        "model_version": vec!["v1"; n],
        "config_hash": vec!["c1"; n],
        "levels": [0.1, 0.5, 0.9],
        "q": (0..n).flat_map(|_| [1.0, 5.0, 9.0]).collect::<Vec<_>>(),
    })
}

/// Two decisions on `sales.price` at t = 101; the second leaves `recommended` null.
fn decisions() -> Value {
    json!({
        "target": ["units", "units"],
        "entity": ["A", "B"],
        "t": [101, 101],
        "action": ["sales.price", "sales.price"],
        "recommended": [2.5, null],
        "taken": [2.5, 3.0],
        "policy_version": ["p1", "p1"],
    })
}

fn code(a: &Answer) -> &str {
    a.body["code"].as_str().unwrap_or_default()
}

#[tokio::test]
async fn post_predictions_records_and_returns_counts() {
    let api = Api::new().await;
    let a = api
        .post(WorkspaceRole::Member, "toy/predictions", &predictions(2))
        .await;
    assert_eq!(a.status, StatusCode::OK, "{}", a.body);
    assert_eq!(a.body, json!({ "accepted": 2, "rejected": [] }));
    let stored =
        api.duck("SELECT CAST(count(*) AS VARCHAR), min(source) FROM oxy_airdynamic.predictions");
    assert_eq!(stored, [vec![Some("2".into()), Some("http".into())]]);
}

#[tokio::test]
async fn post_predictions_reports_rejected_rows() {
    let api = Api::new().await;
    let mut body = predictions(2);
    // Row 1's quantiles go down: rejected, row 0 still recorded.
    body["q"] = json!([1.0, 5.0, 9.0, 9.0, 5.0, 1.0]);
    let a = api
        .post(WorkspaceRole::Member, "toy/predictions", &body)
        .await;
    assert_eq!(a.status, StatusCode::OK, "{}", a.body);
    assert_eq!(
        a.body,
        json!({
            "accepted": 1,
            "rejected": [{
                "row": 1,
                "code": "non_monotone_quantiles",
                "message": "quantiles not non-decreasing",
            }],
        })
    );
}

#[tokio::test]
async fn post_decisions_records_and_returns_counts() {
    let api = Api::new().await;
    let a = api
        .post(WorkspaceRole::Member, "toy/decisions", &decisions())
        .await;
    assert_eq!(a.status, StatusCode::OK, "{}", a.body);
    assert_eq!(a.body, json!({ "accepted": 2, "rejected": [] }));
    let stored = api.duck("SELECT series_key FROM oxy_airdynamic.decisions ORDER BY series_key");
    assert_eq!(
        stored,
        [
            vec![Some("toy|units|A".into())],
            vec![Some("toy|units|B".into())]
        ],
        "the server builds the series key"
    );
}

#[tokio::test]
async fn post_predictions_over_cap_is_413() {
    let api = Api::new().await;
    let a = api
        .post(
            WorkspaceRole::Member,
            "toy/predictions",
            &predictions(10_001),
        )
        .await;
    assert_eq!(a.status, StatusCode::PAYLOAD_TOO_LARGE, "{}", a.body);
    assert_eq!(code(&a), "airdynamic_too_many_rows");
    assert_eq!(
        a.body["message"],
        "use a warehouse producer for more than 10000 rows"
    );
}

#[tokio::test]
async fn member_without_edit_is_403() {
    let api = Api::new().await;
    for path in ["toy/predictions", "toy/decisions", "toy/rescore"] {
        let a = api.post(WorkspaceRole::Viewer, path, &predictions(1)).await;
        assert_eq!(a.status, StatusCode::FORBIDDEN, "{path}");
    }
    let stored = api.duck(
        "SELECT CAST(count(*) AS VARCHAR) FROM information_schema.tables \
         WHERE table_schema = 'oxy_airdynamic'",
    );
    assert_eq!(
        stored,
        [vec![Some("0".into())]],
        "a refusal touches nothing"
    );
}

#[tokio::test]
async fn unknown_world_is_404() {
    let api = Api::new().await;
    for (role, path, body) in [
        (WorkspaceRole::Member, "nope/predictions", predictions(1)),
        (WorkspaceRole::Member, "nope/decisions", decisions()),
        (WorkspaceRole::Admin, "nope/rescore", json!({})),
    ] {
        let a = api.post(role, path, &body).await;
        assert_eq!(a.status, StatusCode::NOT_FOUND, "{path}: {}", a.body);
        assert_eq!(code(&a), "airdynamic_world_not_found", "{path}");
    }
}

#[tokio::test]
async fn no_airhouse_is_409() {
    let api = Api::over(Some(Arc::new(NoAirhouse)), Setup::Compiled).await;
    let a = api
        .post(WorkspaceRole::Member, "toy/predictions", &predictions(2))
        .await;
    assert_eq!(a.status, StatusCode::CONFLICT, "{}", a.body);
    assert_eq!(code(&a), "airdynamic_no_airhouse");
}

#[tokio::test]
async fn not_compiled_is_503_with_retry_after() {
    let api = Api::over(None, Setup::NotPromoted).await;
    for (role, path) in [
        (WorkspaceRole::Member, "toy/predictions"),
        (WorkspaceRole::Admin, "toy/rescore"),
    ] {
        let a = api.post(role, path, &predictions(1)).await;
        assert_eq!(
            a.status,
            StatusCode::SERVICE_UNAVAILABLE,
            "{path}: {}",
            a.body
        );
        assert_eq!(code(&a), "airdynamic_not_compiled", "{path}");
        assert_eq!(a.headers["retry-after"], "30", "{path}");
    }
}

#[tokio::test]
async fn rescore_needs_admin_and_enqueues() {
    let api = Api::new().await;
    let refused = api
        .post(WorkspaceRole::Member, "toy/rescore?from=95", &json!({}))
        .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);

    let a = api
        .post(WorkspaceRole::Admin, "toy/rescore?from=95", &json!({}))
        .await;
    assert_eq!(a.status, StatusCode::ACCEPTED, "{}", a.body);
    let task_id = a.body["task_id"].as_str().expect("a task id").to_string();
    let (kind, payload) = api.queued(&task_id).await;
    assert_eq!(kind, "airdynamic_score");
    assert_eq!(
        payload,
        json!({ "workspace_id": api.ws, "world": "toy", "force_from": 95 })
    );

    // Pressed twice: the same task.
    let again = api
        .post(WorkspaceRole::Owner, "toy/rescore?from=95", &json!({}))
        .await;
    assert_eq!(again.body["task_id"], task_id.as_str());
}

#[tokio::test]
async fn bad_frame_is_400() {
    let api = Api::new().await;
    let mut short = predictions(2);
    short["entity"] = json!(["e0"]);
    let a = api
        .post(WorkspaceRole::Member, "toy/predictions", &short)
        .await;
    assert_eq!(a.status, StatusCode::BAD_REQUEST, "{}", a.body);
    assert_eq!(code(&a), "airdynamic_bad_frame");

    let decisions = json!({
        "target": ["units"],
        "entity": ["A"],
        "t": [101, 102],
        "action": ["sales.price"],
        "taken": [1.0],
        "policy_version": ["p1"],
    });
    let a = api
        .post(WorkspaceRole::Member, "toy/decisions", &decisions)
        .await;
    assert_eq!(a.status, StatusCode::BAD_REQUEST, "{}", a.body);
    assert_eq!(code(&a), "airdynamic_bad_frame");

    let a = api
        .send(
            WorkspaceRole::Member,
            "toy/predictions",
            Body::from("{not json"),
        )
        .await;
    assert_eq!(a.status, StatusCode::BAD_REQUEST);
    assert_eq!(code(&a), "airdynamic_bad_frame");
}

/// The rejected-row codes are a wire contract: one snake_case name per `IssueCode`.
#[test]
fn issue_codes_are_pinned() {
    use oxy_airdynamic::error::IssueCode::*;
    use oxy_api_airdynamic::api::record::issue_code;
    let pinned = [
        (NanValue, "nan_value"),
        (LoAboveHi, "lo_above_hi"),
        (NonMonotoneQuantiles, "non_monotone_quantiles"),
        (QuantileOutsideSupport, "quantile_outside_support"),
        (ObsOutsideSupport, "obs_outside_support"),
        (Leak, "leak"),
        (AfterSettled, "after_settled"),
        (NegativeHorizon, "negative_horizon"),
        (DuplicateId, "duplicate_id"),
    ];
    for (c, name) in pinned {
        assert_eq!(issue_code(c), name);
    }
}

/// A row the promoted revision holds but this binary cannot use (its `schema_hash` drifted)
/// is not compiled, retryable (plan S4), not an unknown world.
#[tokio::test]
async fn drifted_definition_is_503_with_retry_after() {
    let api = Api::over(None, Setup::Drifted).await;
    for (role, path, body) in [
        (WorkspaceRole::Member, "toy/predictions", predictions(1)),
        (WorkspaceRole::Member, "toy/decisions", decisions()),
        (WorkspaceRole::Admin, "toy/rescore", json!({})),
    ] {
        let a = api.post(role, path, &body).await;
        assert_eq!(
            a.status,
            StatusCode::SERVICE_UNAVAILABLE,
            "{path}: {}",
            a.body
        );
        assert_eq!(code(&a), "airdynamic_not_compiled", "{path}");
        assert_eq!(a.headers["retry-after"], "30", "{path}");
    }
}

#[tokio::test]
async fn decision_for_an_undeclared_target_is_refused() {
    let api = Api::new().await;
    let mut body = decisions();
    body["target"] = json!(["units", "revenue"]);
    let a = api
        .post(WorkspaceRole::Member, "toy/decisions", &body)
        .await;
    assert_eq!(a.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", a.body);
    assert_eq!(code(&a), "airdynamic_refused");
    assert!(
        a.body["message"]
            .as_str()
            .unwrap()
            .contains("target `revenue`"),
        "{}",
        a.body
    );
    let tables = api.duck(
        "SELECT CAST(count(*) AS VARCHAR) FROM information_schema.tables \
         WHERE table_schema = 'oxy_airdynamic'",
    );
    assert_eq!(tables, [vec![Some("0".into())]], "refused before any I/O");
}

#[tokio::test]
async fn malformed_from_is_400() {
    let api = Api::new().await;
    let a = api
        .post(
            WorkspaceRole::Admin,
            "toy/rescore?from=yesterday",
            &json!({}),
        )
        .await;
    assert_eq!(a.status, StatusCode::BAD_REQUEST, "{}", a.body);
    assert_eq!(code(&a), "airdynamic_bad_frame");
}

/// The target is compared to the declared names exactly: `units|x` with entity `A` builds the
/// same key prefix as target `units`, and is still refused.
#[tokio::test]
async fn decision_target_with_a_pipe_is_refused() {
    let api = Api::new().await;
    let mut body = decisions();
    body["target"] = json!(["units", "units|x"]);
    let a = api
        .post(WorkspaceRole::Member, "toy/decisions", &body)
        .await;
    assert_eq!(a.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", a.body);
    assert_eq!(code(&a), "airdynamic_refused");
    assert!(
        a.body["message"].as_str().unwrap().contains("`units|x`"),
        "{}",
        a.body
    );
}
