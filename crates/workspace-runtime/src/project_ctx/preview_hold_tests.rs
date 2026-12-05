//! A context built for a workspace-preview request holds every write, and
//! keeps holding after the request's task is gone; a production context is
//! unchanged.

use agentic_connector::ConnectorProvider;
use agentic_pipeline::platform::ProjectContext;
use agentic_runtime::step_review::HttpReview;
use agentic_runtime::workspace_host::WorkspaceHost;
use oxy_config_loader::adapters::workspace::builder::WorkspaceBuilder;
use oxy_config_loader::adapters::workspace::manager::WorkspaceManager;
use oxy_config_loader::config::WorkingCopy;
use oxy_test_utils::fixtures::TestFixture;

use super::OxyProjectContext;
use agentic_connector::write_hold;

/// A ClickHouse on the discard port: a statement that is sent fails to
/// connect, one that is held never tries.
const CONFIG: &str = "models: []\ndatabases:\n  - name: warehouse\n    type: clickhouse\n    host: http://127.0.0.1:9\n";

async fn manager(fixture: &TestFixture) -> WorkspaceManager<WorkingCopy> {
    fixture
        .create_file("config.yml", CONFIG)
        .expect("write config.yml");
    WorkspaceBuilder::new(uuid::Uuid::new_v4())
        .with_working_copy(
            fixture.path(),
            None,
            oxy_config_loader::config::OnMissing::Fail,
        )
        .await
        .expect("config builder")
        .build()
        .await
        .expect("workspace manager")
}

async fn refusal(ctx: &OxyProjectContext) -> String {
    let conn = ctx
        .resolve_pre_built_connector("warehouse")
        .await
        .expect("every database is pre-built, held");
    conn.execute_query("DELETE FROM orders WHERE 1", 1)
        .await
        .expect_err("a write is refused")
        .to_string()
}

#[tokio::test]
async fn a_context_built_for_a_preview_request_holds_every_write() {
    let fixture = TestFixture::new().expect("tempdir");
    let wm = manager(&fixture).await;
    // Built inside the request, used outside it — as the spawned task that
    // drives a chat run uses it.
    let ctx =
        write_hold::scope(async { OxyProjectContext::new(wm, &crate::test_support::host()) }).await;
    assert!(!write_hold::active());
    assert!(ctx.holds_writes());
    assert!(
        ctx.is_workspace_preview(),
        "no runner, no bridges, no Airway"
    );

    assert!(
        ctx.resolve_connector("warehouse").await.is_none(),
        "no bare config: the pipeline would build it unwrapped"
    );
    let err = refusal(&ctx).await;
    assert!(
        err.contains("`warehouse` cannot be written in a workspace preview"),
        "{err}"
    );
    let step = ConnectorProvider::get_connector(&ctx, "warehouse")
        .await
        .expect("a step's connector");
    let err = step
        .execute_query("INSERT INTO t SELECT 1", 1)
        .await
        .expect_err("a step's write is refused")
        .to_string();
    assert!(err.contains("cannot be written"), "{err}");

    assert!(matches!(
        ctx.review_http("POST", "https://hooks.example.test").await,
        HttpReview::Hold { .. }
    ));
    assert_eq!(
        ctx.review_http("GET", "https://api.example.test").await,
        HttpReview::Proceed
    );
    assert!(ctx.store_secret("TOKEN", "v").await.is_err());
    assert!(ctx.persist_secret("TOKEN", "v").await.is_err());
    assert!(
        ctx.resolve_pipeline_destination("warehouse", "raw_orders")
            .await
            .is_none()
    );
    assert!(ctx.anomaly_store().is_none());
    assert!(ctx.as_monitor_scan_port().is_none());
    assert!(ctx.compile_dispatcher().is_none());
    assert!(ctx.metric_tree_runner_system().is_none());
}

#[tokio::test]
async fn a_production_context_is_unchanged() {
    let fixture = TestFixture::new().expect("tempdir");
    let ctx = OxyProjectContext::new(manager(&fixture).await, &crate::test_support::host());
    assert!(!ctx.holds_writes());
    assert!(!ctx.is_workspace_preview());
    assert!(ctx.resolve_connector("warehouse").await.is_some());
    assert!(
        ctx.resolve_pre_built_connector("warehouse").await.is_none(),
        "pre-built stays Airhouse-only"
    );
    assert_eq!(
        ctx.review_http("POST", "https://hooks.example.test").await,
        HttpReview::Proceed
    );
    assert!(ctx.as_monitor_scan_port().is_some());
}

/// Stands in for the Airhouse connection a read-only credential opens: it
/// records every SQL call that reaches it, so a held one shows nothing sent.
struct AirhouseWire(std::sync::Mutex<Vec<String>>);

#[async_trait::async_trait]
impl agentic_connector::DatabaseConnector for AirhouseWire {
    fn dialect(&self) -> agentic_connector::SqlDialect {
        agentic_connector::SqlDialect::DuckDb
    }
    async fn execute_query(
        &self,
        sql: &str,
        _: u64,
    ) -> Result<agentic_connector::ExecutionResult, agentic_connector::ConnectorError> {
        self.0.lock().unwrap().push(sql.to_string());
        Ok(agentic_connector::ExecutionResult::empty())
    }
}

/// What `read_only_connector` hands react for an `airhouse_managed`
/// database, through the same decision (`read_only_from`), with the mint
/// replaced: it returns the confirmed Airhouse connection over a recorder
/// instead of minting a credential, which needs a live Airhouse.
async fn read_only_airhouse(
    ctx: &OxyProjectContext,
) -> (
    std::sync::Arc<AirhouseWire>,
    std::sync::Arc<dyn agentic_connector::DatabaseConnector>,
) {
    let wire = std::sync::Arc::new(AirhouseWire(Default::default()));
    let confirmed = crate::read_only_airhouse::ReadOnlyAirhouse::confirmed(wire.clone());
    let minted: std::sync::Arc<dyn agentic_connector::DatabaseConnector> =
        std::sync::Arc::new(confirmed);
    let conn = ctx
        .read_only_from("airhouse", move || async move { Some(minted) })
        .await
        .expect("a minted read-only Airhouse is handed to react, held or not");
    (wire, conn)
}

/// Held, the managed Airhouse keeps its read-only path, so react serves its
/// agent: a read is sent on the read-only credential, and a write is refused
/// by the hold before anything is sent, as the FSM's held connector refuses
/// it. A database that is not `airhouse_managed` gets none here: a held
/// ClickHouse keeps its own read-only path through `resolve_pre_built_connector`.
#[tokio::test]
async fn a_held_context_hands_react_the_read_only_airhouse_held() {
    use agentic_connector::write_hold::connector::HELD_CODE;
    let fixture = TestFixture::new().expect("tempdir");
    let wm = manager(&fixture).await;
    let ctx =
        write_hold::scope(async { OxyProjectContext::new(wm, &crate::test_support::host()) }).await;
    assert!(ctx.holds_writes());
    assert!(ctx.read_only_connector("warehouse").await.is_none());
    assert!(
        ctx.read_only_from("warehouse", || async { None })
            .await
            .is_none(),
        "nothing minted (not airhouse_managed): nothing handed out"
    );

    let (wire, conn) = read_only_airhouse(&ctx).await;
    assert!(conn.supports_read_only(), "react can serve it");
    conn.read_only_ready().await.expect("ready");
    for write in [
        "DELETE FROM orders WHERE 1 = 1",
        "CREATE TABLE t AS SELECT 1",
        "SELECT 1; DROP TABLE orders",
    ] {
        match conn.execute_query_read_only(write, 10).await {
            Err(agentic_connector::ConnectorError::QueryFailed(d)) => {
                assert_eq!(d.code.as_deref(), Some(HELD_CODE), "{write}: {}", d.message)
            }
            Err(e) => panic!("`{write}` must be held, got {e}"),
            Ok(_) => panic!("`{write}` must be held, and it ran"),
        }
    }
    assert!(conn.begin_transaction().await.is_err(), "no transaction");
    assert!(wire.0.lock().unwrap().is_empty(), "nothing was sent");

    conn.execute_query_read_only("SELECT count(*) FROM orders", 10)
        .await
        .expect("a read is sent");
    assert_eq!(
        *wire.0.lock().unwrap(),
        ["SELECT count(*) FROM orders"],
        "on the read-only credential"
    );
}

/// Off a held request the read-only Airhouse is handed out as before, with
/// no hold around it: the credential Airhouse enforces is the guard there.
#[tokio::test]
async fn a_production_context_hands_the_read_only_airhouse_unwrapped() {
    let fixture = TestFixture::new().expect("tempdir");
    let ctx = OxyProjectContext::new(manager(&fixture).await, &crate::test_support::host());
    let (wire, conn) = read_only_airhouse(&ctx).await;
    assert!(conn.supports_read_only());
    // A write reaches the connection, where Airhouse refuses it.
    let _ = conn
        .execute_query_read_only("DELETE FROM orders WHERE 1 = 1", 10)
        .await;
    assert_eq!(*wire.0.lock().unwrap(), ["DELETE FROM orders WHERE 1 = 1"]);
}
