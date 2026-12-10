//! `GET …/decisions/runs`: the workspace's runs the caller may see, newest first, filtered
//! by status and decision, with the chips' counts, the in-flight count against the cap and
//! the compiled decisions. A run the caller could not poll is not listed.

use oxy_api_decision::decision::store::{NewRun, queue_run};

use super::*;
use crate::decision_routes::harness::list;

/// A run of `w`'s decision queued in `environment`, as the start route queues it.
async fn queue_in(db: &DatabaseConnection, w: &World, mode: &str, environment: &str) -> Uuid {
    let run_id = Uuid::new_v4();
    queue_run(
        db,
        NewRun {
            run_id,
            workspace_id: w.workspace,
            revision_id: w.revision,
            decision_name: seed::DECISION.into(),
            app_slug: Some(seed::APP.into()),
            environment: Some(environment.into()),
            mode: mode.into(),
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

/// Close `run_id` `done` as an optimize does: the baseline, two top candidates (best
/// first) and one infeasible.
async fn finish_optimize(db: &DatabaseConnection, run_id: Uuid) {
    let candidate = |ordinal: i32, role: &str, qty: i32| NewCandidate {
        ordinal,
        role: role.into(),
        parameters: json!({ "ship_qty": qty }),
        scenarios_scored: 4,
        score: json!({ "value": 10.0 + f64::from(qty), "feasible": role != "infeasible", "violations": [] }),
        metrics: json!({ "net": { "mean": 1.0, "quantiles": { "p50": 1.0 } } }),
        vs_baseline: (role != "baseline")
            .then(|| json!([{ "metric": "net", "n_pairs": 4, "mean_diff": f64::from(qty) }])),
    };
    let outcome = Outcome {
        candidates: vec![
            candidate(0, "baseline", 0),
            candidate(1, "top", 8),
            candidate(2, "top", 6),
            candidate(3, "infeasible", 99),
        ],
        batches_done: 3,
        ..Default::default()
    };
    store::mark_running(db, store::Claimant::no_claim(run_id))
        .await
        .unwrap();
    assert!(
        store::finish_run(db, store::Claimant::no_claim(run_id), outcome)
            .await
            .unwrap()
    );
}

fn ids(json: &Value) -> Vec<String> {
    (json["runs"].as_array().unwrap().iter())
        .map(|r| r["run_id"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_runs_list_newest_first_with_counts_and_header() {
    let (db, w) = setup().await;
    let done = seed::queue(&db, &w, "optimize").await;
    finish_optimize(&db, done).await;
    let queued = seed::queue(&db, &w, "evaluate").await;

    let (status, json) = list(&w, "").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(ids(&json), [queued.to_string(), done.to_string()]);
    assert_eq!(json["total"], 2);
    assert_eq!(json["counts"], json!({ "done": 1, "queued": 1 }));
    assert_eq!(json["in_flight"]["count"], 1, "{json}");
    assert_eq!(json["in_flight"]["max"], 4, "the default cap");
    assert_eq!(
        json["decisions"],
        json!([{ "name": seed::DECISION, "apps": [seed::APP] }])
    );

    let row = &json["runs"][1];
    assert_eq!(row["decision"], seed::DECISION);
    assert_eq!(row["mode"], "optimize");
    assert_eq!(row["candidates"], 4);
    assert_eq!(row["progress"]["batches_done"], 3);
    assert!(row["reach"].is_null(), "{row}");
    let s = &row["suggestion"];
    assert_eq!(s["baseline"], json!({ "ship_qty": 0 }));
    assert_eq!(
        s["parameters"],
        json!({ "ship_qty": 8 }),
        "the best top: {s}"
    );
    assert_eq!(s["vs_baseline"][0]["mean_diff"], 8.0);
    assert!(
        json["runs"][0]["suggestion"].is_null(),
        "a queued run has no result"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_runs_list_filters_by_status_and_decision_and_pages() {
    let (db, w) = setup().await;
    let done = seed::queue(&db, &w, "optimize").await;
    finish_optimize(&db, done).await;
    let first = seed::queue(&db, &w, "optimize").await;
    let second = seed::queue(&db, &w, "optimize").await;

    let (_, json) = list(&w, "status=done").await;
    assert_eq!(ids(&json), [done.to_string()]);
    assert_eq!(
        json["counts"],
        json!({ "done": 1, "queued": 2 }),
        "the chips count every status"
    );
    let (_, json) = list(&w, "status=queued,running").await;
    assert_eq!(ids(&json), [second.to_string(), first.to_string()]);
    let (_, json) = list(&w, "limit=1&offset=1").await;
    assert_eq!(
        (ids(&json), json["total"].clone()),
        (vec![first.to_string()], json!(3))
    );
    let (_, json) = list(&w, "decision=another").await;
    assert_eq!(json["total"], 0, "{json}");

    let (status, json) = list(&w, "status=finished").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{json}");
    assert_eq!(json["code"], "decision_runs_invalid_query");
    let (status, _) = list(&w, "limit=lots").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_runs_list_holds_only_runs_the_caller_could_poll() {
    let (db, w) = setup().await;
    let production = seed::queue(&db, &w, "optimize").await;
    // The guest member has no non-production reach: the start route refuses a staging run,
    // and a poll of one answers 404, so the list must not hold it either.
    let staging = queue_in(&db, &w, "optimize", "staging").await;
    assert_eq!(poll(&w, staging).await.0, StatusCode::NOT_FOUND);
    let (_, json) = list(&w, "").await;
    assert_eq!(ids(&json), [production.to_string()]);
    assert_eq!(json["counts"], json!({ "queued": 1 }));
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_runs_list_is_empty_when_the_app_is_out_of_reach() {
    let (db, w) = setup().await;
    seed::queue(&db, &w, "optimize").await;
    // Unpublished before any request: the access check caches its verdict per (user, app).
    set_published(&db, &w, false).await;
    let (status, json) = list(&w, "").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["total"], 0, "{json}");
    assert!(json["runs"].as_array().unwrap().is_empty());
    assert_eq!(json["decisions"], json!([]), "nor its decisions: {json}");
}

/// Review F12: a run is open to the apps that listed it through its indexed `listed_apps`
/// column, written when it is queued; the list filters on that column, not on the request
/// JSON, which it would otherwise unpack for every run of the workspace.
#[tokio::test(flavor = "multi_thread")]
async fn decision_runs_list_reads_the_listing_apps_from_their_column() {
    use sea_orm::{ConnectionTrait, DbBackend, Statement};
    let (db, w) = setup().await;
    let run_id = Uuid::new_v4();
    queue_run(
        &db,
        NewRun {
            run_id,
            workspace_id: w.workspace,
            revision_id: w.revision,
            decision_name: seed::DECISION.into(),
            // Started by a caller, not an app: only the listing opens it to the app.
            app_slug: None,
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
            request: json!({ "apps": [{ "app": seed::APP }] }),
        },
    )
    .await
    .expect("queue run");
    // The request no longer says who listed it; the column still does.
    db.execute_raw(Statement::from_sql_and_values(
        DbBackend::Postgres,
        "UPDATE decision_runs SET request = request - 'apps' WHERE run_id = $1",
        [run_id.into()],
    ))
    .await
    .unwrap();
    let (status, json) = list(&w, "").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(ids(&json), [run_id.to_string()], "{json}");
}
