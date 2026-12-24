//! A spent budget: one final call, barred from tools, that answers from what
//! the run found, instead of a bare `error`.

use std::sync::Arc;
use std::time::Duration;

use crate::react::{Decision, Engine, EngineError, Entry, Tool, Toolset, Transcript, TurnUsage};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::super::testkit::*;
use super::super::{
    BUDGET_FINAL_PROMPT, BUDGET_FINAL_STATE, Budgets, LoopConfig, LoopOutcome, run_loop,
};

async fn drive(
    engine: &dyn Engine,
    budgets: Budgets,
    cancel: CancellationToken,
) -> (LoopOutcome, Vec<(String, Value)>) {
    let (tx, mut rx) = mpsc::channel(256);
    let tools: Vec<Arc<dyn Tool>> = vec![Arc::new(EchoRead)];
    let ts = Toolset {
        system_prompt: "sys".into(),
        tools,
    };
    let cfg = LoopConfig {
        budgets,
        run_id: "run1".into(),
        results: Arc::new(NoResults),
        on_done: None,
        nudge: None,
        reflect: None,
        must_finish: None,
    };
    let t = Transcript {
        system: "sys".into(),
        entries: vec![Entry::User("q".into())],
    };
    let out = run_loop(engine, &ts, t, &cfg, &tx, &cancel).await;
    drop(tx);
    let mut rows = Vec::new();
    while let Some(r) = rx.recv().await {
        rows.push(r);
    }
    (out, rows)
}

fn count(rows: &[(String, Value)], t: &str) -> usize {
    rows.iter().filter(|(e, _)| e == t).count()
}

fn position(rows: &[(String, Value)], t: &str) -> usize {
    rows.iter().rposition(|(e, _)| e == t).unwrap()
}

fn echo(id: &str) -> Result<Decision, EngineError> {
    call_tools(vec![call(id, "echo", json!({"text": id}))])
}

/// An echo turn that reports `usage`.
fn echo_costing(id: &str, usage: TurnUsage) -> Result<Decision, EngineError> {
    let mut t = turn("", vec![call(id, "echo", json!({"text": id}))]);
    t.usage = usage;
    Ok(Decision::CallTools(t))
}

fn turns(n: u32) -> Budgets {
    Budgets {
        max_turns: n,
        ..Budgets::default()
    }
}

fn answer(out: &LoopOutcome) -> &str {
    match out {
        LoopOutcome::Done { answer } => &answer.text,
        other => panic!("expected Done, got {other:?}"),
    }
}

/// An engine that always calls tools reaches `max_turns`, then gets exactly
/// one final call: the instruction is appended after the last tool result,
/// the tools are the run's own, and the reply ends the run `Done`.
#[tokio::test]
async fn react_max_turns_gets_one_final_call_that_answers() {
    let e = ScriptedEngine::new(vec![echo("c1"), echo("c2"), reply("partial answer")]);
    let (out, rows) = drive(&e, turns(2), CancellationToken::new()).await;
    assert_eq!(answer(&out), "partial answer");
    assert_eq!(*e.finals.lock().unwrap(), [2], "one final call, the third");
    let seen = e.seen.lock().unwrap();
    assert_eq!(seen.len(), 3);
    let last = &seen[2].entries;
    assert!(matches!(last.last(), Some(Entry::User(p)) if p == BUDGET_FINAL_PROMPT));
    assert!(matches!(&last[last.len() - 2], Entry::ToolResult { call_id, .. } if call_id == "c2"));
    assert_eq!(
        last.len(),
        6,
        "q, two turns and their results, the instruction"
    );
    let tools = e.seen_tools.lock().unwrap();
    assert_eq!(tools[2], tools[0], "the run's own tools");
    // The marker precedes the answer, which is an ordinary turn, then `done`.
    let marker = position(&rows, "react_budget_final");
    assert_eq!(rows[marker].1["message"], "budget exceeded: turns 2/2");
    assert!(marker < position(&rows, "react_turn"));
    assert_eq!(rows.last().unwrap().0, "done");
    assert_eq!((count(&rows, "done"), count(&rows, "error")), (1, 0));
    assert_eq!(count(&rows, "react_budget_final"), 1);
    assert_eq!(count(&rows, "react_turn"), 3);
    let states: Vec<&Value> = (rows.iter())
        .filter(|(t, _)| t == "llm_end")
        .map(|(_, p)| &p["state"])
        .collect();
    assert_eq!(states, ["react", "react", BUDGET_FINAL_STATE]);
}

#[tokio::test]
async fn react_a_failed_final_call_fails_with_the_budget_message() {
    let e = ScriptedEngine::new(vec![
        echo("c1"),
        Err(EngineError::Fatal("provider down".into())),
    ]);
    let (out, rows) = drive(&e, turns(1), CancellationToken::new()).await;
    let LoopOutcome::Failed { message } = out else {
        panic!("expected Failed, got {out:?}");
    };
    assert_eq!(message, "budget exceeded: turns 1/1");
    assert_eq!(e.seen.lock().unwrap().len(), 2, "no second try");
    assert_eq!((count(&rows, "done"), count(&rows, "error")), (0, 1));
    assert_eq!(
        rows.last().unwrap().1["message"],
        "budget exceeded: turns 1/1"
    );
}

#[tokio::test]
async fn react_a_blank_final_reply_fails_with_the_budget_message() {
    let e = ScriptedEngine::new(vec![echo("c1"), reply("  ")]);
    let (out, rows) = drive(&e, turns(1), CancellationToken::new()).await;
    assert!(matches!(out, LoopOutcome::Failed { ref message } if message.contains("turns 1/1")));
    assert_eq!((count(&rows, "done"), count(&rows, "error")), (0, 1));
}

#[tokio::test]
async fn react_the_token_limit_takes_the_same_path() {
    let usage = TurnUsage {
        input_tokens: 90,
        output_tokens: 20,
        ..TurnUsage::default()
    };
    let e = ScriptedEngine::new(vec![echo_costing("c1", usage), reply("from tokens")]);
    let budgets = Budgets {
        max_tokens: 100,
        ..Budgets::default()
    };
    let (out, rows) = drive(&e, budgets, CancellationToken::new()).await;
    assert_eq!(answer(&out), "from tokens");
    assert_eq!(*e.finals.lock().unwrap(), [1]);
    let marker = position(&rows, "react_budget_final");
    assert_eq!(rows[marker].1["message"], "budget exceeded: tokens 110/100");
}

#[tokio::test]
async fn react_the_cost_limit_takes_the_same_path() {
    let usage = TurnUsage {
        cost_usd: Some(0.02),
        ..TurnUsage::default()
    };
    let e = ScriptedEngine::new(vec![echo_costing("c1", usage), reply("from cost")]);
    let budgets = Budgets {
        max_cost_usd: Some(0.01),
        ..Budgets::default()
    };
    let (out, rows) = drive(&e, budgets, CancellationToken::new()).await;
    assert_eq!(answer(&out), "from cost");
    assert_eq!(*e.finals.lock().unwrap(), [1]);
    assert_eq!((count(&rows, "done"), count(&rows, "error")), (1, 0));
}

/// Cancelled during the final call: `Cancelled` and no terminal row, as for
/// any other turn (the worker owns the `cancelled` outcome).
#[tokio::test(start_paused = true)]
async fn react_cancel_during_the_final_call_returns_cancelled() {
    let e = ScriptedEngine::new(vec![echo("c1"), reply("too late")]).with_delay(60_000);
    let cancel = CancellationToken::new();
    let c2 = cancel.clone();
    let canceller = async move {
        // After the first (delayed) turn, during the final one.
        tokio::time::sleep(Duration::from_millis(90_000)).await;
        c2.cancel();
    };
    let ((out, rows), ()) = tokio::join!(drive(&e, turns(1), cancel), canceller);
    assert!(matches!(out, LoopOutcome::Cancelled), "{out:?}");
    assert_eq!(*e.finals.lock().unwrap(), [1]);
    assert_eq!(count(&rows, "done") + count(&rows, "error"), 0);
    assert_eq!(count(&rows, "react_turn"), 1);
}

/// A run cancelled before its budget check never makes the final call.
#[tokio::test]
async fn react_a_cancelled_run_makes_no_final_call() {
    let e = ScriptedEngine::new(vec![]);
    let cancel = CancellationToken::new();
    cancel.cancel();
    let (out, rows) = drive(&e, turns(0), cancel).await;
    assert!(matches!(out, LoopOutcome::Cancelled));
    assert!(e.finals.lock().unwrap().is_empty());
    assert!(rows.is_empty(), "{rows:?}");
}
