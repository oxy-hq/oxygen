//! The execution limit of one claimed attempt.
//!
//! A hung task keeps its claim: its heartbeat beats on, so the reaper never
//! calls it dead, and until this module nothing else ended it. [`Deadline`]
//! is the attempt's clock, started at the claim, covering `execute` and the
//! run after it. At the limit the worker stops the task and reports why:
//!
//! | what the task does once stopped | reported | retried per its policy |
//! | --- | --- | --- |
//! | ends (`Cancelled`, or its driver returns) | `Failed("timed out: stopped after its … execution limit")` | yes |
//! | fails on its way out | the same, with its own error appended | yes |
//! | finishes or suspends first | what it reported | — |
//! | nothing, for the stop grace | `Failed("timed out: still running …")` | **never** |
//!
//! The last row is the one that matters. A retry is safe only after the
//! failed execution has returned (`oxy_airconductor`'s
//! `transport::durable::retry`); an attempt that ignores its stop has not,
//! so the queue refuses to retry that failure whatever the policy says
//! (`agentic_core::execution_limit::is_unstopped_timeout`). The worker then
//! lets go of the attempt: it reads no more of its outcomes or events, and
//! the terminal stamp fences its claim, so nothing the attempt reports later
//! reaches the queue or the run.
//!
//! **A suspended task is not running.** The clock stops at `Suspended`: a
//! task waiting on a child or a person does no work, and the coordinator's
//! suspend timeout bounds that wait. A task resumed by a new claim gets a new
//! clock; one resumed in place (through its answer channel) runs on without
//! one, which is the gap this leaves.
//!
//! Design: `internal-docs/worker-fleet.md`, "Every attempt has an execution
//! limit".

use agentic_core::delegation::TaskOutcome;
use agentic_core::execution_limit::{ExecutionLimit, timed_out, timed_out_still_running};
use tokio::sync::mpsc;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

/// One attempt's clock.
pub(super) struct Deadline {
    limit: Option<ExecutionLimit>,
    /// When the limit passes. `None` once the clock stopped: no limit, a
    /// suspension, or the limit already acted on.
    at: Option<Instant>,
    /// The attempt passed its limit and its stop grace without ending.
    abandoned: bool,
}

impl Deadline {
    /// The clock of an attempt claimed now, under the limit its executor
    /// states. `None` is no limit: a bare executor, or a host whose
    /// deployment turned limits off (`OXY_WORKER_EXECUTION_LIMITS=off`, which
    /// the host reads, not the worker).
    pub(super) fn starting_now(limit: Option<ExecutionLimit>) -> Self {
        Self {
            limit,
            at: limit.map(|l| Instant::now() + l.limit),
            abandoned: false,
        }
    }

    /// Resolves when the limit passes; never, while the clock is stopped.
    pub(super) async fn passed(&self) {
        match self.at {
            Some(at) => tokio::time::sleep_until(at).await,
            None => std::future::pending().await,
        }
    }

    /// The failure of an attempt whose `execute` was still starting at the
    /// limit. Dropping that future is the stop, so it has ended.
    pub(super) fn failed_starting(&self) -> TaskOutcome {
        TaskOutcome::Failed(self.limit.map_or_else(
            || "timed out while starting".to_string(),
            |l| timed_out(l.limit),
        ))
    }

    /// Did the attempt outlive its stop?
    #[cfg(test)]
    fn abandoned(&self) -> bool {
        self.abandoned
    }

    /// Wait for the attempt's events to finish forwarding. An attempt that
    /// outlived its stop still holds its event sender, so its stream never
    /// closes: its forwarder is dropped instead of awaited.
    pub(super) async fn settle_events(&self, forwarder: tokio::task::JoinHandle<()>) {
        if self.abandoned {
            forwarder.abort();
        }
        forwarder.await.ok();
    }

    /// The attempt's next outcome, or the failure its limit produced.
    /// `None` when the task's driver is gone, as `recv` reports it.
    pub(super) async fn next_outcome(
        &mut self,
        outcomes: &mut mpsc::Receiver<TaskOutcome>,
        stop: &CancellationToken,
        task_id: &str,
    ) -> Option<TaskOutcome> {
        if self.abandoned {
            return None;
        }
        tokio::select! {
            // An outcome already waiting wins over a limit that passed with it.
            biased;
            outcome = outcomes.recv() => {
                if matches!(outcome, Some(TaskOutcome::Suspended { .. })) {
                    self.at = None;
                }
                outcome
            }
            _ = self.passed() => Some(self.stop_and_report(outcomes, stop, task_id).await),
        }
    }

    /// The limit passed: stop the task, then report how it ended.
    async fn stop_and_report(
        &mut self,
        outcomes: &mut mpsc::Receiver<TaskOutcome>,
        stop: &CancellationToken,
        task_id: &str,
    ) -> TaskOutcome {
        // One limit per attempt: whatever comes next is not timed again.
        self.at = None;
        let Some(ExecutionLimit { limit, stop_grace }) = self.limit else {
            // Unreachable: `passed` resolves only with a limit.
            return TaskOutcome::Failed("timed out".to_string());
        };
        tracing::warn!(
            target: "worker", rule = "execution-limit", %task_id,
            limit_secs = limit.as_secs(),
            "task passed its execution limit; stopping it"
        );
        stop.cancel();
        match tokio::time::timeout(stop_grace, outcomes.recv()).await {
            // It ended: by the stop, or because its driver returned.
            Ok(Some(TaskOutcome::Cancelled)) | Ok(None) => TaskOutcome::Failed(timed_out(limit)),
            Ok(Some(TaskOutcome::Failed(error))) => {
                TaskOutcome::Failed(format!("{}; it ended with: {error}", timed_out(limit)))
            }
            // Done, suspended or deferred before the stop reached it.
            Ok(Some(reported)) => reported,
            Err(_) => {
                self.abandoned = true;
                tracing::error!(
                    target: "worker", rule = "execution-limit", %task_id,
                    limit_secs = limit.as_secs(), stop_grace_secs = stop_grace.as_secs(),
                    "task did not end after it was stopped at its execution limit; \
                     failing it without a retry and letting go of the attempt"
                );
                TaskOutcome::Failed(timed_out_still_running(limit, stop_grace))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use agentic_core::execution_limit::is_unstopped_timeout;

    fn deadline(limit_ms: u64, grace_ms: u64) -> Deadline {
        Deadline::starting_now(Some(ExecutionLimit {
            limit: Duration::from_millis(limit_ms),
            stop_grace: Duration::from_millis(grace_ms),
        }))
    }

    fn failure(outcome: Option<TaskOutcome>) -> String {
        match outcome {
            Some(TaskOutcome::Failed(error)) => error,
            other => panic!("expected a failure, got {other:?}"),
        }
    }

    /// A task that ends when stopped fails as a timeout the queue may retry.
    #[tokio::test(start_paused = true)]
    async fn a_task_past_its_limit_is_stopped_and_fails_as_timed_out() {
        let (tx, mut rx) = mpsc::channel(4);
        let stop = CancellationToken::new();
        let observed = stop.clone();
        tokio::spawn(async move {
            observed.cancelled().await;
            let _ = tx.send(TaskOutcome::Cancelled).await;
        });
        let mut clock = deadline(1_000, 5_000);
        let error = failure(clock.next_outcome(&mut rx, &stop, "t").await);
        assert_eq!(error, "timed out: stopped after its 1 s execution limit");
        assert!(stop.is_cancelled());
        assert!(!is_unstopped_timeout(&error));
        assert!(!clock.abandoned());
    }

    /// A task that ignores its stop fails as the timeout nothing retries, and
    /// the worker stops reading it.
    #[tokio::test(start_paused = true)]
    async fn a_task_that_ignores_its_stop_is_abandoned_and_marked_never_to_retry() {
        let (tx, mut rx) = mpsc::channel(4);
        let stop = CancellationToken::new();
        let mut clock = deadline(1_000, 5_000);
        let error = failure(clock.next_outcome(&mut rx, &stop, "t").await);
        assert!(is_unstopped_timeout(&error), "{error}");
        assert!(clock.abandoned());
        // What the attempt reports afterwards is never read.
        tx.send(TaskOutcome::Done {
            answer: "late".into(),
            metadata: None,
        })
        .await
        .unwrap();
        assert!(clock.next_outcome(&mut rx, &stop, "t").await.is_none());
    }

    /// A task whose driver returns without an outcome once stopped has ended.
    #[tokio::test(start_paused = true)]
    async fn a_driver_that_returns_when_stopped_counts_as_ended() {
        let (tx, mut rx) = mpsc::channel::<TaskOutcome>(4);
        let stop = CancellationToken::new();
        let observed = stop.clone();
        tokio::spawn(async move {
            observed.cancelled().await;
            drop(tx);
        });
        let mut clock = deadline(1_000, 5_000);
        let error = failure(clock.next_outcome(&mut rx, &stop, "t").await);
        assert!(!is_unstopped_timeout(&error), "{error}");
        assert!(!clock.abandoned());
    }

    /// A task's own error on its way out is kept, after the timeout.
    #[tokio::test(start_paused = true)]
    async fn a_task_that_fails_when_stopped_keeps_its_error() {
        let (tx, mut rx) = mpsc::channel(4);
        let stop = CancellationToken::new();
        let observed = stop.clone();
        tokio::spawn(async move {
            observed.cancelled().await;
            let _ = tx.send(TaskOutcome::Failed("query cancelled".into())).await;
        });
        let mut clock = deadline(1_000, 5_000);
        let error = failure(clock.next_outcome(&mut rx, &stop, "t").await);
        assert_eq!(
            error,
            "timed out: stopped after its 1 s execution limit; it ended with: query cancelled"
        );
    }

    /// An outcome inside the limit passes through and nothing is stopped.
    #[tokio::test(start_paused = true)]
    async fn an_outcome_inside_the_limit_is_passed_through() {
        let (tx, mut rx) = mpsc::channel(4);
        let stop = CancellationToken::new();
        tx.send(TaskOutcome::Done {
            answer: "ok".into(),
            metadata: None,
        })
        .await
        .unwrap();
        let mut clock = deadline(1_000, 5_000);
        let outcome = clock.next_outcome(&mut rx, &stop, "t").await;
        assert!(
            matches!(outcome, Some(TaskOutcome::Done { .. })),
            "{outcome:?}"
        );
        assert!(!stop.is_cancelled());
    }

    /// A suspended task is not running: its clock stops.
    #[tokio::test(start_paused = true)]
    async fn a_suspension_stops_the_clock() {
        let (tx, mut rx) = mpsc::channel(4);
        let stop = CancellationToken::new();
        tx.send(TaskOutcome::Suspended {
            reason: agentic_core::delegation::SuspendReason::HumanInput { questions: vec![] },
            resume_data: agentic_core::human_input::SuspendedRunData {
                from_state: "clarifying".into(),
                original_input: "q".into(),
                trace_id: "t".into(),
                stage_data: serde_json::json!({}),
                question: "?".into(),
                suggestions: vec![],
            },
            trace_id: "t".into(),
        })
        .await
        .unwrap();
        let mut clock = deadline(1_000, 5_000);
        let first = clock.next_outcome(&mut rx, &stop, "t").await;
        assert!(
            matches!(first, Some(TaskOutcome::Suspended { .. })),
            "{first:?}"
        );
        // Far past the limit, still parked: nothing fires.
        let parked = tokio::time::timeout(
            Duration::from_secs(3_600),
            clock.next_outcome(&mut rx, &stop, "t"),
        )
        .await;
        assert!(parked.is_err(), "a parked task was timed: {parked:?}");
        assert!(!stop.is_cancelled());
        drop(tx);
    }

    /// No limit: the clock never fires.
    #[tokio::test(start_paused = true)]
    async fn no_limit_never_stops_a_task() {
        let (_tx, mut rx) = mpsc::channel::<TaskOutcome>(4);
        let stop = CancellationToken::new();
        let mut clock = Deadline::starting_now(None);
        let waited = tokio::time::timeout(
            Duration::from_secs(86_400),
            clock.next_outcome(&mut rx, &stop, "t"),
        )
        .await;
        assert!(waited.is_err());
        assert!(!stop.is_cancelled());
    }
}
