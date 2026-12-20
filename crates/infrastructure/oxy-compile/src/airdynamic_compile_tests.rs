//! `*.dynamic.yml` compiles to an `airdynamic_definitions` row; a bad world is a problem on
//! the revision, never a failure of it.

use tempfile::TempDir;

use super::tests::{compile_workspace_files, write};
use super::{CURRENT_SCHEMA_VERSION, CompiledRow};
use crate::outcome::FailureKind;
use crate::walker::{FileKind, discover};

fn world(name: &str, schedule: &str) -> String {
    format!(
        "name: {name}
module: ./{name}.world.ts
stages:
  - name: daily
    grain: {{ entity: stores.id, time: sales.date, step: day, timezone: America/New_York }}
    state: [sales.net_sales_end]
targets:
  - {{ name: net_sales, stage: daily, actual: sales.net_sales, support: [0, .inf] }}
producers:
  - name: sales_model
    source: push
    targets: [net_sales]
scoring:
  schedule: \"{schedule}\"
  observation_lag: 1d
  settle_after: 2d
  horizons: [1, 7]
  coverage: [0.8, 0.9]
"
    )
}

#[test]
fn schema_version_is_5() {
    assert_eq!(CURRENT_SCHEMA_VERSION, 5);
}

#[test]
fn dynamic_files_are_discovered_and_do_not_fail_a_revision() {
    let dir = TempDir::new().unwrap();
    write(dir.path(), "worlds/a.dynamic.yml", "name: a");
    let found: Vec<_> = discover(dir.path())
        .unwrap()
        .into_iter()
        .map(|f| f.kind)
        .collect();
    assert_eq!(found, vec![FileKind::AirdynamicWorld]);
    assert!(!FileKind::AirdynamicWorld.fails_revision());
}

#[tokio::test]
async fn dynamic_world_compiles_to_a_definition_row() {
    let dir = TempDir::new().unwrap();
    let src = world("store_sales", "0 5 * * *");
    write(dir.path(), "worlds/store_sales.dynamic.yml", &src);
    let batch = compile_workspace_files(dir.path()).await;
    assert!(
        batch.failures.is_empty() && batch.problems.is_empty(),
        "{:?} {:?}",
        batch.failures,
        batch.problems
    );
    let w = batch
        .rows
        .iter()
        .find_map(|r| match r {
            CompiledRow::AirdynamicWorld(w) => Some(w),
            _ => None,
        })
        .expect("a world row");
    let parsed = oxy_airdynamic_wire::world::parse_world(&src).unwrap();
    assert_eq!(w.world, "store_sales");
    assert_eq!(w.file_path, "worlds/store_sales.dynamic.yml");
    assert_eq!(w.source, src);
    assert_eq!(
        w.schema_hash,
        oxy_airdynamic_wire::world::schema_hash(&parsed)
    );
    assert_eq!(w.schedule.as_deref(), Some("0 5 * * *"));
    assert_eq!(w.timezone.as_deref(), Some("America/New_York"));
}

#[tokio::test]
async fn broken_dynamic_world_is_a_problem_not_a_failure() {
    let dir = TempDir::new().unwrap();
    write(
        dir.path(),
        "worlds/bad.dynamic.yml",
        "name: bad\nnot_a_field: 1\n",
    );
    let batch = compile_workspace_files(dir.path()).await;
    assert!(batch.failures.is_empty(), "{:?}", batch.failures);
    assert!(
        batch
            .rows
            .iter()
            .all(|r| !matches!(r, CompiledRow::AirdynamicWorld(_)))
    );
    assert_eq!(batch.problems.len(), 1, "{:?}", batch.problems);
    assert_eq!(batch.problems[0].path, "worlds/bad.dynamic.yml");
}

#[tokio::test]
async fn bad_cron_is_a_problem() {
    let dir = TempDir::new().unwrap();
    write(
        dir.path(),
        "worlds/w.dynamic.yml",
        &world("w", "not a cron"),
    );
    let batch = compile_workspace_files(dir.path()).await;
    assert!(batch.failures.is_empty(), "{:?}", batch.failures);
    assert!(
        batch
            .rows
            .iter()
            .all(|r| !matches!(r, CompiledRow::AirdynamicWorld(_)))
    );
    let p = batch.problems.first().expect("a problem");
    assert_eq!(p.path, "worlds/w.dynamic.yml");
    assert!(p.message.contains("schedule"), "{}", p.message);
}

#[tokio::test]
async fn duplicate_world_names_are_a_problem() {
    let dir = TempDir::new().unwrap();
    write(dir.path(), "a/w.dynamic.yml", &world("w", "0 5 * * *"));
    write(dir.path(), "b/w.dynamic.yml", &world("w", "0 6 * * *"));
    let batch = compile_workspace_files(dir.path()).await;
    assert!(batch.failures.is_empty(), "{:?}", batch.failures);
    let rows = batch
        .rows
        .iter()
        .filter(|r| matches!(r, CompiledRow::AirdynamicWorld(_)))
        .count();
    assert_eq!(rows, 1);
    let p = batch.problems.first().expect("a problem");
    assert!(matches!(p.kind, FailureKind::Duplicate));
    assert_eq!(p.path, "b/w.dynamic.yml");
    assert!(p.message.contains("a/w.dynamic.yml"), "{}", p.message);
}

#[tokio::test]
async fn six_field_cron_is_a_problem() {
    let dir = TempDir::new().unwrap();
    write(
        dir.path(),
        "worlds/w.dynamic.yml",
        &world("w", "0 30 6 * * *"),
    );
    let batch = compile_workspace_files(dir.path()).await;
    assert!(batch.failures.is_empty(), "{:?}", batch.failures);
    assert!(
        batch
            .rows
            .iter()
            .all(|r| !matches!(r, CompiledRow::AirdynamicWorld(_)))
    );
    let p = batch.problems.first().expect("a problem");
    assert!(p.message.contains("schedule"), "{}", p.message);
}

#[tokio::test]
async fn bad_timezone_is_a_problem() {
    let dir = TempDir::new().unwrap();
    let src = world("w", "0 5 * * *").replace("America/New_York", "America/LosAngeles");
    write(dir.path(), "worlds/w.dynamic.yml", &src);
    let batch = compile_workspace_files(dir.path()).await;
    assert!(batch.failures.is_empty(), "{:?}", batch.failures);
    assert!(
        batch
            .rows
            .iter()
            .all(|r| !matches!(r, CompiledRow::AirdynamicWorld(_)))
    );
    let p = batch.problems.first().expect("a problem");
    assert_eq!(p.path, "worlds/w.dynamic.yml");
    assert!(
        p.message.contains("stages[0].grain.timezone") && p.message.contains("America/LosAngeles"),
        "{}",
        p.message
    );
}
