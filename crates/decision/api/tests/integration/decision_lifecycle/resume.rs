//! A resume keeps what earlier attempts finished: a re-claim past the deadline still
//! summarizes the stored batches (review I1), and a resume's start does not wipe the
//! progress they recorded (review M7).

use std::sync::Arc;
use std::time::Duration;

use agentic_core::delegation::TaskOutcome;
use oxy_api_decision::decision::{Mode, store};
use sea_orm::{ConnectionTrait, DatabaseConnection, Statement};
use serde_json::{Map, json};
use uuid::Uuid;

use super::fake::Script;
use super::harness::{executor, payload, row, run, setup, start};
use super::seed;

/// Move the run's first start back by `hours`: wall time counts from it (ruling R16).
pub(super) async fn started_hours_ago(db: &DatabaseConnection, run_id: Uuid, hours: u32) {
    db.execute_raw(Statement::from_string(
        db.get_database_backend(),
        format!(
            "UPDATE decision_runs SET started_at = now() - interval '{hours} hours' \
             WHERE run_id = '{run_id}'"
        ),
    ))
    .await
    .expect("move the first start back");
}

/// Review I1: a worker dies after two saved batches and the run is re-claimed after its
/// deadline. The re-claim's loaders still run, every stored batch loads, and the run ends
/// `partial` with their candidates — not "no batch finished" with nothing.
#[tokio::test(flavor = "multi_thread")]
async fn decision_lifecycle_late_reclaim_keeps_the_stored_batches() {
    let (db, w) = setup().await;
    let run_id = seed::queue(&db, &w, "optimize").await;
    let p = payload(&w, run_id, Mode::Optimize);
    let crashing = Arc::new(Script::default());
    run(&executor(&db, &crashing).crash_after_saved_batches(2), &p).await;
    assert_eq!(row(&db, run_id).await.batches_done, 2);
    // The default wall is an hour.
    started_hours_ago(&db, run_id, 2).await;

    // A deadline in the past clamps to now, and the watchdog's deadline arm waits the 5 s
    // grace past it: work before the engine that outlasts the grace (slow loaders, many
    // stored batches to load) was stopped.
    let late = Arc::new(Script {
        loader_delay: Some(Duration::from_secs(6)),
        ..Script::default()
    });
    let outcome = run(&executor(&db, &late), &p).await;
    assert!(matches!(outcome, TaskOutcome::Done { .. }), "{outcome:?}");
    let r = row(&db, run_id).await;
    assert_eq!(
        (r.status.as_str(), r.partial_reason.as_deref()),
        ("partial", Some("wall_time")),
        "error: {:?}",
        r.error
    );
    assert_eq!(r.batches_done, 2, "the two stored batches count");
    assert_eq!(late.calls(), 0, "no batch runs past the deadline");
    let stored = store::list_candidates(&db, run_id).await.unwrap();
    let roles: Vec<&str> = stored.iter().map(|c| c.role.as_str()).collect();
    assert_eq!(roles.first(), Some(&"baseline"), "{roles:?}");
    assert!(
        stored.iter().all(|c| c.scenarios_scored == 4),
        "each scored on every scenario: {stored:?}"
    );
}

/// Review M7: a resume shows the batches earlier attempts finished from its start, rather
/// than 0 until its engine reloads them. Detail batches are recomputed, never loaded (R9),
/// so this attempt writes no progress of its own before its first batch.
#[tokio::test(flavor = "multi_thread")]
async fn decision_lifecycle_resume_keeps_the_recorded_progress() {
    let (db, w) = setup().await;
    let (reached_tx, reached_rx) = std::sync::mpsc::channel();
    let (go_tx, go_rx) = std::sync::mpsc::channel();
    let script = Arc::new(Script {
        pause_on: Some((1, reached_tx.into(), go_rx.into())),
        ..Script::default()
    });
    let run_id = seed::queue(&db, &w, "evaluate").await;
    // An earlier attempt claimed the run and finished one of its two batches.
    store::mark_running(&db, store::Claimant::no_claim(run_id))
        .await
        .unwrap();
    store::record_progress(&db, store::Claimant::no_claim(run_id), 1, Some(2))
        .await
        .unwrap();
    let mut p = payload(&w, run_id, Mode::Evaluate);
    let mut ship = Map::new();
    ship.insert("ship_qty".into(), json!(8));
    p.candidates = vec![ship];
    p.keep_detail = true;

    let mut task = start(&executor(&db, &script), &p).await;
    tokio::task::spawn_blocking(move || reached_rx.recv_timeout(Duration::from_secs(60)))
        .await
        .unwrap()
        .expect("the resume reaches its first batch");
    let during = row(&db, run_id).await.batches_done;
    go_tx.send(()).unwrap();
    let outcome = task.outcomes.recv().await.unwrap();
    assert!(matches!(outcome, TaskOutcome::Done { .. }), "{outcome:?}");
    assert_eq!(during, 1, "not reset to 0 at the resume's start");
    assert_eq!(row(&db, run_id).await.batches_done, 2);
}
