//! Which failed roots the queue retries per their queue row's policy.
//!
//! The queue honours a root's `TaskPolicy` only when its transport opts in
//! ([`DurableTransport::retry_failed_root`]), and a transport opts in by the
//! run's kind. A kind is in [`QUEUE_RETRIED_KINDS`] when its own code says a
//! second attempt is safe and its policy says which failures deserve one:
//!
//! | kind | what its policy retries | why a second attempt is safe |
//! | --- | --- | --- |
//! | `app_function` | any failure, as the manifest's `retries` declares | the app's author declared it |
//! | `compile_git` | a failure the task marks as passing (GitHub or Postgres briefly unavailable) | the retried row keeps its run, and a compile is keyed on its commit |
//! | `airdynamic_score` | a failure marked `airdynamic:retryable` (a busy lease, a world not compiled yet) | a score is idempotent per request |
//! | `airdynamic_record` | a failure marked `airdynamic:retryable` (a world not compiled yet) | a prediction is keyed on its producer, issue time and step, so a second write records nothing new |
//! | `metric_monitor_backfill` | a failure marked `metric_monitor_backfill:retryable` (a semantic or warehouse read, the queue's database), or an old worker's "no executor" | the payload freezes the monitor and its origins, and each command it queues is keyed on its content, so a second attempt queues the same records again and the writer records nothing new |
//! | `airdynamic_gate` | a failure marked `airdynamic:retryable` (the database or the module host briefly unavailable), or an old worker's "no executor" | the gate writes only its build's report and staging's `served_at`, so a second attempt writes the same verdict again |
//! | `notification_deliver` | any failure | an attempt re-claims only the deliveries recorded `failed`; one left `claimed` is never resent |
//! | `notification_quiet_summary` | any failure | the window is marked summarized before the push, so a second attempt finds nothing held and sends nothing |
//! | `custom_app_replay_forget` | any failure | every step is a delete of what had arrived by a time: idempotent |
//! | `pipeline_page` | a failure marked `[pipeline:retry]` (a load, the source's 5xx, a credential mint) | a retried page reads its state again: the page ledger skips a load that committed, and the sequence guard ends a page whose save committed (pipelines design §5.2) |
//!
//! The last three declared a policy and wrote that reasoning before anything
//! honoured it (until 2026-12-21 only `app_function`, `compile_git` and
//! `airdynamic_score` were listed here), so a push the provider refused ended
//! the run on its first failure. `pipeline_page` declared its policy in phase
//! 2c and was listed only on 2026-12-31, after a pilot page that failed to
//! load once sat `queued` until the stall sweeper ended its run `stalled`.
//!
//! **Declared and not honoured**, each undecided
//! (`internal-docs/worker-fleet.md`), so they still run once:
//!
//! - `preview_compare`, `preview_analyze`: each closes its
//!   `workspace_preview_runs` row when it fails, and the change check queues
//!   runs of its own. Whether a second attempt over a closed row is right is
//!   the preview domain's to decide.
//! - `pipeline_control`: a reset or rewind carries the page policy and marks
//!   its transient failures, and each of its steps is safe to run again. Its
//!   lost request is ended by the stall sweeper (`control_lost`) today;
//!   whether to retry it is the pipelines design's to decide.
//! - `decision_run`: its policy retries only "no executor for this kind",
//!   to land the run on a node that has the decision host. A retry here
//!   stays with the node driving the run, so it would wait out five backoffs
//!   on the same node and fail later instead of at once.
//!
//! A kind in [`AT_MOST_ONCE_KINDS`] is never retried here, whatever a row's
//! policy says: its design is that a run executes once. Every other kind is
//! simply not listed, and runs once because nothing decided otherwise.
//!
//! An attempt that passed its execution limit and did not stop is final for
//! every kind (`agentic_core::execution_limit::is_unstopped_timeout`): it may
//! still be running.

use agentic_core::pipeline_task::PIPELINE_PAGE_KIND;
use agentic_core::task_kind::{
    AIRDYNAMIC_GATE_SOURCE_TYPE, AIRDYNAMIC_RECORD_SOURCE_TYPE, AIRDYNAMIC_SCORE_SOURCE_TYPE,
    COMPILE_GIT_SOURCE_TYPE, METRIC_MONITOR_BACKFILL_SOURCE_TYPE,
};
use oxy_airconductor::transport::DurableTransport;

/// The kinds whose failed root the queue retries per its row's policy. The
/// three below the constants are written out because this crate sits beside
/// the crates that own them; `oxy-server`'s `queue_retry_names_the_real_kinds`
/// holds each to its constant.
pub const QUEUE_RETRIED_KINDS: [&str; 10] = [
    crate::app_function_task::APP_FUNCTION_KIND,
    COMPILE_GIT_SOURCE_TYPE,
    AIRDYNAMIC_SCORE_SOURCE_TYPE,
    AIRDYNAMIC_RECORD_SOURCE_TYPE,
    AIRDYNAMIC_GATE_SOURCE_TYPE,
    METRIC_MONITOR_BACKFILL_SOURCE_TYPE,
    "notification_deliver",
    "notification_quiet_summary",
    "custom_app_replay_forget",
    PIPELINE_PAGE_KIND,
];

/// The kinds that run at most once by design, so the queue never retries
/// them even if a row one day carries a policy.
///
/// | kind | why |
/// | --- | --- |
/// | `custom_app_procedure_run` | its steps send email and call out; `begin_execution` lets a run start once |
/// | `custom_app_agent_ask`, `analytics_chat_run` | the pipeline starts at most once (`queued_run::attempt`); a second claim resumes or closes the run as interrupted |
/// | `eval_run` | a retried eval spends the suite's model calls twice |
/// | `preview_schema_drop` | a refused drop is refused again; its sweep re-queues what is worth another try |
/// | `custom_app_usage_purge` | it deletes customer data; a person starts it again |
pub const AT_MOST_ONCE_KINDS: [&str; 6] = [
    "custom_app_procedure_run",
    "custom_app_agent_ask",
    "analytics_chat_run",
    "eval_run",
    "preview_schema_drop",
    "custom_app_usage_purge",
];

/// Whether a root of `source_type` is retried per its queue row's policy.
fn retries_failed_root(source_type: Option<&str>) -> bool {
    source_type.is_some_and(|kind| {
        QUEUE_RETRIED_KINDS.contains(&kind) && !AT_MOST_ONCE_KINDS.contains(&kind)
    })
}

/// Opt `transport`, which drives a root of `source_type`, into its retry.
pub(super) fn opt_in(transport: &DurableTransport, source_type: Option<&str>) {
    if retries_failed_root(source_type) {
        transport.retry_failed_root();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_declared_kinds_retry_a_failed_root() {
        for kind in QUEUE_RETRIED_KINDS {
            assert!(retries_failed_root(Some(kind)), "{kind}");
        }
        for kind in [Some("workflow"), Some("compile"), Some("airway"), None] {
            assert!(!retries_failed_root(kind), "{kind:?}");
        }
        // Declared a policy, undecided: see the module docs.
        for kind in [
            "preview_compare",
            "preview_analyze",
            "decision_run",
            "pipeline_control",
        ] {
            assert!(!retries_failed_root(Some(kind)), "{kind}");
        }
    }

    /// A pipeline page's retryable failure is retried: its row carries the
    /// page policy, and before 2026-12-31 nothing honoured it, so the first
    /// failed load stranded the run until the stall sweeper ended it.
    #[test]
    fn a_pipeline_page_is_retried() {
        assert!(retries_failed_root(Some(PIPELINE_PAGE_KIND)));
    }

    /// An at-most-once kind is never retried, and cannot be listed as retried
    /// by mistake: the two lists share nothing.
    #[test]
    fn an_at_most_once_kind_is_never_retried() {
        for kind in AT_MOST_ONCE_KINDS {
            assert!(!retries_failed_root(Some(kind)), "{kind}");
            assert!(
                !QUEUE_RETRIED_KINDS.contains(&kind),
                "`{kind}` runs at most once and is listed as retried"
            );
        }
    }
}
