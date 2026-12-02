//! A decision or control file that does not compile is reported per file and does not fail
//! the revision; a `*.control.yml` is a decision control file only beside a `.decision.yml`
//! of the same stem (ruling R32, final review I5).

use std::path::Path;

use tempfile::TempDir;

use super::tests::{by_schema, compile_workspace_files, decision_file, write};
use super::{CompileBatch, CompiledRow};
use crate::walker::{FileKind, discover};

/// The world-model controls format (`docs/build/world-model/controls.mdx`): a
/// `*.control.yml` that is not a decision control schema, and must not be read as one.
const WORLD_MODEL_CONTROL: &str = "name: replenishment
kind: acting
owner: ops
";

fn kinds(root: &Path) -> Vec<(String, FileKind)> {
    discover(root)
        .unwrap()
        .into_iter()
        .map(|f| (f.rel_path, f.kind))
        .collect()
}

fn decision_names(batch: &CompileBatch) -> Vec<&str> {
    (batch.rows.iter())
        .filter_map(|r| match r {
            CompiledRow::Decision(d) => Some(d.name.as_str()),
            _ => None,
        })
        .collect()
}

fn problem_paths(batch: &CompileBatch) -> Vec<&str> {
    batch.problems.iter().map(|p| p.path.as_str()).collect()
}

#[test]
fn an_unpaired_control_file_is_not_picked_up() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    write(root, "decisions/bmg.decision.yml", "name: bmg");
    write(root, "decisions/bmg.control.yml", "parameters: {}");
    // Same stem, another directory: not paired.
    write(root, "controls/bmg.control.yml", "parameters: {}");
    // No decision of that stem anywhere: another format's file.
    write(root, "world/replenishment.control.yml", WORLD_MODEL_CONTROL);

    let found = kinds(root);
    assert!(found.contains(&("decisions/bmg.control.yml".into(), FileKind::ControlSchema)));
    for unpaired in [
        "controls/bmg.control.yml",
        "world/replenishment.control.yml",
    ] {
        assert!(
            found.iter().all(|(path, _)| path != unpaired),
            "{unpaired} is not beside a decision of its stem: {found:?}"
        );
    }
}

#[tokio::test]
async fn an_unpaired_control_file_is_neither_a_failure_nor_a_problem() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    write(root, "world/replenishment.control.yml", WORLD_MODEL_CONTROL);
    let batch = compile_workspace_files(root).await;
    assert!(batch.failures.is_empty(), "{:?}", batch.failures);
    assert!(batch.problems.is_empty(), "{:?}", batch.problems);
    assert!(batch.rows.is_empty(), "nothing compiled from it");
}

#[tokio::test]
async fn a_bad_decision_file_is_a_problem_not_a_failure() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    write(
        root,
        "decisions/good.decision.yml",
        &decision_file("  share: { type: number, min: 0, max: 1, default: 0.75 }")
            .replace("name: bmg_walkthrough", "name: good"),
    );
    write(root, "decisions/bad.decision.yml", "name: [not, a, name]\n");

    let batch = compile_workspace_files(root).await;
    assert!(
        batch.failures.is_empty(),
        "a bad decision must not fail the revision: {:?}",
        batch.failures
    );
    assert_eq!(problem_paths(&batch), ["decisions/bad.decision.yml"]);
    assert_eq!(
        decision_names(&batch),
        ["good"],
        "the good decision compiles"
    );
}

#[tokio::test]
async fn a_bad_paired_control_file_is_reported_and_not_fatal() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    write(
        root,
        "decisions/bmg.control.yml",
        "parameters: [this is not a map]\n",
    );
    write(
        root,
        "decisions/bmg.decision.yml",
        &by_schema("    share: { min: 0.5 }"),
    );

    let batch = compile_workspace_files(root).await;
    assert!(batch.failures.is_empty(), "{:?}", batch.failures);
    let mut paths = problem_paths(&batch);
    paths.sort_unstable();
    assert_eq!(
        paths,
        ["decisions/bmg.control.yml", "decisions/bmg.decision.yml"],
        "the control file, and the decision that reads it"
    );
    assert!(decision_names(&batch).is_empty());
}

#[tokio::test]
async fn a_duplicate_decision_name_is_a_problem_not_a_failure() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    let inline = decision_file("  share: { type: number, min: 0, max: 1, default: 0.75 }");
    write(root, "a/bmg.decision.yml", &inline);
    write(root, "b/bmg.decision.yml", &inline);

    let batch = compile_workspace_files(root).await;
    assert!(batch.failures.is_empty(), "{:?}", batch.failures);
    assert_eq!(problem_paths(&batch), ["b/bmg.decision.yml"]);
    assert_eq!(decision_names(&batch), ["bmg_walkthrough"]);
}

#[tokio::test]
async fn any_other_kind_still_fails_the_revision() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    write(root, "broken.agentic.yml", "name: [unclosed\n");
    let batch = compile_workspace_files(root).await;
    assert_eq!(batch.failures.len(), 1, "{:?}", batch.failures);
    assert!(batch.problems.is_empty(), "{:?}", batch.problems);
}

/// A lever file in BMG's shape (`*.control-schema.yml`).
const LEVER_FILE: &str = "version: 1
levers:
  share: { type: number, unit: fraction, min: 0, max: 1, default: 0.75, note: x }
  never_zero: { type: list<sku_pattern>, max_items: 10, default: ['RFAK-*'] }
constants:
  cover: { type: int, unit: days, min: 2, max: 7, default: 3 }
";

#[tokio::test]
async fn a_lever_file_compiles_on_its_own() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    write(root, "apps/reorder/fbm.control-schema.yml", LEVER_FILE);

    assert!(kinds(root).contains(&(
        "apps/reorder/fbm.control-schema.yml".into(),
        FileKind::ControlSchema
    )));
    let batch = compile_workspace_files(root).await;
    assert!(batch.failures.is_empty(), "{:?}", batch.failures);
    assert!(batch.problems.is_empty(), "{:?}", batch.problems);
    assert!(
        batch.rows.iter().any(|r| matches!(r,
            CompiledRow::ControlSchema(c) if c.file_path == "apps/reorder/fbm.control-schema.yml")),
        "stored with no decision beside it"
    );
}

#[tokio::test]
async fn a_decision_references_a_lever_file_for_its_bounds() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    write(root, "apps/reorder/fbm.control-schema.yml", LEVER_FILE);
    let decision = decision_file(
        "  schema: ../apps/reorder/fbm.control-schema.yml\n  search:\n    share: { min: 0.5 }",
    );
    write(root, "decisions/bmg.decision.yml", &decision);
    write(
        root,
        "decisions/wide.decision.yml",
        &decision
            .replace("{ min: 0.5 }", "{ max: 2 }")
            .replace("name: bmg_walkthrough", "name: wide"),
    );

    let batch = compile_workspace_files(root).await;
    assert!(batch.failures.is_empty(), "{:?}", batch.failures);
    assert_eq!(decision_names(&batch), ["bmg_walkthrough"]);
    assert_eq!(
        problem_paths(&batch),
        ["decisions/wide.decision.yml"],
        "widening is refused"
    );
}

#[tokio::test]
async fn a_bad_lever_file_is_a_problem_not_a_failure() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    write(
        root,
        "apps/reorder/fbm.control-schema.yml",
        "version: 1\nlevers:\n  share: { type: int, min: 1, max: 10, default: 50 }\n",
    );
    let batch = compile_workspace_files(root).await;
    assert!(batch.failures.is_empty(), "{:?}", batch.failures);
    assert_eq!(
        problem_paths(&batch),
        ["apps/reorder/fbm.control-schema.yml"]
    );
    let p = &batch.problems[0];
    assert!(format!("{p:?}").contains("outside [1, 10]"), "{p:?}");
}
