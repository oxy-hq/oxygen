//! The cycle's rebuild fan-out, with a stop for rebuilds the cycle's cancel
//! reaches before they start.
//!
//! The queue holds no permit and never stops a started rebuild. A rebuild takes
//! one of the process's permits only around a memory-heavy phase that is
//! running, and bounds only its droppable phase (`rebuild::bounded`), so a
//! rebuild waiting on its workspace's publish lock holds no capacity.

use std::future::Future;

use tokio::task::{JoinError, JoinSet};
use tokio_util::sync::CancellationToken;

/// A `JoinSet` of rebuilds that the cycle's cancel can skip before they start.
///
/// A rebuild future is not polled if the cycle was already cancelled when its
/// task first ran, so whatever it does first (the cycle sends `RollupStarted`)
/// happens only for a rebuild that actually runs. A skipped one yields `None`.
pub(super) struct RebuildQueue<T> {
    set: JoinSet<Option<T>>,
    cancel: CancellationToken,
}

impl<T: Send + 'static> RebuildQueue<T> {
    pub(super) fn new(cancel: &CancellationToken) -> Self {
        Self {
            set: JoinSet::new(),
            cancel: cancel.clone(),
        }
    }

    pub(super) fn spawn<F>(&mut self, rebuild: F)
    where
        F: Future<Output = T> + Send + 'static,
    {
        let cancel = self.cancel.clone();
        self.set.spawn(async move {
            if cancel.is_cancelled() {
                return None;
            }
            Some(rebuild.await)
        });
    }

    /// The next finished task: `Ok(None)` for a rebuild skipped because the
    /// cycle was cancelled before it started.
    pub(super) async fn join_next(&mut self) -> Option<Result<Option<T>, JoinError>> {
        self.set.join_next().await
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use tokio_util::sync::CancellationToken;

    use super::RebuildQueue;

    /// Every rebuild of an uncancelled cycle runs and returns its result.
    #[tokio::test]
    async fn every_rebuild_of_an_uncancelled_cycle_runs() {
        let mut queue = RebuildQueue::new(&CancellationToken::new());
        for i in 0..5usize {
            queue.spawn(async move { i });
        }
        let mut ran = Vec::new();
        while let Some(result) = queue.join_next().await {
            ran.push(result.expect("panicked").expect("not cancelled"));
        }
        ran.sort_unstable();
        assert_eq!(ran, (0..5).collect::<Vec<_>>());
    }

    /// A rebuild the cycle's cancel reaches before it starts never runs, so it
    /// never sends `RollupStarted` (the first thing the cycle's rebuild future
    /// does, modelled here by `started`), and comes back `None`.
    #[tokio::test]
    async fn a_rebuild_cancelled_before_it_starts_never_sends_started() {
        let cancel = CancellationToken::new();
        let mut queue = RebuildQueue::new(&cancel);
        let started = Arc::new(AtomicUsize::new(0));
        cancel.cancel();

        for _ in 0..5 {
            let started = Arc::clone(&started);
            queue.spawn(async move {
                started.fetch_add(1, Ordering::SeqCst);
            });
        }
        let mut skipped = 0;
        while let Some(result) = queue.join_next().await {
            assert!(
                result.expect("panicked").is_none(),
                "a cancelled rebuild ran"
            );
            skipped += 1;
        }

        assert_eq!(skipped, 5);
        assert_eq!(
            started.load(Ordering::SeqCst),
            0,
            "a skipped rebuild sent started"
        );
    }
}
