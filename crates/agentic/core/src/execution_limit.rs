//! Execution limits: how long one attempt of a queued task may run.
//!
//! A worker that holds a claim proves it is alive by beating, and a task that
//! hangs keeps beating, so nothing else ever ends it. The limit is the bound:
//! a start-to-close time for one attempt, counted from the claim. The design,
//! with the reason for each kind's number, is `internal-docs/worker-fleet.md`
//! ("Every attempt has an execution limit"); this module is its vocabulary.
//!
//! **What is here.** [`ExecutionLimits`], a value keyed on the task's
//! `source_type` like [`crate::lane::LaneMap`]: this crate names the limits
//! of its own kinds ([`ExecutionLimits::builtin`]) and a host adds its custom
//! kinds' ([`ExecutionLimits::with_kinds`]), so the kernel holds no table of
//! every domain's kinds. And the two failures a limit produces
//! ([`timed_out`], [`timed_out_still_running`]), whose texts are a contract:
//! the queue reads the second to refuse a retry ([`is_unstopped_timeout`]).
//!
//! **What enforces it.** `oxy-airconductor-worker`'s `Worker`, for every task
//! it claims. A task driven without one (a chat root, a virtual worker) has
//! no limit.

use std::collections::BTreeMap;
use std::time::Duration;

use crate::task_kind::AIRWAY_SOURCE_TYPE;

/// The limit of a kind nobody gave one: six hours.
///
/// A backstop, not a target. It is the longest bound the code already states
/// for work on this queue (an Airway run's pipeline lease, 6 h), and about
/// 3.5 times the longest run seen to succeed (1 h 41 min, see
/// [`crate::airconductor::DEFAULT_SUSPEND_TIMEOUT`]). A kind whose healthy
/// runs are known to be shorter gets its own row; one that is not known
/// keeps this, so a limit never fails work that was only slow.
pub const DEFAULT_EXECUTION_LIMIT: Duration = Duration::from_secs(6 * 60 * 60);

/// An Airway run's limit: the TTL of its pipeline lease
/// (`agentic_airway`'s `pipeline_lease::LEASE_TTL_SECS`, which nothing renews
/// during a run). An attempt still running past it could run beside the next
/// holder of the lease. `agentic-pipeline` holds the two equal.
pub const AIRWAY_EXECUTION_LIMIT: Duration = Duration::from_secs(6 * 60 * 60);

/// How long a task has to end once its limit stopped it: thirty seconds.
///
/// A task that observes its cancel token ends in well under a second. One
/// that is blocked where no token reaches (a synchronous call, a query with
/// no timeout) never does, and the worker must not wait on it for ever.
pub const DEFAULT_STOP_GRACE: Duration = Duration::from_secs(30);

/// One attempt's bound, as the worker enforces it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExecutionLimit {
    /// How long the attempt may run, from its claim.
    pub limit: Duration,
    /// How long it then has to end before the worker gives up on it.
    pub stop_grace: Duration,
}

/// The execution limit of each task kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutionLimits {
    /// The limit of a kind with no row. `None`: such a kind has no limit.
    default: Option<Duration>,
    /// kind (`source_type`) → limit.
    kinds: BTreeMap<String, Duration>,
    stop_grace: Duration,
}

impl Default for ExecutionLimits {
    /// [`Self::builtin`]: an executor nobody configured still bounds its tasks.
    fn default() -> Self {
        Self::builtin()
    }
}

impl ExecutionLimits {
    /// The limits of the kinds this crate defines, and
    /// [`DEFAULT_EXECUTION_LIMIT`] for every other kind.
    ///
    /// | kind | limit | why |
    /// | --- | --- | --- |
    /// | `airway` | 6 h | its pipeline lease's TTL: past it another run may hold the lease |
    /// | every other kind | 6 h | the backstop |
    ///
    /// `airway` equals the backstop today and has its own row because its
    /// reason is its own: raise the backstop and this must stay at the lease.
    pub fn builtin() -> Self {
        Self::new(DEFAULT_EXECUTION_LIMIT)
            .with_kinds(&[(AIRWAY_SOURCE_TYPE, AIRWAY_EXECUTION_LIMIT)])
    }

    /// Limits with `default` for every kind and no rows.
    pub fn new(default: Duration) -> Self {
        Self {
            default: Some(default),
            kinds: BTreeMap::new(),
            stop_grace: DEFAULT_STOP_GRACE,
        }
    }

    /// No limit for any kind without a row of its own.
    pub fn unlimited() -> Self {
        Self {
            default: None,
            kinds: BTreeMap::new(),
            stop_grace: DEFAULT_STOP_GRACE,
        }
    }

    /// Give each `(kind, limit)` its row, replacing a row the kind had.
    ///
    /// # Panics
    ///
    /// When a limit is zero: it would fail every task of the kind at its
    /// claim. A composition bug in a table written once, at boot.
    pub fn with_kinds(mut self, rows: &[(&str, Duration)]) -> Self {
        for (kind, limit) in rows {
            assert!(!limit.is_zero(), "the limit of `{kind}` is zero");
            self.kinds.insert((*kind).to_string(), *limit);
        }
        self
    }

    /// Wait `stop_grace` for a stopped task to end.
    pub fn with_stop_grace(mut self, stop_grace: Duration) -> Self {
        self.stop_grace = stop_grace;
        self
    }

    /// The limit of a task of `kind` (its `source_type`).
    pub fn limit_of(&self, kind: &str) -> Option<ExecutionLimit> {
        let limit = self.kinds.get(kind).copied().or(self.default)?;
        Some(ExecutionLimit {
            limit,
            stop_grace: self.stop_grace,
        })
    }

    /// Every kind with a row of its own, in kind order.
    pub fn rows(&self) -> impl Iterator<Item = (&str, Duration)> + '_ {
        self.kinds
            .iter()
            .map(|(kind, limit)| (kind.as_str(), *limit))
    }
}

/// How every failure a limit produces starts. A host may name it in a
/// `RetryPolicy::retry_on` to retry its timeouts and nothing else.
pub const TIMED_OUT_PREFIX: &str = "timed out: ";

/// How [`timed_out_still_running`] starts. Read by [`is_unstopped_timeout`].
const STILL_RUNNING_PREFIX: &str = "timed out: still running";

/// The failure of an attempt its limit stopped.
pub fn timed_out(limit: Duration) -> String {
    format!(
        "{TIMED_OUT_PREFIX}stopped after its {} execution limit",
        spell(limit)
    )
}

/// The failure of an attempt that passed its limit and did not end when
/// stopped. The queue never retries it ([`is_unstopped_timeout`]): the
/// attempt may still be running, and a second one beside it is the duplicate
/// execution a retry must never be.
pub fn timed_out_still_running(limit: Duration, stop_grace: Duration) -> String {
    format!(
        "{STILL_RUNNING_PREFIX} {} after it was stopped at its {} execution limit; \
         not retried, because this attempt may not have ended",
        spell(stop_grace),
        spell(limit)
    )
}

/// Is `error` [`timed_out_still_running`]'s?
pub fn is_unstopped_timeout(error: &str) -> bool {
    error.starts_with(STILL_RUNNING_PREFIX)
}

/// `d` as a person reads a limit: `6 h`, `90 min`, `45 s`, `250 ms`.
fn spell(d: Duration) -> String {
    let secs = d.as_secs();
    if secs == 0 {
        format!("{} ms", d.as_millis())
    } else if secs % 3600 == 0 {
        format!("{} h", secs / 3600)
    } else if secs % 60 == 0 {
        format!("{} min", secs / 60)
    } else {
        format!("{secs} s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kind_with_no_row_gets_the_default_and_a_row_wins() {
        let limits = ExecutionLimits::new(Duration::from_secs(600))
            .with_kinds(&[("app_function", Duration::from_secs(60))]);
        assert_eq!(
            limits.limit_of("app_function").map(|l| l.limit),
            Some(Duration::from_secs(60))
        );
        assert_eq!(
            limits.limit_of("never_placed").map(|l| l.limit),
            Some(Duration::from_secs(600))
        );
    }

    #[test]
    fn unlimited_bounds_only_the_kinds_given_a_row() {
        let limits =
            ExecutionLimits::unlimited().with_kinds(&[("airway", Duration::from_secs(60))]);
        assert!(limits.limit_of("airway").is_some());
        assert_eq!(limits.limit_of("analytics"), None);
    }

    #[test]
    fn the_builtin_table_bounds_every_kind() {
        let limits = ExecutionLimits::default();
        for kind in ["analytics", "workflow", "workflow_step", "anything_new"] {
            assert_eq!(
                limits.limit_of(kind).map(|l| l.limit),
                Some(DEFAULT_EXECUTION_LIMIT),
                "{kind}"
            );
        }
        assert_eq!(
            limits.rows().collect::<Vec<_>>(),
            vec![(AIRWAY_SOURCE_TYPE, AIRWAY_EXECUTION_LIMIT)]
        );
    }

    #[test]
    #[should_panic(expected = "the limit of `airway` is zero")]
    fn a_zero_limit_is_refused() {
        let _ = ExecutionLimits::builtin().with_kinds(&[("airway", Duration::ZERO)]);
    }

    #[test]
    fn only_the_unstopped_timeout_is_marked_never_to_retry() {
        let limit = Duration::from_secs(3600);
        let stopped = timed_out(limit);
        let hung = timed_out_still_running(limit, Duration::from_secs(30));
        assert_eq!(stopped, "timed out: stopped after its 1 h execution limit");
        assert!(
            hung.starts_with("timed out: still running 30 s after"),
            "{hung}"
        );
        assert!(!is_unstopped_timeout(&stopped));
        assert!(is_unstopped_timeout(&hung));
        // Both are a timeout to a policy that retries on one.
        assert!(stopped.starts_with(TIMED_OUT_PREFIX) && hung.starts_with(TIMED_OUT_PREFIX));
    }

    #[test]
    fn a_limit_is_spelled_in_its_largest_whole_unit() {
        assert_eq!(spell(Duration::from_secs(6 * 3600)), "6 h");
        assert_eq!(spell(Duration::from_secs(90 * 60)), "90 min");
        assert_eq!(spell(Duration::from_secs(45)), "45 s");
        assert_eq!(spell(Duration::from_millis(250)), "250 ms");
    }
}
