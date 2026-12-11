//! The backtest's pieces without a database: the actuals read over a fake reader and what
//! it refuses, the start's checks, and the report over a hand-built replay.

use crate::decision::inputs::SeriesQuery;
use std::collections::BTreeMap;

use async_trait::async_trait;
use chrono::{Duration, NaiveDate, NaiveDateTime};
use oxy_decision::spec::StepUnit;
use oxy_decision::step::{Detail, StepRecord};
use oxy_decision::{DecisionSpec, EvaluateResult, Frame, parse};
use oxy_decision_wire::window::DecisionWindow;
use serde_json::{Map, json};

use super::super::inputs::SeriesReader;
use super::super::payload::Mode;
use super::{Actuals, Plan, actuals, compare, request, window_grid};

type Rows = BTreeMap<String, Vec<(NaiveDateTime, f64)>>;

fn day(d: u32) -> NaiveDateTime {
    NaiveDate::from_ymd_opt(2026, 9, d)
        .unwrap()
        .and_hms_opt(0, 0, 0)
        .unwrap()
}

/// Per measure, per entity, `value` on each of `days` (September).
#[derive(Default)]
struct Reader(BTreeMap<String, Rows>);

impl Reader {
    fn with(
        mut self,
        measure: &str,
        entity: &str,
        days: std::ops::RangeInclusive<u32>,
        v: f64,
    ) -> Self {
        let rows = days.map(|d| (day(d), v)).collect();
        self.0
            .entry(measure.into())
            .or_default()
            .insert(entity.into(), rows);
        self
    }
}

#[async_trait]
impl SeriesReader for Reader {
    async fn series(&self, q: SeriesQuery<'_>) -> Result<Rows, String> {
        let SeriesQuery {
            measure,
            time_dimension: _,
            entity_key: _,
            granularity: _,
            period: (start, end),
            filter: _,
        } = q;
        Ok((self.0.get(measure).into_iter().flatten())
            .map(|(k, rows)| {
                let kept = rows.iter().filter(|(t, _)| *t >= start && *t < end);
                (k.clone(), kept.copied().collect::<Vec<_>>())
            })
            .filter(|(_, rows)| !rows.is_empty())
            .collect())
    }

    async fn attribute(
        &self,
        _: &str,
        _: &str,
        _: &str,
    ) -> Result<BTreeMap<String, String>, String> {
        Ok(BTreeMap::new())
    }
}

const SPEC: &str = r#"
name: restock
module: functions/restock.decision.ts
entities: { topic: skus, key: sku }
horizon: { step: day, length: 14 }
scenarios: 50
seed: 7
inputs:
  demand: { source: empirical, measure: sales.units, time_dimension: day }
state: { stock: number }
policies: [{ export: p }]
parameters:
  ship_qty: { type: int, min: 0, max: 8, default: 0 }
causal:
  stockout_lost:
    driver: state.stock
    lag: 1
    affects: demand
    source: assumed
    coefficient: 0
outputs: [sold]
metrics:
  lost: { sum: "sold" }
goal: { minimize: "p50(lost)" }
backtest: { time_dimension: day, compare: { sold: sales.sold } }
"#;

fn spec() -> DecisionSpec {
    parse(SPEC).unwrap()
}

fn ents() -> Vec<String> {
    vec!["A".into(), "B".into()]
}

/// 1–10 September, ten days.
fn window() -> DecisionWindow {
    DecisionWindow {
        start: "2026-09-01".into(),
        end: "2026-09-11".into(),
    }
}

async fn read(reader: &Reader) -> Result<Actuals, String> {
    let grid = window_grid(StepUnit::Day, window().parse().unwrap());
    actuals::read(reader, &spec(), &ents(), &grid)
        .await
        .map_err(|e| e.to_string())
}

fn full() -> Reader {
    Reader::default()
        .with("sales.units", "A", 1..=10, 2.0)
        .with("sales.units", "B", 1..=10, 3.0)
        .with("sales.sold", "A", 1..=10, 2.0)
        .with("sales.sold", "B", 1..=10, 3.0)
}

#[tokio::test]
async fn backtest_reads_each_input_and_compared_output_over_the_window() {
    let got = read(&full()).await.unwrap();
    assert_eq!(got.inputs["demand"]["A"], vec![2.0; 10]);
    assert_eq!(got.compare["sold"]["B"], 30.0);
    // A day one entity has no row for, inside the data's span, is a real 0 (B5′).
    let gap = Reader::default()
        .with("sales.units", "A", 1..=10, 2.0)
        .with("sales.units", "B", 1..=4, 3.0)
        .with("sales.units", "B", 6..=10, 3.0)
        .with("sales.sold", "A", 1..=10, 2.0)
        .with("sales.sold", "B", 1..=10, 3.0);
    let got = read(&gap).await.unwrap();
    assert_eq!(got.inputs["demand"]["B"][4], 0.0);
}

/// Review focus 5: a window the actuals do not cover is refused naming the input or the
/// compared measure and the missing range, never read as zeros.
#[tokio::test]
async fn window_without_actuals_is_refused_naming_range() {
    // The data ends on the 6th: the 7th to the 10th are missing for every entity.
    let short =
        Reader::default()
            .with("sales.units", "A", 1..=6, 2.0)
            .with("sales.units", "B", 1..=6, 3.0);
    let e = read(&short).await.unwrap_err();
    assert!(
        e.contains("`demand`") && e.contains("2026-09-07 to 2026-09-10"),
        "{e}"
    );
    assert!(
        e.contains("2026-09-01 to 2026-09-10"),
        "names the window: {e}"
    );

    // Starts late and ends early: both ends named.
    let middle = Reader::default().with("sales.units", "A", 3..=8, 2.0);
    let e = read(&middle).await.unwrap_err();
    assert!(
        e.contains("2026-09-01 to 2026-09-02") && e.contains("2026-09-09 to 2026-09-10"),
        "{e}"
    );

    // Nothing at all.
    let e = read(&Reader::default()).await.unwrap_err();
    assert!(
        e.contains("`demand`") && e.contains("returned nothing"),
        "{e}"
    );

    // One entity with nothing over the window is set aside, named, for the run to skip
    // (ruling B14), not refused.
    let one = Reader::default()
        .with("sales.units", "A", 1..=10, 2.0)
        .with("sales.sold", "A", 1..=10, 2.0);
    let got = read(&one).await.unwrap();
    assert!(got.missing["B"].contains("`demand`"), "{:?}", got.missing);
    assert!(!got.missing.contains_key("A"), "{:?}", got.missing);

    // The compared measure, likewise.
    let unsold = Reader::default()
        .with("sales.units", "A", 1..=10, 2.0)
        .with("sales.units", "B", 1..=10, 3.0)
        .with("sales.sold", "A", 1..=9, 2.0)
        .with("sales.sold", "B", 1..=9, 3.0);
    let e = read(&unsold).await.unwrap_err();
    assert!(
        e.contains("backtest.compare.sold") && e.contains("2026-09-10"),
        "{e}"
    );
}

#[test]
fn backtest_window_covers_every_bucket_it_touches() {
    let g = window_grid(StepUnit::Day, window().parse().unwrap());
    assert_eq!((g.start, g.len), (day(1), 10));
    let partial = (day(1) + Duration::hours(6), day(3) + Duration::hours(1));
    assert_eq!(
        window_grid(StepUnit::Day, partial).len,
        3,
        "the 1st, 2nd and 3rd"
    );
}

fn win(start: &str, end: &str) -> DecisionWindow {
    DecisionWindow {
        start: start.into(),
        end: end.into(),
    }
}

/// `request::check` refuses, saying `says`.
fn refused(
    mode: Mode,
    window: Option<&DecisionWindow>,
    params: Option<&Map<String, serde_json::Value>>,
    spec: &DecisionSpec,
    says: &str,
) {
    let e = request::check(mode, window, params, spec).unwrap_err();
    assert!(e.contains(says), "{says}: {e}");
}

#[test]
fn backtest_request_is_checked_at_start() {
    let s = spec();
    let w = window();
    assert_eq!(request::check(Mode::Backtest, Some(&w), None, &s), Ok(()));
    let mut ship = Map::new();
    ship.insert("ship_qty".into(), json!(4));
    assert_eq!(
        request::check(Mode::Backtest, Some(&w), Some(&ship), &s),
        Ok(())
    );
    refused(Mode::Backtest, None, None, &s, "needs `window");
    ship.insert("ship_qty".into(), json!("lots"));
    refused(Mode::Backtest, Some(&w), Some(&ship), &s, "`parameters`");
    let mut bare = s.clone();
    bare.backtest = None;
    refused(Mode::Backtest, Some(&w), None, &bare, "`backtest:` block");
    let custom = parse(&SPEC.replace(
        "demand: { source: empirical, measure: sales.units, time_dimension: day }",
        "demand: { source: custom }",
    ))
    .unwrap();
    refused(
        Mode::Backtest,
        Some(&w),
        None,
        &custom,
        "input `demand`'s actuals",
    );
}

#[test]
fn backtest_request_window_is_past_forwards_and_within_the_horizon() {
    let s = spec();
    refused(
        Mode::Backtest,
        Some(&win("2998-12-25", "2999-01-01")),
        None,
        &s,
        "after now",
    );
    // Review minor 7: the length is checked before the end's date arithmetic.
    let long_and_future = win("2026-09-01", "2999-01-01");
    let horizon = "longer than the decision's horizon";
    refused(Mode::Backtest, Some(&long_and_future), None, &s, horizon);
    refused(
        Mode::Backtest,
        Some(&win("2026-09-11", "2026-09-01")),
        None,
        &s,
        "before",
    );
    // Ruling B11: no more buckets than `horizon.length` (14 days here).
    let long = win("2026-09-01", "2026-09-16");
    refused(Mode::Backtest, Some(&long), None, &s, "is 15 ");
    refused(Mode::Backtest, Some(&long), None, &s, "of 14 ");
    let exact = win("2026-09-01", "2026-09-15");
    assert_eq!(
        request::check(Mode::Backtest, Some(&exact), None, &s),
        Ok(())
    );
}

#[test]
fn window_and_parameters_are_refused_on_the_modes_that_take_neither() {
    let s = spec();
    let mut ship = Map::new();
    ship.insert("ship_qty".into(), json!("lots"));
    refused(Mode::Evaluate, Some(&window()), None, &s, "`window` is for");
    // An optimize's `parameters` are its baseline's live values (an app passes the settings
    // it runs with); they must be values the decision takes. `evaluate` takes candidates.
    refused(Mode::Evaluate, None, Some(&ship), &s, "`parameters` is for");
    refused(Mode::Optimize, None, Some(&ship), &s, "`parameters`");
    ship.insert("ship_qty".into(), json!(4));
    assert_eq!(
        request::check(Mode::Optimize, None, Some(&ship), &s),
        Ok(())
    );
}

fn frame(name: &str, col: Vec<f64>) -> Frame {
    let mut f = Frame::new(col.len());
    f.insert(name, col).unwrap();
    f
}

/// A replay's detail: `sold` per entity per step.
fn detail(sold: &[[f64; 2]]) -> Detail {
    let steps = (sold.iter().enumerate())
        .map(|(t, row)| StepRecord {
            t,
            state_before: Frame::new(2),
            inputs: Frame::new(2),
            actions: Frame::new(2),
            outputs: frame("sold", row.to_vec()),
            state_after: Frame::new(2),
        })
        .collect();
    Detail { steps }
}

fn replayed(details: Vec<Detail>) -> EvaluateResult {
    EvaluateResult {
        candidates: vec![],
        detail: Some(details),
        detail_rows: None,
        partial: None,
        causal_floor_hits: BTreeMap::new(),
    }
}

fn plan(actual_a: f64, actual_b: f64) -> Plan {
    let mut actuals = Actuals::default();
    actuals.compare.insert(
        "sold".into(),
        [("A".to_string(), actual_a), ("B".to_string(), actual_b)].into(),
    );
    Plan {
        window: window(),
        grid: window_grid(StepUnit::Day, (day(1), day(3))),
        actuals,
        entities: ents(),
        skipped: vec![],
        forecast_view_omitted: vec![],
    }
}

/// The result names every causal edge the replay leaned on and its source (design §4.7).
#[test]
fn backtest_names_edges_used() {
    let r = replayed(vec![detail(&[[1.0, 2.0], [1.0, 2.0]])]);
    let report = compare::report(&plan(4.0, 0.0), &spec(), &r).expect("a full replay");
    assert_eq!(
        report["edges_used"],
        json!([{ "edge": "stockout_lost", "source": "assumed" }])
    );
    assert_eq!(report["window"]["steps"], 2);
    let a = &report["per_entity"][0];
    assert_eq!(
        (&a["entity"], &a["simulated"], &a["actual"], &a["error_pct"]),
        (&json!("A"), &json!(2.0), &json!(4.0), &json!(-0.5))
    );
    assert!(
        report["per_entity"][1]["error_pct"].is_null(),
        "an actual of 0 has no error ratio: {report}"
    );
    let total = &report["total"][0];
    assert_eq!(
        (&total["simulated"], &total["actual"]),
        (&json!(6.0), &json!(4.0))
    );
}

#[test]
fn backtest_report_needs_the_whole_then_live_replay() {
    let cut = replayed(vec![detail(&[[1.0, 2.0]])]);
    assert!(compare::report(&plan(4.0, 1.0), &spec(), &cut).is_none());
    assert_eq!(compare::error_pct(1.0, 0.0), None);
    assert_eq!(compare::error_pct(3.0, 2.0), Some(0.5));
}

/// A candidate wall time cut short stays in `counterfactual`, in its ordinal's place,
/// marked not scored, rather than vanishing.
#[test]
fn backtest_counterfactual_keeps_a_candidate_cut_short() {
    let full = || detail(&[[1.0, 2.0], [1.0, 2.0]]);
    let r = replayed(vec![full(), full(), detail(&[[1.0, 2.0]])]);
    let report = compare::report(&plan(4.0, 1.0), &spec(), &r).expect("the then-live run is whole");
    let cf = report["counterfactual"].as_array().unwrap();
    assert_eq!(cf.len(), 2, "{report}");
    assert_eq!(
        (&cf[0]["candidate"], &cf[0]["scored"]),
        (&json!(1), &json!(true))
    );
    assert_eq!(cf[0]["total"][0]["diff"], json!(0.0));
    assert_eq!(
        (&cf[1]["candidate"], &cf[1]["scored"]),
        (&json!(2), &json!(false))
    );
    assert!(cf[1]["total"].is_null(), "{report}");
}

fn observed_spec(block: &str) -> DecisionSpec {
    parse(&SPEC.replace(
        "backtest: { time_dimension: day, compare: { sold: sales.sold } }",
        &format!("backtest:\n  time_dimension: day\n  compare: {{ sold: sales.sold }}\n  observed_actions:\n{block}"),
    ))
    .unwrap()
}

/// `observed_actions`: an action's recorded value per entity per bucket, where `when` says
/// it was set outside the policy (a person); with no `when`, wherever the measure has a row.
#[tokio::test]
async fn backtest_reads_observed_actions_where_recorded() {
    let grid = window_grid(StepUnit::Day, window().parse().unwrap());
    let reader =
        full()
            .with("listings.qty", "A", 1..=10, 5.0)
            .with("listings.hand_set", "A", 3..=4, 1.0);
    let s = observed_spec("    ship: { measure: listings.qty, when: listings.hand_set }\n");
    let got = actuals::read(&reader, &s, &ents(), &grid).await.unwrap();
    let a = &got.observed["ship"]["A"];
    assert_eq!(a.len(), 10);
    assert_eq!(a.iter().filter(|v| v.is_some()).count(), 2);
    assert_eq!((a[2], a[3], a[4]), (Some(5.0), Some(5.0), None));
    assert!(
        got.observed["ship"]
            .get("B")
            .is_none_or(|p| p.iter().all(Option::is_none))
    );

    let always = observed_spec("    ship: { measure: listings.qty }\n");
    let got = actuals::read(&reader, &always, &ents(), &grid)
        .await
        .unwrap();
    assert_eq!(
        got.observed["ship"]["A"]
            .iter()
            .filter(|v| v.is_some())
            .count(),
        10
    );
}

/// A measure that is not `view.measure` is refused when the decision compiles.
#[test]
fn backtest_observed_actions_name_measures() {
    let text = SPEC.replace(
        "backtest: { time_dimension: day, compare: { sold: sales.sold } }",
        "backtest:\n  time_dimension: day\n  compare: { sold: sales.sold }\n  observed_actions:\n    ship: { measure: qty }\n",
    );
    let e = parse(&text).unwrap_err().to_string();
    assert!(e.contains("backtest.observed_actions.ship"), "{e}");
}

fn observable_spec(output: &str) -> String {
    SPEC.replace(
        "backtest: { time_dimension: day, compare: { sold: sales.sold } }",
        &format!("backtest:\n  time_dimension: day\n  compare: {{ sold: sales.sold }}\n  observable:\n    {output}: listings.on_sale\n"),
    )
}

/// `observable`: an output's actual is a real reading only where its measure is above 0
/// (the listing was on sale): the totals are over those buckets alone, and the mask is kept
/// for the simulated side.
#[tokio::test]
async fn backtest_reads_actuals_only_where_observable() {
    let grid = window_grid(StepUnit::Day, window().parse().unwrap());
    // A on sale days 1–4 only; B recorded off sale every day.
    let reader = (full()).with("listings.on_sale", "A", 1..=4, 1.0).with(
        "listings.on_sale",
        "B",
        1..=10,
        0.0,
    );
    let s = parse(&observable_spec("sold")).unwrap();
    let got = actuals::read(&reader, &s, &ents(), &grid).await.unwrap();
    assert_eq!(
        got.compare["sold"]["A"], 8.0,
        "2 a day over the 4 days on sale"
    );
    assert_eq!(got.compare["sold"]["B"], 0.0, "never observable");
    let a = &got.observable["sold"]["A"];
    assert_eq!(a.iter().filter(|x| **x).count(), 4);
    assert!(got.observable["sold"]["B"].iter().all(|x| !x));
}

/// An observable measure is read like any other: one that returns nothing for the window,
/// or nothing at its start or end for every entity (a view lagging the sales, say), is
/// refused naming the range, not read as "never observable" there.
#[tokio::test]
async fn backtest_refuses_an_observable_measure_missing_from_the_window() {
    let grid = window_grid(StepUnit::Day, window().parse().unwrap());
    let s = parse(&observable_spec("sold")).unwrap();
    let e = actuals::read(&full(), &s, &ents(), &grid)
        .await
        .unwrap_err()
        .to_string();
    assert!(e.contains("backtest.observable.sold"), "{e}");
    assert!(e.contains("returned nothing"), "{e}");
    // The view stops on 7 September for every entity.
    let lagging = (full()).with("listings.on_sale", "A", 1..=7, 1.0).with(
        "listings.on_sale",
        "B",
        1..=7,
        0.0,
    );
    let e = actuals::read(&lagging, &s, &ents(), &grid)
        .await
        .unwrap_err()
        .to_string();
    assert!(e.contains("backtest.observable.sold"), "{e}");
    assert!(e.contains("2026-09-08 to 2026-09-10"), "{e}");
}

/// The simulated side is summed over the same buckets as the actual, so a step the
/// replay could not have been judged on counts on neither side.
#[test]
fn backtest_report_compares_only_observable_steps() {
    let mut p = plan(1.0, 0.0);
    p.actuals.observable.insert(
        "sold".into(),
        [
            ("A".to_string(), vec![true, false]),
            ("B".to_string(), vec![false, false]),
        ]
        .into(),
    );
    let r = replayed(vec![detail(&[[1.0, 2.0], [5.0, 7.0]])]);
    let report = compare::report(&p, &spec(), &r).expect("a full replay");
    assert_eq!(report["per_entity"][0]["simulated"], json!(1.0), "{report}");
    assert_eq!(report["per_entity"][1]["simulated"], json!(0.0));
    assert_eq!(report["total"][0]["simulated"], json!(1.0));
    assert_eq!(
        report["notes"]["observable"]["sold"],
        json!(1),
        "entity-buckets compared"
    );
}

/// `observable` names compared outputs and `view.measure`s.
#[test]
fn backtest_observable_names_a_compared_output() {
    let e = parse(&observable_spec("unsold")).unwrap_err().to_string();
    assert!(e.contains("backtest.observable.unsold"), "{e}");
}

/// DE-17: a backtest run as the poll route sends it, pinned to the SDK's
/// `contract/run.backtest.json` (`tests::sdk_contract`): an actual of 0 (no error ratio), a
/// candidate wall time cut short (no total), a skipped entity and the report's notes.
#[test]
fn decision_sdk_contract_a_backtest_run_matches_the_sdk_fixture() {
    use super::super::read::RunView;
    use super::super::tests::sdk_contract::{assert_contract, summary};
    let full = || detail(&[[1.0, 2.0], [1.0, 2.0]]);
    let r = replayed(vec![full(), full(), detail(&[[1.0, 2.0]])]);
    let mut p = plan(4.0, 0.0);
    p.skipped = vec![super::churn::Skipped {
        entity: "C".into(),
        reason: "no_actuals",
        detail: "sales.sold returned nothing over the window".into(),
    }];
    p.forecast_view_omitted = vec!["demand".into()];
    (p.actuals.observable).insert("sold".into(), [("A".to_string(), vec![true, false])].into());
    let report = compare::report(&p, &spec(), &r).expect("the then-live run is whole");
    let view = RunView {
        run: summary("backtest", None, None),
        candidates: vec![],
        sensitivity: None,
        backtest: Some(report),
        reach: None,
    };
    assert_contract("backtest", &view);
}
