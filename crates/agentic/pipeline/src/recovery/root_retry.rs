//! Which failed roots the queue retries per their queue row's policy.
//!
//! The queue honours a root's `TaskPolicy` only when its transport opts in
//! ([`DurableTransport::retry_failed_root`]). An Oxy Function's `retries` is
//! the user's declared contract, carried as the root's queue-row policy
//! (seeded with the kind as its source type). So is a commit compile's: its
//! policy retries only a failure the task itself marks as passing (GitHub or
//! Postgres briefly unavailable). An Airdynamic score run's retries only a
//! failure its text marks `airdynamic:retryable` (a busy lease, a world not
//! compiled yet). Other roots carrying a policy keep their behaviour.

use agentic_core::task_kind::{AIRDYNAMIC_SCORE_SOURCE_TYPE, COMPILE_GIT_SOURCE_TYPE};
use oxy_airconductor::transport::DurableTransport;

/// Whether a root of `source_type` is retried per its queue row's policy.
fn retries_failed_root(source_type: Option<&str>) -> bool {
    matches!(
        source_type,
        Some(crate::app_function_task::APP_FUNCTION_KIND)
            | Some(COMPILE_GIT_SOURCE_TYPE)
            | Some(AIRDYNAMIC_SCORE_SOURCE_TYPE)
    )
}

/// Opt `transport`, which drives a root of `source_type`, into its retry.
pub(super) fn opt_in(transport: &DurableTransport, source_type: Option<&str>) {
    if retries_failed_root(source_type) {
        transport.retry_failed_root();
    }
}

#[cfg(test)]
mod tests {
    use super::retries_failed_root;

    #[test]
    fn only_the_declared_kinds_retry_a_failed_root() {
        for kind in ["app_function", "compile_git", "airdynamic_score"] {
            assert!(retries_failed_root(Some(kind)), "{kind}");
        }
        for kind in [
            Some("decision_run"),
            Some("workflow"),
            Some("compile"),
            None,
        ] {
            assert!(!retries_failed_root(kind), "{kind:?}");
        }
    }
}
