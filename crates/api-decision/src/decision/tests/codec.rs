//! Batches packed and answers decoded, and what the codec refuses.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Arc;

use oxy_decision::frame::BatchShape;
use oxy_decision::module::{BusinessLogicBatch, History};
use oxy_decision::{Module, PolicyBatch};
use oxy_decision_wire::wire::RowKeys;
use oxy_surface_core::decision_seam::{DecisionCallError, DecisionModuleSession};
use serde_json::Value;

use super::super::codec::{self, Contract};
use super::super::module::{IsolateModule, SharedSession};
use super::{frame, no_json, pack, session, spec};

/// Entity keys `e0…` and scenario ids `10…` for `shape`.
fn keys(shape: BatchShape) -> (Vec<String>, Vec<u32>) {
    let entities = (0..shape.entities).map(|e| format!("e{e}")).collect();
    let scenarios = (0..shape.scenarios as u32).map(|s| 10 + s).collect();
    (entities, scenarios)
}

#[test]
fn policy_batch_round_trips_through_codec() {
    let shape = BatchShape {
        candidates: 1,
        scenarios: 1,
        entities: 2,
    };
    let state = frame(2, &[("fba_stock", vec![40.0, 5.0])]);
    let history = History {
        length: 2,
        series: BTreeMap::from([("sold".to_string(), vec![1.0, 2.0, 3.0, 4.0])]),
        known: vec![2, 1],
    };
    let parameters = frame(2, &[("ship_qty", vec![150.0, 7.0])]);
    let (attributes, actions) = (frame(2, &[]), frame(2, &[]));
    let keys = keys(shape);
    let batch = PolicyBatch {
        t: 3,
        shape,
        entities: &keys.0,
        scenarios: &keys.1,
        state: &state,
        history: &history,
        forecast: None,
        attributes: &attributes,
        parameters: &parameters,
        actions: &actions,
    };
    let (s, _) = session(
        Box::new(|export, seen| {
            assert_eq!(export, "restockPolicy");
            assert_eq!(seen.t, 3.0);
            assert_eq!(seen.shape["rows"], 2);
            assert_eq!(
                seen.keys,
                Some(RowKeys {
                    entities: vec!["e0".into(), "e1".into()],
                    scenarios: vec![10],
                }),
                "the rows are named, for the module's draws"
            );
            assert_eq!(seen.shape["historyLength"], 2);
            assert_eq!(seen.groups["history"]["sold"], vec![1.0, 2.0, 3.0, 4.0]);
            assert_eq!(seen.groups["known"]["history"], vec![2.0, 1.0]);
            for g in ["forecast", "attributes", "action"] {
                assert!(seen.groups.contains_key(g), "group {g} is always sent");
            }
            let (stock, qty) = (
                &seen.groups["state"]["fba_stock"],
                &seen.groups["parameters"]["ship_qty"],
            );
            let ship = stock
                .iter()
                .zip(qty)
                .map(|(s, q)| if *s < 10.0 { *q } else { 0.0 })
                .collect();
            pack(&[("action", "ship", ship)])
        }),
        no_json(),
    );
    let mut module = IsolateModule::new(&s, Contract::of(&spec()));
    let out = module.policy("restockPolicy", &batch).unwrap();
    assert_eq!(out.get("ship"), Some(&[0.0, 7.0][..]));
}

#[test]
fn business_logic_out_decodes_schedule() {
    let shape = BatchShape {
        candidates: 1,
        scenarios: 1,
        entities: 2,
    };
    let state = frame(
        2,
        &[("warehouse", vec![9.0, 9.0]), ("fba_stock", vec![1.0, 2.0])],
    );
    let actions = frame(2, &[("ship", vec![3.0, 4.0])]);
    let inputs = frame(
        2,
        &[("demand", vec![1.0, 1.0]), ("lead_days", vec![2.0, 5.0])],
    );
    let empty = frame(2, &[]);
    let arrivals = BTreeMap::from([("in_transit".to_string(), vec![0.5, 0.0])]);
    let keys = keys(shape);
    let batch = BusinessLogicBatch {
        t: 1,
        shape,
        entities: &keys.0,
        scenarios: &keys.1,
        state: &state,
        actions: &actions,
        inputs: &inputs,
        attributes: &empty,
        parameters: &empty,
        causal: &empty,
        arrivals: &arrivals,
    };
    let (s, _) = session(
        Box::new(|_, seen| {
            assert_eq!(seen.groups["arrivals"]["in_transit"], vec![0.5, 0.0]);
            let g = &seen.groups;
            pack(&[
                ("state", "warehouse", vec![6.0, 5.0]),
                ("state", "fba_stock", g["state"]["fba_stock"].clone()),
                ("outputs", "sold", vec![1.0, 1.0]),
                ("outputs", "unmet", vec![0.0, 0.0]),
                ("schedule", "in_transit", g["action"]["ship"].clone()),
                (
                    "scheduleLag",
                    "in_transit",
                    g["inputs"]["lead_days"].clone(),
                ),
            ])
        }),
        no_json(),
    );
    let mut module = IsolateModule::new(&s, Contract::of(&spec()));
    let out = module.business_logic("businessLogic", &batch).unwrap();
    assert_eq!(out.state.get("warehouse"), Some(&[6.0, 5.0][..]));
    assert_eq!(out.outputs.get("unmet"), Some(&[0.0, 0.0][..]));
    assert_eq!(out.schedule["in_transit"], (vec![3.0, 4.0], vec![2.0, 5.0]));
}

#[test]
fn missing_action_column_is_module_error() {
    let shape = BatchShape {
        candidates: 1,
        scenarios: 1,
        entities: 1,
    };
    let (state, history, empty) = (
        frame(1, &[]),
        History {
            length: 0,
            series: BTreeMap::new(),
            known: vec![0],
        },
        frame(1, &[]),
    );
    let keys = keys(shape);
    let batch = PolicyBatch {
        t: 4,
        shape,
        entities: &keys.0,
        scenarios: &keys.1,
        state: &state,
        history: &history,
        forecast: None,
        attributes: &empty,
        parameters: &empty,
        actions: &empty,
    };
    let (s, _) = session(
        Box::new(|_, _| pack(&[("acton", "ship", vec![1.0])])),
        no_json(),
    );
    let mut module = IsolateModule::new(&s, Contract::of(&spec()));
    let e = module.policy("restockPolicy", &batch).unwrap_err();
    assert_eq!((e.export.as_str(), e.t, e.row), ("restockPolicy", 4, None));
    assert!(e.why.contains("`acton`"), "{}", e.why);
    let (s, _) = session(Box::new(|_, _| pack(&[])), no_json());
    let e = IsolateModule::new(&s, Contract::of(&spec()))
        .policy("restockPolicy", &batch)
        .unwrap_err();
    assert!(e.why.contains("no `action` columns"), "{}", e.why);

    // Coded business logic that leaves out an output, or adds a state field.
    let contract = Contract::of(&spec());
    let missing = pack(&[
        ("state", "warehouse", vec![1.0]),
        ("state", "fba_stock", vec![1.0]),
        ("outputs", "sold", vec![1.0]),
    ]);
    let e = codec::decode_business_logic_out(&missing.0, &missing.1, 1, &contract)
        .err()
        .expect("refused");
    assert!(e.contains("output column `unmet`"), "{e}");
    let extra = pack(&[
        ("state", "warehouse", vec![1.0]),
        ("state", "fba_stock", vec![1.0]),
        ("state", "in_transit", vec![1.0]),
        ("outputs", "sold", vec![1.0]),
        ("outputs", "unmet", vec![1.0]),
    ]);
    let e = codec::decode_business_logic_out(&extra.0, &extra.1, 1, &contract)
        .err()
        .expect("refused");
    assert!(e.contains("unknown state column `in_transit`"), "{e}");
}

#[test]
fn a_thrown_row_reaches_the_engine() {
    let shape = BatchShape {
        candidates: 1,
        scenarios: 1,
        entities: 1,
    };
    let (empty, history) = (
        frame(1, &[]),
        History {
            length: 0,
            series: BTreeMap::new(),
            known: vec![0],
        },
    );
    let keys = keys(shape);
    let batch = PolicyBatch {
        t: 2,
        shape,
        entities: &keys.0,
        scenarios: &keys.1,
        state: &empty,
        history: &history,
        forecast: None,
        attributes: &empty,
        parameters: &empty,
        actions: &empty,
    };
    struct Throws;
    impl DecisionModuleSession for Throws {
        fn call(
            &mut self,
            export: &str,
            _: String,
            _: Vec<u8>,
        ) -> Result<(String, Vec<u8>), DecisionCallError> {
            Err(DecisionCallError::Thrown {
                export: export.into(),
                row: Some(0),
                why: "no stock".into(),
            })
        }
        fn call_json(&mut self, _: &str, _: Value) -> Result<Value, DecisionCallError> {
            unreachable!()
        }
        fn terminator(&self) -> Arc<dyn Fn() + Send + Sync> {
            Arc::new(|| {})
        }
    }
    let s: SharedSession = RefCell::new(Box::new(Throws));
    let e = IsolateModule::new(&s, Contract::of(&spec()))
        .policy("p", &batch)
        .unwrap_err();
    assert_eq!(
        (e.row, e.t, e.why.as_str()),
        (Some(0), 2, "threw: no stock")
    );
}
