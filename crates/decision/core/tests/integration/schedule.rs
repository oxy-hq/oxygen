//! A refused schedule names the entity, scenario, run candidate and step, whatever the
//! batch cap, under declared and coded business logic alike.

use std::collections::BTreeMap;

use oxy_decision::{Budgets, Candidate, InputSource, NoHooks, RunInput, evaluate};

use crate::restock::{Logic, PerCell, RESTOCK, Restock, initial, spec_for};

/// The lag is `lead_days × scale`; `B`'s lead time in scenario 7 is 1, elsewhere 8.
fn scaled() -> String {
    RESTOCK
        .replace("scenarios: 3", "scenarios: 10")
        .replace("after: lead_days)", "after: lead_days * scale)")
        .replace(
            "  ship_qty: { type: int, min: 0, max: 500, default: 0 }",
            "  ship_qty: { type: int, min: 0, max: 500, default: 0 }\n  \
             scale: { type: number, min: 0, max: 1, default: 1 }",
        )
}

fn cand(scale: f64) -> Candidate {
    Candidate::from([("ship_qty".to_string(), 0.0), ("scale".to_string(), scale)])
}

fn refusal(logic: Logic, max_rows_per_batch: usize) -> String {
    let spec = spec_for(&scaled(), logic);
    let mut module = Restock;
    let lead = |e: &str, s: u32| if e == "B" && s == 7 { 1.0 } else { 8.0 };
    let input = RunInput {
        rows: None,
        spec: &spec,
        entities: ["A", "B", "C"].map(String::from).to_vec(),
        initial: initial(3),
        inputs: BTreeMap::from([
            (
                "demand".to_string(),
                Box::new(PerCell(|_, _| 10.0)) as Box<dyn InputSource>,
            ),
            (
                "lead_days".to_string(),
                Box::new(PerCell(lead)) as Box<dyn InputSource>,
            ),
        ]),
        module: &mut module,
        hooks: &mut NoHooks,
        external_coefficients: BTreeMap::new(),
        current: None,
        overrides: vec![],
        entity_live: vec![],
        budgets: Budgets {
            max_rows_per_batch,
            ..Budgets::default()
        },
    };
    // Candidate 2 scales B's lead time in scenario 7 to 0.3, which rounds to 0 steps.
    evaluate(input, &[cand(1.0), cand(0.3)], false)
        .unwrap_err()
        .to_string()
}

#[test]
fn a_refused_schedule_names_entity_scenario_run_candidate_and_step() {
    for logic in [Logic::Declared, Logic::Coded] {
        // One batch; one candidate per batch (10 × 3 rows); two scenarios per batch.
        let errors: Vec<String> = [1_000_000, 30, 6]
            .into_iter()
            .map(|cap| refusal(logic, cap))
            .collect();
        let e = &errors[0];
        for part in [
            "in_transit",
            "entity `B`",
            "scenario 7",
            "candidate 2",
            "step 0",
            "0.3",
        ] {
            assert!(e.contains(part), "{logic:?}: `{part}` missing from: {e}");
        }
        assert!(
            errors.windows(2).all(|w| w[0] == w[1]),
            "{logic:?}: varies with the batch cap: {errors:?}"
        );
    }
}
