//! Design §5's hand-checked walkthrough: one SKU, one scenario, six days. The engine must
//! reproduce it exactly with declared and with coded business logic.

use oxy_decision::step::Detail;

use crate::fixtures::{Logic, run_walkthrough, walkthrough_outcome};

/// Per day: warehouse, transit, fba, fbm_listed (start of day), demand (adjusted), sold, unmet.
const TABLE: [(f64, f64, f64, f64, f64, f64, f64); 6] = [
    (200., 0., 25., 0., 11., 11., 0.),
    (100., 100., 14., 0., 12., 12., 0.),
    (100., 100., 2., 0., 10., 2., 8.),
    (100., 100., 0., 0., 15., 15., 0.),
    (85., 100., 0., 60., 10., 10., 0.),
    (75., 0., 100., 54., 10., 10., 0.),
];

/// A column over the steps, from the first frame of the record that has it.
fn col(d: &Detail, name: &str) -> Vec<f64> {
    d.steps
        .iter()
        .map(|s| {
            [&s.outputs, &s.inputs, &s.state_before, &s.actions]
                .into_iter()
                .find_map(|f| f.get(name))
                .unwrap_or_else(|| panic!("no column `{name}` at step {}", s.t))[0]
        })
        .collect()
}

/// An action column over the steps.
fn action(d: &Detail, name: &str) -> Vec<f64> {
    d.steps
        .iter()
        .map(|s| s.actions.get(name).unwrap()[0])
        .collect()
}

fn state_before(d: &Detail, name: &str) -> Vec<f64> {
    d.steps
        .iter()
        .map(|s| s.state_before.get(name).unwrap()[0])
        .collect()
}

fn assert_table(d: Detail) {
    assert_eq!(d.steps.len(), 6);
    let sold: Vec<f64> = col(&d, "sold_fba")
        .iter()
        .zip(col(&d, "sold_fbm"))
        .map(|(a, b)| a + b)
        .collect();
    let got: Vec<_> = (0..6)
        .map(|t| {
            let at = |name: &str| state_before(&d, name)[t];
            (
                at("warehouse"),
                at("in_transit"),
                at("fba"),
                at("fbm_listed"),
                col(&d, "demand")[t],
                sold[t],
                col(&d, "unmet")[t],
            )
        })
        .collect();
    assert_eq!(got, TABLE);
    assert_eq!(sold.iter().sum::<f64>(), 60.0);
}

#[test]
fn declared_business_logic_reproduces_the_walkthrough() {
    assert_table(run_walkthrough(Logic::Declared));
}

#[test]
fn coded_business_logic_reproduces_the_walkthrough() {
    assert_table(run_walkthrough(Logic::Coded));
}

#[test]
fn actions_match_the_walkthrough() {
    let d = run_walkthrough(Logic::Declared);
    assert_eq!(col(&d, "ship"), [100., 0., 0., 0., 0., 0.]);
    // The action, not the state.
    assert_eq!(action(&d, "fbm_listed"), [0., 0., 0., 75., 64., 0.]);
}

#[test]
fn declared_and_coded_agree_step_for_step() {
    assert_eq!(
        run_walkthrough(Logic::Declared),
        run_walkthrough(Logic::Coded)
    );
}

#[test]
fn walkthrough_metrics() {
    for logic in [Logic::Declared, Logic::Coded] {
        let out = walkthrough_outcome(logic);
        let m = &out.totals.0[&0][&0];
        assert_eq!(m["sold"], 60.0, "{logic:?}");
        assert!((m["lost"] - 3.0).abs() < 1e-9, "{logic:?}: {}", m["lost"]);
        assert_eq!(m["stockout_days"], 1.0, "{logic:?}");
    }
}

/// With one scenario every quantile is the value itself: P50 of the outputs per step is the
/// hand table's sold (fba + fbm), and unmet.
#[test]
fn detail_summary_of_one_scenario_is_the_value() {
    use crate::fixtures::{
        SKU, Walkthrough, walkthrough_initial, walkthrough_inputs, walkthrough_spec,
    };
    use oxy_decision::{Budgets, NoHooks, RunInput, evaluate};
    let spec = walkthrough_spec();
    let run = RunInput {
        rows: None,
        spec: &spec,
        entities: vec![SKU.to_string()],
        initial: walkthrough_initial(),
        inputs: walkthrough_inputs(),
        module: &mut Walkthrough,
        hooks: Box::leak(Box::new(NoHooks)),
        external_coefficients: Default::default(),
        current: None,
        overrides: vec![],
        entity_live: vec![],
        budgets: Budgets::default(),
    };
    let rows = evaluate(run, &[], true).unwrap().detail_rows.unwrap();
    let p50 = |field: &str| -> Vec<f64> {
        rows.iter()
            .filter(|r| r.candidate == 0 && r.field == field)
            .map(|r| r.quantiles["p50"].unwrap())
            .collect()
    };
    let sold: Vec<f64> = p50("outputs.sold_fba")
        .iter()
        .zip(p50("outputs.sold_fbm"))
        .map(|(a, b)| a + b)
        .collect();
    assert_eq!(sold, TABLE.map(|r| r.5));
    assert_eq!(p50("outputs.unmet"), TABLE.map(|r| r.6));
}
