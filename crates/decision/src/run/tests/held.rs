//! Held per-entity values (hand overrides and per-entity live values) on the batch's
//! parameter columns: which value each row gets, and what that costs (DE-05).

use super::*;
use crate::frame::{BatchShape, PARTS_CALLS};
use crate::run::batches::parameters;
use crate::run::per_entity::levels;
use crate::run::prepare::{Held, prepare};

fn per_entity_spec() -> DecisionSpec {
    let mut spec = unit();
    spec.per_entity.insert("knob".into());
    spec
}

fn held(entity: usize, value: f64) -> Held {
    Held {
        entity,
        parameter: "knob".into(),
        value,
    }
}

fn row(entity: &str, value: f64) -> Override {
    Override {
        entity: entity.into(),
        parameter: "knob".into(),
        value,
    }
}

/// Each row carries its candidate's value unless its entity is held; the last held row of
/// an (entity, parameter) wins, and a held row of another parameter changes nothing.
#[test]
fn held_rows_replace_their_entitys_values_and_the_last_one_wins() {
    let spec = unit();
    let shape = BatchShape {
        candidates: 2,
        scenarios: 2,
        entities: 3,
    };
    let (c0, c1) = (
        Candidate::from([("knob".into(), 3.0)]),
        Candidate::from([("knob".into(), 4.0)]),
    );
    let rows = [
        held(0, 5.0),
        held(2, 1.0),
        held(0, 6.0),
        Held {
            entity: 1,
            parameter: "not_knob".into(),
            value: 9.0,
        },
    ];
    let f = parameters(&spec, shape, &[&c0, &c1], &rows);
    // Rows are (candidate × scenarios + scenario) × entities + entity.
    let expected = [
        6.0, 3.0, 1.0, 6.0, 3.0, 1.0, // candidate 0, scenarios 0 and 1
        6.0, 4.0, 1.0, 6.0, 4.0, 1.0, // candidate 1
    ];
    assert_eq!(f.get("knob").unwrap(), expected);
    assert_eq!(f.get("not_knob"), None);
}

/// Through `prepare`: an override beats its entity's per-entity live value, a later live
/// value beats an earlier one, a live value for an entity outside the run is dropped, and
/// an override for one is refused.
#[test]
fn overrides_beat_live_values_and_unknown_entities_are_handled() -> Result<(), DecisionError> {
    let spec = per_entity_spec();
    let mut m = Knob::default();
    let mut run = input(&spec, &mut m, &["a", "b", "c"]);
    run.entity_live = vec![row("a", 6.0), row("b", 5.0), row("z", 7.0), row("b", 4.0)];
    run.overrides = vec![row("a", 2.0)];
    let prep = prepare(&run)?;
    let shape = BatchShape {
        candidates: 1,
        scenarios: 1,
        entities: 3,
    };
    let f = parameters(&spec, shape, &[&prep.baseline], &prep.fixed);
    assert_eq!(f.get("knob").unwrap(), [2.0, 4.0, 3.0]);

    // The per-entity search reads the same: `a` fixed at its override, `b` at its last
    // live value, `c` at the run's.
    let lv = levels(&run, &prep)?.expect("knob is per_entity");
    let live = |e: usize| lv.per_entity[e][lv.live[e]][0];
    assert_eq!((live(0), live(1), live(2)), (2.0, 4.0, 3.0));
    assert_eq!(
        lv.per_entity[0].len(),
        1,
        "an override is its entity's one level"
    );

    run.overrides = vec![row("z", 2.0)];
    match prepare(&run) {
        Err(DecisionError::UnknownOverride { entity, .. }) => assert_eq!(entity, "z"),
        Err(other) => panic!("expected UnknownOverride, got {other:?}"),
        Ok(_) => panic!("an override for an entity outside the run was accepted"),
    }
    Ok(())
}

/// Filling the parameter columns is linear in the rows, however many entities are held:
/// at most one row-layout lookup per row and parameter, where matching every held row
/// against every row cost `rows × held` (DE-05). Counted, not timed.
#[test]
fn held_values_cost_one_pass_over_the_rows() {
    let spec = unit();
    let entities = 200;
    let shape = BatchShape {
        candidates: 1,
        scenarios: 2,
        entities,
    };
    let baseline = Candidate::from([("knob".into(), 3.0)]);
    let rows: Vec<Held> = (0..entities).map(|e| held(e, (e % 7 + 1) as f64)).collect();
    PARTS_CALLS.with(|n| n.set(0));
    let f = parameters(&spec, shape, &[&baseline], &rows);
    let calls = PARTS_CALLS.with(|n| n.get());
    let per_pass = (shape.rows() * spec.parameters.len()) as u64;
    assert!(
        calls <= per_pass,
        "{calls} row-layout lookups for {per_pass} cells: quadratic in the held rows"
    );
    let knob = f.get("knob").unwrap();
    assert!((0..shape.rows()).all(|r| knob[r] == ((r % entities) % 7 + 1) as f64));
}
