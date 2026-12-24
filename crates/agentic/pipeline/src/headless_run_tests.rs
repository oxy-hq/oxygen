//! Headless runs through the real entry points with a scripted engine, so no
//! test calls a model: Slack and the Workspace Health probe, which have no
//! person to ask, and the eval harness, which grades a run that asked.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use agentic_analytics::{AnalyticsEvent, QuerySource};
use agentic_connector::DatabaseConnector;
use agentic_core::events::Event;
use agentic_core::react::{Decision, Engine, EngineError, EventSink, Transcript};
use agentic_core::tools::ToolDef;
use serde_json::json;

use super::{
    EvalMemory, HeadlessError, run_agentic_eval, run_agentic_streaming,
    run_agentic_streaming_with_states,
};
use crate::platform::PlatformContext;
use crate::react_run::tests::{Five, NoBackstop, call, turn};

const AGENT_REF: &str = "_analytics.agentic.yml";
const AGENT: &str = "databases:\n  - wh\n";
/// What each built engine was offered, one entry per model turn.
type Offered = Arc<Mutex<Vec<Vec<String>>>>;

/// Answers with its script, recording the tools it was offered each turn.
/// Past its script it fails as a model outage does.
struct Recording {
    script: Arc<Mutex<VecDeque<Decision>>>,
    offered: Offered,
}

#[async_trait::async_trait]
impl Engine for Recording {
    async fn decide(
        &self,
        _: &Transcript,
        tools: &[ToolDef],
        _: &EventSink,
    ) -> Result<Decision, EngineError> {
        let names = tools.iter().map(|t| t.name.to_string()).collect();
        self.offered.lock().unwrap().push(names);
        let next = self.script.lock().unwrap().pop_front();
        next.ok_or_else(|| EngineError::Fatal("model down".into()))
    }
}

/// One org's workspace: the connector its read-only path gives a run, and the
/// engine any react build gets.
struct Org {
    /// The agent's definition at [`AGENT_REF`].
    agent: &'static str,
    read_only: Option<Arc<dyn DatabaseConnector>>,
    script: Arc<Mutex<VecDeque<Decision>>>,
    offered: Offered,
    /// How many react builds asked for an engine.
    built: Arc<Mutex<usize>>,
    dir: tempfile::TempDir,
}

impl Org {
    fn new(read_only: Option<Arc<dyn DatabaseConnector>>) -> Self {
        Self {
            agent: AGENT,
            read_only,
            script: Arc::default(),
            offered: Arc::default(),
            built: Arc::default(),
            dir: tempfile::tempdir().unwrap(),
        }
    }

    fn with_agent(mut self, agent: &'static str) -> Self {
        self.agent = agent;
        self
    }

    fn scripted(self, script: Vec<Decision>) -> Self {
        *self.script.lock().unwrap() = script.into();
        self
    }

    fn builds(&self) -> usize {
        *self.built.lock().unwrap()
    }

    fn offered(&self) -> Vec<Vec<String>> {
        self.offered.lock().unwrap().clone()
    }
}

#[async_trait::async_trait]
impl crate::platform::ProjectContext for Org {
    async fn resolve_agent(
        &self,
        agent_id: &str,
    ) -> Result<Option<String>, agentic_automation::WorkspaceReadError> {
        Ok((agent_id == AGENT_REF).then(|| self.agent.to_string()))
    }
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
    async fn read_only_connector(&self, _: &str) -> Option<Arc<dyn DatabaseConnector>> {
        self.read_only.clone()
    }
    fn react_engine(&self) -> Option<Box<dyn Engine>> {
        *self.built.lock().unwrap() += 1;
        Some(Box::new(Recording {
            script: self.script.clone(),
            offered: self.offered.clone(),
        }))
    }
}

#[async_trait::async_trait]
impl crate::platform::ConnectorProvider for Org {
    async fn get_connector(&self, name: &str) -> Result<Arc<dyn DatabaseConnector>, String> {
        Err(format!("no connector {name}"))
    }
}

impl crate::platform::SemanticWorkspace for Org {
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
impl crate::platform::WorkspaceHost for Org {
    fn workspace_path(&self) -> Option<&Path> {
        Some(self.dir.path())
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
    async fn resolve_automation_yaml(&self, _: &str) -> Result<String, crate::WorkspaceReadError> {
        Err("unused".into())
    }
}

fn five() -> Option<Arc<dyn DatabaseConnector>> {
    Some(Arc::new(Five))
}

/// A stray `ask_user` (no such tool on this run), a query, the answer.
fn answers_five() -> Vec<Decision> {
    vec![
        call("ask_user", json!({"question": "Which year?"})),
        call("query", json!({"sql": "select 5 as n"})),
        Decision::Reply(turn("5 {{result:r1|primary}}", vec![])),
    ]
}

/// The probe's verdict reads only the result. The run offers no `ask_user`
/// (a stray call is an unknown tool and the run goes on) and no memory tools.
#[tokio::test]
async fn the_probe_answers_on_react_with_no_ask_user_and_no_memory() {
    let org = Arc::new(Org::new(five()).scripted(answers_five()));
    let platform: Arc<dyn PlatformContext> = org.clone();
    let answer = run_agentic_eval(platform, AGENT_REF, "How many?".into()).await;
    assert_eq!(answer.unwrap(), "5");
    assert_eq!(org.builds(), 1);
    let offered = org.offered();
    assert!(!offered.is_empty());
    for tools in &offered {
        assert!(tools.contains(&"query".to_string()), "{tools:?}");
        for absent in ["ask_user", "remember", "forget"] {
            assert!(!tools.contains(&absent.to_string()), "{absent}: {tools:?}");
        }
    }
}

/// A run that fails is a run error, which the probe reports Broken; it never
/// parks on a question.
#[tokio::test]
async fn a_failed_react_probe_is_a_run_error() {
    let org = Arc::new(Org::new(five()));
    let platform: Arc<dyn PlatformContext> = org.clone();
    let err = run_agentic_eval(platform, AGENT_REF, "q".into()).await;
    assert!(matches!(err, Err(HeadlessError::Run(_))), "{err:?}");
    assert_eq!(org.builds(), 1);
}

/// React cannot serve the agent (its database has no read-only
/// path): the probe reports the reason, which Workspace Health shows as
/// Broken, and no model is built.
#[tokio::test]
async fn the_health_probe_reports_a_refusal() {
    let no_backstop: Arc<dyn DatabaseConnector> = Arc::new(NoBackstop);
    let org = Arc::new(Org::new(Some(no_backstop)).scripted(answers_five()));
    let platform: Arc<dyn PlatformContext> = org.clone();
    let err = run_agentic_eval(platform, AGENT_REF, "q".into()).await;
    let Err(HeadlessError::Run(msg)) = err else {
        panic!("expected the refusal: {err:?}");
    };
    assert!(msg.starts_with("This agent uses wh (BigQuery)."), "{msg}");
    assert_eq!(org.builds(), 0);
}

/// Slack's entry: the answer comes back stripped, and the rows Slack renders
/// from arrive as events (the SQL artifact reads
/// `query_executed` and its source).
#[tokio::test]
async fn slack_answers_on_react_and_gets_the_query_event() {
    let org = Arc::new(Org::new(five()).scripted(answers_five()));
    let platform: Arc<dyn PlatformContext> = org.clone();
    let (tx, mut rx) = tokio::sync::mpsc::channel(256);
    let answer = run_agentic_streaming(platform, AGENT_REF, "q".into(), tx).await;
    assert_eq!(answer.unwrap(), "5");
    let mut events = Vec::new();
    while let Ok(ev) = rx.try_recv() {
        events.push(ev);
    }
    assert!(events.iter().any(|e| matches!(
        e,
        Event::Domain(AnalyticsEvent::QueryExecuted {
            success: true,
            source: QuerySource::Llm,
            ..
        })
    )));
    let offered = org.offered();
    assert!(offered.iter().all(|t| !t.contains(&"ask_user".to_string())));
}

// ── the eval harness (`oxy test`, the eval route) ─────────────────────────

/// A query, then the answer: no `ask_user`, which the harness's run offers
/// and which would suspend it.
fn queries_five() -> Vec<Decision> {
    vec![
        call("query", json!({"sql": "select 5 as n"})),
        Decision::Reply(turn("5 {{result:r1|primary}}", vec![])),
    ]
}

/// One harness run on `org`: its result, every event its sink received, and
/// the runtime those events say was selected.
async fn harness(org: Arc<Org>) -> (Result<String, String>, Vec<String>) {
    let (tx, mut rx) = tokio::sync::mpsc::channel(256);
    let platform: Arc<dyn PlatformContext> = org;
    let memory = EvalMemory::default();
    let result =
        run_agentic_streaming_with_states(platform, AGENT_REF, "q".into(), tx, &memory).await;
    let mut selected = Vec::new();
    // The pump owns the sink, so this ends once it has forwarded everything.
    while let Some(ev) = rx.recv().await {
        if let Event::Domain(AnalyticsEvent::RuntimeSelected { runtime }) = ev {
            selected.push(runtime);
        }
    }
    (result, selected)
}

/// The harness answers on react whatever the agent's `runtime:` key says, keeps
/// `ask_user`, and says `react`.
#[tokio::test]
async fn the_harness_runs_every_agent_on_react() {
    for key in ["", "runtime: react\n", "runtime: fsm\n"] {
        let agent = Box::leak(format!("databases:\n  - wh\n{key}").into_boxed_str());
        let org = Org::new(five()).with_agent(agent);
        let org = Arc::new(org.scripted(queries_five()));
        let (answer, selected) = harness(org.clone()).await;
        assert_eq!(answer.unwrap(), "5", "{key}");
        assert_eq!(selected, vec!["react"], "{key}");
        assert_eq!(org.builds(), 1, "{key}");
        assert!(org.offered()[0].contains(&"ask_user".to_string()));
    }
}

/// A refusal is the harness's error, with no run.
#[tokio::test]
async fn the_harness_reports_a_refusal_as_an_error() {
    let no_backstop: Arc<dyn DatabaseConnector> = Arc::new(NoBackstop);
    let org = Arc::new(Org::new(Some(no_backstop)));
    let (result, selected) = harness(org.clone()).await;
    let msg = result.unwrap_err();
    assert!(msg.starts_with("This agent uses wh (BigQuery)."), "{msg}");
    assert!(selected.is_empty(), "nothing ran: {selected:?}");
    assert_eq!(org.builds(), 0);
}

/// A brief agent (`instructions:` only) whose one model call goes to `uri`.
fn brief_agent(uri: &str) -> &'static str {
    let yaml = format!(
        "llm:\n  vendor: openai_compat\n  model: m\n  api_key: k\n  base_url: {uri}\n\
         instructions: Write one sentence.\n"
    );
    Box::leak(yaml.into_boxed_str())
}

/// An OpenAI-compatible model that answers `one sentence`.
async fn brief_model() -> wiremock::MockServer {
    let body = concat!(
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"one sentence\"},",
        "\"finish_reason\":\"stop\"}]}\n\n",
        "data: [DONE]\n\n",
    );
    let server = wiremock::MockServer::start().await;
    wiremock::Mock::given(wiremock::matchers::any())
        .respond_with(wiremock::ResponseTemplate::new(200).set_body_raw(body, "text/event-stream"))
        .mount(&server)
        .await;
    server
}

/// A brief agent answers with its one model call and builds no react run.
#[tokio::test]
async fn a_headless_brief_agent_answers_with_one_call() {
    let server = brief_model().await;
    let org = Arc::new(Org::new(None).with_agent(brief_agent(&server.uri())));
    let platform: Arc<dyn PlatformContext> = org.clone();
    let answer = run_agentic_eval(platform, AGENT_REF, "q".into()).await;
    assert_eq!(answer.unwrap(), "one sentence");
    assert_eq!(org.builds(), 0, "no react build");
}

/// With no model of its own and none from the host, a brief agent says so.
#[tokio::test]
async fn a_brief_agent_with_no_model_fails_with_the_config_error() {
    let org = Org::new(None).with_agent("instructions: Write one sentence.\n");
    let answer = run_agentic_eval(Arc::new(org), AGENT_REF, "q".into()).await;
    let Err(HeadlessError::Run(message)) = answer else {
        panic!("expected a run error, got {answer:?}");
    };
    let config = agentic_analytics::config::ConfigError::MissingLlmConfig.to_string();
    assert!(message.contains(&config), "{message}");
}
