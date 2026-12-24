//! The agent's context is read once per compiled revision, and once per run
//! on a working copy, whose files can change between runs.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use agentic_analytics::config::{AgentConfig, BuildContext};
use agentic_connector::DatabaseConnector;
use uuid::Uuid;

use super::{ContextScan, Loaded, load};
use crate::react_run::tests::Five;

const VIEW: &str = "name: sales\ntable: sales\ndatasource: warehouse\n\
                    dimensions:\n  - name: day\n    type: date\n    expr: day\n\
                    measures:\n  - name: n\n    type: count\n";

/// A workspace with one view and one note, and an agent whose context
/// reaches both.
fn workspace() -> (tempfile::TempDir, AgentConfig) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("sales.view.yml"), VIEW).unwrap();
    std::fs::write(dir.path().join("notes.md"), "Sales are net of refunds.").unwrap();
    let config = AgentConfig::from_yaml("context:\n  - ./*.view.yml\n  - ./*.md\n").unwrap();
    (dir, config)
}

/// One run's scan and load of `base_dir` on `revision`.
async fn read(
    config: &AgentConfig,
    base_dir: &Path,
    revision: Option<Uuid>,
) -> (ContextScan, Loaded) {
    let scan = ContextScan::read(config, base_dir, revision).await;
    let loaded = load(config, &ctx(&scan), base_dir)
        .await
        .unwrap_or_else(|e| panic!("loads: {e}"));
    (scan, loaded)
}

/// A build context on the one warehouse, carrying `scan`.
fn ctx(scan: &ContextScan) -> BuildContext {
    let mut ctx = BuildContext {
        extra_connectors: HashMap::from([(
            "warehouse".to_string(),
            Arc::new(Five) as Arc<dyn DatabaseConnector>,
        )]),
        ..BuildContext::default()
    };
    scan.clone().onto(&mut ctx);
    ctx
}

/// A compiled revision never changes, so a second run on it reads nothing:
/// the files deleted under it do not show.
#[tokio::test]
async fn a_compiled_revision_is_read_once() {
    let (dir, config) = workspace();
    let revision = Some(Uuid::new_v4());
    let (scan, loaded) = read(&config, dir.path(), revision).await;
    let resolved = scan.resolved.clone().expect("the context resolves");
    assert_eq!(resolved.semantic_files.len(), 1);
    assert!(loaded.catalog.is_some());
    assert_eq!(loaded.files.paths().len(), 2);

    std::fs::remove_file(dir.path().join("sales.view.yml")).unwrap();
    let (again, reloaded) = read(&config, dir.path(), revision).await;
    assert!(Arc::ptr_eq(&again.resolved.unwrap(), &resolved));
    assert!(Arc::ptr_eq(&reloaded.files, &loaded.files));
    assert!(reloaded.catalog.is_some(), "the revision's catalog is kept");
}

/// A working copy is read again by each run: a view deleted between runs is
/// gone from the next one.
#[tokio::test]
async fn a_working_copy_is_read_each_run() {
    let (dir, config) = workspace();
    let (_, loaded) = read(&config, dir.path(), None).await;
    assert!(loaded.catalog.is_some());

    std::fs::remove_file(dir.path().join("sales.view.yml")).unwrap();
    let (scan, reloaded) = read(&config, dir.path(), None).await;
    assert!(scan.resolved.unwrap().semantic_files.is_empty());
    assert!(reloaded.catalog.is_none());
    assert_eq!(reloaded.files.paths().len(), 1);
}

/// A `semantic_only` agent with no view is refused even when a run of
/// another agent on the same revision left its (catalog-less) files cached.
#[tokio::test]
async fn a_cached_load_still_refuses_semantic_only_without_views() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("notes.md"), "No views here.").unwrap();
    let plain = AgentConfig::from_yaml("context:\n  - ./*.md\n").unwrap();
    let strict = AgentConfig::from_yaml("semantic_only: true\ncontext:\n  - ./*.md\n").unwrap();
    let revision = Some(Uuid::new_v4());
    let (_, loaded) = read(&plain, dir.path(), revision).await;
    assert!(loaded.catalog.is_none());

    let scan = ContextScan::read(&strict, dir.path(), revision).await;
    let Err(err) = load(&strict, &ctx(&scan), dir.path()).await else {
        panic!("semantic_only with no view must refuse");
    };
    assert_eq!(err, crate::react_refusal::NO_VIEWS);
}
