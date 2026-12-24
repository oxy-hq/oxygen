//! A run that ends only through a `Finish` tool, live and resumed.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::react::{Effect, Entry, Toolset};
use serde_json::json;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::super::testkit::*;
use super::super::{LoopConfig, LoopOutcome, MustFinish, ReactEvent, ResumeInput, run_loop};
use super::resume_support::*;

const REMINDER: &str = "call submit";
const FAILURE: &str = "finished without submitting";
/// What `CountedRead` named `submit` replies.
const ANSWER: &str = "ran submit";

fn must(max_turns: u32) -> LoopConfig {
    LoopConfig {
        must_finish: Some(MustFinish {
            reminder: REMINDER.into(),
            failure: FAILURE.into(),
        }),
        ..cfg(max_turns)
    }
}

async fn drive(ts: &Toolset, e: &ScriptedEngine, max_turns: u32) -> (LoopOutcome, Rows) {
    let (tx, rx) = mpsc::channel(256);
    let cancel = CancellationToken::new();
    let out = run_loop(e, ts, seed(), &must(max_turns), &tx, &cancel).await;
    drop(tx);
    (out, collect(rx).await)
}

async fn recover(ts: &Toolset, e: &ScriptedEngine, rows: Rows) -> (LoopOutcome, Rows) {
    let input = ResumeInput {
        run_id: "run1".into(),
        answer: None,
        call_id: None,
    };
    resume_cfg(ts, e, rows, input, must(30)).await
}

fn done(out: &LoopOutcome) -> &str {
    match out {
        LoopOutcome::Done { answer } => &answer.text,
        other => panic!("expected Done, got {other:?}"),
    }
}

fn failed(out: &LoopOutcome) -> &str {
    match out {
        LoopOutcome::Failed { message } => message,
        other => panic!("expected Failed, got {other:?}"),
    }
}

fn submit() -> crate::react::ToolCallReq {
    call("s1", "submit", json!({}))
}

fn prose(text: &str) -> (String, serde_json::Value) {
    let turn = turn(text, vec![]);
    ReactEvent::ReactTurn { turn }.to_row()
}

fn reminders(e: &ScriptedEngine, at: usize) -> usize {
    let seen = e.seen.lock().unwrap();
    let is = |x: &&Entry| matches!(x, Entry::User(t) if t == REMINDER);
    seen[at].entries.iter().filter(is).count()
}

#[tokio::test]
async fn a_finish_tool_ends_the_run_with_its_text() {
    let (s, _) = counted("submit", Effect::Finish);
    let e = ScriptedEngine::new(vec![call_tools(vec![submit()])]);
    let (out, rows) = drive(&toolset(vec![s]), &e, 30).await;
    assert_eq!(done(&out), ANSWER);
    assert_eq!(
        e.seen.lock().unwrap().len(),
        1,
        "the model is not asked again"
    );
    assert_eq!((count(&rows, "done"), count(&rows, "error")), (1, 0));
    assert_eq!(rows.last().unwrap().0, "done");
}

#[tokio::test]
async fn a_failed_finish_call_goes_back_to_the_model() {
    /// Fails its first call, then succeeds.
    struct Picky(std::sync::atomic::AtomicBool);
    #[async_trait::async_trait]
    impl crate::react::Tool for Picky {
        fn def(&self) -> crate::tools::ToolDef {
            crate::tools::ToolDef {
                name: "submit",
                ..Default::default()
            }
        }
        fn effect(&self) -> Effect {
            Effect::Finish
        }
        async fn call(
            &self,
            _: serde_json::Value,
            _: &crate::react::ToolCx,
        ) -> Result<crate::react::ToolReply, crate::react::ToolFailure> {
            if self.0.swap(true, Ordering::SeqCst) {
                return Ok(crate::react::ToolReply::new("ok".into(), json!(null)));
            }
            Err(crate::react::ToolFailure {
                error: "bad column".into(),
                hint: None,
                candidates: vec![],
            })
        }
    }
    let ts = toolset(vec![Arc::new(Picky(Default::default()))]);
    let e = ScriptedEngine::new(vec![
        call_tools(vec![submit()]),
        call_tools(vec![call("s2", "submit", json!({}))]),
    ]);
    let (out, _) = drive(&ts, &e, 30).await;
    assert_eq!(done(&out), "ok");
    let seen = e.seen.lock().unwrap();
    assert!(matches!(
        seen[1].entries.last(),
        Some(Entry::ToolResult { text, is_error: true, .. }) if text == "bad column"
    ));
}

#[tokio::test]
async fn calls_after_a_finish_do_not_run() {
    let (s, _) = counted("submit", Effect::Finish);
    let (r, ran) = counted("read_a", Effect::Read);
    let calls = vec![submit(), call("c2", "read_a", json!({}))];
    let e = ScriptedEngine::new(vec![call_tools(calls)]);
    let (out, _) = drive(&toolset(vec![s, r]), &e, 30).await;
    assert_eq!(done(&out), ANSWER);
    assert_eq!(ran.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_plain_reply_gets_one_reminder_then_fails() {
    let (s, _) = counted("submit", Effect::Finish);
    let e = ScriptedEngine::new(vec![reply("here you go"), reply("I said so")]);
    let (out, rows) = drive(&toolset(vec![s]), &e, 30).await;
    assert_eq!(failed(&out), FAILURE);
    assert_eq!((reminders(&e, 0), reminders(&e, 1)), (0, 1));
    assert_eq!((count(&rows, "done"), count(&rows, "error")), (0, 1));
}

#[tokio::test]
async fn a_reminded_model_can_still_finish() {
    let (s, _) = counted("submit", Effect::Finish);
    let e = ScriptedEngine::new(vec![reply("here you go"), call_tools(vec![submit()])]);
    let (out, _) = drive(&toolset(vec![s]), &e, 30).await;
    assert_eq!(done(&out), ANSWER);
}

#[tokio::test]
async fn a_spent_budget_fails_without_a_final_call() {
    let (s, _) = counted("submit", Effect::Finish);
    let (r, _) = counted("read_a", Effect::Read);
    let e = ScriptedEngine::new(vec![call_tools(vec![call("c1", "read_a", json!({}))])]);
    let (out, rows) = drive(&toolset(vec![s, r]), &e, 1).await;
    assert_eq!(failed(&out), FAILURE);
    assert!(e.finals.lock().unwrap().is_empty());
    assert_eq!((count(&rows, "done"), count(&rows, "error")), (0, 1));
}

/// The dangerous one: without the reminder, the recorded prose would be taken
/// for the answer and handed on as SQL.
#[tokio::test]
async fn a_resume_after_a_plain_reply_reminds_instead_of_finishing() {
    let (s, _) = counted("submit", Effect::Finish);
    let e = ScriptedEngine::new(vec![call_tools(vec![submit()])]);
    let (out, _) = recover(&toolset(vec![s]), &e, vec![prose("here you go")]).await;
    assert_eq!(done(&out), ANSWER);
    assert_eq!(reminders(&e, 0), 1);
}

#[tokio::test]
async fn a_resume_after_two_plain_replies_fails() {
    let (s, _) = counted("submit", Effect::Finish);
    let e = ScriptedEngine::new(vec![]);
    let rows = vec![prose("here you go"), prose("I said so")];
    let (out, rows) = recover(&toolset(vec![s]), &e, rows).await;
    assert_eq!(failed(&out), FAILURE);
    assert_eq!((count(&rows, "done"), count(&rows, "error")), (0, 1));
}

#[tokio::test]
async fn a_resume_after_the_finish_result_ends_done_without_the_model() {
    let (s, ran) = counted("submit", Effect::Finish);
    let ts = toolset(vec![s]);
    let first = ScriptedEngine::new(vec![call_tools(vec![submit()])]);
    let (_, rows) = drive(&ts, &first, 30).await;
    let turns: Vec<usize> = (0..rows.len())
        .filter(|i| rows[*i].0 == "react_turn")
        .collect();
    // Crashed before the answer's own turn, then before `done`.
    for (cut, turns_written) in [(turns[1], 1), (turns[1] + 1, 0)] {
        let e = ScriptedEngine::new(vec![]);
        let (out, new) = recover(&ts, &e, rows[..cut].to_vec()).await;
        assert_eq!(done(&out), ANSWER);
        assert_eq!(count(&new, "react_turn"), turns_written);
        assert_eq!(count(&new, "done"), 1);
    }
    assert_eq!(ran.load(Ordering::SeqCst), 1, "never run again");
}

#[tokio::test]
async fn a_duplicate_resume_returns_the_finished_text() {
    let (s, _) = counted("submit", Effect::Finish);
    let ts = toolset(vec![s]);
    let first = ScriptedEngine::new(vec![call_tools(vec![submit()])]);
    let (_, rows) = drive(&ts, &first, 30).await;
    let e = ScriptedEngine::new(vec![]);
    let (out, new) = recover(&ts, &e, rows).await;
    assert_eq!(done(&out), ANSWER);
    assert!(new.is_empty(), "{new:?}");
}
