use agentic_core::delegation::TaskSpec;
use agentic_core::pipeline_task::{PIPELINE_CONTROL_KIND, PIPELINE_RETRY_MARKER};
use serde_json::json;

use migration::MigratorTrait as _;

use super::*;

fn payload() -> serde_json::Value {
    json!({
        "app_id": "6f1c2b9e-1d3a-4c5e-8f00-0a1b2c3d4e5f",
        "env": "production",
        "pipeline": "github",
        "action": "reset",
        "request_id": "a0a1a2a3-b4b5-4c6c-9d7d-e8e9f0f1f2f3",
    })
}

#[test]
fn a_control_payload_reads_and_anything_else_says_why() {
    let task = read_control_task(&TaskSpec::Custom {
        kind: PIPELINE_CONTROL_KIND.into(),
        payload: payload(),
    })
    .unwrap();
    assert_eq!(task.action, PipelineControlAction::Reset);
    let mut bad = payload();
    bad.as_object_mut().unwrap().remove("request_id");
    let err = read_control_task(&TaskSpec::Custom {
        kind: PIPELINE_CONTROL_KIND.into(),
        payload: bad,
    })
    .unwrap_err();
    assert!(err.contains("does not parse"), "{err}");
    let err = read_control_task(&TaskSpec::Custom {
        kind: "pipeline_page".into(),
        payload: payload(),
    })
    .unwrap_err();
    assert!(err.contains("`pipeline_page`"), "{err}");
}

/// A fence or drop failure is retried; a refusal is not, and both are capped.
#[test]
fn only_a_retryable_failure_carries_the_marker() {
    let retried = ControlFailure::retry("fence_raise", "Transaction conflict").text();
    assert!(retried.starts_with(PIPELINE_RETRY_MARKER), "{retried}");
    let refused = ControlFailure::refuse("unknown_resource", "x".repeat(1000));
    assert!(!refused.text().starts_with(PIPELINE_RETRY_MARKER));
    assert_eq!(refused.message.chars().count(), 300);
}

// ── carry_out over a fake fence and a real Postgres ──────────────────────

/// A fence that writes `ahead` when it is higher than the asked epoch (a
/// fence an earlier, lost task already raised), and records what it dropped.
struct FakeFence {
    ahead: i64,
    dropped: std::sync::Mutex<Vec<String>>,
}

#[async_trait]
impl PipelineFence for FakeFence {
    async fn raise(
        &self,
        _pipeline: &str,
        raises: &[agentic_airway::pages::fence::FenceRaise],
        _clear_ledger: bool,
    ) -> Result<std::collections::BTreeMap<String, i64>, String> {
        Ok(raises
            .iter()
            .map(|r| (r.resource.clone(), r.epoch.max(self.ahead)))
            .collect())
    }

    async fn drop_tables(&self, tables: &[String]) -> Result<(), String> {
        self.dropped.lock().unwrap().extend_from_slice(tables);
        Ok(())
    }
}

/// The runtime's tables, then Airway's (the state rows), under the shared
/// migration lock.
async fn control_db() -> Option<DatabaseConnection> {
    let db = crate::drivers::test_support::test_db().await?;
    let url = oxy_test_utils::db::database_url()?;
    let lock =
        oxy_test_utils::db::AdvisoryLock::acquire(&url, oxy_test_utils::db::MIGRATION_LOCK_KEY)
            .await;
    agentic_airway::extension::AirwayMigrator::up(&db, None)
        .await
        .expect("airway migrations");
    lock.release().await;
    Some(db)
}

fn resolved(workspace_id: uuid::Uuid) -> ResolvedPipeline {
    ResolvedPipeline {
        workspace_id,
        app_slug: "acme".into(),
        environment: oxy_surface_core::custom_app_environment::AppEnvironment::Production,
        spec: serde_json::from_value(json!({
            "source": "pull-github",
            "resources": { "issues": { "disposition": "merge", "primaryKey": ["id"] } }
        }))
        .unwrap(),
        source_function: "pull-github".into(),
        source_timeout: std::time::Duration::from_secs(300),
    }
}

/// A reset writes the epoch the fence returned, adopting a fence already
/// ahead of Postgres; drops nothing when nothing was loaded; supersedes the
/// live run; and a second delivery of the same task finds the request done.
#[tokio::test(flavor = "multi_thread")]
async fn a_reset_writes_the_fences_epoch_and_runs_once() {
    use agentic_runtime::pipeline_control_store::{
        ControlStart, NewControl, read_control, start_control_run,
    };
    use agentic_runtime::pipeline_run_store::{NewRun, RunStart, start_incremental_run};
    use oxy_airconductor::task_queue::DurableTaskQueue;
    let Some(db) = control_db().await else {
        eprintln!("skipping: no DB available");
        return;
    };
    let (workspace_id, app_id) = (uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
    let resources = vec!["issues".to_string()];
    let new_run = NewRun {
        workspace_id,
        app_id,
        environment: "production",
        pipeline: "github",
        trigger: "manual",
        resources: &resources,
        source_function: "pull-github",
    };
    let RunStart::Created(live) = start_incremental_run(&db, &DurableTaskQueue, new_run)
        .await
        .unwrap()
    else {
        panic!("a new run");
    };
    let new = NewControl {
        workspace_id,
        app_id,
        environment: "production",
        pipeline: "github",
        action: PipelineControlAction::Reset,
        trigger: "manual",
        resources: &resources,
        cursor: None,
        source_function: "pull-github",
    };
    let ControlStart::Queued(id) = start_control_run(&db, &DurableTaskQueue, new)
        .await
        .unwrap()
    else {
        panic!("queued");
    };
    let request = read_control(&db, id).await.unwrap().unwrap();
    let fence = FakeFence {
        ahead: 4,
        dropped: std::sync::Mutex::default(),
    };
    let resolved = resolved(workspace_id);
    let code = carry_out(
        &db,
        &request,
        &resolved,
        &fence,
        PipelineControlAction::Reset,
    )
    .await
    .map_err(|f| f.text())
    .unwrap();
    assert_eq!(code, "reset");
    let pref = PipelineRef::new(app_id, "production", "github");
    let row = agentic_airway::pages::state::load_resource(&db, workspace_id, &pref, "issues")
        .await
        .unwrap();
    assert_eq!(row.epoch, 4, "the fence's epoch, ahead of Postgres's 1");
    assert!(
        fence.dropped.lock().unwrap().is_empty(),
        "no state row: nothing was loaded, so nothing is dropped"
    );
    let run = agentic_runtime::pipeline_run_store::read_run(&db, live)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(run.status, "superseded");

    let again = carry_out(
        &db,
        &request,
        &resolved,
        &fence,
        PipelineControlAction::Reset,
    )
    .await
    .map_err(|f| f.text())
    .unwrap();
    assert_eq!(again, "already_done");
}
