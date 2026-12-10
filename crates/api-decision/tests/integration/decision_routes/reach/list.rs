//! The runs list under a narrowed caller (R35, ruling B15): an `optimize`'s suggestion is a
//! ranking over every entity of the run, withheld exactly as the poll route withholds the
//! candidates' aggregates.

use oxy_api_decision::decision::list::{ListQuery, list_runs};

use super::*;

/// A finished optimize of `w`: the baseline and one top candidate.
async fn finished_optimize(db: &DatabaseConnection, w: &World) -> decision_runs::Model {
    let run = run_of(db, w).await;
    let candidate = |ordinal, role: &str| NewCandidate {
        ordinal,
        role: role.into(),
        parameters: json!({ "ship_qty": ordinal * 10 }),
        scenarios_scored: 4,
        score: json!({ "value": 1.5, "feasible": true, "violations": [] }),
        metrics: json!({ "lost": { "mean": 1.5, "quantiles": {} } }),
        vs_baseline: (role != "baseline").then(|| json!([{ "metric": "lost", "mean_diff": -0.5 }])),
    };
    let outcome = Outcome {
        candidates: vec![candidate(0, "baseline"), candidate(1, "top")],
        batches_done: 2,
        detail_status: Some("written: 48 rows".into()),
        ..Default::default()
    };
    assert!(
        finish_run(db, Claimant::no_claim(run.run_id), outcome)
            .await
            .unwrap()
    );
    get_run(db, run.run_id).await.unwrap().unwrap()
}

async fn listed(
    db: &DatabaseConnection,
    w: &World,
    who: &AuthenticatedUser,
    places: &dyn EntityPlaces,
) -> Value {
    let list = list_runs(db, who, (w.org, w.workspace), ListQuery::default(), places)
        .await
        .expect("list the runs");
    serde_json::to_value(list).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_runs_list_withholds_the_suggestion_from_a_narrowed_caller() {
    let (db, w) = setup().await;
    let first = store(&db, w.org, "SKU-1").await;
    let second = store(&db, w.org, "SKU-2").await;
    let narrowed = user(&db, w.org, "store-manager").await;
    assign(&db, w.org, narrowed.id, first).await;
    let both = user(&db, w.org, "area-manager").await;
    assign(&db, w.org, both.id, first).await;
    assign(&db, w.org, both.id, second).await;
    let org_wide = user(&db, w.org, "office").await;
    let run = finished_optimize(&db, &w).await;
    let bound = Bound(Some(SYSTEM), &["SKU-1", "SKU-2"]);

    let seen = listed(&db, &w, &narrowed, &bound).await;
    let row = &seen["runs"][0];
    assert_eq!(row["run_id"], run.run_id.to_string(), "{seen}");
    assert!(row["suggestion"].is_null(), "SKU-2 is outside reach: {row}");
    assert_eq!(row["reach"], NOTE_AGGREGATES_HIDDEN);
    assert_eq!(row["status"], "done", "the lifecycle stays visible");
    assert_eq!(row["candidates"], 2, "a count is not an aggregate");
    assert_eq!(
        row["detail_status"], "written",
        "the row count tells how many ranked top, so the list never carries it: {row}"
    );

    for who in [&both, &org_wide] {
        let seen = listed(&db, &w, who, &bound).await;
        let row = &seen["runs"][0];
        assert_eq!(
            row["suggestion"]["parameters"],
            json!({ "ship_qty": 10 }),
            "{row}"
        );
        assert!(row["reach"].is_null(), "{row}");
    }

    let seen = listed(&db, &w, &narrowed, &Bound(None, RUN_ENTITIES)).await;
    assert!(seen["runs"][0]["suggestion"].is_null(), "unbound: {seen}");
    let seen = listed(&db, &w, &narrowed, &Unlistable).await;
    assert_eq!(
        seen["runs"][0]["reach"], NOTE_AGGREGATES_UNCONFIRMED,
        "{seen}"
    );
}
