//! Slack and the Workspace Health probe follow the org's `react_runtime` flag
//! (`ReactPolicy::Flag`), and the eval harness reads the agent's `runtime:`
//! key with react the default (`ReactPolicy::Harness`), driven through the
//! real entry points with a scripted engine, so no test calls a model.
//!
//! The FSM side never gets past its build here: the host resolves no
//! connector for it, so an FSM run fails with "no databases configured".
//! That is the oracle for "this run took the FSM".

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
use crate::react_mode::RunMode;
use crate::react_run::tests::{Five, NoBackstop, call, turn};
use crate::react_run::{EVAL_ENTRY_REACT, STREAMING_ENTRY_REACT, picks_react};

const AGENT_REF: &str = "_analytics.agentic.yml";
const AGENT: &str = "databases:\n  - wh\n";
/// What every FSM run here fails with: the host builds it no connector.
const FSM_FAILS: &str = "no databases configured";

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

/// One org's workspace: the flag, the connector its read-only path gives a
/// react run, and the engine any react build gets.
struct Org {
    flag: bool,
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
    fn new(flag: bool, read_only: Option<Arc<dyn DatabaseConnector>>) -> Self {
        Self {
            flag,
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
    async fn react_runtime_enabled(&self) -> bool {
        self.flag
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

/// The policy decision: both entries go to react exactly when the flag is on,
/// with no `ask_user`.
#[tokio::test]
async fn the_entries_pick_react_from_the_flag_alone() {
    for policy in [EVAL_ENTRY_REACT, STREAMING_ENTRY_REACT] {
        let (on, off) = (Org::new(true, None), Org::new(false, None));
        assert_eq!(
            picks_react(&on, policy, AGENT_REF).await,
            Some(RunMode::answers(false))
        );
        assert_eq!(picks_react(&off, policy, AGENT_REF).await, None);
    }
}

/// Flag on: the probe answers on react. Its verdict reads only the result, so
/// a react answer passes as an FSM one does. The run offers no `ask_user`
/// (a stray call is an unknown tool and the run goes on) and no memory tools.
#[tokio::test]
async fn the_probe_answers_on_react_with_no_ask_user_and_no_memory() {
    let org = Arc::new(Org::new(true, five()).scripted(answers_five()));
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

/// A react run that fails is a run error, which the probe reports Broken, as
/// it does an FSM failure; it never parks on a question.
#[tokio::test]
async fn a_failed_react_probe_is_a_run_error() {
    let org = Arc::new(Org::new(true, five()));
    let platform: Arc<dyn PlatformContext> = org.clone();
    let err = run_agentic_eval(platform, AGENT_REF, "q".into()).await;
    assert!(matches!(err, Err(HeadlessError::Run(_))), "{err:?}");
    assert_eq!(org.builds(), 1, "it failed on react, not on the fsm");
}

/// Flag off: nothing changes. The run takes the FSM, and no react build
/// happens, even though the host has a read-only connector.
#[tokio::test]
async fn flag_off_runs_the_fsm() {
    let org = Arc::new(Org::new(false, five()).scripted(answers_five()));
    let platform: Arc<dyn PlatformContext> = org.clone();
    let err = run_agentic_eval(platform, AGENT_REF, "q".into()).await;
    let Err(HeadlessError::Run(msg)) = err else {
        panic!("expected the fsm build to fail: {err:?}");
    };
    assert!(msg.contains(FSM_FAILS), "{msg}");
    assert_eq!(org.builds(), 0);

    let (tx, _rx) = tokio::sync::mpsc::channel(8);
    let org = Arc::new(Org::new(false, five()));
    let platform: Arc<dyn PlatformContext> = org.clone();
    let err = run_agentic_streaming(platform, AGENT_REF, "q".into(), tx).await;
    assert!(err.unwrap_err().contains(FSM_FAILS));
    assert_eq!(org.builds(), 0);
}

/// Flag on, and react cannot serve the agent (its database has no read-only
/// path): the probe reports the reason, which Workspace Health shows as
/// Broken, and no model is built or fallback counted.
#[tokio::test]
async fn the_health_probe_reports_a_refusal() {
    let (captured, _guard) = crate::fsm_fallback::tests::capture();
    let no_backstop: Arc<dyn DatabaseConnector> = Arc::new(NoBackstop);
    let org = Arc::new(Org::new(true, Some(no_backstop)).scripted(answers_five()));
    let platform: Arc<dyn PlatformContext> = org.clone();
    let err = run_agentic_eval(platform, AGENT_REF, "q".into()).await;
    let Err(HeadlessError::Run(msg)) = err else {
        panic!("expected the refusal: {err:?}");
    };
    assert!(msg.starts_with("This agent uses wh (BigQuery)."), "{msg}");
    assert_eq!(org.builds(), 0);
    assert!(captured.events().is_empty(), "a refusal is no fallback");
}

/// Slack's entry, flag on: the answer comes back stripped, and the rows Slack
/// renders from arrive as the FSM's events (the SQL artifact reads
/// `query_executed` and its source).
#[tokio::test]
async fn slack_answers_on_react_and_gets_the_query_event() {
    let org = Arc::new(Org::new(true, five()).scripted(answers_five()));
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

/// Each headless run sent to the FSM counts one `fsm_fallback` under its
/// entry: the probe and Slack with the flag off. A run that answers on react counts none.
#[tokio::test]
async fn each_fsm_run_counts_once_under_its_entry() {
    use crate::fsm_fallback::tests::capture;
    let (captured, _guard) = capture();
    let org = Arc::new(Org::new(true, five()).scripted(answers_five()));
    let answer = run_agentic_eval(org, AGENT_REF, "q".into()).await;
    assert_eq!(answer.unwrap(), "5");
    assert!(captured.events().is_empty(), "answered on react: no count");

    let off = Arc::new(Org::new(false, five()));
    let _ = run_agentic_eval(off, AGENT_REF, "q".into()).await;
    let event = captured.one();
    assert_eq!(event["entry"], "health");
    assert_eq!(event["reason"], "flag_off");
    assert_eq!(event["agent"], AGENT_REF);
    assert!(!event.contains_key("run_id"), "a headless run has no row");

    let (captured, _guard) = capture();
    let (tx, _rx) = tokio::sync::mpsc::channel(8);
    let off = Arc::new(Org::new(false, five()));
    let _ = run_agentic_streaming(off, AGENT_REF, "q".into(), tx).await;
    let event = captured.one();
    assert_eq!(event["entry"], "slack");
    assert_eq!(event["reason"], "flag_off");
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
/// the runtimes those events say were selected.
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

/// The harness answers on react whatever the flag and the agent's `runtime:`
/// key say, keeps `ask_user`, says `react`, and counts nothing.
#[tokio::test]
async fn the_harness_runs_every_agent_on_react() {
    let (captured, _guard) = crate::fsm_fallback::tests::capture();
    for key in ["", "runtime: react\n", "runtime: fsm\n"] {
        let agent = Box::leak(format!("databases:\n  - wh\n{key}").into_boxed_str());
        let org = Org::new(false, five()).with_agent(agent);
        let org = Arc::new(org.scripted(queries_five()));
        let (answer, selected) = harness(org.clone()).await;
        assert_eq!(answer.unwrap(), "5", "{key}");
        assert_eq!(selected, vec!["react"], "{key}");
        assert_eq!(org.builds(), 1, "{key}");
        assert!(org.offered()[0].contains(&"ask_user".to_string()));
    }
    assert!(captured.events().is_empty(), "answered on react: no count");
}

/// A refusal is the harness's error, with no run on either runtime.
#[tokio::test]
async fn the_harness_reports_a_refusal_as_an_error() {
    let no_backstop: Arc<dyn DatabaseConnector> = Arc::new(NoBackstop);
    let org = Arc::new(Org::new(false, Some(no_backstop)));
    let (result, selected) = harness(org.clone()).await;
    let msg = result.unwrap_err();
    assert!(msg.starts_with("This agent uses wh (BigQuery)."), "{msg}");
    assert!(selected.is_empty(), "neither runtime ran: {selected:?}");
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

/// A brief agent answers with its one model call, whatever the flag says: it
/// is checked before a runtime is picked, so it builds no react run and
/// counts no fallback.
#[tokio::test]
async fn a_headless_brief_agent_answers_without_a_pick() {
    let server = brief_model().await;
    for flag in [true, false] {
        let (captured, _guard) = crate::fsm_fallback::tests::capture();
        let org = Arc::new(Org::new(flag, None).with_agent(brief_agent(&server.uri())));
        let platform: Arc<dyn PlatformContext> = org.clone();
        let answer = run_agentic_eval(platform, AGENT_REF, "q".into()).await;
        assert_eq!(answer.unwrap(), "one sentence", "flag {flag}");
        assert_eq!(org.builds(), 0, "flag {flag}: no react build");
        assert!(captured.events().is_empty(), "flag {flag}: no fallback");
    }
}

/// With no model of its own and none from the host, a brief agent says so.
#[tokio::test]
async fn a_brief_agent_with_no_model_fails_with_the_config_error() {
    let org = Org::new(true, None).with_agent("instructions: Write one sentence.\n");
    let answer = run_agentic_eval(Arc::new(org), AGENT_REF, "q".into()).await;
    let Err(HeadlessError::Run(message)) = answer else {
        panic!("expected a run error, got {answer:?}");
    };
    let config = agentic_analytics::config::ConfigError::MissingLlmConfig.to_string();
    assert!(message.contains(&config), "{message}");
}
