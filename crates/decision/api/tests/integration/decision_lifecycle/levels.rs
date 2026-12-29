//! A per-entity run's finished levels survive a dead worker (DE-24): the re-claim loads them,
//! ends as an uninterrupted run does, and closing the run removes them.

use std::sync::Arc;

use agentic_core::delegation::TaskOutcome;
use entity::{decision_definitions, decision_run_scenario_metrics};
use oxy_api_decision::decision::{Mode, store};
use sea_orm::sea_query::Expr;
use sea_orm::{
    ColumnTrait, ConnectionTrait, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter,
};
use serde_json::json;
use uuid::Uuid;

use super::fake::Script;
use super::harness::{
    CALLS_PER_BATCH, candidates, executor, payload, row, run, saved_totals, setup, stop,
};
use super::resume::started_hours_ago;
use super::seed::{self, World};

/// Level rows sit at and past this candidate id.
const LEVEL_ID_BASE: i32 = 1 << 30;

/// [`setup`], with the decision's one parameter searched per entity: levels 0 to 8, so the
/// baseline and nine levels, a batch each.
async fn setup_per_entity() -> (DatabaseConnection, World) {
    let (db, w) = setup().await;
    let mut definition = seed::definition();
    definition["parameters"]["ship_qty"]["per_entity"] = json!(true);
    decision_definitions::Entity::update_many()
        .col_expr(
            decision_definitions::Column::Definition,
            Expr::value(definition),
        )
        .filter(decision_definitions::Column::RevisionId.eq(w.revision))
        .exec(&db)
        .await
        .expect("search ship_qty per entity");
    (db, w)
}

async fn level_rows(db: &DatabaseConnection, run_id: Uuid) -> u64 {
    decision_run_scenario_metrics::Entity::find()
        .filter(decision_run_scenario_metrics::Column::RunId.eq(run_id))
        .filter(decision_run_scenario_metrics::Column::CandidateId.gte(LEVEL_ID_BASE))
        .count(db)
        .await
        .unwrap()
}

/// A run whose worker died with its baseline and three levels saved, and its payload.
async fn crashed(
    db: &DatabaseConnection,
    w: &World,
) -> (Uuid, oxy_api_decision::decision::DecisionRunPayload) {
    let run_id = seed::queue(db, w, "optimize").await;
    let p = payload(w, run_id, Mode::Optimize);
    let script = Arc::new(Script::default());
    run(&executor(db, &script).crash_after_saved_batches(4), &p).await;
    assert_eq!(row(db, run_id).await.status, "running", "no terminal write");
    // Three levels of four scenarios, one metric the goal reads.
    assert_eq!(level_rows(db, run_id).await, 3 * 4);
    (run_id, p)
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_lifecycle_resume_loads_the_stored_levels() {
    let (db, w) = setup_per_entity().await;
    let straight = Arc::new(Script::default());
    let whole_id = seed::queue(&db, &w, "optimize").await;
    let whole_payload = payload(&w, whole_id, Mode::Optimize);
    run(&executor(&db, &straight), &whole_payload).await;
    let whole = row(&db, whole_id).await;
    assert_eq!(whole.status, "done", "error: {:?}", whole.error);
    assert_eq!(
        level_rows(&db, whole_id).await,
        0,
        "closed: nothing resumes"
    );

    let (run_id, p) = crashed(&db, &w).await;
    let script = Arc::new(Script::default());
    let outcome = run(&executor(&db, &script), &p).await;
    assert!(matches!(outcome, TaskOutcome::Done { .. }), "{outcome:?}");
    assert_eq!(
        straight.calls() - script.calls(),
        4 * CALLS_PER_BATCH,
        "the baseline and three levels were loaded"
    );
    let resumed = row(&db, run_id).await;
    assert_eq!(resumed.status, "done", "error: {:?}", resumed.error);
    assert_eq!(resumed.sensitivity, whole.sensitivity);
    assert!(
        resumed.sensitivity.unwrap()["per_entity"].is_object(),
        "a per-entity suggestion"
    );
    assert_eq!(resumed.batches_done, whole.batches_done);
    assert_eq!(level_rows(&db, run_id).await, 0);
    assert_eq!(
        candidates(&db, run_id).await,
        candidates(&db, whole_id).await
    );
    // Only levels go: the scoring checkpoint is retention's to prune.
    let totals = saved_totals(&db, run_id).await;
    assert_eq!(
        (totals, totals > 0),
        (saved_totals(&db, whole_id).await, true)
    );
}

/// Every way a run closes removes its levels: nothing resumes a closed run, and retention
/// keeps the newest done run's totals whatever its age.
#[tokio::test(flavor = "multi_thread")]
async fn decision_lifecycle_closing_a_run_removes_its_levels() {
    let (db, w) = setup_per_entity().await;
    let (stopped, _) = crashed(&db, &w).await;
    stop(&db, stopped).await;
    assert_eq!(row(&db, stopped).await.status, "cancelled");
    assert_eq!(level_rows(&db, stopped).await, 0);

    let (lost, _) = crashed(&db, &w).await;
    assert!(store::fail_run(&db, lost, "lost".into()).await.unwrap());
    assert_eq!(level_rows(&db, lost).await, 0);

    // Past its deadline a re-claim ends without a suggestion, whatever is stored.
    let (late, p) = crashed(&db, &w).await;
    started_hours_ago(&db, late, 2).await;
    run(&executor(&db, &Arc::new(Script::default())), &p).await;
    assert_eq!(row(&db, late).await.status, "partial");
    assert_eq!(level_rows(&db, late).await, 0);
}

/// The limit is the run's, not each attempt's: it counts every level that is stored, one the
/// resume has not reached included. Past it levels are not saved, and the run still ends done.
#[tokio::test(flavor = "multi_thread")]
async fn decision_lifecycle_levels_past_the_limit_are_not_stored() {
    // A level is four rows of 128 bytes and a few numbers.
    const TWO_LEVELS: usize = 1_300;
    const ONE_LEVEL: usize = 700;
    let (db, w) = setup_per_entity().await;
    let run_id = seed::queue(&db, &w, "optimize").await;
    let p = payload(&w, run_id, Mode::Optimize);
    let crashing = |saves, limit| {
        executor(&db, &Arc::new(Script::default()))
            .crash_after_saved_batches(saves)
            .with_max_level_bytes(limit)
    };
    run(&crashing(3, TWO_LEVELS), &p).await;
    assert_eq!(row(&db, run_id).await.status, "running");
    assert_eq!(level_rows(&db, run_id).await, 2 * 4, "the baseline and two");

    // Level 0 as if its save had failed: running it again must not store it beside level 1.
    decision_run_scenario_metrics::Entity::delete_many()
        .filter(decision_run_scenario_metrics::Column::RunId.eq(run_id))
        .filter(decision_run_scenario_metrics::Column::CandidateId.eq(LEVEL_ID_BASE))
        .exec(&db)
        .await
        .unwrap();
    run(&crashing(1, ONE_LEVEL), &p).await;
    let ended = row(&db, run_id).await;
    assert_eq!(ended.status, "done", "it saved one; {:?}", ended.error);
}

/// A level's save is best effort: a database that refuses every one costs a resume its head
/// start, not the run.
#[tokio::test(flavor = "multi_thread")]
async fn decision_lifecycle_a_level_that_cannot_be_saved_fails_nothing() {
    let (db, w) = setup_per_entity().await;
    db.execute_unprepared(&format!(
        "ALTER TABLE decision_run_scenario_metrics \
         ADD CONSTRAINT no_levels CHECK (candidate_id < {LEVEL_ID_BASE})"
    ))
    .await
    .unwrap();
    let run_id = seed::queue(&db, &w, "optimize").await;
    let p = payload(&w, run_id, Mode::Optimize);
    run(&executor(&db, &Arc::new(Script::default())), &p).await;
    let ended = row(&db, run_id).await;
    assert_eq!(ended.status, "done", "error: {:?}", ended.error);
    assert!(ended.sensitivity.unwrap()["per_entity"].is_object());
}
