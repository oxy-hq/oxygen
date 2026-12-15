//! A run's model clients ask the platform's call gate, as the run: a refusal
//! sends nothing to the provider, and a platform with no gate sends as before.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use agentic_core::llm::{
    ClientSpec, LlmCallGate, LlmCallSource, LlmCallUsage, LlmCaller, LlmError, LlmRecordError,
    LlmRefusal, LlmVendor,
};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::client;
use crate::platform::ProjectContext;

const WORKSPACE: uuid::Uuid = uuid::Uuid::from_u128(42);

/// Refuses (or admits) every call, and remembers who asked.
#[derive(Default)]
struct Gate {
    refuse: bool,
    asked: Mutex<Vec<LlmCaller>>,
}

#[async_trait::async_trait]
impl LlmCallGate for Gate {
    async fn admit(&self, caller: &LlmCaller) -> Result<(), LlmRefusal> {
        self.asked.lock().unwrap().push(caller.clone());
        if self.refuse {
            return Err(LlmRefusal::Suspended);
        }
        Ok(())
    }

    async fn record(&self, _: &LlmCaller, _: &LlmCallUsage) -> Result<(), LlmRecordError> {
        Ok(())
    }
}

/// A platform whose only answers that matter are its workspace and its gate.
struct Platform {
    gate: Option<Arc<Gate>>,
}

#[async_trait::async_trait]
impl ProjectContext for Platform {
    async fn resolve_connector(&self, _db: &str) -> Option<agentic_connector::ConnectorConfig> {
        None
    }
    async fn resolve_model(
        &self,
        _model_ref: Option<&str>,
        _explicit: bool,
    ) -> Option<agentic_core::llm::ResolvedModelInfo> {
        None
    }
    async fn resolve_secret(&self, _var: &str) -> Option<String> {
        None
    }
    fn workspace_id(&self) -> uuid::Uuid {
        WORKSPACE
    }
    fn llm_call_gate(&self) -> Option<Arc<dyn LlmCallGate>> {
        self.gate.clone().map(|g| g as Arc<dyn LlmCallGate>)
    }
}

#[async_trait::async_trait]
impl crate::platform::ConnectorProvider for Platform {
    async fn get_connector(
        &self,
        name: &str,
    ) -> Result<Arc<dyn agentic_connector::DatabaseConnector>, String> {
        Err(format!("no connector {name}"))
    }
}

impl crate::platform::SemanticWorkspace for Platform {
    fn rollup_manifests(
        &self,
    ) -> Option<std::sync::Arc<dyn oxy_airlayer_compat::query::RollupManifests>> {
        None
    }

    fn database_configs(&self) -> Vec<oxy_airlayer_compat::DatabaseConfig> {
        vec![]
    }
}

#[async_trait::async_trait]
impl crate::platform::WorkspaceHost for Platform {
    fn workspace_path(&self) -> Option<&Path> {
        None
    }
    async fn get_integration(
        &self,
        name: &str,
    ) -> Result<agentic_core::workspace_host::IntegrationConfig, String> {
        Err(format!("no integration {name}"))
    }
    async fn list_automation_files(&self) -> Result<Vec<PathBuf>, String> {
        Ok(vec![])
    }
    async fn resolve_automation_yaml(&self, _r: &str) -> Result<String, crate::WorkspaceReadError> {
        Err("unused".into())
    }
}

/// An OpenAI-compatible model at `server`, which answers every request 500.
fn spec(server: &MockServer) -> ClientSpec {
    ClientSpec {
        vendor: LlmVendor::OpenAiCompat,
        api_key: "k".into(),
        model: "m".into(),
        base_url: Some(server.uri()),
        azure_deployment_id: None,
        azure_api_version: None,
        headers: None,
        advisor: None,
    }
}

async fn provider() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(wiremock::matchers::any())
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    server
}

async fn requests(server: &MockServer) -> usize {
    server.received_requests().await.unwrap_or_default().len()
}

#[tokio::test]
async fn a_stopped_org_refuses_the_call_before_it_reaches_the_provider() {
    let server = provider().await;
    let gate = Arc::new(Gate {
        refuse: true,
        ..Gate::default()
    });
    let platform = Platform {
        gate: Some(gate.clone()),
    };

    let err = client(&platform, &spec(&server))
        .complete("s", "u")
        .await
        .expect_err("refused");

    assert!(
        matches!(err, LlmError::Refused(LlmRefusal::Suspended)),
        "{err:?}"
    );
    assert_eq!(requests(&server).await, 0, "nothing was sent");
    assert_eq!(
        *gate.asked.lock().unwrap(),
        vec![LlmCaller {
            workspace_id: WORKSPACE,
            source: LlmCallSource::AgentRun,
        }],
        "asked once, as the platform's workspace's run"
    );
}

#[tokio::test]
async fn an_admitted_call_and_an_ungated_one_both_reach_the_provider() {
    let server = provider().await;
    let gate = Arc::new(Gate::default());
    let gated = Platform {
        gate: Some(gate.clone()),
    };
    let err = client(&gated, &spec(&server))
        .complete("s", "u")
        .await
        .expect_err("the provider answers 500");
    assert!(!matches!(err, LlmError::Refused(_)), "{err:?}");
    let after_gated = requests(&server).await;
    assert!(after_gated > 0, "the admitted call was sent");
    assert_eq!(gate.asked.lock().unwrap().len(), 1);

    let ungated = Platform { gate: None };
    let err = client(&ungated, &spec(&server))
        .complete("s", "u")
        .await
        .expect_err("the provider answers 500");
    assert!(!matches!(err, LlmError::Refused(_)), "{err:?}");
    assert!(requests(&server).await > after_gated, "sent as before");
}
