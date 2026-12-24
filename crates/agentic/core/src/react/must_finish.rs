//! Runs that end only through a [`Effect::Finish`] tool.
//!
//! A caller that consumes the answer as data (an automation step that wants
//! SQL) cannot take prose instead. Such a run sets [`MustFinish`]: a plain
//! reply gets one reminder and is then a failure, a spent budget is a failure,
//! and a resume never takes a recorded reply for the answer.

use crate::react::{Effect, Entry, EventSink, Toolset, Transcript, Turn, TurnUsage};
use serde_json::Value;

use super::dispatch::DispatchCx;
use super::driver::{LoopConfig, LoopOutcome, finish};
use super::events::{ReactEvent, emit_react};
use super::nudge::results_of;
use super::resume_guard::unfinished_reply;

/// What a run that must end through a tool says when the model does not.
#[derive(Clone, Debug)]
pub struct MustFinish {
    /// The user turn sent after the first plain reply.
    pub reminder: String,
    /// The run's error after a second plain reply, or a spent budget.
    pub failure: String,
}

impl MustFinish {
    pub(super) fn failed(&self) -> LoopOutcome {
        LoopOutcome::Failed {
            message: self.failure.clone(),
        }
    }

    fn reminded(&self, t: &Transcript) -> bool {
        let is_reminder = |e: &Entry| matches!(e, Entry::User(text) if *text == self.reminder);
        t.entries.iter().any(is_reminder)
    }
}

/// A plain reply where a finish was due: appended with the reminder (`None`,
/// the run goes on), or the failure when the reminder was already sent.
pub(super) fn on_reply(t: &mut Transcript, turn: Turn, must: &MustFinish) -> Option<LoopOutcome> {
    if must.reminded(t) {
        return Some(must.failed());
    }
    t.entries.push(Entry::Assistant(turn));
    t.entries.push(Entry::User(must.reminder.clone()));
    None
}

/// Ends the run with `text`. It is recorded as a last turn first, so a
/// duplicate resume (`already_terminal`) and one after a crash before `done`
/// both read the answer from the log.
pub(super) async fn end_with(ev: &EventSink, cfg: &LoopConfig, text: String) -> LoopOutcome {
    let answer = Turn {
        text,
        tool_calls: Vec::new(),
        native: Value::Null,
        usage: TurnUsage::default(),
    };
    let turn = answer.clone();
    emit_react(ev, ReactEvent::ReactTurn { turn }).await;
    finish(ev, cfg, LoopOutcome::Done { answer }).await
}

/// How a rebuilt run stands: `Some` when a finish call already succeeded, or
/// when a run that must finish has replied twice. Otherwise the reminder,
/// which the log does not hold, goes back after the plain reply it answered.
pub(super) async fn resumed(
    toolset: &Toolset,
    t: &mut Transcript,
    seed_len: usize,
    cx: &DispatchCx<'_>,
) -> Option<LoopOutcome> {
    let (cfg, ev) = (cx.cfg, cx.ev);
    if let Some(text) = finished(toolset, t) {
        return Some(match unfinished_reply(t, seed_len) {
            Some(answer) => finish(ev, cfg, LoopOutcome::Done { answer }).await,
            None => end_with(ev, cfg, text).await,
        });
    }
    let must = cfg.must_finish.as_ref()?;
    let recorded = t.entries.split_off(seed_len);
    for entry in recorded {
        match entry {
            Entry::Assistant(turn) if turn.tool_calls.is_empty() => {
                if let Some(failed) = on_reply(t, turn, must) {
                    return Some(finish(ev, cfg, failed).await);
                }
            }
            other => t.entries.push(other),
        }
    }
    None
}

/// The text of the finish call the log records as successful.
fn finished(toolset: &Toolset, t: &Transcript) -> Option<String> {
    let finishers = toolset
        .tools
        .iter()
        .filter(|tool| tool.effect() == Effect::Finish);
    finishers
        .flat_map(|tool| results_of(t, tool.def().name))
        .find(|(_, is_error)| !is_error)
        .map(|(text, _)| text.to_string())
}
