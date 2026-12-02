use std::collections::BTreeMap;

use super::*;
use crate::Frame;
use crate::frame::BatchShape;
use crate::module::{
    BusinessLogicBatch, BusinessLogicOut, Forecast, History, Module, ModuleError, PolicyBatch,
};

/// Lists 9 on every row.
struct Nine;

impl Module for Nine {
    fn policy(&mut self, _: &str, batch: &PolicyBatch<'_>) -> Result<Frame, ModuleError> {
        let mut f = Frame::new(batch.shape.rows());
        f.insert("list_qty", vec![9.0; batch.shape.rows()]).unwrap();
        f.insert("other", vec![1.0; batch.shape.rows()]).unwrap();
        Ok(f)
    }

    fn business_logic(
        &mut self,
        _: &str,
        _: &BusinessLogicBatch<'_>,
    ) -> Result<BusinessLogicOut, ModuleError> {
        unreachable!("policy only")
    }
}

fn observed() -> ObservedActions {
    // A was set by hand to 4 on step 1; B never.
    BTreeMap::from([(
        "list_qty".to_string(),
        BTreeMap::from([
            ("A".to_string(), vec![None, Some(4.0)]),
            ("B".to_string(), vec![None, None]),
        ]),
    )])
}

fn policy_at(t: usize, m: &mut dyn Module) -> Frame {
    // Two candidates × one scenario × two entities.
    let shape = BatchShape {
        candidates: 2,
        scenarios: 1,
        entities: 2,
    };
    let rows = shape.rows();
    let (state, attributes, parameters, actions) = (
        Frame::new(rows),
        Frame::new(rows),
        Frame::new(rows),
        Frame::new(rows),
    );
    let history = History {
        length: 0,
        series: BTreeMap::new(),
        known: vec![0; rows],
    };
    let entities = vec!["A".to_string(), "B".to_string()];
    let batch = PolicyBatch {
        t,
        shape,
        entities: &entities,
        scenarios: &[0],
        state: &state,
        history: &history,
        forecast: None::<&Forecast>,
        attributes: &attributes,
        parameters: &parameters,
        actions: &actions,
    };
    m.policy("p", &batch).unwrap()
}

#[test]
fn observed_actions_replace_the_policys_where_they_were_recorded() {
    let obs = observed();
    let mut inner = Nine;
    let mut m = ObservedModule::new(&mut inner, &obs);
    // Step 0: nothing observed, the policy's own.
    assert_eq!(
        policy_at(0, &mut m).get("list_qty").unwrap(),
        &[9.0, 9.0, 9.0, 9.0]
    );
    // Step 1: A's recorded 4 on every candidate's row for A; B and other fields untouched.
    let f = policy_at(1, &mut m);
    assert_eq!(f.get("list_qty").unwrap(), &[4.0, 9.0, 4.0, 9.0]);
    assert_eq!(f.get("other").unwrap(), &[1.0, 1.0, 1.0, 1.0]);
}

/// A replay's detail whose policy set `actions` on each of `steps` steps.
fn detail(steps: usize, actions: &[&str]) -> crate::step::Detail {
    let rows = 2;
    let frame = |cols: &[&str]| {
        let mut f = Frame::new(rows);
        for c in cols {
            f.insert(c, vec![0.0; rows]).unwrap();
        }
        f
    };
    crate::step::Detail {
        steps: (0..steps)
            .map(|t| crate::step::StepRecord {
                t,
                state_before: frame(&[]),
                inputs: frame(&[]),
                actions: frame(actions),
                outputs: frame(&[]),
                state_after: frame(&[]),
            })
            .collect(),
    }
}

#[test]
fn observed_actions_are_counted_by_entity_step_replayed() {
    let entities = ["A".to_string(), "B".to_string()];
    assert_eq!(
        replayed_counts(&observed(), &entities, &detail(2, &["list_qty"])),
        BTreeMap::from([("list_qty".to_string(), 1)])
    );
}

/// An observed action no policy sets (a misnamed key, say) replaces nothing, so the report
/// must not claim it replayed anything.
#[test]
fn an_observed_action_no_policy_sets_counts_nothing() {
    let entities = ["A".to_string(), "B".to_string()];
    assert_eq!(
        replayed_counts(&observed(), &entities, &detail(2, &["list_quantity"])),
        BTreeMap::from([("list_qty".to_string(), 0)])
    );
}
