//! The forecast policies see: the platform inputs' point, frozen at t0, never a sampled path.

use std::collections::BTreeMap;

use oxy_decision::metrics::quantile;
use oxy_decision::module::{BusinessLogicBatch, BusinessLogicOut, ModuleError, PolicyBatch};
use oxy_decision::{
    Budgets, Forecast, Frame, InitialState, InputSource, Module, NoHooks, RunInput, evaluate,
};

use super::super::super::engine::seed_forecast;
use super::*;

const SPREAD: &str =
    "{ source: forecast, measure: pos.due, time_dimension: pos.day, spread: { relative: 0.3 } }";

fn view_spec() -> DecisionSpec {
    let mut s = spec(&[("demand", PROJ), ("receipts", SPREAD)]);
    s.inputs.remove("lead");
    s.quantiles = vec![0.1, 0.5, 0.9];
    s.business_logic = Some(vec![
        "sold = min(demand, stock + act);  stock += act - sold".into(),
    ]);
    s
}

/// A's customer forecast: 14 days from today, 5 every third day.
fn receipts() -> Vec<f64> {
    (0..14)
        .map(|k| if k % 3 == 0 { 5.0 } else { 1.0 })
        .collect()
}

fn fake() -> Fake {
    let future = receipts().into_iter().enumerate();
    let future = future.map(|(k, v)| (day(-(k as i64)), v)).collect();
    Fake::default()
        .with("sales.units", None, "A", daily(70, 0, demand))
        .with("pos.due", None, "A", future)
}

/// A policy that records the forecast it was shown at every call.
#[derive(Default)]
struct Spy {
    saw: Vec<Option<Forecast>>,
}

impl Module for Spy {
    fn policy(&mut self, _: &str, b: &PolicyBatch<'_>) -> Result<Frame, ModuleError> {
        self.saw.push(b.forecast.cloned());
        let mut f = Frame::new(b.shape.rows());
        f.insert("act", vec![1.0; b.shape.rows()]).unwrap();
        Ok(f)
    }

    fn business_logic(
        &mut self,
        export: &str,
        b: &BusinessLogicBatch<'_>,
    ) -> Result<BusinessLogicOut, ModuleError> {
        Err(ModuleError {
            export: export.into(),
            t: b.t,
            why: "declared only".into(),
            row: None,
        })
    }
}

fn initial(forecast: Option<Forecast>) -> InitialState {
    let mut state = Frame::new(1);
    state.insert("stock", vec![5.0]).unwrap();
    InitialState {
        state,
        attributes: Frame::new(1),
        history: BTreeMap::new(),
        forecast,
    }
}

#[tokio::test]
async fn policy_sees_point_forecast_not_the_scenario() {
    let s = view_spec();
    let b = built(&s, &["A"], &fake()).await.unwrap();
    let sampled = paths(&b, &["A"], s.seed);
    let frozen = b.3.clone();
    let mut init = initial(None);
    seed_forecast(&mut init, frozen);
    let sources: BTreeMap<String, Box<dyn InputSource>> =
        b.0.into_iter()
            .map(|(k, v)| (k, v as Box<dyn InputSource>))
            .collect();
    let mut spy = Spy::default();
    let input = RunInput {
        rows: None,
        spec: &s,
        entities: ents(&["A"]),
        initial: init,
        inputs: sources,
        module: &mut spy as &mut dyn Module,
        external_coefficients: BTreeMap::new(),
        current: None,
        overrides: vec![],
        entity_live: vec![],
        budgets: Budgets::default(),
        hooks: &mut NoHooks,
    };
    evaluate(input, &[], false).unwrap();

    assert!(!spy.saw.is_empty());
    let first = spy.saw[0].clone().expect("the policy was shown a forecast");
    assert!(spy.saw.iter().all(|f| f.as_ref() == Some(&first)), "frozen");
    assert_eq!(first.steps, 14);
    // The customer's own series is the point, for every scenario.
    assert_eq!(first.series["receipts"], receipts());
    for input in ["demand", "receipts"] {
        for (scenario, path) in sampled[input].iter().enumerate() {
            assert_ne!(&first.series[input], path, "{input} scenario {scenario}");
        }
    }
}

#[tokio::test]
async fn quantile_series_are_present_and_ordered() {
    let s = view_spec();
    let b = built(&s, &["A"], &fake()).await.unwrap();
    let f = b.3.as_ref().expect("a frozen forecast");
    let mut names: Vec<_> = f.series.keys().map(String::as_str).collect();
    names.sort();
    let want = [
        "demand",
        "demand.p10",
        "demand.p50",
        "demand.p90",
        "receipts",
        "receipts.p10",
        "receipts.p50",
        "receipts.p90",
    ];
    assert_eq!(names, want);
    let sampled = paths(&b, &["A"], s.seed);
    for input in ["demand", "receipts"] {
        let (lo, mid, hi) = (
            &f.series[&format!("{input}.p10")],
            &f.series[&format!("{input}.p50")],
            &f.series[&format!("{input}.p90")],
        );
        for k in 0..14 {
            assert!(lo[k] <= mid[k] && mid[k] <= hi[k], "{input} step {k}");
            // The quantiles are those of the very paths the run draws.
            let mut across: Vec<f64> = sampled[input].iter().map(|p| p[k]).collect();
            across.sort_by(f64::total_cmp);
            assert_eq!(mid[k], quantile(&across, 0.5).unwrap(), "{input} step {k}");
        }
    }
}

#[tokio::test]
async fn only_projection_and_forecast_inputs_make_the_view() {
    let mut s = view_spec();
    let price = "{ source: empirical, measure: other.price, time_dimension: other.day }";
    s.inputs
        .insert("price".into(), serde_yaml::from_str(price).unwrap());
    let fake = fake().with("other.price", None, "A", daily(70, 0, |k| k as f64));
    let b = built(&s, &["A"], &fake).await.unwrap();
    let f = b.3.as_ref().unwrap();
    assert!(f.series.keys().all(|n| !n.starts_with("price")));
    assert!(f.series.contains_key("demand") && f.series.contains_key("receipts"));
}

#[tokio::test]
async fn the_modules_own_forecast_wins_wholesale() {
    let s = view_spec();
    let b = built(&s, &["A"], &fake()).await.unwrap();
    let own = Forecast {
        steps: 2,
        series: BTreeMap::from([("mine".to_string(), vec![1.0, 2.0])]),
    };
    let mut init = initial(Some(own.clone()));
    seed_forecast(&mut init, b.3);
    assert_eq!(init.forecast, Some(own));
    let mut bare = initial(None);
    seed_forecast(&mut bare, None);
    assert_eq!(bare.forecast, None);
}

#[tokio::test]
async fn the_view_does_not_inflate_negative_draws() {
    let mut s = view_spec();
    // A spread this wide draws below zero often.
    let wide = "{ source: forecast, measure: pos.due, time_dimension: pos.day, spread: { relative: 5.0 } }";
    s.inputs
        .insert("receipts".into(), serde_yaml::from_str(wide).unwrap());
    let mut b = built(&s, &["A"], &fake()).await.unwrap();
    b.1.settle(false);
    let after_view = b.1.inputs["receipts"].negative_draws;
    assert!(after_view.unwrap() > 0, "the fixture draws negatives");
    // The run then draws the same paths: nothing counted twice.
    paths(&b, &["A"], s.seed);
    b.1.settle(false);
    assert_eq!(b.1.inputs["receipts"].negative_draws, after_view);
}
