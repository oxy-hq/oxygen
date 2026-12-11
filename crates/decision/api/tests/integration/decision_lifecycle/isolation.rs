//! A decision run in a process of its own: the executor starts this test binary again as the
//! child ([`child_entry`], what `oxy decision-run` runs), with the same fake host and
//! database, and supervises it.

use std::sync::Arc;
use std::time::Duration;

use agentic_core::delegation::TaskOutcome;
use oxy_api_decision::decision::isolation::{self, Isolation};
use oxy_api_decision::decision::{DecisionRunExecutor, Mode};

use super::fake::Script;
use super::harness::{executor, payload, row, run, setup, start, stop};
use super::seed;

/// Set only on a child this binary spawned of itself; names what it does.
const MODE: &str = "OXY_TEST_DECISION_RUN_CHILD";

/// This binary as the child, running [`child_entry`] in `mode`, limited to `limit_mb`.
pub(super) fn isolation(mode: &str, limit_mb: u64) -> Isolation {
    Isolation {
        exe: std::env::current_exe().expect("the test binary's path"),
        args: [
            "--exact",
            "decision_lifecycle::isolation::child_entry",
            "--nocapture",
            "--test-threads=1",
        ]
        .map(Into::into)
        .to_vec(),
        envs: vec![(MODE.into(), mode.into())],
        memory_limit: limit_mb * 1024 * 1024,
        poll: Duration::from_millis(20),
        term_grace: Duration::from_secs(20),
        admission: isolation::Admission::unbounded(),
    }
}

/// The child's body, as `oxy decision-run`'s: the run on stdin, through the harness's
/// executor. A no-op in a normal test run (no [`MODE`]).
#[tokio::test(flavor = "multi_thread")]
async fn child_entry() {
    let Ok(mode) = std::env::var(MODE) else {
        return;
    };
    // A platform input whose read never returns: the run stops while it prepares.
    if mode == "hung_input" {
        let db = oxy_platform::db::establish_connection()
            .await
            .expect("the parent's database");
        let x = executor(&db, &Arc::new(Script::default()))
            .with_series_readers(super::prepare_stop::hung_readers(None));
        isolation::child::run(x).await.expect("the child runs");
        std::process::exit(0);
    }
    let script = match mode.as_str() {
        "run" => Script::default(),
        // A loader slow enough to be stopped while it reads.
        "slow" => Script {
            loader_delay: Some(Duration::from_secs(60)),
            ..Default::default()
        },
        // Allocates and touches memory without end, as a run that outgrows its limit does.
        "hog" => {
            let mut held: Vec<Vec<u8>> = vec![];
            loop {
                held.push(vec![1u8; 16 * 1024 * 1024]);
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }
        other => panic!("unknown child mode {other}"),
    };
    // The parent's database: nextest's per-test URL is in the inherited environment.
    let db = oxy_platform::db::establish_connection()
        .await
        .expect("the parent's database");
    isolation::child::run(executor(&db, &Arc::new(script)))
        .await
        .expect("the child runs");
    std::process::exit(0);
}

pub(super) fn isolated(
    db: &sea_orm::DatabaseConnection,
    mode: &str,
    limit_mb: u64,
) -> DecisionRunExecutor {
    executor(db, &Arc::new(Script::default())).isolated(Some(isolation(mode, limit_mb)))
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_lifecycle_isolated_run_finishes_done_in_its_own_process() {
    let (db, w) = setup().await;
    let run_id = seed::queue(&db, &w, "optimize").await;
    let p = payload(&w, run_id, Mode::Optimize);
    let outcome = run(&isolated(&db, "run", 2048), &p).await;
    assert!(matches!(outcome, TaskOutcome::Done { .. }), "{outcome:?}");
    let r = row(&db, run_id).await;
    assert_eq!(r.status, "done", "{:?}", r.error);
    assert!(r.batches_done > 0, "the child checkpointed its batches");
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_lifecycle_isolated_run_over_its_memory_fails_alone() {
    let (db, w) = setup().await;
    let run_id = seed::queue(&db, &w, "optimize").await;
    let p = payload(&w, run_id, Mode::Optimize);
    let outcome = run(&isolated(&db, "hog", 256), &p).await;
    let TaskOutcome::Failed(why) = outcome else {
        panic!("expected the run failed, got {outcome:?}");
    };
    assert!(why.contains("256 MB"), "names the limit: {why}");
    let r = row(&db, run_id).await;
    assert_eq!(r.status, "failed");
    assert_eq!(r.error.as_deref(), Some(why.as_str()));
    // This process, the worker, is still here and still serving: a second run finishes.
    let next = seed::queue(&db, &w, "optimize").await;
    let outcome = run(
        &executor(&db, &Arc::new(Script::default())),
        &payload(&w, next, Mode::Optimize),
    )
    .await;
    assert!(matches!(outcome, TaskOutcome::Done { .. }), "{outcome:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_lifecycle_cancelled_isolated_run_ends_cancelled() {
    let (db, w) = setup().await;
    let run_id = seed::queue(&db, &w, "optimize").await;
    let p = payload(&w, run_id, Mode::Optimize);
    let mut task = start(&isolated(&db, "slow", 2048), &p).await;
    // Once the child holds the run (its claim moved the row), ask it to stop.
    for _ in 0..200 {
        if row(&db, run_id).await.status == "running" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    stop(&db, run_id).await;
    task.cancel.cancel();
    let outcome = task.outcomes.recv().await.expect("an outcome");
    assert!(matches!(outcome, TaskOutcome::Cancelled), "{outcome:?}");
    assert_eq!(row(&db, run_id).await.status, "cancelled");
}
