//! `observed`: a served react run gets the platform's metric sink, as the
//! FSM's served run gets it in `PipelineParams`, and a platform without one
//! leaves the run unattached. The records themselves are
//! `agentic_analytics::react::usage_tests`'.

use std::sync::Arc;

use agentic_analytics::{AnalyticsMetricSink, SharedMetricSink};
use agentic_connector::DatabaseConnector;

use super::{RunOwner, observed};
use crate::react_run::tests::{NoPlatform, react_run};

/// Drops every record; only whether it was handed out matters here.
#[derive(Debug)]
struct Discard;

impl AnalyticsMetricSink for Discard {
    fn record_analytics_query(&self, _: &str, _: &str, _: &[String], _: &[String], _: &str) {}
}

/// [`NoPlatform`] with a metric sink, as a host with an observability store.
struct WithSink;

#[async_trait::async_trait]
impl crate::platform::ProjectContext for WithSink {
    async fn resolve_connector(&self, _: &str) -> Option<agentic_connector::ConnectorConfig> {
        None
    }
    async fn resolve_model(
        &self,
        _: Option<&str>,
        _: bool,
    ) -> Option<agentic_analytics::config::ResolvedModelInfo> {
        None
    }
    async fn resolve_secret(&self, _: &str) -> Option<String> {
        None
    }
    fn metric_sink(&self) -> Option<SharedMetricSink> {
        Some(Arc::new(Discard))
    }
}

#[async_trait::async_trait]
impl crate::platform::ConnectorProvider for WithSink {
    async fn get_connector(&self, name: &str) -> Result<Arc<dyn DatabaseConnector>, String> {
        Err(format!("no connector {name}"))
    }
}

impl crate::platform::SemanticWorkspace for WithSink {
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
impl crate::platform::WorkspaceHost for WithSink {
    fn workspace_path(&self) -> Option<&std::path::Path> {
        None
    }
    async fn get_integration(
        &self,
        name: &str,
    ) -> Result<agentic_automation::workspace::IntegrationConfig, String> {
        Err(format!("no integration {name}"))
    }
    async fn list_automation_files(&self) -> Result<Vec<std::path::PathBuf>, String> {
        Ok(vec![])
    }
    async fn resolve_automation_yaml(&self, _: &str) -> Result<String, crate::WorkspaceReadError> {
        Err("unused".into())
    }
}

fn owner() -> RunOwner {
    RunOwner {
        agent_id: "agents/sales.agentic.yml".into(),
        workspace_id: uuid::Uuid::new_v4(),
    }
}

#[test]
fn a_served_run_gets_the_platform_sink() {
    let dir = tempfile::tempdir().unwrap();
    let built = Ok(react_run(Vec::new(), dir.path()));
    // Built as every react host builds it: nothing attached yet, so a
    // headless run, which is never observed, records nothing.
    let unattached = built.as_ref().unwrap().analytics.usage.is_attached();
    assert!(!unattached);
    let run = observed(&WithSink, built, &owner(), "q").unwrap();
    assert!(run.analytics.usage.is_attached());
}

#[test]
fn a_platform_without_a_sink_attaches_none() {
    let dir = tempfile::tempdir().unwrap();
    let built = Ok(react_run(Vec::new(), dir.path()));
    let run = observed(&NoPlatform, built, &owner(), "q").unwrap();
    assert!(!run.analytics.usage.is_attached());
}

/// A failed build stays the same failure: the served path writes its one
/// `error` row from it.
#[test]
fn a_failed_build_passes_through() {
    let built = Err("no databases".to_string());
    let out = observed(&WithSink, built, &owner(), "q");
    assert_eq!(out.err().as_deref(), Some("no databases"));
}
