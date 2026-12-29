//! `sampler` feeding a whole `evaluate` through the module adapter.

use std::collections::BTreeMap;
use std::sync::atomic::Ordering;

use oxy_decision::{
    Budgets, Candidate, InitialState, InputSource, Module, NoHooks, RunInput, evaluate,
};
use serde_json::json;

use super::super::codec::{self, Contract};
use super::super::module::{IsolateModule, SamplerSource};
use super::{Seen, pack, session, spec};

/// The restock policy and its coded business logic, over the wire.
pub(super) fn restock(export: &str, seen: Seen) -> (String, Vec<u8>) {
    let g = &seen.groups;
    if export == "restockPolicy" {
        let qty = &g["parameters"]["ship_qty"];
        let ship = qty
            .iter()
            .map(|q| if seen.t == 0.0 { *q } else { 0.0 })
            .collect();
        return pack(&[("action", "ship", ship)]);
    }
    let (ship, demand, lead) = (
        &g["action"]["ship"],
        &g["inputs"]["demand"],
        &g["inputs"]["lead_days"],
    );
    let mut warehouse = g["state"]["warehouse"].clone();
    let mut stock = g["state"]["fba_stock"].clone();
    let arrive = &g["arrivals"]["in_transit"];
    let rows = ship.len();
    let (mut sold, mut unmet) = (vec![0.0; rows], vec![0.0; rows]);
    for r in 0..rows {
        warehouse[r] -= ship[r];
        stock[r] += arrive[r];
        sold[r] = demand[r].min(stock[r]);
        stock[r] -= sold[r];
        unmet[r] = demand[r] - sold[r];
    }
    pack(&[
        ("state", "warehouse", warehouse),
        ("state", "fba_stock", stock),
        ("outputs", "sold", sold),
        ("outputs", "unmet", unmet),
        ("schedule", "in_transit", ship.clone()),
        ("scheduleLag", "in_transit", lead.clone()),
    ])
}

/// Each entity reads its own part of the sampler's answer: B sells twice what A does.
#[test]
fn sampler_paths_feed_inputs() {
    let mut spec = spec();
    spec.history = None;
    let entities = vec!["A".to_string(), "B".to_string()];
    let (s, json_calls) = session(
        Box::new(restock),
        Box::new(|export, args| {
            assert_eq!(export, "sampler");
            let a = &args[0];
            let steps = a["steps"].as_u64().unwrap() as usize;
            assert_eq!(a["entities"], json!(["A", "B"]));
            let each = if a["input"] == "demand" {
                [10.0, 20.0]
            } else {
                [8.0, 8.0]
            };
            let scenario = each.map(|v| vec![v; steps]).concat();
            json!(scenario.repeat(a["scenarios"].as_u64().unwrap() as usize))
        }),
    );
    let sampler = |input: &str| {
        Box::new(SamplerSource::new(
            &s,
            input,
            &entities,
            (spec.scenarios, 12, spec.seed),
        )) as Box<dyn InputSource>
    };
    let initial = codec::initial_state_from_json(
        &spec,
        &entities,
        &json!({ "state": { "warehouse": [1000, 1000], "fba_stock": [40, 200] } }),
    )
    .unwrap();
    let mut module = IsolateModule::new(&s, Contract::of(&spec));
    let input = RunInput {
        rows: None,
        spec: &spec,
        entities: entities.clone(),
        initial: InitialState { ..initial },
        inputs: BTreeMap::from([
            ("demand".to_string(), sampler("demand")),
            ("lead_days".to_string(), sampler("lead_days")),
        ]),
        module: &mut module as &mut dyn Module,
        hooks: &mut NoHooks,
        external_coefficients: BTreeMap::new(),
        current: None,
        overrides: vec![],
        entity_live: vec![],
        budgets: Budgets::default(),
    };
    let ship = Candidate::from([("ship_qty".to_string(), 150.0)]);
    let result = evaluate(input, &[ship], false).unwrap();
    let lost: Vec<Option<f64>> = (result.candidates.iter())
        .map(|c| c.metrics["lost"].mean)
        .collect();
    // Unshipped, A loses 120 - 40 and B 240 - 200; a shipment at step 8 saves half of A's
    // and all of B's. Read the other way round, A alone would lose 200.
    assert_eq!(lost, [Some(120.0), Some(40.0)]);
    // One sampler call per input, however many batches and candidates read it.
    assert_eq!(json_calls.load(Ordering::SeqCst), 2);
}
