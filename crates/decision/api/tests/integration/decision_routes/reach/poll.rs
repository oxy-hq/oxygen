//! The poll route under a narrowed caller (R35): aggregates hidden or unconfirmed, and a
//! backtest's rows scoped (B2).

use super::*;

/// A finished run of `w` with two candidates and a sensitivity block.
async fn finished_run(db: &DatabaseConnection, w: &World) -> decision_runs::Model {
    let run = run_of(db, w).await;
    let candidate = |ordinal, role: &str| NewCandidate {
        ordinal,
        role: role.into(),
        parameters: json!({ "ship_qty": ordinal * 10 }),
        scenarios_scored: 4,
        score: json!({ "p50": 1.5 }),
        metrics: json!({ "lost": { "p50": 1.5 } }),
        vs_baseline: Some(json!({ "lost": -0.5 })),
    };
    let outcome = Outcome {
        candidates: vec![candidate(0, "baseline"), candidate(1, "top")],
        sensitivity: Some(json!({
            "parameters": [{ "parameter": "ship_qty", "points": [], "spread": 0.4 }],
            "edges": [], "edges_used": [], "overridden": [], "causal_floor_hits": { "price": 3 },
        })),
        batches_done: 2,
        ..Default::default()
    };
    assert!(
        finish_run(db, Claimant::no_claim(run.run_id), outcome)
            .await
            .unwrap()
    );
    get_run(db, run.run_id).await.unwrap().unwrap()
}

/// The poll view `who` gets, as JSON.
async fn polled(
    db: &DatabaseConnection,
    w: &World,
    who: &AuthenticatedUser,
    run: &decision_runs::Model,
    places: &dyn EntityPlaces,
) -> Value {
    let mut view = read::view(db, run).await.expect("read the run");
    scope_view(db, (w.org, who), run, &mut view, places)
        .await
        .expect("scope the view");
    serde_json::to_value(view).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_poll_hides_aggregates_from_a_caller_narrowed_away_from_an_entity() {
    let (db, w) = setup().await;
    let first = store(&db, w.org, "SKU-1").await;
    let second = store(&db, w.org, "SKU-2").await;
    let narrowed = user(&db, w.org, "store-manager").await;
    assign(&db, w.org, narrowed.id, first).await;
    let both = user(&db, w.org, "area-manager").await;
    assign(&db, w.org, both.id, first).await;
    assign(&db, w.org, both.id, second).await;
    let org_wide = user(&db, w.org, "office").await;
    let run = finished_run(&db, &w).await;
    let bound = Bound(Some(SYSTEM), &["SKU-1", "SKU-2"]);

    let seen = polled(&db, &w, &narrowed, &run, &bound).await;
    for c in seen["candidates"].as_array().unwrap() {
        assert!(
            c["score"].is_null() && c["metrics"].is_null() && c["vs_baseline"].is_null(),
            "SKU-2 is outside the caller's reach: {c}"
        );
    }
    assert!(seen["sensitivity"].get("parameters").is_none(), "{seen}");
    assert!(
        seen["sensitivity"].get("causal_floor_hits").is_none(),
        "{seen}"
    );
    assert_eq!(seen["reach"], NOTE_AGGREGATES_HIDDEN);
    assert_eq!(seen["run"]["status"], "done", "status stays visible");
    assert_eq!(seen["run"]["progress"]["batches_done"], 2);
    // Ruling B15: the ranking goes with the aggregates; the baseline stays.
    assert_eq!(seen["candidates"][0]["role"], "baseline", "{seen}");
    assert!(
        seen["candidates"][1]["ordinal"].is_null() && seen["candidates"][1]["role"].is_null(),
        "{seen}"
    );

    let unbound = polled(&db, &w, &narrowed, &run, &Bound(None, RUN_ENTITIES)).await;
    assert_eq!(
        unbound["reach"], NOTE_AGGREGATES_HIDDEN,
        "unbound: not shown inside"
    );

    let full = polled(&db, &w, &org_wide, &run, &bound).await;
    for who in [&both, &org_wide] {
        let seen = polled(&db, &w, who, &run, &bound).await;
        assert_eq!(seen, full, "reach covers every entity: unchanged");
    }
    assert_eq!(full["reach"], Value::Null);
    assert_eq!(full["candidates"][1]["score"], json!({ "p50": 1.5 }));
    assert_eq!(
        (
            &full["candidates"][1]["ordinal"],
            &full["candidates"][1]["role"]
        ),
        (&json!(1), &json!("top"))
    );
    assert_eq!(
        full["sensitivity"]["causal_floor_hits"],
        json!({ "price": 3 })
    );
}

/// A narrowed caller whose run's entities cannot be listed keeps the run's status, progress
/// and error; the aggregates are hidden with a note saying they could not be confirmed.
#[tokio::test(flavor = "multi_thread")]
async fn decision_poll_keeps_the_status_when_the_runs_entities_cannot_be_listed() {
    let (db, w) = setup().await;
    let first = store(&db, w.org, "SKU-1").await;
    let narrowed = user(&db, w.org, "store-manager").await;
    assign(&db, w.org, narrowed.id, first).await;
    let org_wide = user(&db, w.org, "office").await;
    let run = finished_run(&db, &w).await;

    let seen = polled(&db, &w, &narrowed, &run, &Unlistable).await;
    assert_eq!(seen["reach"], NOTE_AGGREGATES_UNCONFIRMED, "{seen}");
    for c in seen["candidates"].as_array().unwrap() {
        assert!(c["score"].is_null() && c["metrics"].is_null(), "{c}");
    }
    assert!(
        seen["candidates"][1]["role"].is_null(),
        "unconfirmed hides the ranking too: {seen}"
    );
    assert!(seen["sensitivity"].get("parameters").is_none(), "{seen}");
    assert_eq!(seen["run"]["status"], "done", "status stays visible");
    assert_eq!(seen["run"]["progress"]["batches_done"], 2);

    let full = polled(&db, &w, &org_wide, &run, &Unlistable).await;
    assert_eq!(full["reach"], Value::Null, "an org-wide caller never lists");
    assert_eq!(seen["run"], full["run"], "status, progress and error stay");
}

/// Ruling B2 with R35, through the poll's `scope_view`: a backtest's `per_entity` rows are
/// those inside the caller's reach, and its `total` and `counterfactual` are withheld under
/// the note from a caller the run reaches past.
#[tokio::test(flavor = "multi_thread")]
async fn decision_poll_scopes_a_backtests_rows_and_totals() {
    let (db, w) = setup().await;
    let first = store(&db, w.org, "SKU-1").await;
    store(&db, w.org, "SKU-2").await;
    let narrowed = user(&db, w.org, "store-manager").await;
    assign(&db, w.org, narrowed.id, first).await;
    let org_wide = user(&db, w.org, "office").await;
    let run = run_of(&db, &w).await;
    let row = |entity: &str| json!({ "entity": entity, "output": "sold", "simulated": 1.0, "actual": 2.0, "error_pct": -0.5 });
    let outcome = Outcome {
        batches_done: 1,
        backtest: Some(json!({
            "window": { "start": "2026-09-01", "end": "2026-09-05", "steps": 4 },
            "per_entity": [row("SKU-1"), row("SKU-2")],
            "total": [{ "output": "sold", "simulated": 2.0, "actual": 4.0, "error_pct": -0.5 }],
            "counterfactual": [],
            "edges_used": [],
            "notes": { "forecast_view_omitted": [] },
        })),
        ..Default::default()
    };
    assert!(
        finish_run(&db, Claimant::no_claim(run.run_id), outcome)
            .await
            .unwrap()
    );
    let run = get_run(&db, run.run_id).await.unwrap().unwrap();
    let bound = Bound(Some(SYSTEM), &["SKU-1", "SKU-2"]);

    let seen = polled(&db, &w, &narrowed, &run, &bound).await;
    let b = &seen["backtest"];
    let entities: Vec<&str> = (b["per_entity"].as_array().unwrap().iter())
        .map(|r| r["entity"].as_str().unwrap())
        .collect();
    assert_eq!(entities, ["SKU-1"], "{seen}");
    assert!(
        b["total"].is_null() && b["counterfactual"].is_null(),
        "{seen}"
    );
    assert_eq!(b["window"]["steps"], 4, "the window stays");
    assert_eq!(seen["reach"], NOTE_AGGREGATES_HIDDEN);

    let full = polled(&db, &w, &org_wide, &run, &bound).await;
    assert_eq!(full["backtest"]["per_entity"].as_array().unwrap().len(), 2);
    assert_eq!(full["backtest"]["total"][0]["actual"], json!(4.0));
    assert_eq!(full["reach"], Value::Null);
}
