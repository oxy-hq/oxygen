//! A decision run end to end on a real database: the executor reads the compiled
//! definition, opens the module of its decision build behind a fake host (Rust, no V8), runs the
//! engine, checkpoints each batch and closes the run. Crash, cancel, wall time and resume.
//!
//! Run with:
//! `cargo nextest run -p oxy-app --test platform -E 'test(decision_lifecycle)'`

pub(crate) mod backtest;
mod backtest_forecast;
mod edges;
pub(crate) mod fake;
pub(crate) mod harness;
mod inputs;
pub(crate) mod isolation;
mod levels;
mod lost_claim;
mod prepare_stop;
mod resume;
pub(crate) mod seed;
mod two_attempts;

use std::sync::Arc;
use std::time::Duration;

use agentic_core::delegation::TaskOutcome;
use entity::decision_run_candidates;
use oxy_api_decision::decision::{Mode, RunEnvironment, store};
use sea_orm::{ColumnTrait, EntityTrait, PaginatorTrait, QueryFilter};
use serde_json::{Map, json};

use self::fake::Script;
use self::harness::{
    CALLS_PER_BATCH, NoEntities, candidates, executor, executor_listing, payload, row, run,
    saved_totals, setup, start, stop,
};

#[tokio::test(flavor = "multi_thread")]
async fn decision_lifecycle_optimize_run_finishes_done_with_candidates() {
    let (db, w) = setup().await;
    let script = Arc::new(Script::default());
    let run_id = seed::queue(&db, &w, "optimize").await;
    let outcome = run(
        &executor(&db, &script),
        &payload(&w, run_id, Mode::Optimize),
    )
    .await;
    assert!(matches!(outcome, TaskOutcome::Done { .. }), "{outcome:?}");
    let r = row(&db, run_id).await;
    assert_eq!(r.status, "done");
    assert!(r.error.is_none() && r.partial_reason.is_none() && r.finished_at.is_some());
    // The baseline and the top 2 are re-scored on fresh scenarios for the best-vs-baseline
    // test: three more batches of calls, not counted (not checkpointed).
    let batches = script.calls() / CALLS_PER_BATCH - 3;
    assert_eq!(r.batches_done as usize, batches, "one per search batch");
    assert_eq!(
        r.batches_planned, None,
        "a search's batch count is not known up front"
    );
    let sensitivity = r
        .sensitivity
        .as_ref()
        .expect("optimize stores its sensitivity");
    assert_eq!(
        sensitivity["causal_floor_hits"],
        json!({}),
        "no causal edge, nothing floored"
    );
    assert!(r.detail_status.is_none(), "no detail was asked for");
    let c = candidates(&db, run_id).await;
    assert_eq!((c[0].0, c[0].1.as_str()), (0, "baseline"));
    assert_eq!(c[0].2, json!({ "ship_qty": 0 }));
    assert_eq!((c[1].0, c[1].1.as_str()), (1, "top"));
    assert_eq!(
        c[1].2,
        json!({ "ship_qty": 8 }),
        "shipping the most loses the least"
    );
    assert_eq!(c.iter().filter(|c| c.1 == "top").count(), 2, "top_k");
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_lifecycle_evaluate_run_plans_its_batches() {
    let (db, w) = setup().await;
    let script = Arc::new(Script::default());
    let run_id = seed::queue(&db, &w, "evaluate").await;
    let mut p = payload(&w, run_id, Mode::Evaluate);
    let mut ship = Map::new();
    ship.insert("ship_qty".into(), json!(8));
    p.candidates = vec![ship];
    let outcome = run(&executor(&db, &script), &p).await;
    assert!(matches!(outcome, TaskOutcome::Done { .. }), "{outcome:?}");
    let r = row(&db, run_id).await;
    assert_eq!((r.batches_planned, r.batches_done), (Some(2), 2));
    let c = candidates(&db, run_id).await;
    let roles: Vec<&str> = c.iter().map(|c| c.1.as_str()).collect();
    assert_eq!(roles, ["baseline", "evaluated"]);
    assert_eq!(script.calls(), 2 * CALLS_PER_BATCH);
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_lifecycle_over_cap_is_refused_with_numbers() {
    let (db, w) = setup().await;
    let script = Arc::new(Script::default());
    let run_id = seed::queue(&db, &w, "optimize").await;
    let mut p = payload(&w, run_id, Mode::Optimize);
    p.budgets.max_cells = Some(10);
    let outcome = run(&executor(&db, &script), &p).await;
    assert!(matches!(outcome, TaskOutcome::Failed(_)), "{outcome:?}");
    let r = row(&db, run_id).await;
    assert_eq!(r.status, "failed");
    let error = r.error.unwrap();
    // 2 entities × 4 scenarios × 4 steps × (9 grid candidates + the baseline and top 2
    // re-scored on fresh scenarios).
    assert!(error.contains("cells"), "{error}");
    assert!(
        error.contains("= 384 cells, over the budget of 10"),
        "{error}"
    );
    assert_eq!(
        script.calls(),
        0,
        "the module's batched exports were never called"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_lifecycle_cancel_between_steps_ends_cancelled_keeping_batches() {
    let (db, w) = setup().await;
    let (reached_tx, reached_rx) = std::sync::mpsc::channel();
    let (go_tx, go_rx) = std::sync::mpsc::channel();
    let pause_on = 2 * CALLS_PER_BATCH + 1;
    let script = Arc::new(Script {
        pause_on: Some((pause_on, reached_tx.into(), go_rx.into())),
        ..Script::default()
    });
    let run_id = seed::queue(&db, &w, "optimize").await;
    let mut task = start(
        &executor(&db, &script),
        &payload(&w, run_id, Mode::Optimize),
    )
    .await;
    tokio::task::spawn_blocking(move || reached_rx.recv_timeout(Duration::from_secs(60)))
        .await
        .unwrap()
        .expect("the run reaches its third batch");
    // A person's Stop: the route closes the row and raises the cancel flag, then the task's
    // token is cancelled.
    stop(&db, run_id).await;
    task.cancel.cancel();
    go_tx.send(()).unwrap();
    let outcome = task.outcomes.recv().await.unwrap();
    assert!(matches!(outcome, TaskOutcome::Cancelled), "{outcome:?}");
    let r = row(&db, run_id).await;
    assert_eq!(r.status, "cancelled");
    assert!(r.error.is_none());
    assert_eq!(r.batches_done, 2);
    // Two finished batches: one candidate × 4 scenarios × 1 metric each.
    assert_eq!(
        saved_totals(&db, run_id).await,
        8,
        "finished batches are kept"
    );
    assert!(
        script.calls() <= pause_on + 1,
        "stopped at the next step boundary"
    );
    assert!(candidates(&db, run_id).await.is_empty());
}

/// Ruling R6: a crash after two saved batches leaves the run `running`; the same payload
/// again runs only the batches that were not saved, and ends where an uninterrupted run does.
#[tokio::test(flavor = "multi_thread")]
async fn decision_lifecycle_resume_skips_persisted_batches() {
    let (db, w) = setup().await;
    let whole = Arc::new(Script::default());
    let straight = seed::queue(&db, &w, "optimize").await;
    run(
        &executor(&db, &whole),
        &payload(&w, straight, Mode::Optimize),
    )
    .await;
    let all_calls = whole.calls();

    let crashing = Arc::new(Script::default());
    let run_id = seed::queue(&db, &w, "optimize").await;
    let p = payload(&w, run_id, Mode::Optimize);
    let crashed = run(&executor(&db, &crashing).crash_after_saved_batches(2), &p).await;
    assert!(matches!(crashed, TaskOutcome::Failed(_)), "{crashed:?}");
    let before = row(&db, run_id).await;
    assert_eq!(before.status, "running", "a crash writes nothing terminal");
    assert_eq!(crashing.calls(), 2 * CALLS_PER_BATCH);
    assert_eq!(
        before.entities,
        Some(json!(["A", "B"])),
        "pinned on the first start"
    );

    // The topic matches nothing now: the resume simulates the entities it pinned (review F1).
    let resumed = Arc::new(Script::default());
    let outcome = run(&executor_listing(&db, &resumed, Arc::new(NoEntities)), &p).await;
    assert!(matches!(outcome, TaskOutcome::Done { .. }), "{outcome:?}");
    assert_eq!(
        resumed.calls(),
        all_calls - 2 * CALLS_PER_BATCH,
        "the two saved batches were not run again"
    );
    let after = row(&db, run_id).await;
    assert_eq!(after.status, "done");
    assert_eq!(
        after.started_at, before.started_at,
        "wall time counts from the first start"
    );
    assert_eq!(
        candidates(&db, run_id).await,
        candidates(&db, straight).await
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_lifecycle_resume_with_changed_initial_state_fails() {
    let (db, w) = setup().await;
    let script = Arc::new(Script::default());
    let run_id = seed::queue(&db, &w, "optimize").await;
    let p = payload(&w, run_id, Mode::Optimize);
    run(&executor(&db, &script).crash_after_saved_batches(1), &p).await;
    *script.initial_stock.lock().unwrap() = 5.0;
    let outcome = run(&executor(&db, &script), &p).await;
    let reason = "inputs changed since the run started; start a new run";
    assert!(
        matches!(&outcome, TaskOutcome::Failed(e) if e == reason),
        "{outcome:?}"
    );
    let r = row(&db, run_id).await;
    assert_eq!(
        (r.status.as_str(), r.error.as_deref()),
        ("failed", Some(reason))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_lifecycle_wall_time_ends_partial() {
    let (db, w) = setup().await;
    // The first batch's last call outlasts the 2 s wall: it finishes, the next never starts.
    let script = Arc::new(Script {
        sleep_on: Some((CALLS_PER_BATCH, Duration::from_millis(2500))),
        ..Script::default()
    });
    let run_id = seed::queue(&db, &w, "optimize").await;
    let mut p = payload(&w, run_id, Mode::Optimize);
    p.budgets.wall_seconds = Some(2);
    let outcome = run(&executor(&db, &script), &p).await;
    assert!(matches!(outcome, TaskOutcome::Done { .. }), "{outcome:?}");
    let r = row(&db, run_id).await;
    assert_eq!(r.status, "partial");
    assert_eq!(r.partial_reason.as_deref(), Some("wall_time"));
    assert_eq!(r.batches_done, 1);
    assert_eq!(script.calls(), CALLS_PER_BATCH);
    let stored = store::list_candidates(&db, run_id).await.unwrap();
    assert!(!stored.is_empty(), "the candidate that finished is kept");
    assert!(
        stored.iter().all(|c| c.scenarios_scored == 4),
        "only the finished candidate, never an unscored one (R10): {stored:?}"
    );
}

/// Ruling R8: out of wall time before any batch finished is partial, with nothing stored.
#[tokio::test(flavor = "multi_thread")]
async fn decision_lifecycle_wall_time_before_any_batch_is_partial_with_nothing() {
    let (db, w) = setup().await;
    let script = Arc::new(Script::default());
    let run_id = seed::queue(&db, &w, "optimize").await;
    let mut p = payload(&w, run_id, Mode::Optimize);
    p.budgets.wall_seconds = Some(0);
    let outcome = run(&executor(&db, &script), &p).await;
    assert!(matches!(outcome, TaskOutcome::Done { .. }), "{outcome:?}");
    let r = row(&db, run_id).await;
    assert_eq!(r.status, "partial");
    assert_eq!(
        r.partial_reason.as_deref(),
        Some("wall_time: no batch finished")
    );
    assert_eq!((r.batches_done, script.calls()), (0, 0));
    assert!(candidates(&db, run_id).await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_lifecycle_module_throw_fails_with_entity_and_step() {
    let (db, w) = setup().await;
    let script = Arc::new(Script {
        throw_at: Some((2, 1)),
        ..Script::default()
    });
    let run_id = seed::queue(&db, &w, "optimize").await;
    let outcome = run(
        &executor(&db, &script),
        &payload(&w, run_id, Mode::Optimize),
    )
    .await;
    assert!(matches!(outcome, TaskOutcome::Failed(_)), "{outcome:?}");
    let r = row(&db, run_id).await;
    assert_eq!(r.status, "failed");
    let error = r.error.unwrap();
    assert!(
        error.contains("`businessLogic` failed for entity `B`"),
        "{error}"
    );
    assert!(error.contains("step 2"), "{error}");
    assert!(error.contains("no shelf for this sku"), "{error}");
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_lifecycle_run_stores_hashes_seed_and_as_of() {
    use oxy_api_decision::decision::definition::hash_json;
    let (db, w) = setup().await;
    let script = Arc::new(Script::default());
    let run_id = seed::queue(&db, &w, "optimize").await;
    run(
        &executor(&db, &script),
        &payload(&w, run_id, Mode::Optimize),
    )
    .await;
    let r = row(&db, run_id).await;
    assert_eq!(r.status, "done");
    assert_eq!(r.seed, 7);
    assert_eq!(r.module_hash, fake::MODULE_HASH);
    assert_eq!(r.entities, Some(json!(["A", "B"])));
    assert_eq!(r.spec_hash, hash_json(&seed::definition()));
    assert_eq!(
        r.control_schema_revision, None,
        "inline parameters name no control schema"
    );
    let initial = json!({ "state": { "stock": [0.0, 0.0] } });
    assert_eq!(r.initial_state_hash, hash_json(&initial));
    let current = json!({ "values": { "ship_qty": 0 } });
    assert_eq!(r.current_parameters_hash, hash_json(&current));
    for loader in ["initialState", "currentParameters"] {
        let at = r.inputs_as_of[loader].as_str().expect("an as-of time");
        chrono::DateTime::parse_from_rfc3339(at).expect("rfc3339");
    }
    assert_eq!(
        r.parameter_space["ship_qty"],
        json!({ "type": "int", "min": 0, "max": 8, "held": false })
    );
}

/// The module comes from the decision build the run's environment serves: the request names
/// the decision, its store, its build and environment, and no app and no person (the
/// loaders' ctx reads as the workspace).
#[tokio::test(flavor = "multi_thread")]
async fn decision_lifecycle_opens_the_environment_decision_build() {
    use oxy_surface_core::custom_app_environment::AppEnvironment;
    use oxy_surface_core::decision_seam::OpenDecisionModule;
    let (db, w) = setup().await;
    let script = Arc::new(Script::default());
    let x = executor(&db, &script);
    let production = seed::queue(&db, &w, "optimize").await;
    run(&x, &payload(&w, production, Mode::Optimize)).await;
    let staging = seed::queue(&db, &w, "optimize").await;
    let mut p = payload(&w, staging, Mode::Optimize);
    p.environment = RunEnvironment::Staging;
    run(&x, &p).await;
    let expected = |build_id: &str, environment| OpenDecisionModule {
        org_id: w.org,
        project_id: w.workspace,
        decision: seed::DECISION.into(),
        store_id: oxy_api_decision::decision::builds::store_key(w.workspace, seed::DECISION),
        build_id: build_id.into(),
        module_path: oxy_surface_core::decision_seam::DECISION_MODULE_PATH.into(),
        environment,
        seed: 7,
        heap_mb: 1024,
    };
    let opens = script.opens.lock().unwrap().clone();
    assert_eq!(
        opens,
        [
            expected(&w.production_build, AppEnvironment::Production),
            expected(&w.staging_build, AppEnvironment::Staging),
        ]
    );
    let done = decision_run_candidates::Entity::find()
        .filter(decision_run_candidates::Column::RunId.eq(staging))
        .count(&db)
        .await
        .unwrap();
    assert!(done > 0, "the staging run ran");
}

/// A decision build made from another version of the `.decision.yml` than the one compiled
/// at the run's revision is refused before it is opened, naming the fix.
#[tokio::test(flavor = "multi_thread")]
async fn decision_lifecycle_refuses_a_build_of_another_file() {
    use sea_orm::{ConnectionTrait, DatabaseBackend, Statement};
    let (db, w) = setup().await;
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE decision_builds SET file_sha256 = $1 WHERE workspace_id = $2 AND build_id = $3",
        [
            "f".repeat(64).into(),
            w.workspace.into(),
            w.production_build.clone().into(),
        ],
    ))
    .await
    .expect("another file's build");
    let script = Arc::new(Script::default());
    let run_id = seed::queue(&db, &w, "optimize").await;
    let outcome = run(
        &executor(&db, &script),
        &payload(&w, run_id, Mode::Optimize),
    )
    .await;
    assert!(matches!(outcome, TaskOutcome::Failed(_)), "{outcome:?}");
    let error = row(&db, run_id).await.error.unwrap();
    assert!(
        error.contains("another version of its `.decision.yml`"),
        "{error}"
    );
    assert!(error.contains("oxyc decision publish restock"), "{error}");
    assert!(
        script.opens.lock().unwrap().is_empty(),
        "nothing was opened"
    );
}
