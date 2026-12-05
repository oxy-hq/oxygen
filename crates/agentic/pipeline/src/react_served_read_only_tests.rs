//! React on a database whose own connector has no read-only path: the
//! platform's read-only connector (an `airhouse_managed` warehouse over a
//! credential Airhouse confirmed read-only) replaces it, on a production host
//! and on one holding writes.

use std::collections::HashMap;
use std::sync::Arc;

use agentic_analytics::config::AgentConfig;
use agentic_connector::DatabaseConnector;

use super::super::{ServeCheck, ServedInputs, cannot_serve, serves_react};
use super::{RUN_ID, fresh_pick, inputs};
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
/// read-only credential), and only that one is swapped: one it has none for
/// still keeps the agent on the FSM. The swap leaves read-only ones alone.
#[tokio::test]
async fn a_read_only_replacement_lets_react_serve_the_agent() {
    let config = AgentConfig::from_yaml("instructions: hi\n").unwrap();
    let inputs = ServedInputs {
        connectors: HashMap::from([(
            "wh".to_string(),
            Arc::new(NoBackstop) as Arc<dyn DatabaseConnector>,
        )]),
        ..inputs(ThinkingMode::Auto)
    };
    let served = |platform: &'static dyn crate::platform::PlatformContext| {
        let (config, inputs) = (&config, &inputs);
        async move {
            let check = ServeCheck {
                platform,
                config,
                inputs: inputs.clone(),
                base_dir: std::path::Path::new("."),
            };
            cannot_serve(check).await
        }
    };
    assert_eq!(
        served(&ReadOnlyFor {
            name: "wh",
            held: false
        })
        .await,
        None,
        "swapped, so served"
    );
    let why = served(&ReadOnlyFor {
        name: "other",
        held: false,
    })
    .await
    .expect("no replacement for wh");
    assert!(why.contains("wh"), "{why}");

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

/// A host holding writes (a preview-pinned request, a custom app's staging or
/// sandbox ask) that has a read-only connector for the managed Airhouse:
/// react serves the agent, and nothing is counted. One it has none for stays
/// on the FSM, counted `no_read_only_connection` (not `preview`, which is a
/// staff dry run's), with its kind.
#[tokio::test]
async fn a_held_host_serves_react_through_its_read_only_connector() {
    use crate::fsm_fallback::tests::capture;
    let (db, pick) = (
        sea_orm::DatabaseConnection::default(),
        fresh_pick(true, false, false).await,
    );
    let config = AgentConfig::from_yaml("instructions: hi\n").unwrap();
    let serve = |platform: &'static ReadOnlyFor| {
        let (db, config, pick) = (&db, &config, &pick);
        async move {
            use crate::platform::ProjectContext;
            assert!(platform.is_workspace_preview() && platform.preview_scope().is_none());
            let inputs = ServedInputs {
                connectors: HashMap::from([(
                    "wh".to_string(),
                    Arc::new(NoBackstop) as Arc<dyn DatabaseConnector>,
                )]),
                ..inputs(ThinkingMode::Auto)
            };
            let check = ServeCheck {
                platform,
                config,
                inputs,
                base_dir: std::path::Path::new("."),
            };
            serves_react(db, RUN_ID, pick, check).await.is_some()
        }
    };
    let (captured, _guard) = capture();
    assert!(
        serve(&ReadOnlyFor {
            name: "wh",
            held: true
        })
        .await,
        "the held read-only connector: react"
    );
    assert!(captured.events().is_empty(), "served on react: no count");
    assert!(
        !serve(&ReadOnlyFor {
            name: "other",
            held: true
        })
        .await,
        "no read-only path: fsm"
    );
    let event = captured.one();
    assert_eq!(event["reason"], "no_read_only_connection");
    assert_eq!(
        event["db_type"],
        NoBackstop.dialect().to_string().to_ascii_lowercase()
    );
}
