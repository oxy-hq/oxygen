//! A lever file (`*.control-schema.yml`) as a control schema: BMG's FBM file as written,
//! and a decision that references it for its bounds.

use super::*;

/// BMG's `apps/reorder-sheet/fbm_replenishment.control-schema.yml`, verbatim (bmg PR 295).
const FBM: &str = include_str!("fbm_replenishment.control-schema.yml");

fn fbm() -> ControlSchema {
    parse_control(FBM).unwrap()
}

fn lever_problems(yaml: &str) -> Vec<String> {
    parse_control(yaml).unwrap_err().problems
}

fn with_fbm(search: &str) -> Result<DecisionSpec, SpecError> {
    let yaml = doc(
        false,
        &format!(
            "parameters:\n  schema: fbm_replenishment.control-schema.yml\n  search:\n{search}"
        ),
    );
    resolve(&parse_file(&yaml).unwrap(), Some(&fbm()))
}

#[test]
fn the_fbm_lever_file_reads_as_written() {
    let c = fbm();
    let names: Vec<&str> = c.parameters.keys().map(String::as_str).collect();
    assert_eq!(
        names,
        [
            "allow_lower",
            "allow_zero",
            "fba_cover_min_days",
            "fbm_share_pct",
            "segments_fba_backup",
            "segments_fbm_only",
        ],
        "scalar levers and constants; a group is flattened; `mode:` is not a parameter"
    );
    assert_eq!(
        c.parameters["fbm_share_pct"],
        ParameterSpec::Int {
            min: 1,
            max: 100,
            default: 75,
            max_step: None
        }
    );
    assert_eq!(
        c.parameters["fba_cover_min_days"],
        ParameterSpec::Int {
            min: 2,
            max: 7,
            default: 3,
            max_step: None
        }
    );
    assert_eq!(
        c.parameters["allow_zero"],
        ParameterSpec::Bool { default: false }
    );
    assert_eq!(
        c.parameters["segments_fbm_only"],
        ParameterSpec::Bool { default: true }
    );
    let lists: Vec<&str> = c.not_searchable.keys().map(String::as_str).collect();
    assert_eq!(lists, ["exclude", "include", "never_zero"]);
}

#[test]
fn a_decision_takes_its_bounds_from_the_lever_file_and_narrows_them() {
    let spec =
        with_fbm("    fbm_share_pct: { min: 50, max: 90 }\n    fba_cover_min_days: {}").unwrap();
    assert_eq!(
        spec.parameters["fbm_share_pct"],
        ParameterSpec::Int {
            min: 50,
            max: 90,
            default: 75,
            max_step: None
        }
    );
    assert!(
        spec.held.contains("allow_zero"),
        "a lever search leaves out is held"
    );
    assert!(!spec.held.contains("fbm_share_pct"));
    assert_eq!(spec.live_bounds["fba_cover_min_days"], (2.0, 7.0));
}

#[test]
fn widening_a_lever_files_bound_is_refused() {
    let p = problems(with_fbm("    fba_cover_min_days: { max: 10 }"));
    assert!(
        p.iter()
            .any(|l| l.contains("outside the schema's bounds [2, 7]")),
        "{p:?}"
    );
}

#[test]
fn searching_a_list_lever_is_refused_with_why() {
    let p = problems(with_fbm("    never_zero: {}"));
    assert_eq!(p.len(), 1, "{p:?}");
    assert!(
        p[0].contains("never_zero") && p[0].contains("list lever"),
        "{p:?}"
    );
}

#[test]
fn a_lever_file_needs_no_decision_beside_it() {
    // Only the file itself: nothing about it names or requires a decision.
    let c = parse_control(
        "version: 1\nlevers: { share: { type: number, min: 0, max: 1, default: 0.5 } }",
    )
    .unwrap();
    assert_eq!(c.parameters.len(), 1);
}

#[test]
fn every_lever_problem_is_listed() {
    let p = lever_problems(
        r#"
version: 2
levers:
  share: { type: int, min: 1, max: 100, default: 150 }
  half: { type: int, min: 0.5, max: 3, default: 1 }
  flag: { type: bool, min: 0, default: false }
  pick: { type: enum, values: [a, b], default: c }
  skus: { type: list<sku>, max_items: 1, default: [x, y] }
  odd: { type: string, default: x }
  typo: { type: int, min: 1, max: 2, default: 1, maximum: 3 }
mode:
  act_hours: { type: list<int>, min: 0, max: 23, default: [25] }
"#,
    );
    for needle in [
        "version: 2",
        "levers.share.default 150 is outside [1, 100]",
        "levers.half.min 0.5 is not a whole number",
        "levers.flag.min: a `bool` lever has no min",
        "levers.pick.default `c` is not one of its `values`",
        "levers.skus.default has 2 items, over max_items 1",
        "levers.odd.type `string`",
        "levers.typo: unknown field `maximum`",
        "mode.act_hours.default item 25 is outside its min/max",
    ] {
        assert!(
            p.iter().any(|l| l.contains(needle)),
            "missing `{needle}` in {p:?}"
        );
    }
}

#[test]
fn an_unknown_top_level_key_is_refused() {
    let p = lever_problems("version: 1\nlevers: {}\nlever: {}");
    assert!(p.iter().any(|l| l.contains("lever")), "{p:?}");
}

#[test]
fn a_flattened_name_that_collides_is_refused() {
    let p = lever_problems(
        "version: 1\nlevers:\n  seg_a: { type: bool, default: true }\n  seg: { a: { type: bool, default: false } }",
    );
    assert!(
        p.iter().any(|l| l.contains("`seg_a` is declared twice")),
        "{p:?}"
    );
}

#[test]
fn the_provisional_shape_still_reads() {
    assert_eq!(control().not_searchable.len(), 0);
    assert_eq!(control().parameters.len(), 3);
}

#[test]
fn a_lever_the_engine_could_not_use_fails_the_lever_file() {
    let p = lever_problems(
        r#"
version: 1
levers:
  fbm-share: { type: number, min: 0, max: 1, default: 0.5 }
  zero_step: { type: number, min: 0, max: 1, step: 0, default: 0.5 }
  zero_jump: { type: int, min: 0, max: 10, default: 5, max_step: 0 }
"#,
    );
    assert!(
        p.iter()
            .any(|l| l.contains("levers.fbm-share: `fbm-share` is not an identifier")),
        "{p:?}"
    );
    assert!(p.iter().any(|l| l.starts_with("levers.zero_step")), "{p:?}");
    assert!(p.iter().any(|l| l.starts_with("levers.zero_jump")), "{p:?}");
}

#[test]
fn a_key_of_another_type_is_refused() {
    let p = lever_problems(
        r#"
version: 1
levers:
  n: { type: int, values: [a, b], min: 1, max: 9, default: 1 }
  pick: { type: enum, values: [a], default: a, max_items: 3 }
  skus: { type: list<sku>, min: 0, default: [] }
  huge: { type: int, min: 0, max: 1e20, default: 1 }
"#,
    );
    for needle in [
        "levers.n.values: a `int` lever has no values",
        "levers.pick.max_items: a `enum` lever has no max_items",
        "levers.skus.min: a `list<sku>` lever has no min",
        "levers.huge.max 100000000000000000000 is out of range",
    ] {
        assert!(
            p.iter().any(|l| l.contains(needle)),
            "missing `{needle}` in {p:?}"
        );
    }
}
