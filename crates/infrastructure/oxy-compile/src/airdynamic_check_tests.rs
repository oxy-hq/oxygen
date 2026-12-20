//! Worlds resolve against the semantic model of the revision they compile in.

use std::collections::BTreeSet;
use std::sync::Arc;

use super::{resolve, resolve_worlds};
use crate::CompiledConfig;
use crate::compile::{CompiledAirdynamicWorld, CompiledRow, ConfigGate};
use crate::manifest::SourceEntry;
use crate::outcome::FileFailure;
use crate::semantic_gate::{SemanticNames, SemanticSource};

fn world_yaml(actual: &str, derived: &str) -> String {
    format!(
        "name: w
module: ./w.world.ts
stages:
  - name: daily
    grain: {{ entity: stores.id, time: sales.date, step: day }}
    state: [sales.net_sales_end]
    derived: [{derived}]
targets:
  - {{ name: net_sales, stage: daily, actual: {actual}, support: [0, .inf] }}
producers:
  - name: sales_model
    source: push
    targets: [net_sales]
scoring:
  schedule: \"0 5 * * *\"
  observation_lag: 1d
  settle_after: 2d
  horizons: [1]
  coverage: [0.8]
"
    )
}

fn row(source: String) -> CompiledRow {
    CompiledRow::AirdynamicWorld(CompiledAirdynamicWorld {
        world: "w".into(),
        file_path: "worlds/w.dynamic.yml".into(),
        source,
        schema_hash: [0; 16],
        schedule: None,
        timezone: None,
    })
}

fn names(measures: &[&str], dimensions: &[&str]) -> SemanticNames {
    let set = |xs: &[&str]| xs.iter().map(|x| x.to_string()).collect::<BTreeSet<_>>();
    SemanticNames {
        measures: set(measures),
        dimensions: set(dimensions),
    }
}

fn full() -> SemanticNames {
    names(
        &["sales.net_sales", "sales.net_sales_end"],
        &["stores.id", "sales.date"],
    )
}

fn worlds(rows: &[CompiledRow]) -> usize {
    rows.iter()
        .filter(|r| matches!(r, CompiledRow::AirdynamicWorld(_)))
        .count()
}

#[test]
fn world_naming_an_unknown_measure_is_dropped_with_a_problem() {
    let mut rows = vec![row(world_yaml("sales.missing", ""))];
    let mut problems = Vec::new();
    resolve(&mut rows, Some(&full()), &mut problems);
    assert_eq!(worlds(&rows), 0);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert_eq!(problems[0].path, "worlds/w.dynamic.yml");
    assert!(
        problems[0].message.contains("sales.missing"),
        "{}",
        problems[0].message
    );
    assert!(
        problems[0].message.contains("targets[0].actual"),
        "{}",
        problems[0].message
    );
}

#[test]
fn world_resolving_every_name_keeps_its_row() {
    let mut rows = vec![row(world_yaml("sales.net_sales", ""))];
    let mut problems = Vec::new();
    resolve(&mut rows, Some(&full()), &mut problems);
    assert_eq!(worlds(&rows), 1);
    assert!(problems.is_empty(), "{problems:?}");
}

#[test]
fn no_semantic_model_drops_every_world() {
    let mut rows = vec![row(world_yaml("sales.net_sales", ""))];
    let mut problems = Vec::new();
    resolve(&mut rows, None, &mut problems);
    assert_eq!(worlds(&rows), 0);
    assert_eq!(problems.len(), 1, "{problems:?}");
}

#[test]
fn derived_actual_resolves_locally() {
    let mut rows = vec![row(world_yaml("units_next_14d", "units_next_14d"))];
    let mut problems = Vec::new();
    resolve(&mut rows, Some(&full()), &mut problems);
    assert_eq!(worlds(&rows), 1, "{problems:?}");
    assert!(problems.is_empty(), "{problems:?}");
}

struct FixedNames(Option<SemanticNames>);

impl ConfigGate for FixedNames {
    fn check(&self, _: &CompiledConfig) -> Result<(), String> {
        Ok(())
    }

    fn semantic_names(
        &self,
        _: Option<&CompiledConfig>,
        _: &[SemanticSource<'_>],
        _: &[SemanticSource<'_>],
    ) -> Option<SemanticNames> {
        self.0.clone()
    }
}

async fn through_gate(gate: Option<SemanticNames>) -> (Vec<CompiledRow>, Vec<FileFailure>) {
    let gate: Arc<dyn ConfigGate> = Arc::new(FixedNames(gate));
    let mut rows = vec![row(world_yaml("sales.net_sales", ""))];
    let mut problems = Vec::new();
    let sources: Vec<SourceEntry> = Vec::new();
    resolve_worlds(Some(&gate), &mut rows, &sources, &mut problems).await;
    (rows, problems)
}

#[tokio::test]
async fn the_gates_names_decide_each_world() {
    let (rows, problems) = through_gate(Some(full())).await;
    assert_eq!((worlds(&rows), problems.len()), (1, 0));
    let (rows, problems) = through_gate(Some(names(&[], &[]))).await;
    assert_eq!((worlds(&rows), problems.len()), (0, 1));
    let (rows, problems) = through_gate(None).await;
    assert_eq!((worlds(&rows), problems.len()), (0, 1));
}

fn dropped_for(yaml: String) -> Option<String> {
    let mut rows = vec![row(yaml)];
    let mut problems = Vec::new();
    resolve(&mut rows, Some(&full()), &mut problems);
    assert_eq!(worlds(&rows) + problems.len(), 1, "{problems:?}");
    problems.pop().map(|p| p.message)
}

#[test]
fn value_weight_resolves_through_the_target_stages_derived() {
    let ok = world_yaml("sales.net_sales", "w_col").replace(
        "support: [0, .inf]",
        "support: [0, .inf], value_weight: w_col",
    );
    assert_eq!(dropped_for(ok), None);
    let bad = world_yaml("sales.net_sales", "").replace(
        "support: [0, .inf]",
        "support: [0, .inf], value_weight: w_col",
    );
    let message = dropped_for(bad).expect("dropped");
    assert!(message.contains("targets[0].value_weight") && message.contains("w_col"));
}

fn warehouse_world(rows: &str, issued_at: &str) -> String {
    world_yaml("sales.net_sales", "").replace(
        "    source: push\n    targets: [net_sales]",
        &format!(
            "    source: warehouse\n    target: net_sales\n    rows: [{rows}]\n    issued_at: {issued_at}\n    model_version: sales.net_sales"
        ),
    )
}

#[test]
fn unknown_producer_rows_and_issued_at_are_dropped() {
    assert_eq!(
        dropped_for(warehouse_world("sales.net_sales", "sales.date")),
        None
    );
    let rows = dropped_for(warehouse_world("sales.nope", "sales.date")).unwrap();
    assert!(rows.contains("producers[0].rows[0]"), "{rows}");
    let issued = dropped_for(warehouse_world("sales.net_sales", "sales.nope")).unwrap();
    assert!(issued.contains("producers[0].issued_at"), "{issued}");
}

#[test]
fn unknown_decision_column_is_dropped() {
    let yaml = world_yaml("sales.net_sales", "")
        + "decisions:\n  source: warehouse\n  recommended: sales.net_sales\n  taken: sales.nope\n";
    assert!(dropped_for(yaml).unwrap().contains("decisions.taken"));
}

#[test]
fn a_stages_derived_name_does_not_leak_to_another_stage() {
    let yaml = world_yaml("sales.net_sales", "only_here").replace(
        "targets:\n",
        "  - name: weekly\n    grain: { entity: stores.id, time: sales.date, step: week }\n    state: [only_here]\ntargets:\n",
    );
    let message = dropped_for(yaml).expect("dropped");
    assert!(message.contains("stages[1].state[0]") && message.contains("only_here"));
    let target = world_yaml("sales.net_sales", "only_here").replace(
        "targets:\n",
        "  - name: weekly\n    grain: { entity: stores.id, time: sales.date, step: week }\ntargets:\n  - { name: other, stage: weekly, actual: only_here, support: [0, .inf] }\n",
    );
    let message = dropped_for(target).expect("dropped");
    assert!(message.contains("only_here"), "{message}");
}

#[test]
fn unknown_auxiliary_measure_is_dropped() {
    let yaml = world_yaml("sales.net_sales", "").replace(
        "    derived: []",
        "    derived: []\n    auxiliary: [labor.nope]",
    );
    assert!(
        dropped_for(yaml)
            .unwrap()
            .contains("stages[0].auxiliary[0]")
    );
}
