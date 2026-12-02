//! Decision run persistence against a real database. Lives here, not in `store/tests.rs`:
//! `--lib` tests have no database (`common::fresh_db` is integration-only).

use std::collections::BTreeMap;

use oxy_api_decision::decision::store::{self, Claim, NewCandidate, NewRun, Outcome};
use oxy_decision::hooks::{BatchKey, BatchTotals};
use serde_json::json;
use uuid::Uuid;

use crate::common::{Schema, fresh_db};

fn new_run() -> NewRun {
    NewRun {
        run_id: Uuid::new_v4(),
        workspace_id: Uuid::new_v4(),
        revision_id: Uuid::new_v4(),
        decision_name: "pricing".into(),
        app_slug: None,
        environment: None,
        mode: "optimize".into(),
        seed: -1,
        spec_hash: "s".into(),
        control_schema_revision: None,
        module_hash: "m".into(),
        initial_state_hash: "i".into(),
        current_parameters_hash: "c".into(),
        inputs_as_of: json!({}),
        parameter_space: json!({}),
        budgets: json!({}),
        request: json!({}),
    }
}

fn totals(candidates: &[usize], scenarios: &[u32], metrics: &[(&str, f64)]) -> BatchTotals {
    candidates
        .iter()
        .map(|c| {
            let per_scenario = scenarios
                .iter()
                .map(|s| {
                    let m: BTreeMap<String, f64> =
                        metrics.iter().map(|(k, v)| (k.to_string(), *v)).collect();
                    (*s, m)
                })
                .collect();
            (*c, per_scenario)
        })
        .collect()
}

fn key(candidates: &[usize], scenarios: &[u32]) -> BatchKey {
    BatchKey {
        candidates: candidates.to_vec(),
        scenarios: scenarios.to_vec(),
    }
}

fn candidate() -> NewCandidate {
    NewCandidate {
        ordinal: 0,
        role: "baseline".into(),
        parameters: json!({"p": 1}),
        scenarios_scored: 2,
        score: json!({}),
        metrics: json!({}),
        vs_baseline: None,
    }
}

#[tokio::test]
async fn save_then_load_batch_roundtrips() {
    let (db, _) = fresh_db(Schema::Central).await;
    let run = new_run();
    let id = run.run_id;
    store::queue_run(&db, run).await.unwrap();
    // A value that single precision would mangle.
    let t = totals(
        &[0, 3],
        &[1, 2],
        &[("profit", 0.1 + 0.2), ("units", 1e-300)],
    );
    store::save_batch(&db, id, &t).await.unwrap();
    let loaded = store::load_batch(&db, id, &key(&[0, 3], &[1, 2]))
        .await
        .unwrap();
    assert_eq!(loaded, Some(t));
}

#[tokio::test]
async fn load_batch_is_none_when_one_pair_missing() {
    let (db, _) = fresh_db(Schema::Central).await;
    let run = new_run();
    let id = run.run_id;
    store::queue_run(&db, run).await.unwrap();
    store::save_batch(&db, id, &totals(&[0], &[1, 2], &[("profit", 1.0)]))
        .await
        .unwrap();
    // (0, 3) was never saved.
    assert_eq!(
        store::load_batch(&db, id, &key(&[0], &[1, 2, 3]))
            .await
            .unwrap(),
        None
    );
    // A different run's rows do not count.
    assert_eq!(
        store::load_batch(&db, Uuid::new_v4(), &key(&[0], &[1]))
            .await
            .unwrap(),
        None
    );
}

#[tokio::test]
async fn save_batch_twice_is_idempotent() {
    let (db, _) = fresh_db(Schema::Central).await;
    let run = new_run();
    let id = run.run_id;
    store::queue_run(&db, run).await.unwrap();
    let t = totals(&[0], &[1], &[("profit", 2.5)]);
    store::save_batch(&db, id, &t).await.unwrap();
    store::save_batch(&db, id, &t).await.unwrap();
    assert_eq!(
        store::load_batch(&db, id, &key(&[0], &[1])).await.unwrap(),
        Some(t)
    );
}

#[tokio::test]
async fn terminal_write_is_first_wins() {
    let (db, _) = fresh_db(Schema::Central).await;
    let run = new_run();
    let id = run.run_id;
    store::queue_run(&db, run).await.unwrap();
    assert_eq!(store::mark_running(&db, id).await.unwrap(), Claim::Claimed);
    let out = Outcome {
        candidates: vec![candidate()],
        batches_done: 1,
        ..Default::default()
    };
    assert!(store::finish_run(&db, id, out).await.unwrap());
    // Later writes lose and change nothing.
    assert!(!store::fail_run(&db, id, "late".into()).await.unwrap());
    assert!(!store::cancel_run(&db, id).await.unwrap());
    assert_eq!(
        store::mark_running(&db, id).await.unwrap(),
        Claim::AlreadyClosed
    );
    let row = store::get_run(&db, id).await.unwrap().unwrap();
    assert_eq!(row.status, "done");
    assert_eq!(row.error, None);
    assert_eq!(store::list_candidates(&db, id).await.unwrap().len(), 1);
}

/// Ruling R16: a re-claim keeps the run's first `started_at`, so wall time counts from the
/// run's original start and a crash-looping run cannot outlive its wall budget.
#[tokio::test]
async fn reclaim_keeps_the_first_started_at() {
    let (db, _) = fresh_db(Schema::Central).await;
    let run = new_run();
    let id = run.run_id;
    store::queue_run(&db, run).await.unwrap();
    assert_eq!(store::mark_running(&db, id).await.unwrap(), Claim::Claimed);
    let first = store::get_run(&db, id).await.unwrap().unwrap().started_at;
    assert!(first.is_some());
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    assert_eq!(
        store::mark_running(&db, id).await.unwrap(),
        Claim::Claimed,
        "a running run is claimable again (a crashed attempt's)"
    );
    let again = store::get_run(&db, id).await.unwrap().unwrap();
    assert_eq!(again.status, "running");
    assert_eq!(again.started_at, first, "the first start stands");
}
