//! [`until_cancelled`]: a one-shot task's work, under the token its
//! [`ExecutingTask`](crate::airconductor::ExecutingTask) hands back.

use std::future::Future;

use tokio_util::sync::CancellationToken;

use crate::delegation::TaskOutcome;

/// Run `work` until it ends or `cancel` fires, whichever comes first.
///
/// `cancel` is a clone of the token the executor returns as
/// `ExecutingTask.cancel`: the one a Stop and the attempt's execution limit
/// fire. An executor that hands back a token nothing reads cannot be stopped,
/// so its timeout is the kind the queue never retries
/// (`crate::execution_limit::is_unstopped_timeout`).
///
/// Work that has finished is reported as it ended, even when the stop arrived
/// with it. Work that has not is **dropped** and the task reports
/// [`TaskOutcome::Cancelled`].
///
/// Dropping is the whole stop, so use this only where a drop at any await is
/// as safe as that await returning an error:
///
/// - What the work holds through `Drop` is released: a transaction rolls
///   back, a connection closes.
/// - A cleanup the error path runs in code is skipped: a row closed as
///   failed, a lock released by a call, a claim handed back. Run it again
///   after this returns `Cancelled`, or the work is not one to drop.
/// - Only the future stops. A statement the database already has, a request
///   a provider already took and a `spawn_blocking` thread run on.
pub async fn until_cancelled<F>(cancel: &CancellationToken, work: F) -> TaskOutcome
where
    F: Future<Output = TaskOutcome>,
{
    tokio::select! {
        // Polled first: an outcome the work already has wins over a stop
        // that arrived with it.
        biased;
        outcome = work => outcome,
        () = cancel.cancelled() => TaskOutcome::Cancelled,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use tokio::sync::Notify;

    use super::*;

    /// Sets its flag when the work that owns it is dropped or returns.
    struct Ended(Arc<AtomicBool>);

    impl Drop for Ended {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    fn done(answer: &str) -> TaskOutcome {
        TaskOutcome::Done {
            answer: answer.to_string(),
            metadata: None,
        }
    }

    /// A stop ends work that would never end by itself, and the task reports
    /// `Cancelled`. The clock is paused, so the bound on the wait is exact:
    /// it runs out only when nothing is left that could end the task.
    #[tokio::test(start_paused = true)]
    async fn a_cancelled_token_ends_the_work_and_reports_cancelled() {
        let cancel = CancellationToken::new();
        let started = Arc::new(Notify::new());
        let ended = Arc::new(AtomicBool::new(false));
        let work = {
            let (started, ended) = (started.clone(), Ended(ended.clone()));
            async move {
                let _ended = ended;
                started.notify_one();
                std::future::pending::<TaskOutcome>().await
            }
        };
        let stop = cancel.clone();
        let task = tokio::spawn(async move { until_cancelled(&stop, work).await });

        // The work is running, and nothing but the stop will end it.
        started.notified().await;
        assert!(!ended.load(Ordering::SeqCst));
        cancel.cancel();

        let outcome = tokio::time::timeout(Duration::from_secs(60), task)
            .await
            .expect("the stop did not end the task")
            .expect("the task does not panic");
        assert!(matches!(outcome, TaskOutcome::Cancelled), "{outcome:?}");
        assert!(ended.load(Ordering::SeqCst), "the work was not dropped");
    }

    /// Work that ends by itself is reported as it ended: done or failed.
    #[tokio::test]
    async fn finished_work_is_reported_as_it_ended() {
        let cancel = CancellationToken::new();
        let outcome = until_cancelled(&cancel, async { done("ok") }).await;
        assert!(matches!(outcome, TaskOutcome::Done { ref answer, .. } if answer == "ok"));

        let failed = async { TaskOutcome::Failed("no".to_string()) };
        let outcome = until_cancelled(&cancel, failed).await;
        assert!(matches!(outcome, TaskOutcome::Failed(ref why) if why == "no"));
        assert!(!cancel.is_cancelled(), "the helper never fires the token");
    }

    /// A stop that arrives with the work's outcome does not replace it: the
    /// work did end, and saying `Cancelled` would hide what it did.
    #[tokio::test]
    async fn an_outcome_already_there_wins_over_the_stop() {
        let cancel = CancellationToken::new();
        cancel.cancel();
        let outcome = until_cancelled(&cancel, async { done("first") }).await;
        assert!(matches!(outcome, TaskOutcome::Done { ref answer, .. } if answer == "first"));
    }
}
