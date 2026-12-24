//! React on a database whose own connector has no read-only path: the
//! platform's read-only connector (an `airhouse_managed` warehouse over a
//! credential Airhouse confirmed read-only) replaces it, on a production host
//! and on one holding writes.

use std::collections::HashMap;
use std::sync::Arc;

use agentic_analytics::config::AgentConfig;
use agentic_connector::DatabaseConnector;

use super::super::{ServedInputs, build_served};
use super::inputs;
use crate::ThinkingMode;
use crate::react_run::tests::NoBackstop;

/// [`NoPlatform`] whose `read_only_connector` gives a read-only connector for
/// one database name, as the host does for an `airhouse_managed` database.
/// `held` is a host holding writes (a preview-pinned request, a staging ask):
/// a preview with no dry-run scope.
struct ReadOnlyFor {
    name: &'static str,
    held: bool,
}

#[async_trait::async_trait]
impl crate::platform::ProjectContext for ReadOnlyFor {
    async fn resolve_connector(&self, _: &str) -> Option<agentic_connector::ConnectorConfig> {
        None
    }
    async fn resolve_model(
        &self,
        _: Option<&str>,
        _: bool,
    ) -> Option<agentic_core::llm::ResolvedModelInfo> {
        None
    }
    async fn resolve_secret(&self, _: &str) -> Option<String> {
        None
    }
    async fn read_only_connector(&self, name: &str) -> Option<Arc<dyn DatabaseConnector>> {
        (name == self.name).then(|| Arc::new(crate::react_run::tests::Five) as _)
    }
    fn is_workspace_preview(&self) -> bool {
        self.held
    }
}

#[async_trait::async_trait]
impl crate::platform::ConnectorProvider for ReadOnlyFor {
    async fn get_connector(&self, name: &str) -> Result<Arc<dyn DatabaseConnector>, String> {
        Err(format!("no connector {name}"))
    }
}

impl crate::platform::SemanticWorkspace for ReadOnlyFor {
    /// No rollup tier: a test host runs no rebuild worker.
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
impl crate::platform::WorkspaceHost for ReadOnlyFor {
    fn workspace_path(&self) -> Option<&std::path::Path> {
        None
    }
    async fn get_integration(
        &self,
        name: &str,
    ) -> Result<agentic_core::workspace_host::IntegrationConfig, String> {
        Err(format!("no integration {name}"))
    }
    async fn list_automation_files(&self) -> Result<Vec<std::path::PathBuf>, String> {
        Ok(vec![])
    }
    async fn resolve_automation_yaml(&self, _: &str) -> Result<String, crate::WorkspaceReadError> {
        Err("unused".into())
    }
}

/// A database with no read-only path is served when the platform has a
/// read-only connector for it (an `airhouse_managed` warehouse over a
/// read-only credential), held writes or not, and only that one is swapped:
/// an agent on one it has none for is refused.
#[tokio::test]
async fn a_read_only_replacement_lets_react_serve_the_agent() {
    let config = AgentConfig::from_yaml("instructions: hi\n").unwrap();
    let db = sea_orm::DatabaseConnection::default();
    let inputs = ServedInputs {
        connectors: HashMap::from([(
            "wh".to_string(),
            Arc::new(NoBackstop) as Arc<dyn DatabaseConnector>,
        )]),
        ..inputs(ThinkingMode::Auto)
    };
    for held in [false, true] {
        let refused = |name: &'static str| {
            let (db, config, inputs) = (&db, &config, inputs.clone());
            async move {
                let host = ReadOnlyFor { name, held };
                let here = std::path::Path::new(".");
                build_served(&host, db, config, inputs, here).await.err()
            }
        };
        assert_eq!(refused("wh").await, None, "swapped, so served");
        let why = refused("other").await.expect("no replacement for wh");
        assert!(why.starts_with("This agent uses wh (BigQuery)."), "{why}");
    }

    let swapped = super::super::read_only_inputs(
        &ReadOnlyFor {
            name: "wh",
            held: false,
        },
        inputs.clone(),
    )
    .await;
    assert!(swapped.connectors["wh"].supports_read_only());
    assert!(
        !inputs.connectors["wh"].supports_read_only(),
        "the original is untouched"
    );
}
