//! `GET …/decisions/runs/{run_id}/search`: how an optimize reached its pick, replayed from
//! the scores it saved. The seeded decision is a grid over `ship_qty` 0..=8 on 4 scenarios
//! with a top 2, so its search is one round of nine.

use super::*;
use crate::decision_routes::harness::search;

async fn finished_optimize(db: &DatabaseConnection, w: &World) -> Uuid {
    let run_id = seed::queue(db, w, "optimize").await;
    let script = Arc::new(Script::default());
    let outcome = lifecycle::run(
        &lifecycle::executor(db, &script),
        &lifecycle::payload(w, run_id, Mode::Optimize),
    )
    .await;
    assert!(matches!(outcome, TaskOutcome::Done { .. }), "{outcome:?}");
    run_id
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_search_trace_replays_the_rounds_to_the_stored_top() {
    let (db, w) = setup().await;
    let run_id = finished_optimize(&db, &w).await;

    let (status, json) = search(&w, run_id).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert!(json["reach"].is_null(), "{json}");
    let t = &json["trace"];
    assert_eq!(t["method"], "grid");
    assert_eq!(
        (t["scenarios"].clone(), t["top_k"].clone()),
        (json!(4), json!(2))
    );
    assert_eq!(t["finished"], true);
    let rounds = t["rounds"].as_array().unwrap();
    assert_eq!(rounds.len(), 1, "a grid is one round: {t}");
    let round = &rounds[0];
    assert_eq!(
        (round["scenarios"].clone(), round["complete"].clone()),
        (json!(4), json!(true))
    );
    let entries = round["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 9, "every ship_qty 0..=8");

    let kept: Vec<(Value, Value)> = (entries.iter())
        .filter(|e| e["kept"] == true)
        .map(|e| (e["ordinal"].clone(), e["role"].clone()))
        .collect();
    assert_eq!(
        kept,
        [(json!(1), json!("top")), (json!(2), json!("top"))],
        "the kept are the stored top, best first"
    );
    assert_eq!(
        entries[0]["parameters"],
        json!({ "ship_qty": 8 }),
        "best first"
    );
    let baseline = entries.iter().find(|e| e["candidate"] == 0).unwrap();
    assert_eq!(
        (baseline["ordinal"].clone(), baseline["role"].clone()),
        (json!(0), json!("baseline"))
    );
    assert_eq!(baseline["parameters"], json!({ "ship_qty": 0 }));
    let cut = entries.iter().filter(|e| e["ordinal"].is_null()).count();
    assert_eq!(
        cut, 6,
        "nine scored, three stored: the rest the search left behind"
    );
    assert!(
        entries
            .iter()
            .all(|e| e["scenarios_scored"] == 4 && e["score"]["value"].is_number()),
        "{round}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_search_trace_waits_for_results_and_refuses_other_modes() {
    let (db, w) = setup().await;
    let queued = seed::queue(&db, &w, "optimize").await;
    let (status, json) = search(&w, queued).await;
    assert_eq!(status, StatusCode::CONFLICT, "{json}");
    assert_eq!(json["code"], "decision_search_not_ready");

    let evaluate = seed::queue(&db, &w, "evaluate").await;
    let (status, json) = search(&w, evaluate).await;
    assert_eq!(status, StatusCode::CONFLICT, "{json}");
    assert_eq!(json["code"], "decision_search_not_optimize");

    let (status, _) = search(&w, Uuid::new_v4()).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "an unknown run");
}
