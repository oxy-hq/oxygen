use super::*;

mod measure_metrics;
mod names_and_limits;
mod review_checks;
mod sources;

const FBM: &str = r#"
name: fbm_replenishment
module: functions/fbm.decision.ts
entities:
  topic: fba_canada_reorder
  key: sku
  filter: has_fbm_listing
horizon: { step: day, length: 90 }
scenarios: 500
seed: 42
inputs:
  demand_fba:
    source: projection
    measure: fba_canada_reorder.fba_units
    time_dimension: fba_canada_reorder.order_date
    fit_only_when: in_stock
  demand_fbm:
    source: projection
    measure: fba_canada_reorder.fbm_units
    time_dimension: fba_canada_reorder.order_date
  warehouse_receipts:
    source: forecast
    measure: netsuite_open_pos.units_due
  other_channel_draw:
    source: projection
    measure: netsuite_sales.non_amazon_units
  inbound_lead_days:
    source: empirical
    measure: shipments.transfer_days
    group_by: supplier
state:
  fba_on_hand: int
  fbm_listed: int
  warehouse_available: int
  in_transit: delay
history:
  length: 90
  series: [sold_fba, sold_fbm, demand_fba]
policies:
  - export: fbaInboundPolicy
  - export: fbmPolicy
parameters:
  fbmSharePct: { type: number, min: 50, max: 100, step: 5, default: 75 }
  coverMinDays: { type: int, min: 1, max: 7, default: 3 }
  allowZero: { type: bool, default: false }
causal:
  fbm_unmet_lost:
    driver: outputs.unmet
    affects: demand_fbm
    lag: 1
    source: assumed
    coefficient: { low: 0.3, likely: 0.6, high: 0.8 }
outputs: [sold_fba, sold_fbm, unmet, on_hand_units]
business_logic:
  - "fbm_listed = action.fbm_listed"
  - "warehouse_available += warehouse_receipts - min(other_channel_draw, warehouse_available)"
  - "ship = min(action.fba_shipment, warehouse_available);  warehouse_available -= ship"
  - "in_transit.schedule(ship, after: inbound_lead_days)"
  - "fba_on_hand += in_transit.arrive()"
  - "sold_fba = min(demand_fba, fba_on_hand);  fba_on_hand -= sold_fba"
  - "fbm_demand = demand_fbm + (demand_fba - sold_fba)"
  - "sold_fbm = min(fbm_demand, fbm_listed, warehouse_available)"
  - "warehouse_available -= sold_fbm;  fbm_listed -= sold_fbm"
  - "unmet = fbm_demand - sold_fbm"
metrics:
  lost_revenue: { sum: "unmet * price" }
  storage_cost: { sum: "on_hand_units * daily_storage_cost" }
  revenue: { sum: "(sold_fba + sold_fbm) * price" }
  stockout_days: { count_steps: "unmet > 0" }
quantiles: [0.05, 0.5, 0.95]
goal:
  maximize: "p50(revenue) - p50(storage_cost)"
constraints:
  - "p95(stockout_days) <= 2"
search:
  budget: 200
  method: auto
"#;

const AD_EDGES: &str = r#"
name: restock
module: functions/restock.decision.ts
entities: { topic: sales, key: sku }
horizon: { step: day, length: 30 }
scenarios: 10
seed: 1
inputs:
  demand_a: { source: projection, measure: sales.units_a }
state: { stock: int }
policies: [{ export: policy }]
parameters:
  ad_spend_a: { type: number, min: 0, max: 500, step: 50, default: 100 }
  ad_spend_b: { type: number, min: 0, max: 500, step: 50, default: 0 }
causal:
  ad_uplift_a:
    action: ad_spend_a
    affects: demand_a
    shape: diminishing
    lag: 3
    carryover: 14
    source: assumed
    form: multiply
    at: 100
    coefficient: { low: 0.10, likely: 0.25, high: 0.40 }
outputs: [sold]
metrics: { revenue: { sum: "sold * price" } }
goal: { maximize: "p50(revenue)" }
"#;

fn problems(yaml: &str) -> Vec<String> {
    parse(yaml).unwrap_err().problems
}

#[test]
fn the_design_fbm_spec_parses() {
    let s = parse(FBM).unwrap();
    assert_eq!(
        s.horizon,
        Horizon {
            step: StepUnit::Day,
            length: 90
        }
    );
    assert_eq!(s.scenarios, 500);
    assert_eq!(
        s.policies
            .iter()
            .map(|p| p.export.as_str())
            .collect::<Vec<_>>(),
        ["fbaInboundPolicy", "fbmPolicy"]
    );
    assert_eq!(s.state["in_transit"], StateType::Delay);
    assert_eq!(s.causal[0].0, "fbm_unmet_lost");
    assert_eq!(s.causal[0].1.lag, 1);
    assert_eq!(s.causal[0].1.effective_form(), EdgeForm::Add);
    assert_eq!(s.business_logic.as_ref().unwrap().len(), 10);
    assert_eq!(
        s.metrics["stockout_days"],
        MetricSpec::CountSteps("unmet > 0".into())
    );
    assert_eq!(
        s.search,
        SearchSpec {
            budget: 200,
            method: SearchMethod::Auto,
            top_k: 5
        }
    );
    assert_eq!(s.inputs["demand_fba"].source, InputSourceKind::Projection);
    assert!(s.inputs["demand_fba"].params.contains_key("measure"));
}

#[test]
fn the_team_doc_ad_edges_parse() {
    let s = parse(AD_EDGES).unwrap();
    let (name, e) = &s.causal[0];
    assert_eq!(name, "ad_uplift_a");
    assert_eq!(e.action.as_deref(), Some("ad_spend_a"));
    assert_eq!(e.shape, Some(Shape::Diminishing));
    assert_eq!((e.lag, e.carryover, e.at), (3, Some(14), Some(100.0)));
    assert_eq!(
        e.coefficient,
        Some(RangeSpec::Range {
            low: 0.10,
            likely: 0.25,
            high: 0.40
        })
    );
    assert_eq!(e.effective_form(), EdgeForm::Multiply);
}

#[test]
fn causal_edges_keep_declaration_order() {
    let two = AD_EDGES.replace(
        "outputs: [sold]",
        "  zeta:\n    action: ad_spend_b\n    affects: demand_a\n    source: assumed\n    coefficient: 0.5\noutputs: [sold]",
    );
    let s = parse(&two).unwrap();
    let names: Vec<_> = s.causal.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["ad_uplift_a", "zeta"]);
    assert_eq!(s.causal[1].1.coefficient, Some(RangeSpec::Fixed(0.5)));
}

#[test]
fn a_misspelt_key_is_refused() {
    assert!(
        parse(&FBM.replace("horizon:", "horizn:"))
            .unwrap_err()
            .problems[0]
            .contains("horizn")
    );
}

#[test]
fn every_problem_is_reported_at_once() {
    let bad = FBM
        .replace("default: 75", "default: 120")
        .replace("lag: 1", "lag: 0");
    let p = problems(&bad);
    assert!(
        p.iter()
            .any(|l| l.contains("fbmSharePct") && l.contains("bounds")),
        "{p:?}"
    );
    assert!(
        p.iter()
            .any(|l| l.contains("fbm_unmet_lost") && l.contains("lag")),
        "{p:?}"
    );
}

#[test]
fn per_entity_moves_to_the_spec_list() {
    let text = FBM.replace("default: 3 }", "default: 3, per_entity: true }");
    let spec = parse(&text).unwrap();
    assert!(
        spec.per_entity.contains("coverMinDays"),
        "{:?}",
        spec.per_entity
    );
    let bad = FBM.replace("default: 3 }", "default: 3, per_entity: maybe }");
    assert!(problems(&bad).iter().any(|l| l.contains("true or false")));
}

#[test]
fn an_unresolved_schema_reference_is_refused() {
    let start = FBM.find("parameters:").unwrap();
    let end = FBM.find("causal:").unwrap();
    let bad = format!(
        "{}parameters:\n  schema: functions/fbm.control.yml\n{}",
        &FBM[..start],
        &FBM[end..]
    );
    let p = problems(&bad);
    assert_eq!(
        p,
        ["parameters.schema is resolved by the runtime (phase 2); pass resolved parameters"]
    );
}

#[test]
fn duplicate_names_across_kinds_are_refused() {
    let p = problems(&FBM.replace("outputs: [sold_fba,", "outputs: [demand_fbm, sold_fba,"));
    assert!(
        p.iter()
            .any(|l| l.contains("demand_fbm") && l.contains("unique")),
        "{p:?}"
    );
}

#[test]
fn a_range_out_of_order_is_refused() {
    let p = problems(&FBM.replace(
        "low: 0.3, likely: 0.6, high: 0.8",
        "low: 0.5, likely: 0.3, high: 0.7",
    ));
    assert!(
        p.iter()
            .any(|l| l.contains("fbm_unmet_lost") && l.contains("low <= likely")),
        "{p:?}"
    );
}

#[test]
fn a_non_positive_max_step_is_refused() {
    let p = problems(&FBM.replace("default: 75 }", "default: 75, max_step: 0 }"));
    assert!(
        p.iter()
            .any(|l| l.contains("fbmSharePct") && l.contains("max_step")),
        "{p:?}"
    );
}

#[test]
fn a_default_off_its_step_and_an_oversized_max_step_are_refused() {
    let p = problems(&FBM.replace("default: 75 }", "default: 72, max_step: 80 }"));
    assert!(
        p.iter()
            .any(|l| l.contains("fbmSharePct") && l.contains("step 5")),
        "{p:?}"
    );
    assert!(
        p.iter()
            .any(|l| l.contains("fbmSharePct") && l.contains("max_step")),
        "{p:?}"
    );
}

#[test]
fn edge_shape_rules_are_enforced() {
    let both = AD_EDGES.replace(
        "    action: ad_spend_a\n",
        "    action: ad_spend_a\n    driver: outputs.sold\n",
    );
    assert!(
        problems(&both)
            .iter()
            .any(|l| l.contains("exactly one of driver / action"))
    );
    // An action edge may name an action field the policies set, known only at run time:
    // one no policy sets is a module error at its step, not a parse refusal.
    let action_field = AD_EDGES.replace("action: ad_spend_a", "action: promo_push");
    parse(&action_field).unwrap();
    let no_coef = AD_EDGES.replace(
        "    coefficient: { low: 0.10, likely: 0.25, high: 0.40 }\n",
        "",
    );
    assert!(
        problems(&no_coef)
            .iter()
            .any(|l| l.contains("needs a coefficient"))
    );
    let bad_at = AD_EDGES.replace("at: 100", "at: 0");
    assert!(
        problems(&bad_at)
            .iter()
            .any(|l| l.contains(".at must be a finite number > 0"))
    );
    let affects = AD_EDGES.replace("affects: demand_a", "affects: ghost");
    assert!(
        problems(&affects)
            .iter()
            .any(|l| l.contains("not an input"))
    );
}

/// Ruling R28: a driver edge takes `shape` / `at` only with `form: multiply` (they scale
/// the factor); `carryover` stays action-only.
#[test]
fn driver_edges_refuse_action_only_keys() {
    let p = problems(&FBM.replace("    lag: 1\n", "    lag: 1\n    shape: linear\n"));
    assert!(
        p.iter()
            .any(|l| l.contains("shape and at need form: multiply on a driver edge")),
        "{p:?}"
    );
    let p = problems(&FBM.replace("    lag: 1\n", "    lag: 1\n    form: add\n    at: 10\n"));
    assert!(
        p.iter()
            .any(|l| l.contains("shape and at need form: multiply on a driver edge")),
        "{p:?}"
    );
    let p = problems(&FBM.replace(
        "    lag: 1\n",
        "    lag: 1\n    form: multiply\n    carryover: 3\n",
    ));
    assert!(
        p.iter()
            .any(|l| l.contains("carryover is only valid with action")),
        "{p:?}"
    );
}

#[test]
fn a_multiply_driver_edge_takes_a_shape() {
    let yaml = FBM.replace(
        "    lag: 1\n",
        "    lag: 1\n    form: multiply\n    shape: diminishing\n    at: 10\n",
    );
    let spec = parse(&yaml).unwrap();
    let edge = &spec.causal[0].1;
    assert_eq!(
        (edge.shape, edge.at, edge.effective_form()),
        (Some(Shape::Diminishing), Some(10.0), EdgeForm::Multiply)
    );
}

#[test]
fn goal_quantiles_history_and_expressions_are_checked() {
    let p = problems(
        &FBM.replace(
            "maximize: \"p50(revenue) - p50(storage_cost)\"",
            "maximize: \"a +\"\n  minimize: \"b\"",
        )
        .replace("quantiles: [0.05, 0.5, 0.95]", "quantiles: [0.0, 1.5]")
        .replace("series: [sold_fba,", "series: [ghost, sold_fba,"),
    );
    assert!(
        p.iter().any(|l| l.contains("exactly one of maximize")),
        "{p:?}"
    );
    assert!(p.iter().any(|l| l.contains("quantiles")), "{p:?}");
    assert!(
        p.iter().any(|l| l.contains("history.series `ghost`")),
        "{p:?}"
    );
    let q = problems(&FBM.replace("\"unmet > 0\"", "\"unmet >\""));
    assert!(
        q.iter().any(|l| l.contains("metrics.stockout_days")),
        "{q:?}"
    );
}

#[test]
fn counts_and_enum_defaults_are_checked() {
    let p = problems(
        &FBM.replace("length: 90 }", "length: 0 }")
            .replace("scenarios: 500", "scenarios: 0")
            .replace(
                "allowZero: { type: bool, default: false }",
                "mode: { type: enum, values: [a, b], default: c }",
            ),
    );
    assert!(p.iter().any(|l| l.contains("horizon.length")), "{p:?}");
    assert!(p.iter().any(|l| l.contains("scenarios")), "{p:?}");
    assert!(p.iter().any(|l| l.contains("parameters.mode")), "{p:?}");
}

#[test]
fn an_extreme_int_span_does_not_overflow() {
    let wide = FBM.replace(
        "coverMinDays: { type: int, min: 1, max: 7, default: 3 }",
        "coverMinDays: { type: int, min: -9223372036854775808, max: 9223372036854775807, default: 0, max_step: 5 }",
    );
    assert!(parse(&wide).is_ok());
    let too_big = wide.replace("max_step: 5", "max_step: 9223372036854775807");
    assert!(parse(&too_big).is_ok());
}

#[test]
fn ordinary_int_parameters_are_checked() {
    let ok = FBM.replace("default: 3 }", "default: 3, max_step: 2 }");
    assert!(parse(&ok).is_ok());
    let p = problems(&FBM.replace("max: 7, default: 3", "max: 7, default: 9"));
    assert!(
        p.iter()
            .any(|l| l.contains("coverMinDays") && l.contains("bounds")),
        "{p:?}"
    );
    let p = problems(&FBM.replace("default: 3 }", "default: 3, max_step: 7 }"));
    assert!(
        p.iter()
            .any(|l| l.contains("coverMinDays") && l.contains("max_step")),
        "{p:?}"
    );
    let p = problems(&FBM.replace("default: 3 }", "default: 3, max_step: 0 }"));
    assert!(
        p.iter()
            .any(|l| l.contains("coverMinDays") && l.contains("max_step")),
        "{p:?}"
    );
}
