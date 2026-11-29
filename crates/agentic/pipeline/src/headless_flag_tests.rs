//! Slack and the Workspace Health probe follow the org's `react_runtime` flag
//! (`ReactPolicy::Flag`), driven through the real entry points with a scripted
//! engine, so no test calls a model.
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

use super::{HeadlessError, run_agentic_eval, run_agentic_streaming};
use crate::platform::PlatformContext;
use crate::react_run::tests::{Five, NoBackstop, call, turn};
use crate::react_run::{EVAL_ENTRY_REACT, HeadlessReact, STREAMING_ENTRY_REACT, picks_react};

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
            read_only,
            script: Arc::default(),
            offered: Arc::default(),
            built: Arc::default(),
            dir: tempfile::tempdir().unwrap(),
        }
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
        Ok((agent_id == AGENT_REF).then(|| AGENT.to_string()))
    }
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
impl agentic_automation::WorkspaceContext for Org {
    fn workspace_path(&self) -> Option<&Path> {
        Some(self.dir.path())
    }
    fn database_configs(&self) -> Vec<oxy_airlayer_compat::DatabaseConfig> {
        vec![]
    }
    async fn get_connector(&self, name: &str) -> Result<Arc<dyn DatabaseConnector>, String> {
        Err(format!("no connector {name}"))
    }
    async fn get_integration(
        &self,
        name: &str,
    ) -> Result<agentic_automation::workspace::IntegrationConfig, String> {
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

/// The policy decision: both entries go to react exactly when the flag is
/// on, whatever the agent's `runtime:` key says, with no `ask_user` and with
/// the served chat's fallback.
#[tokio::test]
async fn the_entries_pick_react_from_the_flag_alone() {
    let unattended = HeadlessReact {
        can_ask: false,
        falls_back: true,
    };
    let fsm_agent = agentic_analytics::config::AgentConfig::from_yaml(AGENT).unwrap();
    let react_agent =
        agentic_analytics::config::AgentConfig::from_yaml("runtime: react\n").unwrap();
    for policy in [EVAL_ENTRY_REACT, STREAMING_ENTRY_REACT] {
        for agent in [&fsm_agent, &react_agent] {
            let on = Org::new(true, None);
            let off = Org::new(false, None);
            assert_eq!(
                picks_react(&on, agent, policy, AGENT_REF).await,
                Some(unattended)
            );
            assert_eq!(picks_react(&off, agent, policy, AGENT_REF).await, None);
        }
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
/// path): the run falls back to the FSM, built with the FSM's connectors
/// rather than the react ones, and never builds react. The reason is logged.
#[tokio::test]
async fn an_agent_react_cannot_serve_falls_back_to_the_fsm() {
    let no_backstop: Arc<dyn DatabaseConnector> = Arc::new(NoBackstop);
    let org = Arc::new(Org::new(true, Some(no_backstop)).scripted(answers_five()));
    let platform: Arc<dyn PlatformContext> = org.clone();
    let err = run_agentic_eval(platform, AGENT_REF, "q".into()).await;
    let Err(HeadlessError::Run(msg)) = err else {
        panic!("expected the fsm build to fail: {err:?}");
    };
    assert!(msg.contains(FSM_FAILS), "{msg}");
    assert!(!msg.contains("read-only"), "not react's refusal: {msg}");
    assert_eq!(org.builds(), 0);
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
/// entry: the probe and Slack with the flag off, the probe on an agent react
/// cannot serve. A run that answers on react counts none.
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

    let (captured, _guard) = capture();
    let no_backstop: Arc<dyn DatabaseConnector> = Arc::new(NoBackstop);
    let refused = Arc::new(Org::new(true, Some(no_backstop)));
    let _ = run_agentic_eval(refused, AGENT_REF, "q".into()).await;
    let event = captured.one();
    assert_eq!(event["entry"], "health");
    assert_eq!(event["reason"], "no_read_only_connection");
    assert!(event.contains_key("db_type"), "{event:?}");
}
