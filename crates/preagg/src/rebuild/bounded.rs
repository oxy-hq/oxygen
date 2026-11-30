//! What a time limit, a cancel, and the process's rebuild permits may touch.
//!
//! A rebuild has two halves. The droppable half has no effect anyone can see,
//! so stopping it anywhere is safe: the old artifact is untouched, and the
//! staging file goes with it (`staging::StagingFile`). It is two memory-heavy
//! phases (connector and CTAS, then the pull into a staging file) with the
//! wait for the workspace's publish lock between them. The publish half
//! (hot-swap, manifest, ledger, mirrors) changes what is served, so it always
//! runs to the end and reports what it really did. A timeout that fired after
//! the publish had begun would report a served rollup as failed, and the
//! failure path could then retract the build it had just published.
//!
//! Two rules follow:
//! - Only the two droppable phases are bounded, by one budget
//!   (`RebuildContext::pull_timeout`) that the waits do not spend. A cancel
//!   stops a phase or a wait.
//! - A process permit ([`process_rebuild_permits`]) is held only while one of
//!   those phases is running, never while waiting for the workspace's lock.
//!   One workspace's queue of rebuilds therefore cannot sit on the worker's
//!   capacity while it waits for its own lock.

use std::future::Future;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use tokio::sync::{Mutex as TokioMutex, OwnedMutexGuard, Semaphore};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::cycle::MAX_CONCURRENT_REBUILDS;

static REBUILD_PERMITS: OnceLock<Arc<Semaphore>> = OnceLock::new();

/// This process's rebuild permits: [`MAX_CONCURRENT_REBUILDS`] of them, shared
/// by every cycle the process runs, whichever workspace it is for.
pub(crate) fn process_rebuild_permits() -> &'static Arc<Semaphore> {
    REBUILD_PERMITS.get_or_init(|| Arc::new(Semaphore::new(MAX_CONCURRENT_REBUILDS)))
}

/// Why the droppable half stopped short of the publish.
pub(crate) enum Halt {
    /// It failed or ran past its budget. Nothing was published.
    Failed(String),
    /// The cycle was cancelled. Nothing was published.
    Cancelled,
}

/// Run `phase`, stopping it at `limit` or when `cancel` fires.
pub(crate) async fn bound_droppable_phase<T, F>(
    phase: F,
    limit: Duration,
    cancel: &CancellationToken,
) -> Result<T, Halt>
where
    F: Future<Output = Result<T, String>>,
{
    tokio::select! {
        biased;
        () = cancel.cancelled() => Err(Halt::Cancelled),
        ran = tokio::time::timeout(limit, phase) => match ran {
            Ok(result) => result.map_err(Halt::Failed),
            Err(_) => Err(Halt::Failed(
                "rebuild timed out before publishing".to_string(),
            )),
        },
    }
}

/// Run one memory-heavy droppable phase under a process permit. The wait for
/// the permit can be cancelled and does not spend `budget`. The phase is bounded
/// by what is left of `budget` and by `cancel`, and `budget` is reduced by the
/// time it ran. The permit is given back as soon as the phase ends.
pub(crate) async fn run_phase<T, F>(
    permits: &Arc<Semaphore>,
    budget: &mut Duration,
    cancel: &CancellationToken,
    phase: F,
) -> Result<T, Halt>
where
    F: Future<Output = Result<T, String>>,
{
    let permit = tokio::select! {
        biased;
        () = cancel.cancelled() => return Err(Halt::Cancelled),
        permit = Arc::clone(permits).acquire_owned() => permit,
    };
    // `Err` only once the semaphore is closed, and nothing closes it.
    let _permit = permit;
    let started = Instant::now();
    let ran = bound_droppable_phase(phase, *budget, cancel).await;
    *budget = budget.saturating_sub(started.elapsed());
    ran
}

/// Take the workspace's publish lock, unless the cycle is cancelled first.
/// A cancel while waiting leaves the lock untouched. Called holding no permit.
pub(crate) async fn lock_unless_cancelled(
    lock: Arc<TokioMutex<()>>,
    cancel: &CancellationToken,
) -> Result<OwnedMutexGuard<()>, Halt> {
    tokio::select! {
        biased;
        () = cancel.cancelled() => Err(Halt::Cancelled),
        guard = lock.lock_owned() => Ok(guard),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::Duration;

    use tokio::sync::{Mutex as TokioMutex, Semaphore, mpsc, oneshot};
    use tokio_util::sync::CancellationToken;

    use super::{
        Halt, bound_droppable_phase, lock_unless_cancelled, process_rebuild_permits, run_phase,
    };
    use crate::cycle::MAX_CONCURRENT_REBUILDS;
    use crate::rebuild::staging::StagingFile;

    /// Generous: only a test that is broken waits this long.
    const HANG: Duration = Duration::from_secs(5);

    fn cap() -> Arc<Semaphore> {
        Arc::new(Semaphore::new(MAX_CONCURRENT_REBUILDS))
    }

    /// A stand-in phase that counts itself as running across a few scheduler
    /// turns, recording the most that ever ran at once.
    async fn counted(running: Arc<AtomicUsize>, peak: Arc<AtomicUsize>) -> Result<(), String> {
        let now = running.fetch_add(1, Ordering::SeqCst) + 1;
        peak.fetch_max(now, Ordering::SeqCst);
        for _ in 0..10 {
            tokio::task::yield_now().await;
        }
        running.fetch_sub(1, Ordering::SeqCst);
        Ok(())
    }

    #[test]
    fn every_cycle_draws_from_the_same_process_permits() {
        assert!(Arc::ptr_eq(
            process_rebuild_permits(),
            process_rebuild_permits()
        ));
    }

    /// A builder-generation change makes every built rollup in every
    /// workspace stale at once, and on staging the OOM followed ~30 concurrent
    /// CTAS phases. Ten rebuilds over three workspaces, each with a CTAS phase,
    /// its workspace's lock, and a pull phase: no more than the cap of those
    /// phases may ever run together, and the cap is actually used.
    #[tokio::test]
    async fn phases_across_workspaces_never_exceed_the_cap() {
        let permits = cap();
        let cancel = CancellationToken::new();
        let locks: Vec<_> = (0..3).map(|_| Arc::new(TokioMutex::new(()))).collect();
        let running = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));

        let mut rebuilds = tokio::task::JoinSet::new();
        for i in 0..10usize {
            let (permits, cancel) = (Arc::clone(&permits), cancel.clone());
            let lock = Arc::clone(&locks[i % 3]);
            let (running, peak) = (Arc::clone(&running), Arc::clone(&peak));
            rebuilds.spawn(async move {
                let mut budget = HANG;
                let ctas = counted(Arc::clone(&running), Arc::clone(&peak));
                run_phase(&permits, &mut budget, &cancel, ctas)
                    .await
                    .ok()
                    .expect("ctas");
                let _guard = lock_unless_cancelled(lock, &cancel)
                    .await
                    .ok()
                    .expect("lock");
                let pull = counted(running, peak);
                run_phase(&permits, &mut budget, &cancel, pull)
                    .await
                    .ok()
                    .expect("pull");
            });
        }
        while let Some(done) = rebuilds.join_next().await {
            done.expect("rebuild panicked");
        }

        let peak = peak.load(Ordering::SeqCst);
        assert!(
            peak <= MAX_CONCURRENT_REBUILDS,
            "{peak} phases ran at once; the cap is {MAX_CONCURRENT_REBUILDS}"
        );
        assert_eq!(
            peak, MAX_CONCURRENT_REBUILDS,
            "the cap serialized the phases"
        );
        assert_eq!(permits.available_permits(), MAX_CONCURRENT_REBUILDS);
    }

    /// `n` rebuilds of one workspace that run their CTAS phase and then wait on
    /// `lock`. Returns once every one of them has reached the lock.
    async fn rebuilds_reaching_the_lock(
        n: usize,
        permits: &Arc<Semaphore>,
        lock: &Arc<TokioMutex<()>>,
        cancel: &CancellationToken,
    ) -> tokio::task::JoinSet<()> {
        let (reached_tx, mut reached_rx) = mpsc::unbounded_channel();
        let mut rebuilds = tokio::task::JoinSet::new();
        for _ in 0..n {
            let (permits, cancel) = (Arc::clone(permits), cancel.clone());
            let (lock, reached_tx) = (Arc::clone(lock), reached_tx.clone());
            rebuilds.spawn(async move {
                let mut budget = HANG;
                let ctas = async { Ok::<_, String>(()) };
                run_phase(&permits, &mut budget, &cancel, ctas)
                    .await
                    .ok()
                    .expect("ctas");
                let _ = reached_tx.send(());
                lock_unless_cancelled(lock, &cancel)
                    .await
                    .ok()
                    .expect("lock");
            });
        }
        for _ in 0..n {
            reached_rx.recv().await.expect("a rebuild reaches the lock");
        }
        rebuilds
    }

    /// `n` phases that each take a permit and hold it until `gate` opens.
    /// Returns once all of them are running, or fails if they cannot start.
    async fn phases_running(
        n: usize,
        permits: &Arc<Semaphore>,
        gate: &Arc<Semaphore>,
        cancel: &CancellationToken,
    ) -> tokio::task::JoinSet<()> {
        let (running_tx, mut running_rx) = mpsc::unbounded_channel();
        let mut phases = tokio::task::JoinSet::new();
        for _ in 0..n {
            let (permits, cancel) = (Arc::clone(permits), cancel.clone());
            let (gate, running_tx) = (Arc::clone(gate), running_tx.clone());
            phases.spawn(async move {
                let mut budget = HANG;
                let pull = async move {
                    let _ = running_tx.send(());
                    let _held = gate.acquire().await.expect("open");
                    Ok::<_, String>(())
                };
                run_phase(&permits, &mut budget, &cancel, pull)
                    .await
                    .ok()
                    .expect("pull");
            });
        }
        for _ in 0..n {
            tokio::time::timeout(HANG, running_rx.recv())
                .await
                .expect("a phase could not get a permit")
                .expect("the phase runs");
        }
        phases
    }

    /// F6: one workspace's rebuilds that have finished their CTAS and wait on
    /// that workspace's lock hold no permits, so another workspace can still
    /// run as many phases at once as the cap allows.
    #[tokio::test]
    async fn rebuilds_waiting_on_their_workspace_lock_hold_no_permits() {
        let (permits, cancel) = (cap(), CancellationToken::new());
        let lock_a = Arc::new(TokioMutex::new(()));
        // Workspace A's lock is busy (another rebuild of A is publishing).
        let publishing_a = Arc::clone(&lock_a).lock_owned().await;

        let mut workspace_a = rebuilds_reaching_the_lock(4, &permits, &lock_a, &cancel).await;
        tokio::task::yield_now().await;
        assert_eq!(
            permits.available_permits(),
            MAX_CONCURRENT_REBUILDS,
            "rebuilds waiting on their workspace's lock hold permits"
        );

        // Workspace B takes every permit while A's rebuilds wait.
        let gate = Arc::new(Semaphore::new(0));
        let mut workspace_b =
            phases_running(MAX_CONCURRENT_REBUILDS, &permits, &gate, &cancel).await;
        assert_eq!(permits.available_permits(), 0);

        gate.add_permits(MAX_CONCURRENT_REBUILDS);
        drop(publishing_a);
        while let Some(done) = workspace_b.join_next().await {
            done.expect("B panicked");
        }
        while let Some(done) = workspace_a.join_next().await {
            done.expect("A panicked");
        }
    }

    /// A cancel while waiting for a permit stops the rebuild before its phase
    /// runs, and leaves no permit held.
    #[tokio::test]
    async fn a_cancel_while_waiting_for_a_permit_never_runs_the_phase() {
        let permits = Arc::new(Semaphore::new(1));
        let held = Arc::clone(&permits).acquire_owned().await.expect("open");
        let cancel = CancellationToken::new();
        let ran = Arc::new(AtomicBool::new(false));

        let (waiter_permits, waiter_cancel, waiter_ran) =
            (Arc::clone(&permits), cancel.clone(), Arc::clone(&ran));
        let waiter = tokio::spawn(async move {
            let mut budget = HANG;
            let phase = async move {
                waiter_ran.store(true, Ordering::SeqCst);
                Ok::<_, String>(())
            };
            matches!(
                run_phase(&waiter_permits, &mut budget, &waiter_cancel, phase).await,
                Err(Halt::Cancelled)
            )
        });
        tokio::task::yield_now().await;
        cancel.cancel();

        let cancelled = tokio::time::timeout(HANG, waiter)
            .await
            .expect("the cancel never stopped the wait")
            .expect("waiter panicked");
        assert!(
            cancelled,
            "a cancel while waiting for a permit must be Cancelled"
        );
        assert!(
            !ran.load(Ordering::SeqCst),
            "the phase ran after the cancel"
        );
        drop(held);
        assert_eq!(
            permits.available_permits(),
            1,
            "the cancelled waiter holds a permit"
        );
    }

    /// A cancel while waiting for the publish lock stops the rebuild before it
    /// publishes, without ever taking the lock.
    #[tokio::test]
    async fn a_cancel_while_waiting_for_the_lock_never_takes_it() {
        let lock = Arc::new(TokioMutex::new(()));
        let holder = Arc::clone(&lock).lock_owned().await;
        let cancel = CancellationToken::new();

        let (waiter_lock, waiter_cancel) = (Arc::clone(&lock), cancel.clone());
        let waiter = tokio::spawn(async move {
            matches!(
                lock_unless_cancelled(waiter_lock, &waiter_cancel).await,
                Err(Halt::Cancelled)
            )
        });
        tokio::task::yield_now().await;
        cancel.cancel();

        // Settles while the holder still has the lock: it never waited it out.
        let cancelled = tokio::time::timeout(HANG, waiter)
            .await
            .expect("the cancel never stopped the wait")
            .expect("waiter panicked");
        assert!(cancelled, "a cancel while waiting must be Cancelled");
        drop(holder);
        assert!(
            lock.try_lock().is_ok(),
            "the cancelled waiter left the lock held"
        );
    }

    /// Two rebuilds of the same rollup (overlapping cycles for one workspace):
    /// the second takes the publish lock only after the first has published.
    #[tokio::test(start_paused = true)]
    async fn a_second_rebuild_waits_for_the_first_to_publish() {
        let lock = Arc::new(TokioMutex::new(()));
        let cancel = CancellationToken::new();
        let first = lock_unless_cancelled(Arc::clone(&lock), &cancel).await;
        let first = first.ok().expect("the first rebuild takes the lock");
        let first_published = Arc::new(AtomicBool::new(false));

        let second_published = Arc::clone(&first_published);
        let (second_lock, second_cancel) = (Arc::clone(&lock), cancel.clone());
        let mut second = tokio::spawn(async move {
            let guard = lock_unless_cancelled(second_lock, &second_cancel).await;
            let _guard = guard.ok().expect("the second rebuild takes the lock");
            second_published.load(Ordering::SeqCst)
        });

        assert!(
            tokio::time::timeout(Duration::from_millis(50), &mut second)
                .await
                .is_err(),
            "the second rebuild took the lock while the first held it"
        );
        first_published.store(true, Ordering::SeqCst);
        drop(first);

        let saw_first_publish = tokio::time::timeout(HANG, second)
            .await
            .expect("the second rebuild never got the lock")
            .expect("second rebuild panicked");
        assert!(
            saw_first_publish,
            "the second rebuild ran before the first published"
        );
    }

    /// One budget covers both phases, and waiting for a permit does not spend
    /// it: a first phase that waited longer than the whole budget still runs,
    /// and a second phase that alone fits the budget but not what is left of
    /// it times out. On a paused clock, so every duration is exact.
    #[tokio::test(start_paused = true)]
    async fn the_budget_is_shared_by_the_phases_and_not_spent_waiting() {
        let permits = Arc::new(Semaphore::new(1));
        let cancel = CancellationToken::new();
        let held = Arc::clone(&permits).acquire_owned().await.expect("open");
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(1500)).await;
            drop(held);
        });

        let mut budget = Duration::from_millis(1000);
        let slow = || async {
            tokio::time::sleep(Duration::from_millis(600)).await;
            Ok::<_, String>(())
        };
        let first = run_phase(&permits, &mut budget, &cancel, slow()).await;
        assert!(
            first.is_ok(),
            "the wait for a permit was counted against the budget"
        );
        assert_eq!(
            budget,
            Duration::from_millis(400),
            "the first phase's 600 ms, and only that, comes off the budget"
        );

        let second = run_phase(&permits, &mut budget, &cancel, slow()).await;
        assert!(
            matches!(second, Err(Halt::Failed(e)) if e.contains("timed out")),
            "the second phase ran on a fresh budget"
        );
    }

    /// One rebuild's pull as the cycle runs it: under a permit, writing its
    /// staging file and then never finishing, with a publish that runs only
    /// if the pull got through.
    struct Pull {
        permits: Arc<Semaphore>,
        cancel: CancellationToken,
        budget: Duration,
        staging_path: PathBuf,
        published: Arc<AtomicBool>,
    }

    impl Pull {
        fn new(budget: Duration, dir: &tempfile::TempDir) -> Self {
            Self {
                permits: Arc::new(Semaphore::new(1)),
                cancel: CancellationToken::new(),
                budget,
                staging_path: dir.path().join("orders__abc.parquet.1.1.tmp"),
                published: Arc::new(AtomicBool::new(false)),
            }
        }

        async fn run(mut self, pulling: oneshot::Sender<()>) -> Result<(), Halt> {
            let path = self.staging_path;
            let pull = async move {
                let staging = StagingFile::new(path);
                std::fs::write(staging.path(), b"partial pull").expect("write staging");
                let _ = pulling.send(());
                std::future::pending::<()>().await;
                Ok::<_, String>(staging)
            };
            let _staged = run_phase(&self.permits, &mut self.budget, &self.cancel, pull).await?;
            self.published.store(true, Ordering::SeqCst);
            Ok(())
        }
    }

    /// A warehouse that stops answering mid-pull must not hold a process-wide
    /// permit forever: at the budget the pull is dropped, the rebuild fails
    /// before publishing, its permit comes back, and its partial staging file
    /// is removed.
    #[tokio::test(start_paused = true)]
    async fn a_pull_past_the_budget_fails_before_publishing_and_cleans_up() {
        let dir = tempfile::tempdir().expect("tempdir");
        let pull = Pull::new(Duration::from_millis(20), &dir);
        let (permits, path) = (Arc::clone(&pull.permits), pull.staging_path.clone());
        let published = Arc::clone(&pull.published);
        let (pulling_tx, _pulling_rx) = oneshot::channel();

        let outcome = tokio::time::timeout(HANG, tokio::spawn(pull.run(pulling_tx)))
            .await
            .expect("the budget never ran out")
            .expect("rebuild panicked");

        match outcome {
            Err(Halt::Failed(e)) => assert!(e.contains("timed out"), "unexpected error: {e}"),
            _ => panic!("a pull past the budget must fail"),
        }
        assert_eq!(
            permits.available_permits(),
            1,
            "the permit was not returned"
        );
        assert!(!path.exists(), "the partial staging file was left on disk");
        assert!(
            !published.load(Ordering::SeqCst),
            "a timed-out pull published"
        );
    }

    /// A cancel during the pull stops it the same way, but as `Cancelled`, not
    /// a failure: it says nothing about the rollup's artifact.
    #[tokio::test]
    async fn a_cancel_during_the_pull_stops_it_before_publishing_and_cleans_up() {
        let dir = tempfile::tempdir().expect("tempdir");
        let pull = Pull::new(HANG * 2, &dir);
        let (permits, path) = (Arc::clone(&pull.permits), pull.staging_path.clone());
        let (published, cancel) = (Arc::clone(&pull.published), pull.cancel.clone());
        let (pulling_tx, pulling_rx) = oneshot::channel();

        let task = tokio::spawn(pull.run(pulling_tx));
        pulling_rx.await.expect("the pull starts");
        cancel.cancel();
        let outcome = tokio::time::timeout(HANG, task)
            .await
            .expect("the cancel never stopped the pull")
            .expect("rebuild panicked");

        assert!(
            matches!(outcome, Err(Halt::Cancelled)),
            "a cancelled pull must be Cancelled"
        );
        assert_eq!(
            permits.available_permits(),
            1,
            "the permit was not returned"
        );
        assert!(!path.exists(), "the partial staging file was left on disk");
        assert!(
            !published.load(Ordering::SeqCst),
            "a cancelled pull published"
        );
    }

    #[tokio::test]
    async fn a_phase_that_ends_in_time_passes_its_result_through() {
        let cancel = CancellationToken::new();
        let ok = bound_droppable_phase(async { Ok::<_, String>(7) }, HANG, &cancel).await;
        assert!(matches!(ok, Ok(7)));
        let err = bound_droppable_phase(
            async { Err::<u8, _>("ctas failed".to_string()) },
            HANG,
            &cancel,
        )
        .await;
        assert!(matches!(err, Err(Halt::Failed(e)) if e == "ctas failed"));
    }
}
