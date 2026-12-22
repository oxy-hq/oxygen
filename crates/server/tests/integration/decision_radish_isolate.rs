//! The phase-2 gate in V8 (design §5): Radish kitchen staffing, compiled as its decision
//! file and control schema, runs end to end through the real executor with its JS module
//! (`crates/decision/core/tests/integration/radish/radish.decision.js`) on a [`DecisionIsolate`].
//! Its `sampler` export is the stub data source.
//!
//! Here, in the composition root, because it needs two surfaces at once: the isolate is
//! `oxy-api-custom-apps`' (the crate that links V8) and the executor and the seeded world are
//! `oxy-api-decision`'s (the world `#[path]`-shared). A surface may not depend on another.
//!
//! Run with:
//! `cargo nextest run -p oxy-server --test integration -E 'test(radish)'`

// Only `world` and `APP` are used here; the rest serves oxy-api-decision's lifecycle tests.
#[allow(dead_code)]
#[path = "../../../decision/api/tests/integration/decision_lifecycle/seed.rs"]
mod seed;

use std::sync::Arc;

use agentic_core::delegation::{TaskAssignment, TaskOutcome, TaskSpec};
use agentic_core::task_executor::TaskExecutor;
use entity::{decision_control_schemas, decision_definitions};
use oxy_api_decision::decision::detail::NoDetailSink;
use oxy_api_decision::decision::entities::EntityLister;
use oxy_api_decision::decision::store::{self, NewRun};
use oxy_api_decision::decision::{
    DECISION_RUN_KIND, DecisionRunExecutor, DecisionRunPayload, Mode, RequestBudgets,
    RunEnvironment,
};
use oxy_custom_apps_isolate::decision::{DecisionIsolate, IsolateOpts};
use oxy_decision::spec::EntitiesSpec;
use oxy_surface_core::decision_seam::{
    DecisionCallError, DecisionHostError, DecisionModuleHost, DecisionModuleSession,
    OpenDecisionModule, OpenedModule,
};
use sea_orm::{ActiveModelTrait, ActiveValue::Set, DatabaseConnection};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::common::{Schema, test_db_with};

const RADISH_JS: &str =
    include_str!("../../../decision/core/tests/integration/radish/radish.decision.js");
const RADISH_YML: &str =
    include_str!("../../../decision/core/tests/integration/radish/radish.decision.yml");
const CONTROL_YML: &str =
    include_str!("../../../decision/core/tests/integration/radish/radish.control.yml");
const DECISION: &str = "radish_staffing";

/// Opens a radish module (`radish.decision.js`, or a variant of it) on a fresh isolate, as
/// `DecisionHost` opens a build's artifact, with no read ctx (its loaders read nothing).
struct RadishHost(&'static str);

#[async_trait::async_trait]
impl DecisionModuleHost for RadishHost {
    async fn open(&self, req: OpenDecisionModule) -> Result<OpenedModule, DecisionHostError> {
        assert_eq!(
            req.module_path,
            oxy_surface_core::decision_seam::DECISION_MODULE_PATH
        );
        assert_eq!(req.decision, DECISION);
        let js = self.0;
        let opts = IsolateOpts {
            seed: req.seed,
            heap_mb: req.heap_mb,
            read_ctx: None,
        };
        let isolate = tokio::task::spawn_blocking(move || DecisionIsolate::spawn(js.into(), opts))
            .await
            .expect("the opening thread")?;
        Ok(OpenedModule {
            session: Box::new(Session(isolate)),
            module_hash: "radish-js".into(),
        })
    }
}

struct Session(DecisionIsolate);

impl DecisionModuleSession for Session {
    fn call(
        &mut self,
        export: &str,
        header: String,
        data: Vec<u8>,
    ) -> Result<(String, Vec<u8>), DecisionCallError> {
        self.0.call(export, header, data)
    }

    fn call_json(&mut self, export: &str, args: Value) -> Result<Value, DecisionCallError> {
        let answer = self.0.call_json(export, args.to_string())?;
        Ok(serde_json::from_str(&answer).expect("a loader answers JSON"))
    }

    fn terminator(&self) -> Arc<dyn Fn() + Send + Sync> {
        let stop = self.0.terminate_handle();
        Arc::new(move || stop.terminate())
    }
}

/// Radish's three stores.
struct Stores;

#[async_trait::async_trait]
impl EntityLister for Stores {
    async fn list(&self, _: Uuid, _: Uuid, e: &EntitiesSpec) -> Result<Vec<String>, String> {
        assert_eq!(
            (e.topic.as_str(), e.key.as_str()),
            ("radish_stores", "store_id")
        );
        Ok(vec!["s1".into(), "s2".into(), "s3".into()])
    }

    async fn key_member(&self, _: Uuid, _: Uuid, _: &EntitiesSpec) -> Result<String, String> {
        Err("radish's decision records nothing".into())
    }
}

fn yaml_json(yaml: &str) -> Value {
    serde_yaml::from_str(yaml).expect("the fixture is YAML")
}

/// The decision and its control schema as `oxy-compile` stores them, beside the world's
/// restock decision, and the production decision build the run locates.
async fn compile_radish(db: &DatabaseConnection, w: &seed::World) {
    decision_definitions::ActiveModel {
        revision_id: Set(w.revision),
        name: Set(DECISION.into()),
        file_path: Set("decisions/radish.decision.yml".into()),
        app_slug: Set(String::new()),
        file_sha256: Set(Some(seed::FILE_SHA.into())),
        definition: Set(yaml_json(RADISH_YML)),
    }
    .insert(db)
    .await
    .expect("seed radish decision");
    decision_control_schemas::ActiveModel {
        revision_id: Set(w.revision),
        file_path: Set("decisions/radish.control.yml".into()),
        definition: Set(yaml_json(CONTROL_YML)),
    }
    .insert(db)
    .await
    .expect("seed radish control schema");
    seed::decision_build(db, w.workspace, DECISION, "production", seed::FILE_SHA).await;
}

async fn queue(db: &DatabaseConnection, w: &seed::World) -> Uuid {
    let run_id = Uuid::new_v4();
    store::queue_run(
        db,
        NewRun {
            run_id,
            workspace_id: w.workspace,
            revision_id: w.revision,
            decision_name: DECISION.into(),
            app_slug: Some(seed::APP.into()),
            environment: Some("production".into()),
            mode: "optimize".into(),
            seed: 0,
            spec_hash: String::new(),
            control_schema_revision: None,
            module_hash: String::new(),
            initial_state_hash: String::new(),
            current_parameters_hash: String::new(),
            inputs_as_of: json!({}),
            parameter_space: json!({}),
            budgets: json!({}),
            request: json!({}),
        },
    )
    .await
    .expect("queue run");
    run_id
}

async fn run(db: &DatabaseConnection, w: &seed::World, run_id: Uuid) -> TaskOutcome {
    run_module(db, w, run_id, RADISH_JS).await
}

async fn run_module(
    db: &DatabaseConnection,
    w: &seed::World,
    run_id: Uuid,
    js: &'static str,
) -> TaskOutcome {
    let executor = DecisionRunExecutor::new(
        db.clone(),
        Arc::new(RadishHost(js)),
        Arc::new(NoDetailSink),
        Arc::new(Stores),
        oxy_server::runtime_host::decision_ports(),
    )
    .with_run_queue(oxy_server::runtime_host::run_queue());
    let payload = DecisionRunPayload {
        run_id,
        workspace_id: w.workspace,
        org_id: w.org,
        revision_id: w.revision,
        decision_name: DECISION.into(),
        mode: Mode::Optimize,
        candidates: vec![],
        budgets: RequestBudgets::default(),
        environment: RunEnvironment::Production,
        keep_detail: false,
        window: None,
        parameters: None,
        hold: Vec::new(),
        comparison: None,
        series: None,
        apps: vec![],
    };
    let mut task = executor
        .execute(TaskAssignment {
            task_id: run_id.to_string(),
            parent_task_id: None,
            run_id: run_id.to_string(),
            spec: TaskSpec::Custom {
                kind: DECISION_RUN_KIND.to_string(),
                payload: serde_json::to_value(&payload).unwrap(),
            },
            policy: None,
            claim_epoch: agentic_core::NO_CLAIM,
        })
        .await
        .expect("the executor accepts the assignment");
    task.outcomes.recv().await.expect("an outcome")
}

#[tokio::test(flavor = "multi_thread")]
async fn radish_runs_in_the_isolate() {
    let db = test_db_with(Schema::Central).await;
    let w = seed::world(&db).await;
    compile_radish(&db, &w).await;
    let run_id = queue(&db, &w).await;

    let outcome = run(&db, &w, run_id).await;
    assert!(matches!(outcome, TaskOutcome::Done { .. }), "{outcome:?}");
    let r = store::get_run(&db, run_id)
        .await
        .unwrap()
        .expect("the run row");
    assert_eq!(r.status, "done", "{:?}", r.error);
    assert_eq!(r.module_hash, "radish-js");

    let candidates = store::list_candidates(&db, run_id).await.unwrap();
    let baseline = &candidates[0];
    assert_eq!((baseline.ordinal, baseline.role.as_str()), (0, "baseline"));
    let live = |name: &str| baseline.parameters[name].as_f64();
    assert_eq!(
        (live("staff_per_100_orders"), live("min_staff")),
        (Some(4.0), Some(2.0)),
        "the live values `currentParameters` answered: {}",
        baseline.parameters
    );
    assert!(
        candidates.iter().any(|c| c.role == "top"),
        "a feasible staffing: {:?}",
        candidates.iter().map(|c| &c.role).collect::<Vec<_>>()
    );
    assert!(baseline.metrics.get("profit").is_some());

    let sensitivity = r.sensitivity.expect("optimize stores its sensitivity");
    assert_eq!(
        sensitivity["edges_used"],
        json!([{ "edge": "long_wait_lost", "source": "assumed" }])
    );
    assert!(sensitivity["causal_floor_hits"].is_object());
}

/// Radish whose business logic draws: each hour a rostered staffer is out with chance
/// 0.3, a draw from the row's own stream.
fn noisy_radish() -> &'static str {
    const PLAIN: &str =
        "export const businessLogic = ({ shape, state, action, inputs, attributes }) => {";
    const NOISY: &str = "export const businessLogic = (batch) => {
  const { shape, state, action, inputs, attributes } = batch;";
    const ON_SHIFT: &str = "const onShift = Math.max(staff[r] - no_shows[r], 0);";
    const DRAWN: &str =
        "const onShift = Math.max(staff[r] - no_shows[r] - (batch.random(r) < 0.3 ? 1 : 0), 0);";
    assert!(RADISH_JS.contains(PLAIN) && RADISH_JS.contains(ON_SHIFT));
    let js = RADISH_JS.replace(PLAIN, NOISY).replace(ON_SHIFT, DRAWN);
    Box::leak(js.into_boxed_str())
}

/// Review M3: a module's draws are keyed by (entity, scenario), so the same run split into
/// one-candidate, two-scenario batches scores every candidate exactly as one big batch does.
#[tokio::test(flavor = "multi_thread")]
async fn module_draws_do_not_depend_on_batch_size() {
    let db = test_db_with(Schema::Central).await;
    let w = seed::world(&db).await;
    compile_radish(&db, &w).await;
    let js = noisy_radish();

    let mut results = vec![];
    // A candidate is 3 stores × 20 scenarios = 60 rows: 1,000,000 holds every candidate of
    // a round in one batch; 7 runs each candidate alone, two scenarios at a time.
    for cap in ["1000000", "7"] {
        // SAFETY: nextest runs each test in its own process; nothing else reads it meanwhile.
        unsafe { std::env::set_var("OXY_DECISION_MAX_ROWS_PER_BATCH", cap) };
        let run_id = queue(&db, &w).await;
        let outcome = run_module(&db, &w, run_id, js).await;
        assert!(matches!(outcome, TaskOutcome::Done { .. }), "{outcome:?}");
        let r = store::get_run(&db, run_id)
            .await
            .unwrap()
            .expect("the run row");
        assert_eq!(r.status, "done", "cap {cap}: {:?}", r.error);
        let candidates: Vec<_> = (store::list_candidates(&db, run_id).await.unwrap())
            .into_iter()
            .map(|c| (c.ordinal, c.role, c.parameters, c.score, c.metrics))
            .collect();
        assert!(
            candidates.len() > 1,
            "cap {cap}: the search scored candidates"
        );
        results.push(candidates);
    }
    assert_eq!(
        results[0], results[1],
        "the batch size changed a candidate's numbers"
    );
}
