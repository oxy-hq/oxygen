//! How long one attempt of each host task kind may run.
//!
//! `agentic_core::execution_limit` holds the mechanism, the six-hour backstop
//! every kind gets and the row of the one kind the kernel defines (`airway`).
//! This is the host's table, declared beside the lanes because both key on a
//! run's `source_type`. A kind is here only when its own code already bounds
//! its work far below the backstop, so the row fails nothing healthy:
//!
//! | kind | limit | what its own code bounds |
//! | --- | --- | --- |
//! | `app_function` | 30 min | one invocation is capped at 300 s, and its record is reaped as dead at 900 s |
//! | `isolation_agent` | 1 h | a run of at most 600 s, a 10 min wait for a sandbox, a sandbox that lives 15 min |
//! | `isolation_probe` | 1 h | a probe of at most 900 s in a sandbox that lives 15 min |
//! | `custom_app_usage_backfill` | 1 h | a pass stops at its 10 min budget and ends, saying it paused |
//! | `oltp_changes_relay` | 30 min | a pass stops at its 60 s budget, under a 120 s lease |
//! | `airway_backfill_range` | 6 h | the Airway pipeline lease it takes (not renewed): past its TTL another run may hold it |
//!
//! Each limit is several times the kind's own bound: it exists for the
//! attempt that got past that bound by hanging, not to tighten it. Every
//! other kind keeps the backstop, and the kinds whose own bound an operator
//! can raise by environment variable (a decision run's wall clock, a preview
//! sample, a sandbox migration) are left there on purpose: a row here would
//! silently cap the override. Design: `internal-docs/worker-fleet.md`,
//! "Every attempt has an execution limit".

use std::time::Duration;

use agentic_core::app_function_task::APP_FUNCTION_KIND;
use agentic_core::execution_limit::{AIRWAY_EXECUTION_LIMIT, ExecutionLimits};
use agentic_runtime::airway::backfill::AIRWAY_BACKFILL_RANGE_KIND;

/// Written out because this crate is beside the surfaces that own them, not
/// above them; `oxy-server`'s `execution_limits_name_the_real_kinds` test
/// holds each to its constant.
const ISOLATION_AGENT_KIND: &str = "isolation_agent";
const ISOLATION_PROBE_KIND: &str = "isolation_probe";
const USAGE_BACKFILL_KIND: &str = "custom_app_usage_backfill";
const OLTP_CHANGES_RELAY_KIND: &str = "oltp_changes_relay";

const HOUR: Duration = Duration::from_secs(60 * 60);

/// The host kinds with a limit of their own. See the module docs.
pub const HOST_LIMITS: [(&str, Duration); 6] = [
    (APP_FUNCTION_KIND, Duration::from_secs(30 * 60)),
    (ISOLATION_AGENT_KIND, HOUR),
    (ISOLATION_PROBE_KIND, HOUR),
    (USAGE_BACKFILL_KIND, HOUR),
    (OLTP_CHANGES_RELAY_KIND, Duration::from_secs(30 * 60)),
    (AIRWAY_BACKFILL_RANGE_KIND, AIRWAY_EXECUTION_LIMIT),
];

/// The process's execution limits: the kernel's, then [`HOST_LIMITS`]; or
/// none at all when the deployment turned them off
/// (`OXY_WORKER_EXECUTION_LIMITS=off`, read once at boot).
pub fn execution_limits() -> ExecutionLimits {
    let enabled = oxy_surface_core::config::BootConfig::current().worker_execution_limits;
    if !enabled {
        tracing::warn!("OXY_WORKER_EXECUTION_LIMITS is off: tasks run with no execution limit");
    }
    limits_when(enabled)
}

fn limits_when(enabled: bool) -> ExecutionLimits {
    if enabled {
        ExecutionLimits::builtin().with_kinds(&HOST_LIMITS)
    } else {
        ExecutionLimits::unlimited()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agentic_core::execution_limit::DEFAULT_EXECUTION_LIMIT;

    const MINUTE: Duration = Duration::from_secs(60);

    #[test]
    fn a_host_kind_has_its_row_and_every_other_kind_the_backstop() {
        let limits = limits_when(true);
        for (kind, limit) in HOST_LIMITS {
            assert_eq!(
                limits.limit_of(kind).map(|l| l.limit),
                Some(limit),
                "{kind}"
            );
        }
        for kind in ["workflow", "decision_run", "a_kind_added_later"] {
            assert_eq!(
                limits.limit_of(kind).map(|l| l.limit),
                Some(DEFAULT_EXECUTION_LIMIT),
                "{kind}"
            );
        }
    }

    /// The kill switch: no kind has a limit, the ones with a row included.
    #[test]
    fn limits_turned_off_leave_no_kind_with_one() {
        let limits = limits_when(false);
        for kind in ["app_function", "airway", "workflow"] {
            assert_eq!(limits.limit_of(kind), None, "{kind}");
        }
    }

    /// A row is a tighter bound for a kind known to be short. One above the
    /// backstop would be the only limit in the table that loosens something.
    #[test]
    fn no_row_is_longer_than_the_backstop_or_shorter_than_a_slow_start() {
        for (kind, limit) in HOST_LIMITS {
            assert!(limit <= DEFAULT_EXECUTION_LIMIT, "{kind}");
            assert!(
                limit >= 10 * MINUTE,
                "{kind}: {limit:?} would fail a slow healthy attempt"
            );
        }
    }
}
