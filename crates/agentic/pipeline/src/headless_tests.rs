//! The headless eval on a node with no working copy — a serve or worker pod,
//! where Workspace Health runs its agent probe. No database, no LLM: every case
//! here settles at the agent load or at the refusal right after it.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::{HeadlessError, run_agentic_eval};
use crate::platform::{PlatformContext, ProjectContext};

const AGENT_REF: &str = "_analytics.agentic.yml";

/// A stateless replica: no checkout, and a compile boundary that serves
/// `compiled` for [`AGENT_REF`] and nothing for any other ref.
struct Replica {
    compiled: Option<&'static str>,
}

#[async_trait::async_trait]
impl ProjectContext for Replica {
    async fn resolve_agent(
        &self,
        agent_id: &str,
    ) -> Result<Option<String>, agentic_automation::WorkspaceReadError> {
        Ok((agent_id == AGENT_REF)
            .then_some(self.compiled)
            .flatten()
            .map(str::to_string))
    }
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
}

#[async_trait::async_trait]
impl crate::platform::ConnectorProvider for Replica {
    async fn get_connector(
        &self,
        name: &str,
    ) -> Result<Arc<dyn agentic_connector::DatabaseConnector>, String> {
        Err(format!("no connector {name}"))
    }
}

impl crate::platform::SemanticWorkspace for Replica {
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
impl crate::platform::WorkspaceHost for Replica {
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

fn replica(compiled: Option<&'static str>) -> Arc<dyn PlatformContext> {
    Arc::new(Replica { compiled })
}

/// THE case: the agent is in the compiled revision and there is no file to
/// read. The eval must load it from the revision and get as far as opening
/// its database, which the fake cannot, not fail for a missing file.
#[tokio::test]
async fn an_agent_in_the_compiled_revision_loads_without_a_working_copy() {
    let err = run_agentic_eval(
        replica(Some("databases:\n  - warehouse\n")),
        AGENT_REF,
        "How many orders?".into(),
    )
    .await
    .expect_err("the fake resolves no connector, so the run cannot build");

    let HeadlessError::Run(msg) = &err else {
        panic!("the agent was not loaded from the compiled revision: {err}");
    };
    assert!(msg.contains("couldn't connect to warehouse"), "{msg}");
}

/// The control: an agent the revision does not hold, on a node with nothing to
/// fall back to, still fails at the load — so the case above is not passing
/// because the load stopped being checked.
#[tokio::test]
async fn an_agent_the_revision_does_not_hold_fails_at_the_load() {
    let err = run_agentic_eval(replica(None), AGENT_REF, "q".into())
        .await
        .expect_err("nothing serves this agent");

    assert!(matches!(err, HeadlessError::Load(_)), "got {err:?}");
    assert!(
        err.to_string().contains(AGENT_REF),
        "names the agent: {err}"
    );
}

/// A ref that would walk out of the workspace root on the disk fallback — an
/// absolute path, a `..` — is refused before anything is read, the containment
/// `ConfigManager::resolve_file` gave the probe when it went through it.
#[tokio::test]
async fn a_ref_outside_the_workspace_is_refused_before_the_load() {
    for bad in [
        "../_analytics.agentic.yml",
        "/etc/_analytics.agentic.yml",
        "agents/../../x",
        "",
    ] {
        let err = run_agentic_eval(replica(Some("databases: []\n")), bad, "q".into())
            .await
            .expect_err("refused");
        assert!(matches!(err, HeadlessError::Load(_)), "{bad:?}: {err:?}");
        assert!(
            err.to_string().contains("inside the workspace"),
            "{bad:?}: {err}"
        );
    }
}

/// A definition the revision holds that does not parse is the agent being
/// broken, not the probe being unable to run: it must not come back as
/// `Load`, which the health probe reports as Degraded rather than Unhealthy.
#[tokio::test]
async fn a_definition_that_does_not_parse_is_not_a_load_failure() {
    let err = run_agentic_eval(
        replica(Some("databases: [unterminated")),
        AGENT_REF,
        "q".into(),
    )
    .await
    .expect_err("the definition does not parse");

    assert!(matches!(err, HeadlessError::Invalid(_)), "got {err:?}");
    assert!(err.to_string().contains("YAML parse error"), "{err}");
}

/// G5: Slack's streaming run takes a ref, and on a node with no files it reads
/// the agent from the compiled revision — the same load the eval does.
#[tokio::test]
async fn a_streaming_run_reads_its_agent_from_the_revision() {
    let (tx, _rx) = tokio::sync::mpsc::channel(8);
    let err = super::run_agentic_streaming(
        replica(Some("databases:\n  - warehouse\n")),
        AGENT_REF,
        "q".into(),
        tx,
    )
    .await
    .expect_err("the fake resolves no connector");
    assert!(err.contains("couldn't connect to warehouse"), "{err}");
}

/// A stored classic path (a Slack preference saved before retirement) names
/// no compiled agent: the run fails at the load, naming the ref, rather than
/// starting with some other agent.
#[tokio::test]
async fn a_streaming_run_of_a_classic_path_is_a_load_failure() {
    let (tx, _rx) = tokio::sync::mpsc::channel(8);
    let err = super::run_agentic_streaming(
        replica(Some("databases: []\n")),
        "agents/sales.agent.yml",
        "q".into(),
        tx,
    )
    .await
    .expect_err("no compiled agent has that path");
    assert!(err.contains("failed to load agentic config"), "{err}");
    assert!(err.contains("agents/sales.agent.yml"), "{err}");
}

/// G6: the librarian's one-turn answer reads its agent by ref from the
/// revision. The fake resolves no model, so getting that far is the proof
/// the definition loaded without a file.
#[tokio::test]
async fn a_one_turn_answer_reads_its_agent_from_the_revision() {
    let err = super::run_agentic_answer(
        replica(Some("instructions: be brief\n")),
        AGENT_REF,
        "q".into(),
    )
    .await
    .expect_err("the fake resolves no model");
    assert!(err.contains("no model configured"), "{err}");

    let err = super::run_agentic_answer(replica(None), AGENT_REF, "q".into())
        .await
        .expect_err("nothing serves this agent");
    assert!(err.contains("failed to load agentic config"), "{err}");
}
