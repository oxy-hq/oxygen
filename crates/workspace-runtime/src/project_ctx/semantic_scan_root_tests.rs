//! Which semantic scan root a context reads (moved out of `project_ctx.rs`
//! in depth G5b, to keep that file inside its size limit).

use crate::test_support::host;
use agentic_pipeline::platform::ProjectContext;

/// A manager whose working-copy slot names `root`, stat-ed or not:
/// `effective_workspace_path` returns the database column without checking
/// it, so the slot is full whether or not the directory exists. Pass a
/// missing path for a stateless replica, a real one for a node holding the
/// files.
async fn manager_at(
    root: &std::path::Path,
) -> oxy_config_loader::adapters::workspace::manager::WorkspaceManager<
    oxy_config_loader::config::WorkingCopy,
> {
    oxy_config_loader::adapters::workspace::builder::WorkspaceBuilder::new(uuid::Uuid::nil())
        .with_working_copy(root, None, oxy_config_loader::config::OnMissing::Empty)
        .await
        .expect("a manager builds from the database column, unstat-ed")
        .build()
        .await
        .expect("workspace manager")
}

/// The workspace-health eval builds its context on the global-run fleet and
/// took its semantic model from `working_copy().root()` — a directory that
/// node does not have. Poke House Staging read
/// `failed to load semantic model: failed to read /workspace/oxy_data/
/// workspaces/<id>/oxy: No such file or directory` for 58 days while every
/// product surface queried the same model happily, because those resolve
/// through the compile boundary and this did not.
#[tokio::test]
async fn the_system_runner_reads_the_scan_root_the_context_was_handed() {
    let parent = tempfile::tempdir().expect("tempdir");
    let absent = parent.path().join("never-cloned");

    // What `resolve_query_scan_source` materialises out of the compiled
    // rows: the same shape, somewhere this node can actually read.
    let scan = parent.path().join("scan");
    std::fs::create_dir_all(scan.join("semantics/views")).expect("scan dirs");
    std::fs::write(
        scan.join("semantics/views/orders.view.yml"),
        "name: orders\ndata_source: warehouse\ntable: orders\n",
    )
    .expect("view");

    assert!(!absent.is_dir(), "the node holds no working copy");

    let stateless = super::OxyProjectContext::new(manager_at(&absent).await, &host());
    let err = stateless
        .metric_tree_runner_system()
        .expect("system runner")
        .load_layer()
        .await
        .expect_err("there is no layer to read on this node");
    let err = err.to_string();
    assert!(
        !err.contains("No such file or directory"),
        "a node with no files must name the missing SCAN ROOT, not report the \
         workspace directory as an I/O fault — that reads as a broken workspace \
         and sent operators to audit YAML for two months: {err}"
    );

    let boundary = super::OxyProjectContext::new(manager_at(&absent).await, &host())
        .with_semantic_scan_path(scan.clone());
    let layer = boundary
        .metric_tree_runner_system()
        .expect("system runner")
        .load_layer()
        .await
        .expect("the compile-boundary scan is readable on any node");
    assert_eq!(
        layer.views.len(),
        1,
        "the layer must come from the scan root, not the absent working copy"
    );
}

/// Workspace health JUDGES a workspace; it does not serve it. So it reads
/// the promoted revision and nothing else.
///
/// The eval can land on a node that holds a working copy — a single
/// instance, or the factory doubling as the global-run node — and that
/// working copy holds whatever someone is editing in the IDE right now: a
/// half-written view, a branch mid-refactor. Falling back to it means an
/// uncommitted edit pages the on-call about a workspace whose promoted
/// revision, and therefore everything actually being served, is fine.
#[tokio::test]
async fn a_health_context_refuses_the_working_copy_it_could_have_read() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir_all(dir.path().join("semantics/views")).expect("dirs");
    // The IDE edit: on disk, on this node, and broken enough that a probe
    // against it would report the workspace unhealthy.
    std::fs::write(
        dir.path().join("semantics/views/orders.view.yml"),
        "name: orders\ndata_source: warehouse\ntable: orders\n",
    )
    .expect("view");

    let manager = manager_at(dir.path()).await;
    assert!(
        manager
            .config_manager
            .working_copy()
            .is_some_and(|wc| wc.root().is_dir()),
        "this node really does hold the files — that is the trap"
    );

    let health = super::OxyProjectContext::new(manager, &host()).requiring_compiled_semantic_scan();
    let err = health
        .metric_tree_runner_system()
        .expect("system runner")
        .load_layer()
        .await
        .expect_err("a health context must not read the working copy")
        .to_string();
    assert!(
        err.contains("not compiled"),
        "and it must say WHY it read nothing, so the alert names the promoted \
         revision rather than the model: {err}"
    );
}
