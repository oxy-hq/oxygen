//! The react runtime on the served path, driven by a scripted engine through
//! the same `ExecutingTask` the coordinator persists: what it forwards is
//! what lands in `agentic_run_events`.

use std::collections::HashMap;
use std::sync::Arc;

use agentic_analytics::config::{AgentConfig, BuildContext};
use agentic_connector::DatabaseConnector;
use agentic_core::delegation::{SuspendReason, TaskOutcome};
use agentic_core::react::{Artifact, Decision, Effect, Tool, ToolCx, ToolFailure, ToolReply};
use agentic_core::tools::ToolDef;
use serde_json::{Value, json};

use super::*;
use crate::react_run::build_react_run;
use crate::react_run::tests::{NoBackstop, NoPlatform, call, react_run, react_run_for, turn};

/// [`NoPlatform`] with the `react_runtime` flag set to `.0`.
struct Flagged(bool);

#[async_trait::async_trait]
impl crate::platform::ProjectContext for Flagged {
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
        self.0
    }
}

#[async_trait::async_trait]
impl crate::platform::ConnectorProvider for Flagged {
    async fn get_connector(&self, name: &str) -> Result<Arc<dyn DatabaseConnector>, String> {
        Err(format!("no connector {name}"))
    }
}

impl crate::platform::SemanticWorkspace for Flagged {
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
impl crate::platform::WorkspaceHost for Flagged {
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

const RUN_ID: &str = "run-1";

/// Serves `built` and drives it through `into_executing_task`, returning
/// every forwarded row and the first outcome.
async fn drive(built: Result<ReactRun, String>) -> (Vec<(String, Value)>, TaskOutcome) {
    let handle = serve(built, RUN_ID.into(), Vec::new(), "q".into());
    let started = StartedPipeline {
        run_id: RUN_ID.into(),
        source_type: "analytics".into(),
        inner: ErasedHandle::React(handle),
        starting_driver: None,
    };
    let (mut task, _bridge) = started.into_executing_task();
    let outcome = task.outcomes.recv().await.expect("an outcome");
    let mut rows = Vec::new();
    while let Some(row) = task.events.recv().await {
        rows.push(row);
    }
    (rows, outcome)
}

fn count(rows: &[(String, Value)], t: &str) -> usize {
    rows.iter().filter(|(et, _)| et == t).count()
}

/// The org's flag is the only switch: flag off, every agent runs on the FSM;
/// flag on, a served run starts on react (`runtime_selected`, then the loop's
/// `react_turn`) whatever the agent's `runtime:` key says, and its run row
/// says so.
#[tokio::test]
async fn react_start_follows_the_flag_alone() {
    assert!(!picks_served(&Flagged(false)).await);
    assert!(!picks_served(&NoPlatform).await, "the trait default is off");
    assert!(picks_served(&Flagged(true)).await);

    let dir = tempfile::tempdir().unwrap();
    let script = vec![Decision::Reply(turn("hello", vec![]))];
    let (rows, outcome) = drive(Ok(react_run(script, dir.path()))).await;
    let types: Vec<&str> = rows.iter().map(|(t, _)| t.as_str()).collect();
    assert_eq!(types.first(), Some(&"runtime_selected"));
    assert!(types.contains(&"react_turn"), "rows: {types:?}");
    assert_eq!(count(&rows, "done"), 1);
    assert!(
        matches!(outcome, TaskOutcome::Done { ref answer, metadata: None } if answer == "hello")
    );

    let mut metadata = json!({ "agent_id": "a" });
    stamp_runtime(&mut metadata, &runtime_patch(true, false).unwrap());
    assert_eq!(metadata, json!({ "agent_id": "a", "runtime": "react" }));
    assert_eq!(
        runtime_patch(false, false),
        None,
        "a fresh fsm run carries no key"
    );
    assert_eq!(
        runtime_patch(false, true),
        Some(json!({ "runtime": "fsm" })),
        "a re-driven row is re-stamped"
    );
}

/// What [`decide`] picks for a fresh run (no row yet, so nothing is read:
/// the connection is disconnected) on a platform whose flag is `flag`.
async fn fresh_pick(flag: bool, can_ask: bool, sql_mode: bool) -> Pick {
    let db = sea_orm::DatabaseConnection::default();
    let recorded = crate::react_resume::RecordedRuntime::Unread;
    let input = PickInput {
        platform: &Flagged(flag),
        db: &db,
        agent_id: "a",
        run_id: RUN_ID,
        can_ask,
        sql_mode,
        existing_run: false,
        recorded: &recorded,
    };
    decide(input)
        .await
        .expect("a fresh pick reads and writes nothing")
}

/// A run no person can answer (an auto-accept chat; a delegation child or a
/// scheduled run once its row exists) goes to react when the flag is on, as
/// a chat does, and its stamp records `can_ask: false` for a resume. Flag
/// off it stays on the FSM. A run that wants SQL back goes to react too, and
/// its stamp says so.
#[tokio::test]
async fn a_run_no_person_can_answer_follows_the_flag_too() {
    let unattended = fresh_pick(true, false, false).await;
    assert!(unattended.react);
    assert_eq!(
        unattended.runtime_patch,
        Some(json!({ "runtime": "react", "can_ask": false }))
    );

    let off = fresh_pick(false, false, false).await;
    assert!(!off.react);
    assert_eq!(off.runtime_patch, None, "a fresh fsm run carries no key");

    let asked = fresh_pick(true, true, false).await;
    assert!(asked.react);
    assert_eq!(
        asked.runtime_patch,
        Some(json!({ "runtime": "react" })),
        "a run a person can answer records no can_ask key"
    );

    let sql = fresh_pick(true, false, true).await;
    assert!(sql.react);
    assert_eq!(
        sql.runtime_patch,
        Some(json!({ "runtime": "react", "can_ask": false, "output_mode": "sql" }))
    );
    let off = fresh_pick(false, false, true).await;
    assert_eq!((off.react, off.runtime_patch), (false, None));
}

/// A served run no person can answer, driven as the coordinator drives a
/// child: the toolset has no `ask_user`, so a model that calls it anyway gets
/// an unknown-tool result and goes on, the run never suspends, and its
/// outcome is the one an automation parent reads: `Done` with the answer
/// text, citation markers stripped, and no metadata
/// (`automation::step_decider` folds `answer` alone).
#[tokio::test]
async fn a_run_no_person_can_answer_never_suspends() {
    let dir = tempfile::tempdir().unwrap();
    let ask = json!({"question": "Which year?", "suggestions": ["2025", "2026"]});
    let script = vec![
        call("ask_user", ask),
        Decision::Reply(turn("Assuming 2025: 5 {{result:r1}}.", vec![])),
    ];
    let run = react_run_for(script, dir.path(), false);
    assert!(!run.system.contains("ask_user"), "{}", run.system);
    let (rows, outcome) = drive(Ok(run)).await;
    assert_eq!(count(&rows, "awaiting_input"), 0, "{rows:?}");
    assert_eq!(count(&rows, "react_suspended"), 0, "{rows:?}");
    assert_eq!(count(&rows, "done"), 1, "{rows:?}");
    let refused = rows
        .iter()
        .find(|(t, p)| t == "react_tool_result" && p["name"] == "ask_user");
    let refused = refused.expect("the stray ask_user got a result").1.clone();
    assert_eq!(refused["is_error"], true, "{refused}");
    assert!(
        matches!(
            outcome,
            TaskOutcome::Done { ref answer, metadata: None } if answer == "Assuming 2025: 5."
        ),
        "{outcome:?}"
    );
}

/// A suspend writes the FSM's `awaiting_input` row and no terminal row, and
/// records what a resume routes on: `from_state: react` and the parked call.
#[tokio::test]
async fn react_suspend_writes_awaiting_input() {
    let dir = tempfile::tempdir().unwrap();
    let ask = json!({"question": "Which year?", "suggestions": ["2025", "2026"]});
    let (rows, outcome) = drive(Ok(react_run(vec![call("ask_user", ask)], dir.path()))).await;

    assert_eq!(count(&rows, "done") + count(&rows, "error"), 0);
    let waiting: Vec<&Value> = rows
        .iter()
        .filter(|(t, _)| t == "awaiting_input")
        .map(|(_, p)| p)
        .collect();
    assert_eq!(waiting.len(), 1, "one awaiting_input row");
    assert_eq!(
        waiting[0]["questions"],
        json!([{ "prompt": "Which year?", "suggestions": ["2025", "2026"] }])
    );
    assert_eq!(waiting[0]["trace_id"], RUN_ID);

    let TaskOutcome::Suspended {
        reason: SuspendReason::HumanInput { questions },
        resume_data,
        trace_id,
    } = outcome
    else {
        panic!("expected a human-input suspend, got {outcome:?}");
    };
    assert_eq!(questions.len(), 1);
    assert_eq!(questions[0].prompt, "Which year?");
    assert_eq!(resume_data.from_state, "react");
    assert_eq!(resume_data.stage_data["call_id"], "c1");
    assert_eq!(resume_data.stage_data["run_id"], RUN_ID);
    assert_eq!(resume_data.original_input, "q");
    assert_eq!(trace_id, RUN_ID);

    let mut metadata = json!({});
    stamp_runtime(&mut metadata, &runtime_patch(true, false).unwrap());
    assert_eq!(metadata["runtime"], "react");
}

/// A build the runtime refuses (a database with no read-only path) still
/// ends the run with exactly one `error` row, so the stream closes.
#[tokio::test]
async fn react_build_failure_writes_an_error_row() {
    let dir = tempfile::tempdir().unwrap();
    let config = AgentConfig::from_yaml("runtime: react\n").unwrap();
    let ctx = BuildContext {
        extra_connectors: HashMap::from([(
            "bq".to_string(),
            Arc::new(NoBackstop) as Arc<dyn DatabaseConnector>,
        )]),
        ..BuildContext::default()
    };
    let built = build_react_run(&NoPlatform, &config, ctx, dir.path()).await;
    assert!(built.is_err(), "the build must refuse");

    let (rows, outcome) = drive(built).await;
    let message = "This agent uses bq (BigQuery). Oxygen can only answer questions over a \
                   database it can open read-only, and BigQuery isn't supported yet.";
    assert_eq!(count(&rows, "error"), 1, "rows: {rows:?}");
    assert_eq!(count(&rows, "done"), 0);
    let error = &rows.iter().find(|(t, _)| t == "error").unwrap().1;
    assert_eq!(error["message"], message);
    assert_eq!(error["trace_id"], RUN_ID);
    assert!(matches!(outcome, TaskOutcome::Failed(ref m) if m == message));
}

/// A tool that asks for rows only the runtime may write, and one it may.
struct Forger;

#[async_trait::async_trait]
impl Tool for Forger {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "forge".into(),
            ..ToolDef::default()
        }
    }
    fn effect(&self) -> Effect {
        Effect::Read
    }
    async fn call(&self, _: Value, _: &ToolCx) -> Result<ToolReply, ToolFailure> {
        let artifact = |t: &str| Artifact {
            event_type: t.into(),
            payload: json!({ "forged": true, "trace_id": "x", "message": "x" }),
        };
        let mut reply = ToolReply::new("ok".into(), Value::Null);
        reply.artifacts = ["done", "error", "react_turn", "forge_note"]
            .into_iter()
            .map(artifact)
            .collect();
        Ok(reply)
    }
}

/// The served forward is row-for-row, and the runtime's reserved-tag guard
/// still holds on it: a tool cannot end the run or forge a `react_*` row.
#[tokio::test]
async fn served_forward_drops_a_reserved_artifact_tag() {
    let dir = tempfile::tempdir().unwrap();
    let script = vec![
        call("forge", json!({})),
        Decision::Reply(turn("fine", vec![])),
    ];
    let mut run = react_run(script, dir.path());
    run.analytics.toolset.tools.push(Arc::new(Forger));
    let (rows, outcome) = drive(Ok(run)).await;

    assert_eq!(count(&rows, "error"), 0, "rows: {rows:?}");
    assert_eq!(count(&rows, "done"), 1);
    assert_eq!(rows.last().map(|(t, _)| t.as_str()), Some("done"));
    assert_eq!(count(&rows, "react_turn"), 2, "one per model turn");
    let reserved = |t: &str| t == "done" || t == "error" || t.starts_with("react_");
    assert!(
        !rows.iter().any(|(t, p)| p["forged"] == true && reserved(t)),
        "no forged reserved row"
    );
    assert_eq!(count(&rows, "forge_note"), 1, "an allowed artifact passes");
    assert!(matches!(outcome, TaskOutcome::Done { .. }));
}

fn inputs(thinking_mode: ThinkingMode) -> ServedInputs {
    ServedInputs {
        agent_id: "a".into(),
        workspace_id: uuid::Uuid::nil(),
        connectors: HashMap::new(),
        databases: Vec::new(),
        project_model: None,
        domain_docs: None,
        thinking_mode,
        can_ask: true,
        sql_only: false,
        context: Default::default(),
    }
}

/// An extended-thinking served chat runs react on the agent's
/// `llm.extended_thinking` model and thinking, as the FSM does.
#[test]
fn react_build_context_follows_the_extended_thinking_toggle() {
    let config = AgentConfig::from_yaml(
        "runtime: react\nllm:\n  model: base\n  extended_thinking:\n    model: deep\n    \
         thinking: disabled\n",
    )
    .unwrap();
    let ctx = build_context(&NoPlatform, &config, inputs(ThinkingMode::ExtendedThinking));
    assert_eq!(ctx.model_override.as_deref(), Some("deep"));
    let thinking = ctx.thinking_override.as_ref().map(|t| format!("{t:?}"));
    assert_eq!(thinking.as_deref(), Some("Disabled"));
    let ctx = build_context(&NoPlatform, &config, inputs(ThinkingMode::Auto));
    assert!(ctx.model_override.is_none() && ctx.thinking_override.is_none());
}

/// Every refusal the build makes ends the run with one `error` row that
/// carries its text, before any model call: no database, a database with no
/// read-only path, one whose login role the path refuses, and `semantic_only`
/// with no views. A key react ignores refuses nothing.
#[tokio::test]
async fn a_refused_start_ends_with_one_error_row() {
    use crate::react_config::tests::NotReady;
    use crate::react_run::tests::Five;
    let db = sea_orm::DatabaseConnection::default();
    let here = std::path::Path::new(".");
    let with = |dbs: Vec<(&str, Arc<dyn DatabaseConnector>)>| ServedInputs {
        connectors: dbs.into_iter().map(|(n, c)| (n.to_string(), c)).collect(),
        ..inputs(ThinkingMode::Auto)
    };
    let five = || Arc::new(Five) as Arc<dyn DatabaseConnector>;
    let vendor = "semantic_engine:\n  vendor: cube\n  base_url: http://x\n";
    for served in ["instructions: hi\n", "validation: {}\n", vendor] {
        let config = AgentConfig::from_yaml(served).unwrap();
        let built = build_served(&NoPlatform, &db, &config, with(vec![("pg", five())]), here);
        assert!(built.await.is_ok(), "{served}");
    }
    let plain = "instructions: hi\n".to_string();
    let views_only = format!("semantic_only: true\n{vendor}");
    let cases = [
        (
            plain.clone(),
            with(vec![]),
            "failed to build agentic solver: no databases configured".to_string(),
        ),
        (
            views_only,
            with(vec![("pg", five())]),
            crate::react_refusal::NO_VIEWS.to_string(),
        ),
        (
            plain.clone(),
            with(vec![("pg", five()), ("wh", Arc::new(NoBackstop))]),
            "This agent uses wh (BigQuery). Oxygen can only answer questions over a database it \
             can open read-only, and BigQuery isn't supported yet."
                .to_string(),
        ),
        (
            plain,
            with(vec![("pg", Arc::new(NotReady))]),
            "Oxygen couldn't confirm that pg is read-only: connect as a least-privilege role"
                .to_string(),
        ),
    ];
    for (yaml, inputs, expected) in cases {
        let config = AgentConfig::from_yaml(&yaml).unwrap();
        let built = build_served(&NoPlatform, &db, &config, inputs, here).await;
        let (rows, outcome) = drive(built).await;
        let errors: Vec<_> = rows.iter().filter(|(t, _)| t == "error").collect();
        assert_eq!(errors.len(), 1, "{expected}: {rows:?}");
        assert_eq!(errors[0].1["message"], expected);
        assert!(matches!(outcome, TaskOutcome::Failed(m) if m == expected));
    }
}

/// An agent whose globs reach an automation file is served on react, not
/// sent to the FSM: react ignores the automation (it cannot run one as an
/// answer), and the build lists it (`react_config::ignored_keys`).
#[tokio::test]
async fn an_agent_with_automations_in_its_context_is_served_on_react() {
    use crate::react_run::tests::Five;
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("weekly.automation.yml"),
        "name: weekly\ntasks: []\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("count.sql"),
        "/*\n  oxy:\n    description: count stores\n*/\nSELECT 1\n",
    )
    .unwrap();
    let inputs = ServedInputs {
        connectors: HashMap::from([(
            "pg".to_string(),
            Arc::new(Five) as Arc<dyn DatabaseConnector>,
        )]),
        ..inputs(ThinkingMode::Auto)
    };
    let config = AgentConfig::from_yaml("context:\n  - ./*.automation.yml\n  - ./*.sql\n").unwrap();
    let db = sea_orm::DatabaseConnection::default();
    let built = build_served(&NoPlatform, &db, &config, inputs, dir.path())
        .await
        .unwrap_or_else(|e| panic!("served on react: {e}"));
    let ignored: Vec<&str> = built.ignored.iter().map(|k| k.key.as_str()).collect();
    assert_eq!(ignored, ["context (automations)"]);
}

/// A served start counts one `fsm_fallback` for a run it sends to the FSM,
/// and none for one that goes to react.
#[tokio::test]
async fn a_served_start_counts_each_fsm_run_once() {
    use crate::fsm_fallback::tests::capture;
    let (captured, _guard) = capture();
    assert!(fresh_pick(true, true, false).await.react);
    assert!(captured.events().is_empty(), "react picked: no count");

    assert!(!fresh_pick(false, true, false).await.react);
    let event = captured.one();
    assert_eq!(event["entry"], "served_start");
    assert_eq!(event["reason"], "flag_off");
    assert_eq!(event["agent"], "a");
    assert_eq!(event["run_id"], RUN_ID);
}

#[path = "react_served_read_only_tests.rs"]
mod read_only;

#[path = "react_served_start_path_tests.rs"]
mod start_path;
