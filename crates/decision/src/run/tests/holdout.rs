//! The best-vs-baseline test runs on scenarios the search never saw (review finding 1).

use super::*;

/// `act` is noise drawn per knob value, entity and scenario: every knob has the same
/// expected `x`, so any candidate that "beats" the baseline on the search's scenarios
/// does so by luck the search selected for.
struct Lucky;

impl Module for Lucky {
    fn policy(&mut self, _: &str, b: &PolicyBatch<'_>) -> Result<Frame, ModuleError> {
        let knob = b.parameters.get("knob").unwrap();
        let act = (0..knob.len())
            .map(|r| {
                let (_, s, e) = b.shape.parts(r);
                let label = format!(
                    "lucky/{}/{}/{}/{}",
                    knob[r], b.t, b.entities[e], b.scenarios[s]
                );
                10.0 * Rng::stream(3, &label).uniform()
            })
            .collect();
        let mut f = Frame::new(knob.len());
        f.insert("act", act).unwrap();
        Ok(f)
    }

    fn business_logic(
        &mut self,
        export: &str,
        b: &BusinessLogicBatch<'_>,
    ) -> Result<BusinessLogicOut, ModuleError> {
        Knob::default().business_logic(export, b)
    }
}

#[test]
fn the_best_is_compared_on_fresh_scenarios_not_the_ones_it_was_picked_on()
-> Result<(), DecisionError> {
    let mut spec = unit();
    spec.business_logic = Some(vec!["x = act".to_string()]);
    let mut m = Knob::default();
    let mut run = input(&spec, &mut m, &["a", "b"]);
    let mut lucky = Lucky;
    run.module = &mut lucky;
    let r = optimize(run, false)?;
    let best = &r.top[0];
    assert_ne!(best.candidate, r.baseline.candidate, "a lucky knob wins");
    let picked_on = best.metrics["m"].mean.unwrap() - r.baseline.metrics["m"].mean.unwrap();
    assert!(picked_on > 0.0, "{picked_on}");
    let diff = &best.vs_baseline[0];
    assert_eq!(diff.n_pairs, 20, "every fresh scenario");
    let fresh = diff.mean_diff.unwrap();
    assert!(
        (fresh - picked_on).abs() > 1e-9,
        "compared on the selection scenarios: {fresh} == {picked_on}"
    );
    // Same run, same answer: the fresh scenarios are fixed by the seed.
    let mut m = Knob::default();
    let mut run = input(&spec, &mut m, &["a", "b"]);
    let mut lucky = Lucky;
    run.module = &mut lucky;
    assert_eq!(optimize(run, false)?, r);
    Ok(())
}
