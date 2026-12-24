//! A run that returns SQL, driven as the coordinator drives a step.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use agentic_analytics::config::{AgentConfig, BuildContext};
use agentic_connector::DatabaseConnector;
use agentic_core::react::Decision;
use agentic_runtime::react::LoopOutcome;
use serde_json::json;
use tokio_util::sync::CancellationToken;

use super::RunMode;
use crate::react_run::tests::{Five, NoBackstop, NoPlatform, WithheldClaim, call, turn};
use crate::react_run::{ReactRun, build_react_run_for, run_react};

const SQL_STEP: RunMode = RunMode {
    can_ask: false,
    sql_only: true,
};

async fn build(dbs: Vec<(&str, Arc<dyn DatabaseConnector>)>) -> Result<ReactRun, String> {
    let dbs = dbs.into_iter().map(|(n, c)| (n.to_string(), c));
    let ctx = BuildContext {
        extra_connectors: HashMap::from_iter(dbs),
        ..BuildContext::default()
    };
    let config = AgentConfig::from_yaml("databases: [wh]\n").unwrap();
    build_react_run_for(&NoPlatform, &config, ctx, Path::new("."), SQL_STEP).await
}

fn tools(run: &ReactRun) -> Vec<&'static str> {
    let tools = run.analytics.toolset.tools.iter();
    tools.map(|t| t.def().name).collect()
}

/// `script` driven on a SQL-only run over one database.
async fn drive(script: Vec<Decision>) -> LoopOutcome {
    let mut run = build(vec![("wh", Arc::new(Five))]).await.unwrap();
    run.engine = crate::react_run::tests::scripted(script);
    let (tx, mut rx) = tokio::sync::mpsc::channel(256);
    let drain = tokio::spawn(async move { while rx.recv().await.is_some() {} });
    let cancel = CancellationToken::new();
    let outcome = run_react(run, "r".into(), Vec::new(), "q".into(), tx, cancel).await;
    drain.await.unwrap();
    outcome
}

/// The answer is the submitted SQL, untouched: a citation marker inside a
/// string is part of the query here, not something to strip.
#[tokio::test]
async fn a_sql_step_answers_with_the_submitted_sql() {
    let sql = "select '{{result:r1}}' as marker";
    let outcome = drive(vec![
        call("query", json!({"sql": "select 5 as n"})),
        call("submit_sql", json!({ "sql": sql })),
    ])
    .await;
    let LoopOutcome::Done { answer } = outcome else {
        panic!("expected done, got {outcome:?}");
    };
    assert_eq!(answer.text, sql);
}

/// Prose is never handed on as SQL.
#[tokio::test]
async fn a_sql_step_that_only_talks_fails() {
    let talk = || Decision::Reply(turn("You could use select 1.", vec![]));
    let outcome = drive(vec![talk(), talk()]).await;
    let LoopOutcome::Failed { message } = outcome else {
        panic!("expected a failure, got {outcome:?}");
    };
    assert_eq!(message, "the agent finished without returning SQL");
}

/// A database with no usable read-only path, for either reason, is set aside:
/// the run starts, and `query` keeps the one that opens.
#[tokio::test]
async fn a_database_react_cannot_open_is_set_aside() {
    let run = build(vec![
        ("wh", Arc::new(Five) as _),
        ("bq", Arc::new(NoBackstop) as _),
        ("lake", Arc::new(WithheldClaim) as _),
    ])
    .await
    .unwrap();
    assert_eq!(tools(&run), ["search", "read", "query", "submit_sql"]);
    let (_, aside) = run.system.split_once("Databases you cannot query").unwrap();
    assert!(aside.contains("- bq (") && aside.contains("- lake ("));
    assert!(!aside.contains("- wh ("), "{aside}");
}

/// With no database to check raw SQL and nothing else to submit, the step
/// could only fail, so it says why before any model call.
#[tokio::test]
async fn a_sql_step_with_nothing_to_submit_says_why() {
    let built = build(vec![("bq", Arc::new(NoBackstop) as _)]).await;
    let why = built.err().expect("refused");
    assert!(why.contains("bq") && why.contains("BigQuery"), "{why}");
}
