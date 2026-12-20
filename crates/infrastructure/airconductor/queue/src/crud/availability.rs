//! Was the database reachable? What the reaper asks before it reads a silent
//! claim as a dead worker.
//!
//! A claim is reaped when its heartbeat is older than its visibility timeout
//! (60 s unless the task says otherwise). That reads silence as death, and a
//! worker is silent for two reasons: it died, or it could not reach the
//! database. After an outage longer than the timeout every claim in the fleet
//! is silent at once, and the first reaper pass to run would requeue or
//! dead-letter all of them while their workers are still running them. Each
//! worker then finds its claim gone at its next beat and cancels the work, so
//! one database failover (one to two minutes on Multi-AZ) costs the fleet
//! everything in flight, a claim from every task's crash budget, and the
//! tasks already on their last claim.
//!
//! So silence is counted from when the database could last hear a beat:
//!
//! - **Each process watches its own reach** ([`AvailabilityWatch`], probed
//!   every [`PROBE_INTERVAL`] by a task of its own). While its probe fails, it
//!   reaps nothing ([`locally_unreachable`]).
//! - **Coming back from an outage, it says so for everyone**
//!   ([`mark_recovered`] sets `agentic_queue_clock.available_since`), because
//!   a process that booted after the outage saw none of it.
//! - **No claim is older than that moment** ([`available_since_sql`], part of
//!   both reaper statements and of the run-lease checks). A claim is reaped
//!   when its heartbeat *and* the database's return are both older than its
//!   visibility timeout, so after an outage every claim has its whole timeout
//!   again: a live worker beats in that time and is left alone, a dead one
//!   stays silent and is reaped as before. A run's driver lease is read the
//!   same way against its own TTL.
//!
//! Why the whole timeout and not a few seconds: for a while after the
//! database returns a pool hands out connections slowly (22 s to acquire one,
//! measured on a box after a 90 s stop), and a beat waits in that queue with
//! everything else.
//!
//! What it costs: a worker that really died during an outage is reaped one
//! visibility timeout after the database returns (60 s unless the task says
//! otherwise), not at once. A blip shorter than [`OUTAGE_MIN`] changes
//! nothing, and cannot strand a beat: a claim is at most one interval old
//! when it starts and beats within one interval of its end.
//!
//! One process whose own connection keeps failing for [`OUTAGE_MIN`] and
//! coming back reports each return, and each report gives every claim its
//! timeout again. That delays reaping and loses nothing, and each report is a
//! warning in that process's log; the other direction, a reaper that requeues
//! live work, is the one that costs tasks.
//!
//! The clock is one row that is written only when an outage ends. A healthy
//! fleet never writes it, and a database that has never failed reaps exactly
//! as it did before the row existed.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use sea_orm::{ConnectionTrait, DbErr};

/// How often a process checks that it can reach the database.
pub const PROBE_INTERVAL: Duration = Duration::from_secs(5);

/// How long one probe, or the write that reports a recovery, may take.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(3);

/// A failure shorter than this is a blip: two probes in a row have to fail.
pub const OUTAGE_MIN: Duration = Duration::from_secs(10);

/// `true` while this process's own probe is failing.
static UNREACHABLE: AtomicBool = AtomicBool::new(false);

/// This process cannot reach the database, or could not a moment ago and has
/// not yet seen a probe succeed. A reaper pass that runs now would be reading
/// heartbeats nobody could write.
pub fn locally_unreachable() -> bool {
    UNREACHABLE.load(Ordering::Relaxed)
}

/// When the database last came back from an outage anyone reported, as a SQL
/// expression: the epoch when none has been.
///
/// A missing row reads as the epoch too: the migration writes it, and a
/// reaper that never ran again would be worse than the hazard this guards.
pub fn available_since_sql() -> &'static str {
    "COALESCE((SELECT available_since FROM agentic_queue_clock LIMIT 1), 'epoch'::timestamptz)"
}

/// One round trip, naming no table: a probe that failed because a table is
/// missing would hold the reaper for ever.
pub async fn probe(db: &impl ConnectionTrait) -> Result<(), DbErr> {
    db.execute_unprepared("SELECT 1").await.map(|_| ())
}

/// Tell every process the database has just come back.
pub async fn mark_recovered(db: &impl ConnectionTrait) -> Result<(), DbErr> {
    db.execute_unprepared(
        "INSERT INTO agentic_queue_clock (id, available_since) VALUES (TRUE, now()) \
         ON CONFLICT (id) DO UPDATE SET available_since = now()",
    )
    .await
    .map(|_| ())
}

/// What one probe means, given the ones before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Reachable, as it was.
    Steady,
    /// Not reachable.
    Failing,
    /// Reachable again after less than [`OUTAGE_MIN`].
    Blip,
    /// Reachable again after an outage: report it, then call
    /// [`AvailabilityWatch::reported`].
    Recovered { down_for: Duration },
}

/// One process's record of whether it can reach the database.
#[derive(Debug, Default)]
pub struct AvailabilityWatch {
    failing_since: Option<Instant>,
}

impl AvailabilityWatch {
    /// Record a probe taken at `now`.
    ///
    /// A recovery stays pending until [`Self::reported`]: if the report cannot
    /// be written the database is not back, and the next probe says
    /// `Recovered` again.
    pub fn observe(&mut self, reachable: bool, now: Instant) -> Verdict {
        match (reachable, self.failing_since) {
            (false, _) => {
                self.failing_since.get_or_insert(now);
                UNREACHABLE.store(true, Ordering::Relaxed);
                Verdict::Failing
            }
            (true, None) => Verdict::Steady,
            (true, Some(since)) => {
                let down_for = now.saturating_duration_since(since);
                if down_for >= OUTAGE_MIN {
                    return Verdict::Recovered { down_for };
                }
                self.clear();
                Verdict::Blip
            }
        }
    }

    /// The recovery was written for the fleet; this process reaps again, and
    /// every claim's silence now counts from that moment.
    pub fn reported(&mut self) {
        self.clear();
    }

    fn clear(&mut self) {
        self.failing_since = None;
        UNREACHABLE.store(false, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(start: Instant, secs: u64) -> Instant {
        start + Duration::from_secs(secs)
    }

    // One test, because the flag is the process's: nextest gives each test its
    // own process, but `cargo test` would run two of these side by side.
    #[test]
    fn a_process_holds_its_reaper_through_an_outage_and_until_it_is_reported() {
        let t0 = Instant::now();
        let mut watch = AvailabilityWatch::default();
        assert_eq!(watch.observe(true, t0), Verdict::Steady);
        assert!(!locally_unreachable());

        // One failed probe and the next one fine: a blip, nothing to report.
        assert_eq!(watch.observe(false, at(t0, 5)), Verdict::Failing);
        assert!(locally_unreachable(), "held from the first failed probe");
        assert_eq!(watch.observe(true, at(t0, 10)), Verdict::Blip);
        assert!(!locally_unreachable());

        // An outage: measured from the first failure, not the latest.
        assert_eq!(watch.observe(false, at(t0, 20)), Verdict::Failing);
        assert_eq!(watch.observe(false, at(t0, 25)), Verdict::Failing);
        let back = watch.observe(true, at(t0, 95));
        assert_eq!(
            back,
            Verdict::Recovered {
                down_for: Duration::from_secs(75)
            }
        );
        assert!(
            locally_unreachable(),
            "still held: the recovery has not been written for the fleet"
        );

        // The report failed (the database went away again): still pending.
        assert!(matches!(
            watch.observe(true, at(t0, 100)),
            Verdict::Recovered { .. }
        ));
        watch.reported();
        assert!(!locally_unreachable());
        assert_eq!(watch.observe(true, at(t0, 105)), Verdict::Steady);
    }
}
