//! The run's last call once its budget is spent: instead of failing with
//! nothing, one more model turn, barred from tools, answers from what the run
//! has found.
//!
//! Only one per run. A `react_budget_final` row is written before the call,
//! so a resume that finds it ([`already_made`]) fails with the budget message
//! instead of calling again, and a reader can tell an answer that ended on the
//! budget from one that did not.

use std::time::Instant;

use crate::react::{Decision, Engine, Entry, Transcript};
use crate::tools::ToolDef;
use serde_json::Value;

use super::budget::BudgetMeter;
use super::dispatch::DispatchCx;
use super::driver::{LoopOutcome, finish};
use super::events::{ReactEvent, emit_react, emit_turn_as, emit_usage};

/// The user turn appended for the final call. The transcript before it is
/// unchanged, so the request keeps the run's tools and cached prefix.
pub const BUDGET_FINAL_PROMPT: &str = "You have reached the limit of work for this \
    question. Do not call any tools. Answer now from what you have already found: give the \
    best answer the results so far support, and say plainly what you could not finish or \
    check.";

/// The `LlmEnd.state` of the final call, so a reader of the `CoreEvent`
/// stream (the eval's metrics, LLM usage), which never sees `react_*` rows,
/// can also tell it apart.
pub const BUDGET_FINAL_STATE: &str = "react_budget_final";

/// The `event_type` of [`ReactEvent::ReactBudgetFinal`].
const BUDGET_FINAL_ROW: &str = "react_budget_final";

/// Whether `rows` (a run's log) already hold the final call's marker.
pub(super) fn already_made(rows: &[(String, Value)]) -> bool {
    rows.iter().any(|(t, _)| t == BUDGET_FINAL_ROW)
}

/// Where a run stands when its budget is spent.
pub(super) struct Spent<'a> {
    pub transcript: &'a Transcript,
    pub meter: &'a mut BudgetMeter,
    /// `BudgetMeter::exceeded`'s message: the outcome when no answer comes.
    pub message: String,
    /// The log already holds a final call (a resumed run).
    pub already_made: bool,
}

/// Makes the final call and ends the run: `Done` with its reply, `Failed`
/// with the budget message when the call errs, asks for tools anyway or
/// replies with no text, `Cancelled` when cancelled first. A run that must end
/// through a tool (`LoopConfig::must_finish`) fails with no call at all, since
/// this one may not call it. No reflection
/// follows: the answer is partial, and a reflection turn would spend past
/// the budget that just ran out.
pub(super) async fn answer_on_budget(
    engine: &dyn Engine,
    defs: &[ToolDef],
    cx: DispatchCx<'_>,
    s: Spent<'_>,
) -> LoopOutcome {
    let (cfg, ev, cancel) = (cx.cfg, cx.ev, cx.cancel);
    let Spent {
        transcript,
        meter,
        message,
        already_made,
    } = s;
    let failed = LoopOutcome::Failed {
        message: message.clone(),
    };
    if let Some(must) = &cfg.must_finish {
        tracing::warn!(%message, "react: budget spent before the run finished");
        return finish(ev, cfg, must.failed()).await;
    }
    if already_made {
        return finish(ev, cfg, failed).await;
    }
    emit_react(ev, ReactEvent::ReactBudgetFinal { message }).await;
    let mut t = transcript.clone();
    t.entries.push(Entry::User(BUDGET_FINAL_PROMPT.into()));
    let start = Instant::now();
    let decided = tokio::select! {
        biased;
        _ = cancel.cancelled() => return LoopOutcome::Cancelled,
        d = engine.decide_final(&t, defs, ev) => d,
    };
    let ms = start.elapsed().as_millis() as u64;
    let turn = match decided {
        Ok(Decision::Reply(turn)) if !turn.text.trim().is_empty() => turn,
        Ok(Decision::Reply(turn) | Decision::CallTools(turn)) => {
            meter.charge(&turn.usage);
            emit_usage(ev, &turn, ms, BUDGET_FINAL_STATE).await;
            tracing::warn!(
                calls = turn.tool_calls.len(),
                "react: final call gave no answer"
            );
            return finish(ev, cfg, failed).await;
        }
        Err(e) => {
            tracing::warn!(error = %e, "react: final call failed");
            return finish(ev, cfg, failed).await;
        }
    };
    meter.charge(&turn.usage);
    emit_turn_as(ev, &turn, ms, BUDGET_FINAL_STATE).await;
    finish(ev, cfg, LoopOutcome::Done { answer: turn }).await
}
