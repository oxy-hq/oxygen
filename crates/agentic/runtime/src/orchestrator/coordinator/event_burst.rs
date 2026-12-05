//! Worker events, written a burst at a time: one insert per run.
//!
//! Every `llm_token` and `thinking_token` delta reaches the coordinator as a
//! `WorkerMessage::Event` of its own. Written one awaited insert and NOTIFY
//! each, a long answer was thousands of serial round trips, and a slow write
//! backed up the bounded worker channel into the model's stream reader. So the
//! coordinator takes an event, then every event already waiting behind it (up
//! to [`MAX_BURST`], never waiting for more), and writes the burst as one
//! multi-row insert per run it touches.
//!
//! What one-at-a-time guaranteed, and how it still holds:
//!
//! - **Order and `seq`.** An event takes its run's next `seq` when it is
//!   staged, as it did when it was written, so a run's rows in a burst are
//!   contiguous and ascending in arrival order, and the run's rows are the
//!   rows one-at-a-time wrote. A child's event still takes each ancestor's
//!   next `seq` for the `delegation_event` that ancestor gets.
//! - **Nothing overtakes a burst.** The burst is written before
//!   [`Coordinator::handle_event_burst`] returns, so no batch outlives it.
//!   A non-event message met while draining ends the burst and is held for
//!   the loop as its next message ([`Coordinator::held`]): outcomes,
//!   answers, timeouts and the loop's exit come after the events before
//!   them, and the coordinator's own events (`task_failed`,
//!   `delegation_completed`, …) are numbered after them.
//! - **Failure.** A batch the store refuses is written again a row at a time,
//!   so a row Postgres rejects (a payload `jsonb` cannot hold) costs only
//!   itself, logged as one-at-a-time logged it, never its neighbours. A row
//!   already written is skipped (`ON CONFLICT DO NOTHING`), so writing again
//!   is safe.
//! - **Wakes.** Each statement carries one NOTIFY with the run id and no
//!   `seq`; a woken stream reads everything after its cursor, so it finds
//!   every row of the batch. This process's notifier is rung once per run
//!   per burst, after the write.

use std::collections::HashMap;

use agentic_core::run_ledger::{LedgerEvent, LedgerEventBatch};
use agentic_core::transport::WorkerMessage;
use serde_json::{Value, json};

use super::Coordinator;

/// Most worker events one burst takes off the transport before writing them.
/// A run gets at most one row per event, so its insert stays well under the
/// statement's 1000 rows (`crud::events`). A stream of 100 tokens a second
/// queues this many only behind a write that took seconds.
pub(super) const MAX_BURST: usize = 256;

/// One event row to write: `(seq, event_type, payload)`.
type Row = (i64, String, Value);

/// A burst's rows, by run, runs in the order they first appear.
#[derive(Default)]
struct EventBurst {
    runs: Vec<(String, Vec<Row>)>,
    by_run: HashMap<String, usize>,
}

impl EventBurst {
    fn push(&mut self, run_id: &str, row: Row) {
        let at = match self.by_run.get(run_id) {
            Some(&at) => at,
            None => {
                self.runs.push((run_id.to_string(), Vec::new()));
                self.by_run.insert(run_id.to_string(), self.runs.len() - 1);
                self.runs.len() - 1
            }
        };
        self.runs[at].1.push(row);
    }
}

impl Coordinator {
    /// Write this event and every event already waiting behind it, up to
    /// [`MAX_BURST`], as one insert per run. A non-event message drained on
    /// the way is held for the loop ([`Self::held`]).
    pub(super) async fn handle_event_burst(
        &mut self,
        task_id: String,
        event_type: String,
        payload: Value,
    ) {
        debug_assert!(self.held.is_none(), "a held message is the loop's next");
        let mut burst = EventBurst::default();
        self.stage_event(&mut burst, &task_id, event_type, payload);
        for _ in 1..MAX_BURST {
            match self.transport.try_recv() {
                Some(WorkerMessage::Event {
                    task_id,
                    event_type,
                    payload,
                }) => self.stage_event(&mut burst, &task_id, event_type, payload),
                Some(other) => {
                    self.held = Some(other);
                    break;
                }
                None => break,
            }
        }
        for (run_id, rows) in burst.runs {
            self.write_rows(&run_id, &rows).await;
            self.record.wakes.notify(&run_id);
        }
    }

    /// Number `task_id`'s event for its run, and its `delegation_event` for
    /// each ancestor's, and add them to `burst`.
    fn stage_event(
        &mut self,
        burst: &mut EventBurst,
        task_id: &str,
        event_type: String,
        payload: Value,
    ) {
        tracing::debug!(target: "coordinator", task_id, event_type = event_type.as_str(), "handle_event");
        let Some(node) = self.tasks.get_mut(task_id) else {
            tracing::warn!(target: "coordinator", task_id, "event for unknown task");
            return;
        };
        let seq = node.next_seq;
        node.next_seq += 1;
        let mut ancestor = node.parent_task_id.clone();
        // One wrapper for every ancestor: the SSE stream reads the root's
        // run, so a child's events reach the root however deep the child is.
        let wrapped = ancestor.is_some().then(|| {
            json!({
                "child_task_id": task_id,
                "inner_event_type": event_type,
                "inner": payload,
            })
        });
        burst.push(&node.run_id, (seq, event_type, payload));
        let Some(wrapped) = wrapped else {
            return;
        };
        while let Some(id) = ancestor {
            let Some(node) = self.tasks.get_mut(&id) else {
                break;
            };
            let seq = node.next_seq;
            node.next_seq += 1;
            let row = (seq, "delegation_event".to_string(), wrapped.clone());
            burst.push(&node.run_id, row);
            ancestor = node.parent_task_id.clone();
        }
    }

    /// One run's rows in one insert. If the store refuses it, each row again
    /// on its own, so a row it rejects costs only itself, logged as before.
    async fn write_rows(&self, run_id: &str, rows: &[Row]) {
        let batch = LedgerEventBatch {
            run_id,
            events: rows,
            attempt: self.attempt,
        };
        let Err(e) = self.record.ledger.append_event_batch(&self.db, batch).await else {
            return;
        };
        tracing::warn!(
            target: "coordinator",
            run_id,
            rows = rows.len(),
            error = %e,
            "failed to persist a batch of events; writing them one at a time"
        );
        for (seq, event_type, payload) in rows {
            let event = LedgerEvent {
                run_id,
                seq: *seq,
                event_type,
                payload,
                attempt: self.attempt,
            };
            if let Err(e) = self.record.ledger.append_event(&self.db, event).await {
                tracing::error!(
                    target: "coordinator",
                    run_id,
                    seq,
                    event_type = event_type.as_str(),
                    error = %e,
                    "failed to persist event"
                );
            }
        }
    }

    /// After the loop, write the events that arrive late (the `done` event
    /// can follow its task's outcome), a burst at a time, until the transport
    /// is quiet for the drain timeout, closes, or hands back a deferral. Late
    /// outcomes are ignored. Starts with the held message, which the loop
    /// may have exited before handling.
    pub(super) async fn drain_late_events(&mut self) {
        loop {
            let next = match self.held.take() {
                Some(msg) => Some(msg),
                None => tokio::time::timeout(self.drain_timeout, self.transport.recv())
                    .await
                    .ok()
                    .flatten(),
            };
            match next {
                Some(WorkerMessage::Event {
                    task_id,
                    event_type,
                    payload,
                }) => self.handle_event_burst(task_id, event_type, payload).await,
                // Ignore late outcomes — we're shutting down.
                Some(WorkerMessage::Outcome { .. }) => {}
                // A deferral, the timeout, or the channel closed.
                _ => break,
            }
        }
    }
}

#[cfg(test)]
#[path = "event_burst_tests.rs"]
mod tests;
