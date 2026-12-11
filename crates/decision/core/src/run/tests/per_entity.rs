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

/// The suggestion is never worse than live on the search's scenarios.
#[test]
fn the_suggestion_is_never_worse_than_live() -> Result<(), DecisionError> {
    let spec = per_entity_spec();
    let mut m = Knob {
        noisy: true,
        ..Knob::default()
    };
    let out = optimize(input(&spec, &mut m, &["a", "b", "c", "d"]), false)?;
    let pe = out.per_entity.unwrap();
    assert!(pe.score.value.unwrap() >= out.baseline.score.value.unwrap() - 1e-9);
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
