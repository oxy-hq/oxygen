//! Ruling R35: the poll view's cross-entity aggregates (candidates' `score` / `metrics` /
//! `vs_baseline`, sensitivity's parameter, edge and floor-hit entries) are totals over every
//! entity of the run, so a caller narrowed away from any of them gets none, and a note.

use std::collections::BTreeSet;

use serde_json::{Value, json};

use super::super::reach::{
    EntityScope, NOTE_AGGREGATES_HIDDEN, NOTE_AGGREGATES_UNCONFIRMED, scope_aggregates,
};
use oxy_surface_core::operating_graph::reach::Reach;

use super::super::reach::{EntityPlaces, scope_for, scope_view_for};
use super::super::read::{CandidateView, Hashes, Progress, RunSummary, RunView};
use super::super::span::RunSpan;

pub(super) fn view() -> RunView {
    let candidate = |ordinal, role: &str| CandidateView {
        ordinal: Some(ordinal),
        role: Some(role.into()),
        parameters: json!({ "ship_qty": ordinal * 10 }),
        scenarios_scored: Some(4),
        score: json!({ "p50": 1.5 }),
        metrics: json!({ "lost": { "p50": 1.5 } }),
        vs_baseline: Some(json!({ "lost": -0.5 })),
    };
    RunView {
        run: RunSummary {
            run_id: uuid::Uuid::nil(),
            decision: "restock".into(),
            app: Some("restock".into()),
            apps: Value::Null,
            environment: Some("production".into()),
            mode: "optimize".into(),
            status: "done".into(),
            progress: Progress {
                batches_done: 2,
                batches_planned: Some(2),
            },
            hashes: Hashes {
                spec: Some("spec".into()),
                control_schema_revision: None,
                module: Some("module".into()),
                initial_state: None,
                current_parameters: None,
            },
            seed: Some("7".into()),
            partial_reason: None,
            detail_status: None,
            error: None,
            budgets: json!({}),
            inputs_as_of: json!({}),
            input_notes: Some(json!({ "demand": { "history_steps": 30 } })),
            span: Some(RunSpan {
                entities: Some(2),
                entity_key: "sku".into(),
                periods: 28,
                step: "day",
            }),
            queued_at: "2026-11-09T00:00:00+00:00".into(),
            started_at: None,
            finished_at: None,
        },
        candidates: vec![candidate(0, "baseline"), candidate(1, "top")],
        sensitivity: Some(json!({
            "parameters": [{ "parameter": "ship_qty", "points": [], "spread": 0.4 }],
            "edges": [{ "edge": "price", "best": {}, "baseline": {} }],
            "edges_used": [
                { "edge": "price", "source": "assumed" },
                { "edge": "lift", "source": "fitted", "fit": { "coefficient": 0.3, "observations": 600 } },
            ],
            "overridden": [{ "entity": "A", "parameter": "mode", "value": "air" }],
            "causal_floor_hits": { "price": 3 },
        })),
        backtest: None,
        reach: None,
    }
}

fn within(keys: &[&str]) -> EntityScope {
    EntityScope::Within(keys.iter().map(|k| k.to_string()).collect::<BTreeSet<_>>())
}

fn entities(keys: &[&str]) -> Vec<String> {
    keys.iter().map(|k| k.to_string()).collect()
}

fn json_of(v: &RunView) -> Value {
    serde_json::to_value(v).unwrap()
}

fn assert_hidden(scope: &EntityScope, run_entities: &[String]) {
    let mut v = view();
    scope_aggregates(&mut v, scope, run_entities);
    let got = json_of(&v);
    for c in got["candidates"].as_array().unwrap() {
        for field in ["score", "metrics", "vs_baseline"] {
            assert!(c[field].is_null(), "{scope:?}: {field} shown: {c}");
        }
        assert!(c["parameters"].is_object(), "a candidate's own values stay");
    }
    let s = &got["sensitivity"];
    for key in ["parameters", "edges", "causal_floor_hits"] {
        assert!(
            s.get(key).is_none(),
            "{scope:?}: sensitivity.{key} shown: {s}"
        );
    }
    // A fitted coefficient is read from every entity's history: which edge, and its
    // source, stay; the fit does not.
    assert_eq!(
        s["edges_used"],
        json!([
            { "edge": "price", "source": "assumed" },
            { "edge": "lift", "source": "fitted" },
        ]),
        "{scope:?}"
    );
    assert_eq!(got["reach"], NOTE_AGGREGATES_HIDDEN, "{scope:?}");
    // How many entities the run covered is a count over every one of them.
    let mut run = json_of(&view())["run"].clone();
    run["span"]["entities"] = Value::Null;
    assert_eq!(got["run"], run, "status, notes and the horizon stay");
}

#[test]
fn decision_poll_reach_a_narrowed_caller_gets_no_aggregates_over_an_entity_outside_it() {
    assert_hidden(&within(&["A"]), &entities(&["A", "B"]));
}

#[test]
fn decision_poll_reach_unbound_or_unknown_entities_hide_the_aggregates() {
    assert_hidden(&EntityScope::Unbound, &[]);
    assert_hidden(&within(&[]), &entities(&["A"]));
    assert_hidden(
        &within(&["A"]),
        &[],
        // A run with no entity to show inside the reach cannot be shown to be inside it.
    );
}

#[test]
fn decision_poll_reach_a_caller_covering_every_entity_sees_the_aggregates_unchanged() {
    for scope in [EntityScope::All, within(&["A", "B", "C"])] {
        let mut v = view();
        scope_aggregates(&mut v, &scope, &entities(&["A", "B"]));
        assert_eq!(json_of(&v), json_of(&view()), "{scope:?}");
        assert!(v.reach.is_none());
    }
}

/// DE-04: a top candidate's holdout score (and its flag) sits in its `score`, so a caller
/// covering every entity sees it, and a narrowed one sees neither.
#[test]
fn decision_poll_reach_the_holdout_score_is_withheld_with_the_score() {
    let stored = |v: &mut RunView| {
        v.candidates[1].score = json!({
            "value": 1.5, "feasible": true, "violations": [],
            "holdout": { "value": 0.5, "feasible": false, "violations": [
                { "constraint": "p95(lost) <= 1", "lhs": 2.0, "rhs": 1.0, "margin": 1.0 },
            ] },
            "holdout_infeasible": true,
        });
    };
    let mut all = view();
    stored(&mut all);
    scope_aggregates(&mut all, &EntityScope::All, &entities(&["A", "B"]));
    let shown = json_of(&all);
    assert_eq!(shown["candidates"][1]["score"]["holdout"]["value"], 0.5);
    assert_eq!(shown["candidates"][1]["score"]["holdout_infeasible"], true);
    let mut narrowed = view();
    stored(&mut narrowed);
    scope_aggregates(&mut narrowed, &within(&["A"]), &entities(&["A", "B"]));
    let text = json_of(&narrowed).to_string();
    assert!(!text.contains("holdout"), "{text}");
}

fn backtested() -> RunView {
    let mut v = view();
    v.run.mode = "backtest".into();
    v.sensitivity = None;
    v.backtest = Some(json!({
        "window": { "start": "2026-09-01", "end": "2026-09-11", "steps": 10 },
        "per_entity": [
            { "entity": "A", "output": "sold",
              "simulated": 5.0, "actual": 8.0, "error_pct": -0.375 },
            { "entity": "B", "output": "sold",
              "simulated": 5.0, "actual": 12.0, "error_pct": -0.58 },
        ],
        "total": [{ "output": "sold", "simulated": 10.0, "actual": 20.0, "error_pct": -0.5 }],
        "counterfactual": [{ "candidate": 1, "total": [] }],
        "edges_used": [
            { "edge": "price", "source": "assumed" },
            { "edge": "lift", "source": "measured", "fit": { "coefficient": 0.2, "experiments": ["experiment:x"] } },
        ],
        "skipped": [
            { "entity": "A", "reason": "new", "detail": "no row" },
            { "entity": "C", "reason": "no_actuals", "detail": "nothing" },
        ],
    }));
    v
}

/// Ruling B2 with R35: a backtest's `per_entity` rows (and its `skipped` list, B14) follow
/// the caller's reach as detail does, and its `total` and `counterfactual` (sums over every
/// entity) are withheld, under R35's note, from a caller the run reaches past. `window` and
/// `edges_used` stay, without each edge's `fit`.
#[test]
fn decision_poll_reach_backtest_rows_follow_the_callers_reach() {
    use super::super::reach::scope_backtest;
    let scope = within(&["A"]);
    let mut v = backtested();
    scope_backtest(&mut v.backtest, &scope);
    scope_aggregates(&mut v, &scope, &entities(&["A", "B"]));
    let b = &json_of(&v)["backtest"];
    let rows = b["per_entity"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{b}");
    assert_eq!(rows[0]["entity"], "A");
    // Ruling B14: the skipped list names entities, so it is scoped the same way.
    assert_eq!(
        b["skipped"],
        json!([{ "entity": "A", "reason": "new", "detail": "no row" }])
    );
    assert!(b["total"].is_null() && b["counterfactual"].is_null(), "{b}");
    assert_eq!(
        b["edges_used"],
        json!([
            { "edge": "price", "source": "assumed" },
            { "edge": "lift", "source": "measured" },
        ])
    );
    assert_eq!(b["window"]["steps"], 10);
    assert_eq!(v.reach.as_deref(), Some(NOTE_AGGREGATES_HIDDEN));

    let mut unbound = backtested();
    scope_backtest(&mut unbound.backtest, &EntityScope::Unbound);
    assert_eq!(json_of(&unbound)["backtest"]["per_entity"], json!([]));
    assert_eq!(json_of(&unbound)["backtest"]["skipped"], json!([]));

    for scope in [EntityScope::All, within(&["A", "B", "C"])] {
        let mut v = backtested();
        scope_backtest(&mut v.backtest, &scope);
        scope_aggregates(&mut v, &scope, &entities(&["A", "B"]));
        assert_eq!(json_of(&v), json_of(&backtested()), "{scope:?}");
    }
}

/// Review minor 2: both notes name everything they withhold, a backtest's `total` and
/// `counterfactual` included, and the ranking (ruling B15).
#[test]
fn decision_aggregate_notes_name_a_backtests_totals() {
    for note in [NOTE_AGGREGATES_HIDDEN, NOTE_AGGREGATES_UNCONFIRMED] {
        assert!(note.contains("a backtest's totals"), "{note}");
        assert!(note.contains("ranking"), "{note}");
        assert!(note.contains("scenarios_scored"), "{note}");
        assert!(note.contains("detail row count"), "{note}");
        assert!(
            note.contains("every candidate's detail but the baseline's"),
            "{note}"
        );
    }
}

/// An optimize run's baseline and three candidates, stored best first: 30, then 5, then
/// an infeasible 20 that a halving round cut after 2 of its 4 scenarios.
fn ranked() -> RunView {
    let mut v = view();
    v.run.detail_status = Some("written: 48 rows".into());
    let c = |ordinal, role: &str, ship_qty: i32, scenarios: i32| CandidateView {
        ordinal: Some(ordinal),
        role: Some(role.into()),
        parameters: json!({ "ship_qty": ship_qty }),
        scenarios_scored: Some(scenarios),
        score: json!({ "p50": 1.5 }),
        metrics: json!({ "lost": { "p50": 1.5 } }),
        vs_baseline: Some(json!({ "lost": -0.5 })),
    };
    v.candidates = vec![
        c(0, "baseline", 0, 4),
        c(1, "top", 30, 4),
        c(2, "top", 5, 4),
        c(3, "infeasible", 20, 2),
    ];
    v
}

/// Ruling B15: the ranking is an aggregate too. A narrowed caller gets the candidates in an
/// order not derived from their score (the baseline first, the rest by their parameters),
/// with no ordinal, role or `scenarios_scored` (review I2) but the baseline's, which is
/// fixed by construction; and the detail status without its row count (review M1).
#[test]
fn decision_poll_reach_a_narrowed_caller_gets_no_ranking() {
    for (scope, run) in [
        (within(&["A"]), entities(&["A", "B"])),
        (EntityScope::Unbound, vec![]),
    ] {
        let mut v = ranked();
        scope_aggregates(&mut v, &scope, &run);
        let got = json_of(&v);
        let cs = got["candidates"].as_array().unwrap();
        assert_eq!(
            (
                &cs[0]["ordinal"],
                &cs[0]["role"],
                &cs[0]["scenarios_scored"]
            ),
            (&json!(0), &json!("baseline"), &json!(4)),
            "{scope:?}: the baseline stays identifiable"
        );
        for c in &cs[1..] {
            let hidden = ["ordinal", "role", "scenarios_scored"];
            assert!(hidden.iter().all(|k| c[k].is_null()), "{scope:?}: {c}");
        }
        assert_eq!(got["run"]["detail_status"], "written", "{scope:?}");
        let order: Vec<&Value> = cs.iter().map(|c| &c["parameters"]["ship_qty"]).collect();
        assert_eq!(
            order,
            [&json!(0), &json!(5), &json!(20), &json!(30)],
            "{scope:?}"
        );
        assert_eq!(got["reach"], NOTE_AGGREGATES_HIDDEN, "{scope:?}");
    }
}

#[test]
fn decision_poll_reach_a_covering_caller_sees_the_ranking_unchanged() {
    for scope in [EntityScope::All, within(&["A", "B"])] {
        let mut v = ranked();
        scope_aggregates(&mut v, &scope, &entities(&["A", "B"]));
        assert_eq!(json_of(&v), json_of(&ranked()), "{scope:?}");
    }
}

/// Review F1: the reach check reads the entities the run pinned, so an entity that has since
/// left the topic still counts, and a run that pinned none cannot be told.
#[tokio::test]
async fn the_reach_check_reads_the_runs_pinned_entities() {
    use super::super::reach::{EntityPlaces, SemanticEntityPlaces};
    let places = SemanticEntityPlaces {
        db: sea_orm::DatabaseConnection::default(),
        ports: crate::no_runtime::ports(),
    };
    let with = |entities: Option<Value>| entity::decision_runs::Model {
        entities,
        ..super::detail_reach::run()
    };
    let pinned = with(Some(json!(["SKU-1", "SKU-closed"])));
    assert_eq!(
        places.entities_of(&pinned).await.unwrap(),
        vec!["SKU-1".to_string(), "SKU-closed".to_string()]
    );
    assert!(places.entities_of(&with(None)).await.is_err());
    let unreadable = with(Some(json!({ "not": "a list" })));
    assert!(places.entities_of(&unreadable).await.is_err());
}

/// Review F4: a run still running, or one that failed or was cancelled before it wrote
/// candidates, has no other aggregate, but its span already counts every pinned entity, so
/// a narrowed poll still hides the count rather than returning the view as is.
#[tokio::test]
async fn decision_poll_reach_a_span_alone_is_scoped_before_candidates_exist() {
    let mut v = span_only();
    poll(&mut v, Ok(Reach::nowhere()), &NoLayer).await;
    let got = json_of(&v);
    assert!(got["run"]["span"]["entities"].is_null(), "{}", got["run"]);
    assert_eq!(got["run"]["span"]["periods"], 28, "the horizon stays");
    assert!(got["reach"].is_null(), "nothing else was withheld");

    let mut everywhere = span_only();
    poll(
        &mut everywhere,
        Ok(Reach::everywhere("org_admin", vec![])),
        &NoLayer,
    )
    .await;
    assert_eq!(json_of(&everywhere)["run"]["span"]["entities"], 2);
}

/// Places that must not be asked: a poll that would load the semantic layer panics here.
struct NoLayer;

#[async_trait::async_trait]
impl EntityPlaces for NoLayer {
    async fn system_of(&self, _: &entity::decision_runs::Model) -> Result<Option<String>, String> {
        panic!("the poll loaded the semantic layer")
    }
    async fn entities_of(&self, _: &entity::decision_runs::Model) -> Result<Vec<String>, String> {
        panic!("the poll listed the run's entities")
    }
    fn apps(&self) -> &dyn oxy_surface_core::decision_ports::DecisionApps {
        crate::no_runtime::apps()
    }
}

/// Places whose layer will not load on this node.
struct LayerDown;

#[async_trait::async_trait]
impl EntityPlaces for LayerDown {
    async fn system_of(&self, _: &entity::decision_runs::Model) -> Result<Option<String>, String> {
        Err("the semantic layer could not be loaded on this node".into())
    }
    async fn entities_of(&self, _: &entity::decision_runs::Model) -> Result<Vec<String>, String> {
        Err("unreachable".into())
    }
    fn apps(&self) -> &dyn oxy_surface_core::decision_ports::DecisionApps {
        crate::no_runtime::apps()
    }
}

fn span_only() -> RunView {
    let mut v = view();
    v.candidates.clear();
    v.sensitivity = None;
    v
}

/// The poll's scoping once the caller's reach is `reach`. The database is never reached:
/// a narrowed caller's places are asked first, and both fakes answer before it would be.
async fn poll(v: &mut RunView, reach: Result<Reach, String>, places: &dyn EntityPlaces) {
    let db = sea_orm::DatabaseConnection::default();
    let run = entity::decision_runs::Model {
        status: "running".into(),
        entities: Some(json!(["A", "B"])),
        ..super::detail_reach::run()
    };
    let resolve = async |r: &Reach| scope_for(&db, uuid::Uuid::nil(), &run, r, places).await;
    scope_view_for(&run, v, places, reach, resolve)
        .await
        .expect("the poll answers");
}

/// The poll's scoping for a caller narrowed to some places whose entity scope is `scope`.
async fn poll_within(v: &mut RunView, scope: EntityScope, places: &dyn EntityPlaces) {
    let run = entity::decision_runs::Model {
        entities: Some(json!(["A", "B"])),
        ..super::detail_reach::run()
    };
    let narrowed = Reach {
        everywhere: false,
        via: None,
        locations: vec![uuid::Uuid::nil()],
    };
    let resolve = async |_: &Reach| Ok(scope);
    scope_view_for(&run, v, places, Ok(narrowed), resolve)
        .await
        .expect("the poll answers");
}

/// Places that list the run's two entities.
struct Pinned;

#[async_trait::async_trait]
impl EntityPlaces for Pinned {
    async fn system_of(&self, _: &entity::decision_runs::Model) -> Result<Option<String>, String> {
        Ok(Some("pos".into()))
    }
    async fn entities_of(&self, _: &entity::decision_runs::Model) -> Result<Vec<String>, String> {
        Ok(entities(&["A", "B"]))
    }
    fn apps(&self) -> &dyn oxy_surface_core::decision_ports::DecisionApps {
        crate::no_runtime::apps()
    }
}

/// Review F6: a caller narrowed to places that cover every entity of the run sees its
/// aggregates, and so its entity count, which Test it live divides by; one whose places
/// leave an entity out loses both.
#[tokio::test]
async fn decision_poll_reach_a_covering_reach_keeps_the_span_count() {
    let mut v = view();
    poll_within(&mut v, within(&["A", "B"]), &Pinned).await;
    let got = json_of(&v);
    assert_eq!(got["run"]["span"]["entities"], 2, "{}", got["run"]);
    assert!(got["reach"].is_null());
    assert!(got["candidates"][1]["vs_baseline"].is_object());

    let mut partial = view();
    poll_within(&mut partial, within(&["A"]), &Pinned).await;
    let got = json_of(&partial);
    assert!(got["run"]["span"]["entities"].is_null(), "{}", got["run"]);
    assert_eq!(got["reach"], NOTE_AGGREGATES_HIDDEN);
}

/// Review F5: a progress poll of a running run whose only aggregate is its span count hides
/// the count from a narrowed caller without loading the semantic layer.
#[tokio::test]
async fn decision_poll_reach_a_running_run_hides_its_span_count_without_the_layer() {
    let mut v = span_only();
    poll(&mut v, Ok(Reach::nowhere()), &NoLayer).await;
    let got = json_of(&v);
    assert!(got["run"]["span"]["entities"].is_null(), "{}", got["run"]);
    assert_eq!(got["run"]["status"], "done", "status and progress stay");
}

/// Review F5: a scope that cannot be told (the layer will not load, or the app cannot be
/// looked up) withholds the aggregates and still answers, as a failed entity listing does.
#[tokio::test]
async fn decision_poll_reach_an_unknown_scope_withholds_aggregates_and_answers() {
    for reach in [
        Ok(Reach::nowhere()),
        Err("looking up app `restock`: down".to_string()),
    ] {
        let mut v = view();
        v.sensitivity.as_mut().unwrap()["per_entity"] = json!({
            "rows": [{ "entity": "A", "parameters": { "ship_qty": 10 } }],
        });
        v.backtest = Some(json!({
            "per_entity": [{ "entity": "A", "sold": 3.0 }],
            "skipped": [{ "entity": "B", "reason": "new" }],
        }));
        poll(&mut v, reach.clone(), &LayerDown).await;
        let got = json_of(&v);
        assert_eq!(got["reach"], NOTE_AGGREGATES_UNCONFIRMED, "{reach:?}");
        // Review F7: with the scope unknown, no entity's rows are shown either.
        let s = &got["sensitivity"];
        assert_eq!(s["overridden"], json!([]), "{reach:?}: {s}");
        assert_eq!(s["per_entity"]["rows"], json!([]), "{reach:?}: {s}");
        assert_eq!(got["backtest"]["per_entity"], json!([]), "{reach:?}");
        assert_eq!(got["backtest"]["skipped"], json!([]), "{reach:?}");
        for c in got["candidates"].as_array().unwrap() {
            assert!(c["vs_baseline"].is_null(), "{c}");
        }
        assert!(got["run"]["span"]["entities"].is_null());
        assert_eq!(got["run"]["progress"]["batches_done"], 2, "progress stays");
    }
}

/// R35: the per-entity suggestion's score, metrics and holdout comparison are totals over
/// every entity, withheld from a narrowed caller; how the ascent ran stays.
#[test]
fn decision_poll_reach_per_entity_totals_are_withheld() {
    let mut v = view();
    v.sensitivity.as_mut().unwrap()["per_entity"] = json!({
        "method": "coordinate_ascent", "rows": [],
        "score": { "value": 3.0 }, "metrics": {}, "vs_baseline": [],
        "predicted": { "value": 4.0 }, "additivity_gap": -1.0,
        "passes": 2, "converged": true,
    });
    scope_aggregates(&mut v, &within(&["A"]), &entities(&["A", "B"]));
    let pe = &json_of(&v)["sensitivity"]["per_entity"];
    for key in [
        "score",
        "metrics",
        "predicted",
        "additivity_gap",
        "vs_baseline",
    ] {
        assert!(pe.get(key).is_none(), "{key} shown: {pe}");
    }
    assert_eq!(
        (pe["passes"].clone(), pe["converged"].clone()),
        (json!(2), json!(true))
    );
}

/// DE-09: an input note's `regressors` (each effect a mean over every entity) and its
/// `negative_draws` (a count over every entity's draws) are cross-entity aggregates, withheld
/// as an edge's fit is; the note's own facts (its history grid) stay.
fn noted() -> RunView {
    let mut v = view();
    v.run.input_notes = Some(json!({
        "demand": {
            "history_steps": 30,
            "negative_draws": 12,
            "negative_draws_partial": true,
            "regressors": { "promo": 0.12 },
        },
        "price": { "history_steps": 30, "negative_draws": 0 },
    }));
    v
}

#[test]
fn decision_poll_reach_input_note_aggregates_are_withheld() {
    let mut v = noted();
    scope_aggregates(&mut v, &within(&["A"]), &entities(&["A", "B"]));
    assert_eq!(
        json_of(&v)["run"]["input_notes"],
        json!({
            "demand": { "history_steps": 30 },
            "price": { "history_steps": 30 },
        })
    );
}

#[test]
fn decision_poll_reach_a_covering_caller_keeps_the_input_notes() {
    let mut v = noted();
    scope_aggregates(&mut v, &within(&["A", "B"]), &entities(&["A", "B"]));
    assert_eq!(v.run.input_notes, noted().run.input_notes);
}
