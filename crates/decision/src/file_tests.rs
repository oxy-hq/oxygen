use std::collections::BTreeMap;

use crate::Rng;
use crate::file::*;
use crate::frame::Frame;
use crate::hooks::NoHooks;
use crate::inputs::{InputError, InputSource};
use crate::module::PolicyBatch;
use crate::module::{BusinessLogicBatch, BusinessLogicOut, InitialState, Module, ModuleError};
use crate::run::{Budgets, RunInput, optimize};
use crate::spec::{self, DecisionSpec, ParameterSpec, SpecError};

mod inputs;
mod lever_file;

const HEAD: &str = r#"
name: unit
module: functions/unit.decision.ts
entities: { topic: t, key: k }
horizon: { step: day, length: 6 }
scenarios: 8
seed: 3
inputs: { d: { source: custom } }
state: { level: number }
policies: [{ export: p }]
"#;

const TAIL: &str = r#"
outputs: [x]
business_logic: ["x = min(d, level + act);  level += act - x"]
metrics: { m: { sum: "x" } }
goal: { maximize: "p50(m)" }
search: { budget: 50 }
"#;

const INLINE_PARAMS: &str =
    "parameters: { knob: { type: number, min: 50, max: 100, step: 5, default: 75 } }";

const CONTROL: &str = r#"
parameters:
  knob: { type: number, min: 50, max: 100, step: 5, default: 75, max_step: 10 }
  cover: { type: int, min: 1, max: 7, default: 3 }
  flag: { type: bool, default: false }
"#;

fn doc(limits: bool, params: &str) -> String {
    let limits = if limits {
        "limits: { max_cells: 1000, heap_mb: 64 }\n"
    } else {
        ""
    };
    format!("{limits}{HEAD}{params}\n{TAIL}")
}

fn referenced(search: &str) -> String {
    doc(
        true,
        &format!("parameters:\n  schema: functions/unit.control.yml\n  search:\n{search}"),
    )
}

fn control() -> ControlSchema {
    parse_control(CONTROL).unwrap()
}

fn resolved(search: &str) -> Result<DecisionSpec, SpecError> {
    resolve(&parse_file(&referenced(search)).unwrap(), Some(&control()))
}

fn problems(r: Result<DecisionSpec, SpecError>) -> Vec<String> {
    r.unwrap_err().problems
}

#[test]
fn inline_form_still_parses() {
    let yaml = doc(false, INLINE_PARAMS);
    let file = parse_file(&doc(true, INLINE_PARAMS)).unwrap();
    assert_eq!(file.limits.as_ref().unwrap().max_cells, Some(1000));
    let resolved = resolve(&file, None).unwrap();
    assert_eq!(resolved, spec::parse(&yaml).unwrap());
    // The phase-1 walkthrough fixture too, which carries every optional section.
    let walk = parse_file(WALK).unwrap();
    assert_eq!(resolve(&walk, None).unwrap(), spec::parse(WALK).unwrap());
}

const WALK: &str = include_str!("file_tests/walkthrough.decision.yml");

#[test]
fn reference_form_resolves_to_inline_shape() {
    let spec = resolved("    knob: {}\n    cover: {}\n    flag: {}").unwrap();
    assert_eq!(spec.parameters, control().parameters);
    assert!(spec.held.is_empty());
    assert_eq!(spec::validate(&spec), Ok(()));
}

#[test]
fn narrowing_inside_bounds_is_accepted() {
    let spec = resolved("    knob: { min: 60, max: 90, step: 15 }\n    cover: { min: 2, max: 5 }")
        .unwrap();
    assert_eq!(
        spec.parameters["knob"],
        ParameterSpec::Number {
            min: 60.0,
            max: 90.0,
            step: Some(15.0),
            default: 75.0,
            max_step: Some(10.0)
        }
    );
    assert_eq!(
        spec.parameters["cover"],
        ParameterSpec::Int {
            min: 2,
            max: 5,
            default: 3,
            max_step: None
        }
    );
    assert_eq!(spec.held.iter().collect::<Vec<_>>(), ["flag"]);
}

#[test]
fn widening_min_is_refused() {
    let p = problems(resolved(
        "    knob: { min: 40 }\n    cover: {}\n    flag: {}",
    ));
    assert_eq!(p.len(), 1, "{p:?}");
    for want in ["knob", "min", "50", "40"] {
        assert!(p[0].contains(want), "{want}: {p:?}");
    }
}

#[test]
fn unknown_search_key_is_refused() {
    let p = problems(resolved("    knob: {}\n    nope: { step: 1 }"));
    assert!(
        p.iter().any(|l| l.contains("nope") && l.contains("not in")),
        "{p:?}"
    );
}

#[test]
fn every_narrowing_problem_is_listed() {
    let p = problems(resolved(
        "    knob: { max: 120 }\n    cover: { min: 0 }\n    flag: { step: 1 }\n    ghost: {}",
    ));
    assert_eq!(p.len(), 4, "{p:?}");
}

#[test]
fn per_entity_in_search_marks_the_parameter() {
    let spec = resolved("    knob: { per_entity: true }").unwrap();
    assert!(spec.per_entity.contains("knob"), "{:?}", spec.per_entity);
    let spec = resolved("    knob: { per_entity: false }").unwrap();
    assert!(spec.per_entity.is_empty());
}

#[test]
fn missing_control_schema_for_reference_form_is_refused() {
    let file = parse_file(&referenced("    knob: {}")).unwrap();
    let p = problems(resolve(&file, None));
    assert!(
        p.iter().any(|l| l.contains("functions/unit.control.yml")),
        "{p:?}"
    );
}

#[test]
fn unknown_keys_are_refused_in_a_file() {
    assert!(parse_file(&doc(true, INLINE_PARAMS).replace("seed: 3", "seed: 3\nbogus: 1")).is_err());
    assert!(parse_control("parameters: {}\nextra: 1").is_err());
}

/// `act = knob`; records every `knob` value it is handed.
struct Seen(Vec<f64>);

impl Module for Seen {
    fn policy(&mut self, _: &str, b: &PolicyBatch<'_>) -> Result<Frame, ModuleError> {
        let knob = b.parameters.get("knob").unwrap().to_vec();
        self.0.extend(&knob);
        let mut f = Frame::new(knob.len());
        f.insert("act", knob).unwrap();
        Ok(f)
    }

    fn business_logic(
        &mut self,
        e: &str,
        b: &BusinessLogicBatch<'_>,
    ) -> Result<BusinessLogicOut, ModuleError> {
        Err(ModuleError {
            export: e.into(),
            t: b.t,
            why: "declared only".into(),
            row: None,
        })
    }
}

struct Noise;

impl InputSource for Noise {
    fn path(
        &self,
        _: &str,
        _: &str,
        _: u32,
        rng: &mut Rng,
        steps: usize,
    ) -> Result<Vec<f64>, InputError> {
        Ok((0..steps).map(|_| 10.0 * rng.uniform()).collect())
    }
}

#[test]
fn unsearched_parameter_is_held_at_live_value() {
    let spec = resolve(
        &parse_file(&referenced("    cover: {}\n    flag: {}")).unwrap(),
        Some(&control()),
    )
    .unwrap();
    assert!(spec.held.contains("knob"));
    // Bounds stay the schema's, so the baseline validates inside them.
    assert_eq!(spec.parameters["knob"], control().parameters["knob"]);
    let mut module = Seen(vec![]);
    let mut state = Frame::new(2);
    state.insert("level", vec![5.0; 2]).unwrap();
    let run = RunInput {
        rows: None,
        spec: &spec,
        entities: vec!["a".into(), "b".into()],
        initial: InitialState {
            state,
            attributes: Frame::new(2),
            history: BTreeMap::new(),
            forecast: None,
        },
        inputs: BTreeMap::from([("d".to_string(), Box::new(Noise) as Box<dyn InputSource>)]),
        module: &mut module,
        hooks: Box::leak(Box::new(NoHooks)),
        external_coefficients: BTreeMap::new(),
        current: Some(BTreeMap::from([("knob".to_string(), 80.0)])),
        overrides: vec![],
        entity_live: vec![],
        budgets: Budgets::default(),
    };
    let result = optimize(run, false).unwrap();
    let all: Vec<_> = [&result.baseline]
        .into_iter()
        .chain(&result.top)
        .chain(&result.infeasible)
        .collect();
    assert!(all.len() > 1, "cover and flag still search");
    assert!(
        !module.0.is_empty() && module.0.iter().all(|&k| k == 80.0),
        "{:?}",
        module.0
    );
    assert!(all.iter().all(|c| c.candidate["knob"] == 80.0));
}

#[test]
fn a_held_name_that_is_not_a_parameter_is_refused() {
    let yaml = doc(false, INLINE_PARAMS) + "held: [ghost]\n";
    let p = problems(resolve(&parse_file(&yaml).unwrap(), None));
    assert_eq!(p, ["held: `ghost` is not a parameter"]);
}

#[test]
fn non_finite_narrowing_is_refused() {
    for bad in [".nan", ".inf", "-.inf"] {
        for key in ["min", "max", "step"] {
            let p = problems(resolved(&format!(
                "    knob: {{ {key}: {bad} }}\n    cover: {{}}\n    flag: {{}}"
            )));
            assert!(
                p.iter().any(|l| l.contains("knob") && l.contains("finite")),
                "{key} {bad}: {p:?}"
            );
        }
    }
}

fn run_with_live(
    search: &str,
    live: &[(&str, f64)],
) -> Result<crate::OptimizeResult, crate::DecisionError> {
    run_with(search, live, vec![])
}

fn run_with(
    search: &str,
    live: &[(&str, f64)],
    overrides: Vec<crate::Override>,
) -> Result<crate::OptimizeResult, crate::DecisionError> {
    let spec = resolve(&parse_file(&referenced(search)).unwrap(), Some(&control())).unwrap();
    let mut module = Seen(vec![]);
    let mut state = Frame::new(1);
    state.insert("level", vec![5.0]).unwrap();
    let run = RunInput {
        rows: None,
        spec: &spec,
        entities: vec!["a".into()],
        initial: InitialState {
            state,
            attributes: Frame::new(1),
            history: BTreeMap::new(),
            forecast: None,
        },
        inputs: BTreeMap::from([("d".to_string(), Box::new(Noise) as Box<dyn InputSource>)]),
        module: &mut module,
        hooks: Box::leak(Box::new(NoHooks)),
        external_coefficients: BTreeMap::new(),
        current: Some(live.iter().map(|(k, v)| (k.to_string(), *v)).collect()),
        overrides,
        entity_live: vec![],
        budgets: Budgets::default(),
    };
    optimize(run, false)
}

#[test]
fn live_value_outside_bounds_is_refused() {
    // `knob` is held (left out of `search:`), schema max 100.
    let err = run_with_live("    cover: {}\n    flag: {}", &[("knob", 120.0)]).unwrap_err();
    let text = err.to_string();
    for want in ["knob", "120", "50", "100"] {
        assert!(text.contains(want), "{want}: {text}");
    }
    assert!(matches!(err, crate::DecisionError::LiveOutOfBounds(_)));
}

#[test]
fn a_searched_live_value_outside_bounds_is_refused_and_all_are_listed() {
    let err = run_with_live(
        "    knob: {}\n    cover: {}\n    flag: {}",
        &[("knob", 120.0), ("cover", 0.0)],
    )
    .unwrap_err();
    match err {
        crate::DecisionError::LiveOutOfBounds(v) => {
            let names: Vec<_> = v.iter().map(|x| x.parameter.as_str()).collect();
            assert_eq!(names, ["cover", "knob"]);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn live_value_outside_narrowed_range_but_inside_schema_is_accepted() {
    // Schema 50..100; the search is narrowed to 60..90; live is 55.
    let r = run_with_live(
        "    knob: { min: 60, max: 90, step: 15 }\n    cover: {}\n    flag: {}",
        &[("knob", 55.0)],
    )
    .unwrap();
    assert_eq!(r.baseline.candidate["knob"], 55.0);
}

#[test]
fn override_outside_bounds_is_simulated_and_listed() {
    let o = crate::Override {
        entity: "a".into(),
        parameter: "knob".into(),
        value: 130.0,
    };
    let r = run_with(
        "    knob: {}\n    cover: {}\n    flag: {}",
        &[],
        vec![o.clone()],
    )
    .unwrap();
    assert_eq!(r.overridden, [o]);
}

/// `app:` and `shares:` are refused, each naming what replaced it: a decision belongs to
/// no app, and apps list the decisions they use and the levers they own.
#[test]
fn app_and_shares_are_refused_naming_the_manifest() {
    for key in ["app: ops", "shares: [{ app: ads, parameters: [knob] }]"] {
        let err = parse_file(&format!("{key}\n{}", doc(true, CONTROL_INLINE))).unwrap_err();
        assert!(err.problems[0].contains("oxy-app.json"), "{err:?}");
    }
}

const CONTROL_INLINE: &str = "parameters:\n  knob: { type: number, min: 50, max: 100, step: 5, default: 75 }\n  cover: { type: int, min: 1, max: 7, default: 3 }";

#[test]
fn inline_per_entity_resolves_as_spec_parse_does() {
    // DE-03: `parse_file` refused `per_entity: true` as an unknown field, though
    // `spec::parse` reads it into the spec's `per_entity` list.
    let params = "parameters: { knob: { type: number, min: 50, max: 100, step: 5, default: 75, per_entity: true } }";
    let file = parse_file(&doc(false, params)).unwrap();
    let resolved = resolve(&file, None).unwrap();
    assert!(
        resolved.per_entity.contains("knob"),
        "{:?}",
        resolved.per_entity
    );
    assert_eq!(resolved, spec::parse(&doc(false, params)).unwrap());
    let bad = params.replace("per_entity: true", "per_entity: maybe");
    let p = parse_file(&doc(false, &bad)).unwrap_err().problems;
    assert!(
        p.iter().any(|l| l.contains("parameters.knob.per_entity")),
        "{p:?}"
    );
}

#[test]
fn a_narrowing_that_excludes_the_schema_default_is_accepted() {
    // DE-16: the default belongs to the control schema, which the decision cannot change; a
    // `search:` range that leaves it out is still a narrowing (schema 50..100, default 75).
    let spec = resolved("    knob: { min: 80, max: 100 }").unwrap();
    assert!(matches!(
        spec.parameters["knob"],
        ParameterSpec::Number {
            min: 80.0,
            max: 100.0,
            default: 75.0,
            ..
        }
    ));
    let off_step = resolved("    knob: { min: 52, max: 100, step: 4 }").unwrap();
    assert!(matches!(
        off_step.parameters["knob"],
        ParameterSpec::Number {
            min: 52.0,
            step: Some(4.0),
            ..
        }
    ));
    resolved("    cover: { min: 4, max: 7 }").unwrap();
}
