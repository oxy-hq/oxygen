//! The per-entity search through `optimize` (design §1).

use super::*;

fn per_entity_spec() -> DecisionSpec {
    let mut spec = unit();
    spec.per_entity.insert("knob".into());
    spec
}

/// With one entity the ascent is exhaustive over its levels, so it picks what the shared
/// grid search picks on the same scenarios.
#[test]
fn one_entity_matches_the_shared_search() -> Result<(), DecisionError> {
    let shared = unit();
    let mut m = Knob::default();
    let global = optimize(input(&shared, &mut m, &["a"]), false)?;
    let best = global.top[0].candidate["knob"];
    let spec = per_entity_spec();
    let mut m = Knob::default();
    let out = optimize(input(&spec, &mut m, &["a"]), false)?;
    let pe = out.per_entity.expect("a per-entity suggestion");
    assert_eq!(pe.rows.len(), 1);
    assert_eq!(pe.rows[0].entity, "a");
    assert_eq!(pe.rows[0].live, 3.0);
    assert_eq!(pe.rows[0].suggested, best);
    assert!(pe.converged);
    assert!(!pe.vs_baseline.is_empty(), "paired on the holdout");
    // Every other parameter is live while per-entity ones are searched: top is the baseline.
    assert!(
        out.top
            .iter()
            .all(|c| c.candidate == out.baseline.candidate)
    );
    Ok(())
}

/// Each entity's levels sit around its own live value (`max_step`), and a hand override
/// fixes its entity's one level.
#[test]
fn levels_follow_each_entitys_live_value_and_overrides_fix_them() -> Result<(), DecisionError> {
    let mut spec = per_entity_spec();
    if let Some(spec::ParameterSpec::Int { max_step, .. }) = spec.parameters.get_mut("knob") {
        *max_step = Some(1);
    }
    let mut m = Knob::default();
    let mut run = input(&spec, &mut m, &["a", "b", "c"]);
    run.entity_live = vec![Override {
        entity: "a".into(),
        parameter: "knob".into(),
        value: 6.0,
    }];
    run.overrides = vec![Override {
        entity: "c".into(),
        parameter: "knob".into(),
        value: 2.0,
    }];
    let pe = optimize(run, false)?.per_entity.expect("a suggestion");
    let row = |e: &str| pe.rows.iter().find(|r| r.entity == e).unwrap().clone();
    assert_eq!(row("a").live, 6.0);
    assert!((row("a").suggested - 6.0).abs() <= 1.0, "{:?}", row("a"));
    assert_eq!(row("b").live, 3.0);
    assert!((row("b").suggested - 3.0).abs() <= 1.0, "{:?}", row("b"));
    assert_eq!((row("c").live, row("c").suggested), (2.0, 2.0));
    Ok(())
}

/// The suggestion is never worse than live on the search's scenarios (by the prediction,
/// which is the simulation here: `Knob` couples no entities).
#[test]
fn the_suggestion_is_never_worse_than_live() -> Result<(), DecisionError> {
    let spec = per_entity_spec();
    let mut m = Knob {
        noisy: true,
        ..Knob::default()
    };
    let out = optimize(input(&spec, &mut m, &["a", "b", "c", "d"]), false)?;
    let pe = out.per_entity.unwrap();
    assert!(pe.predicted.value.unwrap() >= out.baseline.score.value.unwrap() - 1e-9);
    Ok(())
}

/// A per-entity live value for a parameter that is not `per_entity` is refused.
#[test]
fn a_per_entity_live_value_needs_a_per_entity_parameter() {
    let spec = unit();
    let mut m = Knob::default();
    let mut run = input(&spec, &mut m, &["a"]);
    run.entity_live = vec![Override {
        entity: "a".into(),
        parameter: "knob".into(),
        value: 4.0,
    }];
    let p = problems(optimize(run, false).unwrap_err());
    assert!(p[0].contains("not `per_entity`"), "{p:?}");
}

/// `act = knob`, but every scenario's entities draw on one shared budget, first come first
/// served in the run's entity order: a coded policy that couples entities, so an entity's
/// contribution depends on the others' levels and the per-entity totals do not add up.
struct SharedBudget(f64);

impl Module for SharedBudget {
    fn policy(&mut self, _: &str, b: &PolicyBatch<'_>) -> Result<Frame, ModuleError> {
        let knob = b.parameters.get("knob").unwrap();
        let mut left: BTreeMap<(usize, usize), f64> = BTreeMap::new();
        let mut act = Vec::with_capacity(knob.len());
        for (r, k) in knob.iter().enumerate() {
            let (c, s, _) = b.shape.parts(r);
            let pool = left.entry((c, s)).or_insert(self.0);
            let take = k.min(*pool);
            *pool -= take;
            act.push(take);
        }
        let mut f = Frame::new(act.len());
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

/// DE-19: under a policy that couples entities, the score reported for the chosen vector
/// is that vector simulated on the search's scenarios, not the sum of each entity's
/// contribution measured beside other entities at other levels.
#[test]
fn a_coupled_policy_reports_the_chosen_vector_as_simulated() -> Result<(), DecisionError> {
    let spec = per_entity_spec();
    let entities = ["a", "b", "c"];
    let mut m = SharedBudget(9.0);
    let pe = optimize(input(&spec, &mut m, &entities), false)?
        .per_entity
        .expect("a suggestion");
    // The chosen vector, held by hand overrides, scored by `evaluate` on the same scenarios.
    let mut m = SharedBudget(9.0);
    let mut run = input(&spec, &mut m, &entities);
    run.overrides = (pe.rows.iter())
        .map(|r| Override {
            entity: r.entity.clone(),
            parameter: r.parameter.clone(),
            value: r.suggested,
        })
        .collect();
    let simulated = evaluate(run, &[], false)?.candidates[0].score.clone();
    assert_eq!(pe.score, simulated, "{:?}", pe.rows);
    // The prediction the ascent ranked by stays beside it, and the gap shows the coupling.
    let gap = pe.additivity_gap.expect("both scores have a value");
    assert!(gap.abs() > 1.0, "{gap} {:?} {:?}", pe.score, pe.predicted);
    assert_eq!(
        Some(gap),
        Some(pe.score.value.unwrap() - pe.predicted.value.unwrap())
    );
    Ok(())
}

/// Without a coupling the contributions add up: the simulation agrees with the prediction.
#[test]
fn an_additive_policy_has_no_gap() -> Result<(), DecisionError> {
    let spec = per_entity_spec();
    let mut m = Knob {
        noisy: true,
        ..Knob::default()
    };
    let pe = optimize(input(&spec, &mut m, &["a", "b", "c", "d"]), false)?
        .per_entity
        .expect("a suggestion");
    let gap = pe.additivity_gap.expect("both scores have a value");
    assert!(gap.abs() < 1e-6, "{gap}");
    assert_eq!(pe.score.feasible, pe.predicted.feasible);
    Ok(())
}
