//! How often a run draws its input paths (DE-29).

use std::cell::Cell;
use std::rc::Rc;

use super::*;

/// [`Noise`], counting the paths it is asked for.
struct Counted(Rc<Cell<usize>>);

impl InputSource for Counted {
    fn path(
        &self,
        input: &str,
        entity: &str,
        scenario: u32,
        rng: &mut Rng,
        steps: usize,
    ) -> Result<Vec<f64>, InputError> {
        self.0.set(self.0.get() + 1);
        Noise.path(input, entity, scenario, rng, steps)
    }
}

/// `run` on one entity with `cap` rows a batch, and the paths it drew.
fn drawn<R>(spec: &DecisionSpec, cap: usize, run: impl FnOnce(RunInput) -> R) -> (R, usize) {
    let paths = Rc::new(Cell::new(0));
    let mut m = Knob::default();
    let mut input = input(spec, &mut m, &["a"]);
    input.budgets.max_rows_per_batch = cap;
    let source = Box::new(Counted(paths.clone())) as Box<dyn InputSource>;
    input.inputs.insert("d".into(), source);
    (run(input), paths.get())
}

/// One candidate a batch (20 scenarios × 1 entity): batches over the same scenarios read
/// the same paths, so only a change of scenarios draws again, and no number moves.
#[test]
fn base_inputs_are_drawn_once_per_scenario_slice() -> Result<(), DecisionError> {
    let spec = unit();
    let cands = [
        Candidate::from([("knob".to_string(), 1.0)]),
        Candidate::from([("knob".to_string(), 7.0)]),
    ];
    let (split, evaluated) = drawn(&spec, 20, |r| evaluate(r, &cands, false));
    let (whole, _) = drawn(&spec, 1_000_000, |r| evaluate(r, &cands, false));
    assert_eq!(split?, whole?);

    // The search's scenarios, the holdout's, then both again for the per-entity levels and
    // the vector they choose.
    let mut spec = unit();
    spec.per_entity.insert("knob".into());
    let (split, optimized) = drawn(&spec, 20, |r| optimize(r, false));
    let (whole, _) = drawn(&spec, 1_000_000, |r| optimize(r, false));
    assert_eq!(split?, whole?);

    assert_eq!((evaluated, optimized), (20, 4 * 20));
    Ok(())
}
