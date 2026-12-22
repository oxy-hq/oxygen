//! The replay gate end to end (plan 5, Task 7): a build of a module world, stored in the build
//! store and run in a real V8 isolate (the custom-apps world host), replayed over a fake
//! semantic reader by `GateExecutor`, its verdict recorded on Postgres.

use super::support::{self, Definition, WORLD_YAML};
use agentic_core::delegation::{NO_CLAIM, TaskAssignment, TaskOutcome, TaskSpec};
use agentic_core::task_executor::TaskExecutor;
use async_trait::async_trait;
use oxy_airdynamic::gate::{GATE_STEPS, GateReport};
use oxy_airdynamic::ports::PortError;
use oxy_airdynamic::ports::control::{ClaimOutcome, Clock, RunLedger};
use oxy_airdynamic::ports::semantic::{Column, RowQuery, SemanticReader, StageRows};
use oxy_airdynamic::testkit::{WORLD, job};
use oxy_airdynamic_wire::world::{parse_world, schema_hash};
use oxy_api_airdynamic::builds;
use oxy_api_airdynamic::gate_replay::{GatePorts, SCHEMA_MISMATCH};
use oxy_api_airdynamic::gate_task::{
    AIRDYNAMIC_GATE_SOURCE_TYPE, COULD_NOT_RUN, GateExecutor, GatePayload, gate_policy,
};
use oxy_api_airdynamic::score_task::RETRYABLE;
use oxy_api_airdynamic::semantic::DATA_FAULT;
use oxy_api_airdynamic::{
    HostModuleRunner, ModuleLimits, PostgresDefinitionStore, PostgresRunLedger, store_key,
};
use oxy_custom_apps_isolate::world::WorldHost;
use oxy_surface_core::airdynamic_seam::WORLD_MODULE_PATH;
use sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, Statement};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use uuid::Uuid;

const DAY_US: i64 = 86_400_000_000;
const HOUR_US: i64 = 3_600_000_000;
/// Day 106 at 06:30Z: `to` is 105 (one day of observation lag) and `settled_through` 104
/// (two days to settle), so the replay reads `[104 − GATE_STEPS, 105]`.
const NOW: i64 = 106 * DAY_US + 6 * HOUR_US + HOUR_US / 2;
const TO: i64 = 105;
const SETTLED: i64 = 104;

/// The contract world's `observe`, as the built-in answers it: a null is `missing`, a value
/// past `settledThrough` `unsettled`, any other `exact`. `bump` is added to both bounds of a
/// value row (0 for a well-formed module).
fn observe_js(prelude: &str, bump: &str) -> String {
    format!(
        r#"
{prelude}
export function observe(rows, cx) {{
  const n = rows.length;
  const y = rows["sales.units"];
  const lo = new Float64Array(n), hi = new Float64Array(n), kind = new Uint8Array(n);
  for (let i = 0; i < n; i++) {{
    if (Number.isNaN(y[i])) {{ lo[i] = -Infinity; hi[i] = Infinity; kind[i] = 4; continue; }}
    const b = {bump};
    lo[i] = y[i] - b; hi[i] = y[i] + b;
    kind[i] = rows.t[i] > cx.settledThrough ? 6 : 0;
  }}
  return {{ length: n, series: rows.series, target: Array.from({{ length: n }}, () => "units"),
           t: rows.t, lo, hi, kind }};
}}
"#
    )
}

const THROWING: &str = r#"
class DecisionRowError extends Error {
  constructor(row, message) { super(message); this.name = "DecisionRowError"; this.row = row; }
}
export function observe(rows, cx) { throw new DecisionRowError(2, "no units here"); }
"#;

const ENDLESS: &str = "export function observe(rows, cx) { while (true) {} }";

struct FixedClock;

impl Clock for FixedClock {
    fn now_us(&self) -> i64 {
        NOW
    }
}

/// Stage rows for any query, filtered to its step range; or an outage, malformed data, or a
/// panic.
#[derive(Default)]
struct FakeReader {
    rows: Mutex<Vec<(&'static str, i64, Option<f64>)>>,
    queries: Mutex<Vec<(i64, i64)>>,
    down: bool,
    malformed: bool,
    panics: bool,
}

#[async_trait]
impl SemanticReader for FakeReader {
    async fn rows(&self, q: &RowQuery) -> Result<StageRows, PortError> {
        self.queries.lock().unwrap().push((q.from, q.to));
        if self.down {
            return Err(PortError::Unavailable("the semantic model is down".into()));
        }
        if self.malformed {
            let why = format!("{DATA_FAULT}: a row with a NULL entity");
            return Err(PortError::Unavailable(why));
        }
        assert!(!self.panics, "the reader panics");
        let rows: Vec<_> = (self.rows.lock().unwrap().iter())
            .filter(|r| (q.from..=q.to).contains(&r.1))
            .copied()
            .collect();
        Ok(StageRows {
            entity: rows.iter().map(|r| Arc::from(r.0)).collect(),
            t: rows.iter().map(|r| r.1).collect(),
            columns: BTreeMap::from([(
                "sales.units".to_string(),
                Column::F64(rows.iter().map(|r| r.2).collect()),
            )]),
        })
    }
}

/// A: 100..=105 with a null at 102, B: 101; and one row before the window, never read.
fn history() -> Vec<(&'static str, i64, Option<f64>)> {
    vec![
        ("A", 10, Some(1.0)),
        ("A", 100, Some(4.0)),
        ("A", 101, Some(5.0)),
        ("A", 102, None),
        ("A", 103, Some(6.0)),
        ("A", 104, Some(7.0)),
        ("A", 105, Some(8.0)),
        ("B", 101, Some(2.0)),
    ]
}

struct Gate {
    db: DatabaseConnection,
    ws: Uuid,
    build: Uuid,
    reader: Arc<FakeReader>,
    _dir: tempfile::TempDir,
}

impl Gate {
    /// A workspace serving the contract world, a staging build of it holding `js`, compiled
    /// against `build_hash` (the world's own when `None`).
    async fn new(js: &str, build_hash: Option<[u8; 16]>, reader: FakeReader) -> Self {
        let dir = tempfile::tempdir().unwrap();
        // SAFETY: set before any build-store call, in a process of its own (nextest).
        unsafe {
            std::env::remove_var(oxy_custom_apps::build_store::BUCKET_VAR);
            std::env::set_var("OXY_STATE_DIR", dir.path());
        }
        let db = support::db().await;
        let ws = Uuid::new_v4();
        let rev = support::promoted(&db, ws).await;
        let hash = schema_hash(&parse_world(WORLD_YAML).unwrap());
        let d = Definition {
            ws,
            rev,
            world: WORLD,
            source: WORLD_YAML,
            schema_hash: hex::encode(hash),
        };
        support::define(&db, d).await;
        let build =
            support::serve_build(&db, ws, WORLD, "staging", build_hash.unwrap_or(hash)).await;
        let files = vec![(WORLD_MODULE_PATH.to_string(), js.as_bytes().to_vec())];
        oxy_custom_apps::build_store::put_build(store_key(ws, WORLD), &build.to_string(), files)
            .await
            .expect("the build is stored");
        *reader.rows.lock().unwrap() = history();
        Self {
            db,
            ws,
            build,
            reader: Arc::new(reader),
            _dir: dir,
        }
    }

    fn ports(&self, call_secs: u64) -> GatePorts {
        let limits = ModuleLimits {
            heap_mb: 64,
            call_secs,
        };
        GatePorts {
            db: self.db.clone(),
            definitions: Arc::new(PostgresDefinitionStore::new(self.db.clone())),
            semantic: self.reader.clone(),
            module: HostModuleRunner::with_limits(Some(Arc::new(WorldHost::new())), limits),
            clock: Arc::new(FixedClock),
        }
    }

    /// One `airdynamic_gate` task to its outcome, each module call under `call_secs`.
    async fn run(&self, call_secs: u64) -> TaskOutcome {
        self.run_build(self.build, call_secs).await
    }

    /// One `airdynamic_gate` task of `build` to its outcome.
    async fn run_build(&self, build: Uuid, call_secs: u64) -> TaskOutcome {
        let payload = GatePayload {
            workspace_id: self.ws,
            world: WORLD.into(),
            build,
        };
        let id = Uuid::new_v4().to_string();
        let assignment = TaskAssignment {
            task_id: id.clone(),
            parent_task_id: None,
            run_id: id,
            spec: TaskSpec::Custom {
                kind: AIRDYNAMIC_GATE_SOURCE_TYPE.into(),
                payload: serde_json::to_value(&payload).unwrap(),
            },
            policy: Some(gate_policy()),
            claim_epoch: NO_CLAIM,
        };
        let mut task = GateExecutor::new(self.ports(call_secs))
            .execute(assignment)
            .await
            .expect("the task starts");
        task.outcomes.recv().await.expect("a terminal outcome")
    }

    /// The task done, and the report it recorded.
    async fn verdict(&self, call_secs: u64) -> GateReport {
        let outcome = self.run(call_secs).await;
        assert!(matches!(outcome, TaskOutcome::Done { .. }), "{outcome:?}");
        self.report().await.expect("a recorded report")
    }

    async fn report(&self) -> Option<GateReport> {
        builds::gate_of(&self.db, self.ws, WORLD, Some(self.build))
            .await
            .unwrap()
    }

    async fn one(&self, sql: &str) -> Option<serde_json::Value> {
        let row = self
            .db
            .query_one_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                sql,
                [self.ws.into()],
            ))
            .await
            .unwrap_or_else(|e| panic!("{sql}: {e}"))?;
        row.try_get("", "v").unwrap()
    }

    /// Staging's `served_at`, in UTC microseconds.
    async fn served_at(&self) -> Option<i64> {
        let v = self
            .one(
                "SELECT to_jsonb((extract(epoch FROM served_at) * 1000000)::bigint) AS v \
                 FROM airdynamic_environments WHERE workspace_id = $1 AND environment = 'staging'",
            )
            .await?;
        v.as_i64()
    }
}

fn failed(outcome: TaskOutcome) -> String {
    match outcome {
        TaskOutcome::Failed(why) => why,
        other => panic!("expected a failure, got {other:?}"),
    }
}

/// The only failure of a failed report: (export, why).
fn only_failure(r: &GateReport) -> (&str, &str) {
    assert!(!r.passed, "{r:?}");
    assert_eq!(r.failures.len(), 1, "{r:?}");
    (&r.failures[0].export, &r.failures[0].why)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_good_build_passes_and_stamps_served_at() {
    let g = Gate::new(&observe_js("", "0"), None, FakeReader::default()).await;
    let r = g.verdict(30).await;
    assert_eq!(
        r,
        GateReport {
            passed: true,
            at: NOW,
            steps: [SETTLED - GATE_STEPS, TO],
            rows: 7,
            failures: vec![],
        }
    );
    assert_eq!(
        *g.reader.queries.lock().unwrap(),
        [(SETTLED - GATE_STEPS, TO)]
    );
    assert_eq!(g.served_at().await, Some(NOW));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_throwing_build_fails_with_the_row_named() {
    let g = Gate::new(THROWING, None, FakeReader::default()).await;
    let r = g.verdict(30).await;
    // Rows read in (entity, t) order: A 100, 101, 102, …; row 2 is A at 102.
    assert_eq!(only_failure(&r), ("observe", "threw at row 2 (step 102)"));
    assert_eq!(g.served_at().await, None, "a failed gate stamps nothing");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_endless_build_fails_on_time() {
    let g = Gate::new(ENDLESS, None, FakeReader::default()).await;
    let r = g.verdict(1).await;
    assert_eq!(
        only_failure(&r),
        (
            "observe",
            "stopped at the 1 s time limit (OXY_AIRDYNAMIC_MODULE_SECS)"
        )
    );
    assert_eq!(g.served_at().await, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_random_build_fails_check_same() {
    // A counter in module scope: the second call on the same session answers other bounds.
    let js = observe_js("let calls = 0;\nconst bump = () => calls;", "bump()");
    let js = js.replace(
        "const n = rows.length;",
        "calls += 1;\n  const n = rows.length;",
    );
    let g = Gate::new(&js, None, FakeReader::default()).await;
    let r = g.verdict(30).await;
    let (export, why) = only_failure(&r);
    assert_eq!(export, "observe");
    assert_eq!(
        why,
        "two calls with the same seed differ at row 0 (target units, step 100): the bounds differ"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_mismatched_schema_hash_fails_the_gate() {
    let g = Gate::new(&observe_js("", "0"), Some([9; 16]), FakeReader::default()).await;
    let r = g.verdict(30).await;
    assert_eq!(only_failure(&r), ("world", SCHEMA_MISMATCH));
    assert!(
        g.reader.queries.lock().unwrap().is_empty(),
        "nothing is replayed"
    );
    assert_eq!(g.served_at().await, None);
}

/// The gate has no store, ledger or effect sink to write with (`GatePorts`), so its Airhouse
/// append count is 0 by construction; what it could still touch in Postgres is checked here:
/// the world's watermark row and its check summaries are as they were.
#[tokio::test(flavor = "multi_thread")]
async fn the_gate_writes_no_airhouse_rows() {
    let g = Gate::new(&observe_js("", "0"), None, FakeReader::default()).await;
    let ledger = PostgresRunLedger::new(g.db.clone());
    let ClaimOutcome::Claimed(claim) = ledger.claim(&job(g.ws)).await.unwrap() else {
        panic!("busy");
    };
    ledger.advance(&job(g.ws), &claim, 99).await.unwrap();
    let watermark = "SELECT jsonb_agg(to_jsonb(w)) AS v FROM airdynamic_watermarks w \
                     WHERE workspace_id = $1";
    let summaries = "SELECT to_jsonb(count(*)) AS v FROM airdynamic_check_summaries \
                     WHERE workspace_id = $1";
    let before = (g.one(watermark).await, g.one(summaries).await);
    assert!(g.verdict(30).await.passed);
    assert_eq!((g.one(watermark).await, g.one(summaries).await), before);
}

/// A node with no V8 cannot judge a build: it records no verdict and the queue retries, so a
/// node that runs modules takes the gate.
#[tokio::test(flavor = "multi_thread")]
async fn a_node_without_v8_records_no_verdict() {
    let g = Gate::new(&observe_js("", "0"), None, FakeReader::default()).await;
    let mut ports = g.ports(30);
    ports.module = HostModuleRunner::with_limits(
        None,
        ModuleLimits {
            heap_mb: 64,
            call_secs: 30,
        },
    );
    let payload = GatePayload {
        workspace_id: g.ws,
        world: WORLD.into(),
        build: g.build,
    };
    let stop = oxy_api_airdynamic::gate_replay::replay(&ports, &payload).await;
    assert!(
        matches!(
            stop,
            Err(oxy_api_airdynamic::gate_replay::GateStop::Retry(_))
        ),
        "{stop:?}"
    );
    assert_eq!(g.report().await, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unavailable_stage_read_retries_and_records_nothing() {
    let reader = FakeReader {
        down: true,
        ..FakeReader::default()
    };
    let g = Gate::new(&observe_js("", "0"), None, reader).await;
    let why = failed(g.run(30).await);
    assert!(why.starts_with(RETRYABLE), "{why}");
    let state = oxy_airconductor::crud::RetryState {
        retry: gate_policy().retry,
        spent: 0,
    };
    assert!(state.next_delay(&why).is_some(), "the queue retries it");
    assert_eq!(g.report().await, None, "no verdict is recorded");
}

/// Publishing before the world file is pushed (the natural order for a new world): no
/// compiled definition, so the gate fails the build for good, and says to publish again.
#[tokio::test(flavor = "multi_thread")]
async fn a_world_not_compiled_yet_fails_the_gate() {
    let g = Gate::new(&observe_js("", "0"), None, FakeReader::default()).await;
    g.db.execute_raw(Statement::from_sql_and_values(
        DbBackend::Postgres,
        "DELETE FROM airdynamic_definitions WHERE workspace_id = $1",
        [g.ws.into()],
    ))
    .await
    .unwrap();
    let r = g.verdict(30).await;
    assert_eq!(only_failure(&r), ("world", SCHEMA_MISMATCH));
    assert!(
        SCHEMA_MISMATCH.ends_with("then publish again"),
        "{SCHEMA_MISMATCH}"
    );
    assert!(g.reader.queries.lock().unwrap().is_empty());
    assert_eq!(g.served_at().await, None);
}

/// Malformed data reads the same on every retry, so it is the build's verdict, not a retry.
#[tokio::test(flavor = "multi_thread")]
async fn a_malformed_stage_read_fails_the_gate() {
    let reader = FakeReader {
        malformed: true,
        ..FakeReader::default()
    };
    let g = Gate::new(&observe_js("", "0"), None, reader).await;
    let r = g.verdict(30).await;
    let (export, why) = only_failure(&r);
    assert_eq!(export, "stage");
    assert!(why.starts_with(DATA_FAULT), "{why}");
    assert_eq!(g.served_at().await, None);
}

/// A gate that panics records a failed verdict, so the build does not read as pending.
#[tokio::test(flavor = "multi_thread")]
async fn a_panicking_gate_records_that_it_could_not_run() {
    let reader = FakeReader {
        panics: true,
        ..FakeReader::default()
    };
    let g = Gate::new(&observe_js("", "0"), None, reader).await;
    let why = failed(g.run(30).await);
    assert!(!why.starts_with(RETRYABLE), "{why}");
    let r = g.report().await.expect("a recorded report");
    let (export, why) = only_failure(&r);
    assert_eq!(export, "gate");
    assert!(why.starts_with(COULD_NOT_RUN), "{why}");
    assert_eq!(r.at, NOW);
}

/// No such build: nothing to record a verdict on, and nothing to retry.
#[tokio::test(flavor = "multi_thread")]
async fn a_gate_of_no_build_records_nothing() {
    let g = Gate::new(&observe_js("", "0"), None, FakeReader::default()).await;
    let missing = Uuid::new_v4();
    let why = failed(g.run_build(missing, 30).await);
    assert_eq!(why, format!("no build {missing} of world {WORLD}"));
    assert!(!why.starts_with(RETRYABLE));
    assert_eq!(g.report().await, None, "the real build is untouched");
}

/// The report is in Oxy's Postgres, so a throw's own text, here the row's entity key and
/// measured value, stores none of it: the report names the export, the class, the row and
/// its step.
#[tokio::test(flavor = "multi_thread")]
async fn no_module_text_reaches_the_report() {
    let js = THROWING.replace(
        "\"no units here\"",
        "\"key=\" + rows.series[2] + \" value=\" + rows[\"sales.units\"][2]",
    );
    let g = Gate::new(&js, None, FakeReader::default()).await;
    let r = g.verdict(30).await;
    assert_eq!(only_failure(&r), ("observe", "threw at row 2 (step 102)"));
    let stored = g
        .one("SELECT gate AS v FROM airdynamic_builds WHERE workspace_id = $1")
        .await
        .expect("a stored gate")
        .to_string();
    assert!(
        !stored.contains("key=") && !stored.contains("value="),
        "{stored}"
    );
}
