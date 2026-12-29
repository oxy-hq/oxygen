//! Groups of runs under a narrowed caller (DE-27): `GET …/comparisons/{id}` and
//! `GET …/backtests/{id}` show each run as the poll route would, and what they compute over
//! the runs (`gaps`, `pooled`) is computed from what the caller may see. Driven over HTTP as
//! the guest, through the production ports over a compiled semantic model.

use axum::http::{Method, StatusCode};
use oxy_api_decision::decision::store::{NewRun, pin_entities, queue_run};

use super::super::harness::{call, call_with, guest_id};
use super::super::semantics::{compile_model, counted_ports};
use super::*;

pub(super) const BOTH: &[&str] = &["SKU-1", "SKU-2"];

/// The world with its model compiled and bound, the guest a member of its org with no
/// position (org-wide), and a store for each of two of the runs' entities.
async fn bound_world() -> (DatabaseConnection, World, Uuid) {
    let (db, w) = setup().await;
    compile_model(&db, &w, true).await;
    let first = store(&db, w.org, "SKU-1").await;
    store(&db, w.org, "SKU-2").await;
    (db, w, first)
}

/// The guest now holds a position at `location` only: narrowed to it.
async fn narrow_guest(db: &DatabaseConnection, w: &World, location: Uuid) {
    assign(db, w.org, guest_id(db, w).await, location).await;
}

/// `run`, finished with `outcome` over `entities`; its id.
pub(super) async fn finished(
    db: &DatabaseConnection,
    run: NewRun,
    entities: &[&str],
    outcome: Outcome,
) -> Uuid {
    let who = Claimant::no_claim(run.run_id);
    queue_run(db, run).await.expect("queue the run");
    let entities: Vec<String> = entities.iter().map(|e| e.to_string()).collect();
    assert!(pin_entities(db, who, &entities).await.unwrap());
    assert!(finish_run(db, who, outcome).await.unwrap());
    who.run_id
}

/// Window `index` of `series`, reported over `entities`: 1 simulated and 2 actual each.
async fn window(db: &DatabaseConnection, w: &World, at: (Uuid, usize), entities: &[&str]) {
    let (series, index) = at;
    let run = NewRun {
        request: json!({ "series": { "id": series, "index": index }, "window": index }),
        ..seed::new_run(w, "backtest")
    };
    finished(db, run, entities, backtest_of(entities)).await;
}

pub(super) fn backtest_of(entities: &[&str]) -> Outcome {
    let n = entities.len() as f64;
    let rows: Vec<Value> = (entities.iter())
        .map(|e| json!({ "entity": e, "output": "sold", "simulated": 1.0, "actual": 2.0, "error_pct": -0.5 }))
        .collect();
    Outcome {
        batches_done: 1,
        backtest: Some(json!({
            "window": { "steps": 4 },
            "per_entity": rows,
            "total": [{ "output": "sold", "simulated": n, "actual": 2.0 * n, "error_pct": -0.5 }],
            "counterfactual": [{ "candidate": 1, "total": [{ "output": "sold", "diff": n }] }],
        })),
        ..Default::default()
    }
}

/// Side `name` of comparison `id` over both entities, its suggestion worth `mean_diff`; the
/// run's id.
pub(super) async fn side(
    db: &DatabaseConnection,
    w: &World,
    id: Uuid,
    (name, mean_diff): (&str, f64),
) -> Uuid {
    let run = NewRun {
        request: json!({ "comparison": { "id": id, "side": name } }),
        ..seed::new_run(w, "optimize")
    };
    let candidate = |ordinal, role: &str, vs| NewCandidate {
        ordinal,
        role: role.into(),
        parameters: json!({ "ship_qty": ordinal }),
        scenarios_scored: 4,
        score: json!({ "p50": 1.5 }),
        metrics: json!({ "lost": { "p50": 1.5 } }),
        vs_baseline: vs,
    };
    let vs = json!([{ "metric": "lost", "mean_diff": mean_diff }]);
    let outcome = Outcome {
        candidates: vec![
            candidate(0, "baseline", None),
            candidate(1, "top", Some(vs)),
        ],
        batches_done: 2,
        ..Default::default()
    };
    finished(db, run, BOTH, outcome).await
}

/// `GET …/decisions/{kind}/{id}` as the guest.
async fn read_group(w: &World, kind: &str, id: Uuid) -> (StatusCode, Value) {
    let uri = format!("/projects/{}/decisions/{kind}/{id}", w.workspace);
    call(Method::GET, &uri, None).await
}

async fn group_json(w: &World, kind: &str, id: Uuid) -> Value {
    let (status, json) = read_group(w, kind, id).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    json
}

fn entities_in(rows: &Value) -> Vec<&str> {
    (rows.as_array().unwrap().iter())
        .map(|r| r["entity"].as_str().unwrap())
        .collect()
}

/// Two windows of one decision, revision and app share the caller's scope, never its
/// coverage: which totals show depends on the entities each window pinned.
#[tokio::test(flavor = "multi_thread")]
async fn decision_series_withholds_only_the_windows_that_reach_past_the_caller() {
    let (db, w, first) = bound_world().await;
    let series = Uuid::new_v4();
    window(&db, &w, (series, 0), &["SKU-1"]).await;
    window(&db, &w, (series, 1), BOTH).await;
    window(&db, &w, (series, 2), &["SKU-1"]).await;
    narrow_guest(&db, &w, first).await;

    let json = group_json(&w, "backtests", series).await;
    for (index, covered) in [(0, true), (1, false), (2, true)] {
        let run = &json["windows"][index]["run"];
        let backtest = &run["backtest"];
        assert_eq!(entities_in(&backtest["per_entity"]), ["SKU-1"], "{run}");
        assert_eq!(backtest["total"].is_array(), covered, "{index}: {run}");
        assert_eq!(backtest["counterfactual"].is_array(), covered, "{run}");
        let note = match covered {
            true => Value::Null,
            false => json!(NOTE_AGGREGATES_HIDDEN),
        };
        assert_eq!(run["reach"], note, "{index}: {run}");
    }
    let total = &json["pooled"]["total"];
    assert_eq!(total[0]["simulated"], json!(2.0), "not window 1's: {total}");
}

/// A series over entities outside the caller's reach pools their in-reach rows only.
#[tokio::test(flavor = "multi_thread")]
async fn decision_series_pools_only_what_a_narrowed_caller_may_see() {
    let (db, w, first) = bound_world().await;
    let series = Uuid::new_v4();
    window(&db, &w, (series, 0), BOTH).await;
    window(&db, &w, (series, 1), BOTH).await;

    let full = group_json(&w, "backtests", series).await;
    assert_eq!(entities_in(&full["pooled"]["per_entity"]), BOTH, "{full}");
    assert_eq!(full["pooled"]["total"][0]["simulated"], json!(4.0));

    narrow_guest(&db, &w, first).await;
    let json = group_json(&w, "backtests", series).await;
    let pooled = &json["pooled"];
    assert_eq!(entities_in(&pooled["per_entity"]), ["SKU-1"], "{pooled}");
    assert_eq!(pooled["total"], json!([]), "{pooled}");
    assert_eq!(pooled["counterfactual"], json!([]), "{pooled}");
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_comparison_withholds_both_sides_and_the_gaps_from_a_narrowed_caller() {
    let (db, w, first) = bound_world().await;
    let id = Uuid::new_v4();
    side(&db, &w, id, ("joint", -3.0)).await;
    side(&db, &w, id, ("ads", -1.0)).await;

    let full = group_json(&w, "comparisons", id).await;
    assert_eq!(
        full["gaps"],
        json!([{ "side": "ads", "against": "joint", "metric": "lost", "gap": -2.0 }])
    );

    narrow_guest(&db, &w, first).await;
    let json = group_json(&w, "comparisons", id).await;
    assert_eq!(json["gaps"], json!([]), "{json}");
    let sides = json["sides"].as_array().unwrap();
    let names: Vec<&str> = sides.iter().map(|s| s["side"].as_str().unwrap()).collect();
    assert_eq!(names, ["joint", "ads"]);
    for s in sides {
        assert_eq!(s["run"]["reach"], NOTE_AGGREGATES_HIDDEN, "{s}");
        for c in s["run"]["candidates"].as_array().unwrap() {
            let hidden = ["score", "metrics", "vs_baseline"];
            assert!(hidden.iter().all(|k| c[k].is_null()), "{c}");
        }
    }
}

/// With no model to load, the caller's scope cannot be told: every run of the group is
/// answered, and every one withheld.
#[tokio::test(flavor = "multi_thread")]
async fn decision_groups_withhold_every_run_when_the_scope_cannot_be_told() {
    let (db, w) = setup().await;
    let first = store(&db, w.org, "SKU-1").await;
    narrow_guest(&db, &w, first).await;
    let series = Uuid::new_v4();
    window(&db, &w, (series, 0), &["SKU-1"]).await;
    window(&db, &w, (series, 1), &["SKU-1"]).await;

    let json = group_json(&w, "backtests", series).await;
    for window in json["windows"].as_array().unwrap() {
        let run = &window["run"];
        assert_eq!(run["reach"], NOTE_AGGREGATES_UNCONFIRMED, "{run}");
        assert_eq!(run["backtest"]["per_entity"], json!([]), "{run}");
        assert!(run["backtest"]["total"].is_null(), "{run}");
    }
    assert_eq!(json["pooled"]["per_entity"], json!([]), "{json}");
    assert_eq!(json["pooled"]["total"], json!([]), "{json}");
}

/// One run the caller may not open hides the whole group: the same 404 as a group that does
/// not exist.
#[tokio::test(flavor = "multi_thread")]
async fn decision_groups_with_a_run_the_caller_may_not_open_are_not_found() {
    let (db, w, _) = bound_world().await;
    let (series, comparison) = (Uuid::new_v4(), Uuid::new_v4());
    window(&db, &w, (series, 0), BOTH).await;
    side(&db, &w, comparison, ("joint", -3.0)).await;
    for (kind, id) in [("backtests", series), ("comparisons", comparison)] {
        assert_eq!(read_group(&w, kind, id).await.0, StatusCode::OK, "{kind}");
    }

    let hidden = |mode: &str, request| NewRun {
        app_slug: Some("someone-elses-app".into()),
        request,
        ..seed::new_run(&w, mode)
    };
    let last = hidden(
        "backtest",
        json!({ "series": { "id": series, "index": 1 } }),
    );
    finished(&db, last, BOTH, backtest_of(BOTH)).await;
    let ads = hidden(
        "optimize",
        json!({ "comparison": { "id": comparison, "side": "ads" } }),
    );
    finished(&db, ads, BOTH, Outcome::default()).await;
    for (kind, id) in [("backtests", series), ("comparisons", comparison)] {
        let (status, json) = read_group(&w, kind, id).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{kind}: {json}");
        let unknown = read_group(&w, kind, Uuid::new_v4()).await;
        assert_eq!((status, json), unknown, "{kind}");
    }
}

/// A series of three windows inside SKU-1, read by a caller narrowed to it; how many times
/// the semantic model was asked for.
async fn read_three_windows(db: &DatabaseConnection, w: &World) -> (Value, usize) {
    let series = Uuid::new_v4();
    for index in 0..3 {
        window(db, w, (series, index), &["SKU-1"]).await;
    }
    let uri = format!("/projects/{}/decisions/backtests/{series}", w.workspace);
    let (ports, semantics) = counted_ports();
    let (status, json) = call_with(ports, Method::GET, &uri, None).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    (json, semantics.opened())
}

/// The windows share a decision, a revision and an app, so what the caller may see of each
/// is one question: the model is asked once, not once a window.
#[tokio::test(flavor = "multi_thread")]
async fn decision_series_read_loads_the_model_once_for_a_narrowed_caller() {
    let (db, w, first) = bound_world().await;
    narrow_guest(&db, &w, first).await;
    let (json, opened) = read_three_windows(&db, &w).await;
    for window in json["windows"].as_array().unwrap() {
        assert!(window["run"]["backtest"]["total"].is_array(), "{window}");
    }
    assert_eq!(opened, 1, "models asked for");
}

/// A model that will not load is not asked again: every window is withheld on the one answer.
#[tokio::test(flavor = "multi_thread")]
async fn decision_series_read_asks_once_for_a_model_that_will_not_load() {
    let (db, w) = setup().await;
    let first = store(&db, w.org, "SKU-1").await;
    narrow_guest(&db, &w, first).await;
    let (json, opened) = read_three_windows(&db, &w).await;
    for window in json["windows"].as_array().unwrap() {
        let run = &window["run"];
        assert_eq!(run["reach"], NOTE_AGGREGATES_UNCONFIRMED, "{run}");
    }
    assert_eq!(opened, 1, "models asked for");
}
