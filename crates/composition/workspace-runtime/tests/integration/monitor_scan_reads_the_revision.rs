//! A scheduled anomaly scan reads its semantic model from the promoted
//! revision, as it does its monitors.
//!
//! Poke House prod, 14 Nov to 29 Dec 2026: every scheduled scan failed with
//! `scanned=0 failed=8 persisted=0`. The scan runs on a worker, which holds no
//! workspace files. Its `.monitor.yml` came from the revision, but the model
//! came from the working copy, so each monitor failed on a directory that is
//! on another machine (#2865).
//!
//! Database-backed through [`common::fresh_db`], so it belongs to `db-per-test`.

use std::path::Path;
use std::sync::Arc;

use agentic_runtime::monitor_scan::MonitorScanPort;
use oxy_airlayer_compat::MetricTreeRunner;
use oxy_airlayer_compat::anomaly_store::AnomalyStore;
use oxy_airlayer_compat::monitoring::{MonitorConfigAt, MonitoringAdapters, ScanRequest};
use oxy_workspace_runtime::driver_ctx::DriverEnv;
use oxy_workspace_runtime::driver_ctx::worker_ctx::worker_project_ctx;
use oxy_workspace_runtime::preagg_context::NO_PREAGG;
use oxy_workspace_runtime::workspace_cache::new_workspace_context_cache;
use sea_orm::DatabaseConnection;
use uuid::Uuid;

use super::airway_compile_boundary::{compile_at, seed_workspace_at};
use super::worker_ctx_follows_promote::driver_host;

const MONITORS: &str = "monitors:\n  - measure: orders.count\n    time_dimension: orders.created_at\n    granularity: day\n";

/// Answers a scan with what it was given to read: the monitors' text, then the
/// names of the model's views.
struct ReportsWhatItReads;

#[async_trait::async_trait]
impl MonitoringAdapters<DatabaseConnection> for ReportsWhatItReads {
    fn anomaly_store(&self, db: Arc<DatabaseConnection>) -> Arc<dyn AnomalyStore> {
        crate::no_monitoring::adapters().anomaly_store(db)
    }

    async fn scan(
        &self,
        runner: Arc<dyn MetricTreeRunner>,
        _db: &DatabaseConnection,
        request: ScanRequest<'_>,
    ) -> Result<String, String> {
        let config = match request.config {
            MonitorConfigAt::File(path) => path.to_path_buf(),
            MonitorConfigAt::WorkspaceRoot(root) => root.join(".monitor.yml"),
        };
        let monitors = std::fs::read_to_string(config).map_err(|e| e.to_string())?;
        assert!(monitors.contains("orders.count"), "{monitors}");
        let layer = runner.load_layer().await.map_err(|e| e.to_string())?;
        let mut views: Vec<_> = layer.views.into_iter().map(|v| v.name).collect();
        views.sort();
        Ok(views.join(","))
    }
}

fn write_view(root: &Path, name: &str) {
    let views = root.join("semantics/views");
    std::fs::create_dir_all(&views).expect("views dir");
    let yaml = format!(
        "name: {name}\ndescription: {name}\ndatasource: warehouse\ntable: {name}\n\
         entities: []\ndimensions:\n  - name: created_at\n    type: datetime\n    \
         expr: created_at\nmeasures:\n  - name: count\n    type: count\n"
    );
    std::fs::write(views.join(format!("{name}.view.yml")), yaml).expect("view");
}

/// A workspace whose promoted revision has one view and one monitor on it.
async fn promoted() -> (DatabaseConnection, tempfile::TempDir, Uuid, Uuid) {
    let (db, url) = crate::common::fresh_db(crate::common::Schema::Central).await;
    // SAFETY: before any other env access; nextest gives each test a process.
    unsafe {
        std::env::set_var("OXY_DATABASE_URL", &url);
        std::env::remove_var("OXY_DATABASE_AUTH_MODE");
    }
    let dir = tempfile::tempdir().expect("workspace dir");
    std::fs::write(dir.path().join("config.yml"), "models: []\ndatabases: []\n").expect("config");
    std::fs::write(dir.path().join(".monitor.yml"), MONITORS).expect("monitors");
    write_view(dir.path(), "orders");
    let ws = seed_workspace_at(&db, dir.path()).await;
    let revision = compile_at(&db, ws, dir.path(), Some("r1-sha")).await;
    (db, dir, ws, revision)
}

/// One scheduled scan, on the context the background driver builds.
async fn scan(
    db: &DatabaseConnection,
    ws: Uuid,
    path: &Path,
    revision: Uuid,
) -> Result<String, String> {
    let host = driver_host(Arc::new(ReportsWhatItReads));
    let env = DriverEnv {
        db,
        preagg: &NO_PREAGG,
        host: &host,
    };
    let cache = new_workspace_context_cache();
    let ctx = worker_project_ctx(&cache, ws, &path.to_string_lossy(), Some(revision), env)
        .await
        .expect("a promoted workspace builds a context");
    ctx.run_monitor_scan(db, ws, "day").await
}

#[tokio::test]
async fn a_worker_without_the_files_scans_the_promoted_model() {
    let (db, dir, ws, revision) = promoted().await;
    let path = dir.path().to_path_buf();
    drop(dir);
    assert!(!path.exists(), "a worker holds no workspace files");

    assert_eq!(
        scan(&db, ws, &path, revision).await.as_deref(),
        Ok("orders")
    );
}

/// The node that holds the files must not mix the promoted monitors with a
/// model somebody is still editing.
#[tokio::test]
async fn a_node_with_the_files_scans_the_promoted_model_too() {
    let (db, dir, ws, revision) = promoted().await;
    write_view(dir.path(), "a_draft");

    assert_eq!(
        scan(&db, ws, dir.path(), revision).await.as_deref(),
        Ok("orders")
    );
}
