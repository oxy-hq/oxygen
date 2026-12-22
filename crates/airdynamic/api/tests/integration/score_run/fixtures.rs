//! One score stack: a migrated Postgres with a workspace serving a revision, the DuckDB
//! stand-in for its Airhouse (or one that has none), a fixed clock and a fake semantic
//! reader over `production_ports`.

use crate::control::support::{self, Definition};
use crate::duckdb_airhouse::DuckDbAirhouse;
use crate::routes::TestPlatform;
use agentic_core::delegation::{NO_CLAIM, TaskAssignment, TaskOutcome, TaskSpec};
use agentic_core::task_executor::TaskExecutor;
use async_trait::async_trait;
use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use chrono::NaiveDate;
use oxy_airdynamic::batch::TargetId;
use oxy_airdynamic::ports::control::{Clock, DefinitionStore};
use oxy_airdynamic::ports::semantic::{Column, RowQuery, SemanticReader, StageRows};
use oxy_airdynamic::ports::store::{Prior, ReadScope, Window};
use oxy_airdynamic::ports::{PortError, Ports, RecordPorts, RecordTarget};
use oxy_airdynamic::prediction::{RecordCall, record_predictions};
use oxy_airdynamic::rows::ProducerRows;
use oxy_airdynamic_wire::codes::{PredictionSource, WorldKind};
use oxy_airdynamic_wire::world::{parse_world, schema_hash};
use oxy_airlayer_compat::MetricTreeRunner;
use oxy_api_airdynamic::score_task::{
    AIRDYNAMIC_SCORE_KIND, ScoreExecutor, ScorePayload, enqueue_score, score_policy,
};
use oxy_api_airdynamic::{
    AirdynamicState, AirhouseSql, LiveAirhouseStore, PostgresDefinitionStore, StoreError,
    production_ports,
};
use oxy_authz::WorkspaceRole;
use oxy_authz::workspace_role::EffectiveWorkspaceRole;
use oxy_surface_core::decision_ports::WorkspaceSemantics;
use sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, Statement};
use sea_orm_migration::MigratorTrait;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use tower::ServiceExt;
use uuid::Uuid;

pub const WORLD: &str = "toy";
pub const DAY_US: i64 = 86_400_000_000;
const HOUR_US: i64 = 3_600_000_000;
/// Day 106 at 06:30Z, 15:30 in Tokyo: the window is `[100, 105]`, settled through 104.
pub const NOW: i64 = 106 * DAY_US + 6 * HOUR_US + HOUR_US / 2;

/// The toy world in Tokyo: one push producer, the zero reference, scored day by day.
fn yaml(head: &str) -> String {
    format!(
        r#"
name: toy
{head}
stages:
  - name: daily
    grain: {{ entity: stores.store, time: sales.day, step: day, timezone: Asia/Tokyo }}
targets:
  - {{ name: units, stage: daily, actual: sales.units, support: [0, .inf] }}
producers:
  - {{ name: pusher, source: push, targets: [units] }}
scoring:
  schedule: "0 5 * * *"
  observation_lag: 1d
  settle_after: 2d
  restatement_lookback: 5d
  references: [zero]
  horizons: [1]
  coverage: [0.8]
"#
    )
}

pub fn exact_yaml() -> String {
    yaml("observe: exact")
}

pub fn module_yaml() -> String {
    yaml("module: ./toy.world.ts")
}

/// Step `t`'s local start as DuckDB prints a `TIMESTAMP`.
pub fn local_day_start(t: i64) -> String {
    let day = NaiveDate::from_ymd_opt(1970, 1, 1).unwrap() + chrono::Days::new(t as u64);
    day.and_hms_opt(0, 0, 0)
        .unwrap()
        .format("%Y-%m-%d %H:%M:%S")
        .to_string()
}

/// S8's delay before retry `n` (0-based), in milliseconds.
pub fn backoff_ms(n: u32) -> u64 {
    let retry = score_policy().retry.expect("a retry policy");
    retry.backoff.delay_for_attempt(n).as_millis() as u64
}

/// The single cell of a one-row, one-column result.
pub fn scalar(rows: &[Vec<Option<String>>]) -> String {
    assert_eq!(rows.len(), 1, "{rows:?}");
    rows[0][0].clone().expect("a value")
}

/// The committed read, floats by their bits.
pub fn prior_bits(p: &Prior) -> Vec<String> {
    let o = &p.observations;
    let mut out: Vec<String> = (0..o.len())
        .map(|i| {
            let (lo, hi) = (o.lo[i].to_bits(), o.hi[i].to_bits());
            format!(
                "obs {:?} {:?} {} {lo} {hi} {:?} {:?} {}",
                o.series[i], o.target[i], o.t[i], o.kind[i], o.obs_version[i], o.observed_at[i]
            )
        })
        .collect();
    for b in &p.predictions {
        let q: Vec<u64> = b.q.iter().map(|v| v.to_bits()).collect();
        let levels: Vec<u64> = b.levels.iter().map(|v| v.to_bits()).collect();
        out.push(format!(
            "pred {:?} {levels:?} {q:?} {:?}",
            b.id, b.recorded_at
        ));
    }
    out.extend(
        p.scored
            .iter()
            .map(|(id, v)| format!("scored {id:?} {v:?}")),
    );
    let s = &p.state;
    out.extend((0..s.len()).map(|i| {
        format!(
            "state {:?} {} {:?} {}",
            s.series[i],
            s.t[i],
            s.feature[i],
            s.value[i].to_bits()
        )
    }));
    out
}

pub struct FixedClock(AtomicI64);

impl Clock for FixedClock {
    fn now_us(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }
}

/// Stage rows set by the test, answered for the queried step range.
#[derive(Default)]
pub struct FakeReader(Mutex<Vec<(&'static str, i64, Option<f64>)>>);

#[async_trait]
impl SemanticReader for FakeReader {
    async fn rows(&self, q: &RowQuery) -> Result<StageRows, PortError> {
        let rows: Vec<_> = (self.0.lock().unwrap().iter())
            .filter(|r| (q.from..=q.to).contains(&r.1))
            .copied()
            .collect();
        let units = Column::F64(rows.iter().map(|r| r.2).collect());
        Ok(StageRows {
            entity: rows.iter().map(|r| Arc::from(r.0)).collect(),
            t: rows.iter().map(|r| r.1).collect(),
            columns: BTreeMap::from([("sales.units".to_string(), units)]),
        })
    }
}

/// `production_ports` needs a workspace semantics; the tests replace its reader.
struct NoSemantics;

#[async_trait]
impl WorkspaceSemantics for NoSemantics {
    async fn system_runner(
        &self,
        _: &DatabaseConnection,
        _: Uuid,
    ) -> Result<Arc<dyn MetricTreeRunner>, String> {
        Err("the test reads through its fake".into())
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

pub struct Stack {
    pub db: DatabaseConnection,
    pub ws: Uuid,
    rev: Uuid,
    duck: Arc<DuckDbAirhouse>,
    sql: Arc<dyn AirhouseSql>,
    store: Arc<LiveAirhouseStore>,
    reader: Arc<FakeReader>,
    clock: Arc<FixedClock>,
}

impl Stack {
    pub async fn new() -> Self {
        Self::over(None).await
    }

    pub async fn without_airhouse() -> Self {
        Self::over(Some(Arc::new(NoAirhouse))).await
    }

    async fn over(sql: Option<Arc<dyn AirhouseSql>>) -> Self {
        let db = support::db().await;
        let ws = Uuid::new_v4();
        let rev = support::promoted(&db, ws).await;
        let duck = Arc::new(DuckDbAirhouse::new());
        let sql = sql.unwrap_or_else(|| duck.clone());
        Self {
            db,
            ws,
            rev,
            duck,
            sql: sql.clone(),
            store: Arc::new(LiveAirhouseStore::new(sql)),
            reader: Arc::new(FakeReader::default()),
            clock: Arc::new(FixedClock(AtomicI64::new(NOW))),
        }
    }

    /// `production_ports`, with the test's store, reader and clock.
    pub fn ports(&self) -> Ports {
        Ports {
            store: self.store.clone(),
            semantic: self.reader.clone(),
            clock: self.clock.clone(),
            ..production_ports(self.db.clone(), Arc::new(NoSemantics), None)
        }
    }

    pub fn store(&self) -> &LiveAirhouseStore {
        &self.store
    }

    /// The world compiled at the served revision from `source`.
    pub async fn compile(&self, source: &str) {
        self.compile_world(WORLD, source).await;
    }

    /// `source` compiled at the served revision as the world `name` (its `name:` is the
    /// source's own).
    pub async fn compile_world(&self, name: &str, source: &str) {
        let hash = schema_hash(&parse_world(source).expect("the test world parses"));
        let d = Definition {
            ws: self.ws,
            rev: self.rev,
            world: name,
            source,
            schema_hash: hex::encode(hash),
        };
        support::define(&self.db, d).await;
    }

    /// The pusher's `units` for A and B at t = 101, issued the day before, through the one
    /// writer (source `Http`).
    pub async fn record_two(&self) {
        let issued = 100 * DAY_US + 12 * HOUR_US;
        self.clock.0.store(issued, Ordering::SeqCst);
        let ports = self.ports();
        let p = RecordPorts {
            store: ports.store,
            ledger: ports.ledger,
            registry: ports.registry,
            clock: ports.clock,
        };
        let world = PostgresDefinitionStore::new(self.db.clone())
            .load(self.ws, &self.rev.to_string(), WORLD)
            .await
            .unwrap()
            .expect("compiled");
        let at = RecordTarget {
            workspace_id: self.ws,
            world: WORLD.into(),
            app_id: Uuid::from_u128(9),
            environment: "production".into(),
        };
        let call = RecordCall {
            at: &at,
            world: &world,
            world_kind: WorldKind::Real,
            source: PredictionSource::Http,
        };
        let rows = ProducerRows {
            producer: Arc::from("pusher"),
            target: vec![TargetId::from("units"); 2],
            entity: vec![Arc::from("A"), Arc::from("B")],
            t: vec![101; 2],
            issued_at: vec![issued; 2],
            model_version: vec![Arc::from("v1"); 2],
            config_hash: vec![Arc::from("c1"); 2],
            levels: vec![0.1, 0.5, 0.9],
            q: vec![10.0, 20.0, 40.0, 1.0, 5.0, 9.0],
            point: vec![None; 2],
            prob: vec![None; 2],
            epistemic_sd: vec![None; 2],
            features: BTreeMap::new(),
            feature_available_at: BTreeMap::new(),
        };
        let out = record_predictions(&p, &call, rows).await.unwrap();
        assert_eq!(out.accepted, 2, "{:?}", out.rejected);
        self.clock.0.store(NOW, Ordering::SeqCst);
    }

    /// Makes `world`'s stored `schema_hash` one this binary does not compute.
    pub async fn corrupt_hash(&self, world: &str) {
        support::exec(
            &self.db,
            "UPDATE airdynamic_definitions SET schema_hash = $1 WHERE world = $2 AND workspace_id = $3",
            vec!["00".repeat(16).into(), world.into(), self.ws.into()],
        )
        .await;
    }

    /// The record writer's ports over this stack: `ports()`' store, ledger, registry and clock.
    pub fn record_ports(&self) -> RecordPorts {
        let ports = self.ports();
        RecordPorts {
            store: ports.store,
            ledger: ports.ledger,
            registry: ports.registry,
            clock: ports.clock,
        }
    }

    /// The world compiled at the served revision, as `DefinitionStore::promoted_worlds` reads
    /// them.
    pub fn definitions(&self) -> PostgresDefinitionStore {
        PostgresDefinitionStore::new(self.db.clone())
    }

    /// The stage rows the reader answers: (entity, t, units).
    pub fn observe_rows(&self, rows: Vec<(&'static str, i64, Option<f64>)>) {
        *self.reader.0.lock().unwrap() = rows;
    }

    /// A: 15 at t = 101, null at 102 (a `Missing` check); B: 7 at 101.
    pub fn observe(&self) {
        *self.reader.0.lock().unwrap() = vec![
            ("A", 101, Some(15.0)),
            ("A", 102, None),
            ("B", 101, Some(7.0)),
        ];
    }

    /// One `airdynamic_score` task through `ScoreExecutor`, to its outcome.
    pub async fn run_task(&self) -> TaskOutcome {
        let payload = ScorePayload {
            workspace_id: self.ws,
            world: WORLD.into(),
            force_from: None,
        };
        let id = Uuid::new_v4().to_string();
        let assignment = TaskAssignment {
            task_id: id.clone(),
            parent_task_id: None,
            run_id: id,
            spec: TaskSpec::Custom {
                kind: AIRDYNAMIC_SCORE_KIND.into(),
                payload: serde_json::to_value(&payload).unwrap(),
            },
            policy: Some(score_policy()),
            claim_epoch: NO_CLAIM,
        };
        let mut task = ScoreExecutor::new(self.ports())
            .execute(assignment)
            .await
            .expect("the task starts");
        task.outcomes.recv().await.expect("a terminal outcome")
    }

    /// Whether the queue's retry rule (`next_delay`) retries a first failure reading `why`
    /// under S8.
    pub fn policy_retries(&self, why: &str) -> bool {
        let state = oxy_airconductor::crud::RetryState {
            retry: score_policy().retry,
            spent: 0,
        };
        state.next_delay(why).is_some()
    }

    pub fn scope(&self) -> ReadScope {
        ReadScope {
            workspace_id: self.ws,
            world: Arc::from(WORLD),
            world_kind: WorldKind::Real,
            window: Window {
                from: 0,
                to: 1_000,
                settled_through: 1_000,
            },
            obs_from: 0,
            warehouse_issued_from_us: 0,
            warehouse_issued_to_us: 0,
            first_seen: vec![],
        }
    }

    /// `GET /api/{ws}/airdynamic/worlds/toy{path}` through the real router, as a Viewer: what
    /// the read routes answer over this stack's runs.
    pub async fn read(&self, path: &str) -> serde_json::Value {
        let state = AirdynamicState {
            platform: Arc::new(TestPlatform(self.db.clone())),
            queue: Arc::new(oxy_airconductor::task_queue::DurableTaskQueue),
            airhouse: self.sql.clone(),
            clock: self.clock.clone(),
            apps: crate::routes::TestApps::publishing(false),
        };
        let router = Router::new()
            .nest("/api/{workspace_id}", oxy_api_airdynamic::routes(state))
            .layer(axum::middleware::from_fn(
                |mut req: Request<Body>, next: axum::middleware::Next| {
                    req.extensions_mut()
                        .insert(EffectiveWorkspaceRole(WorkspaceRole::Viewer));
                    next.run(req)
                },
            ));
        let req = Request::builder()
            .uri(format!("/api/{}/airdynamic/worlds/{WORLD}{path}", self.ws))
            .body(Body::empty())
            .unwrap();
        let res = router.oneshot(req).await.expect("oneshot");
        assert_eq!(res.status(), StatusCode::OK, "GET {path}");
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .expect("body");
        serde_json::from_slice(&bytes).expect("a JSON body")
    }

    pub fn duck(&self, sql: &str) -> Vec<Vec<Option<String>>> {
        self.duck
            .query_now(sql)
            .unwrap_or_else(|e| panic!("{sql}: {e:?}"))
    }

    async fn pg_one(&self, sql: &str, values: Vec<sea_orm::Value>) -> Option<sea_orm::QueryResult> {
        self.db
            .query_one_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                sql,
                values,
            ))
            .await
            .unwrap_or_else(|e| panic!("{sql}: {e}"))
    }

    pub async fn live_watermark(&self) -> Option<i64> {
        let row = self
            .pg_one(
                "SELECT live_watermark FROM airdynamic_watermarks WHERE workspace_id = $1",
                vec![self.ws.into()],
            )
            .await?;
        row.try_get("", "live_watermark").unwrap()
    }

    /// Check summary rows of the score run (the one with a `score` marker).
    pub async fn score_check_summaries(&self) -> i64 {
        let run = scalar(
            &self.duck("SELECT run_id FROM oxy_airdynamic.run_commits WHERE kind = 'score'"),
        );
        let row = self
            .pg_one(
                "SELECT count(*) AS n FROM airdynamic_check_summaries \
                 WHERE workspace_id = $1 AND run_id = $2",
                vec![self.ws.into(), run.into()],
            )
            .await
            .expect("a count");
        row.try_get("", "n").unwrap()
    }

    /// `enqueue_score` over the real queue; the runtime's tables are migrated first.
    pub async fn enqueue(&self, p: &ScorePayload) -> String {
        agentic_runtime::migration::RuntimeMigrator::up(&self.db, None)
            .await
            .expect("runtime migrator");
        let queue = oxy_airconductor::task_queue::DurableTaskQueue;
        enqueue_score(&self.db, &queue, p).await.expect("enqueued")
    }

    /// The queued task's `Custom` kind and its stored policy.
    pub async fn queued_task(&self, task_id: &str) -> (String, serde_json::Value) {
        let row = self
            .pg_one(
                "SELECT spec ->> 'kind' AS kind, policy FROM agentic_task_queue \
                 WHERE task_id = $1 AND parent_task_id IS NULL",
                vec![task_id.into()],
            )
            .await
            .expect("the task is queued");
        (
            row.try_get("", "kind").unwrap(),
            row.try_get("", "policy").unwrap(),
        )
    }

    pub async fn root_source_type(&self, run_id: &str) -> String {
        let row = self
            .pg_one(
                "SELECT source_type FROM agentic_runs WHERE id = $1 AND parent_run_id IS NULL",
                vec![run_id.into()],
            )
            .await
            .expect("the root run row");
        row.try_get("", "source_type").unwrap()
    }

    /// `airdynamic_score` run rows of the workspace.
    pub async fn score_roots(&self) -> i64 {
        let row = self
            .pg_one(
                "SELECT count(*) AS n FROM agentic_runs \
                 WHERE workspace_id = $1 AND source_type = 'airdynamic_score'",
                vec![self.ws.into()],
            )
            .await
            .expect("a count");
        row.try_get("", "n").unwrap()
    }

    /// Airdynamic ledger rows of the workspace.
    pub async fn ledger_runs(&self) -> i64 {
        let row = self
            .pg_one(
                "SELECT count(*) AS n FROM airdynamic_watermarks WHERE workspace_id = $1",
                vec![self.ws.into()],
            )
            .await
            .expect("a count");
        row.try_get("", "n").unwrap()
    }
}
