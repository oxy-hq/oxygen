//! Pure status mapping for [`super::recovery`]: persisted statuses to in-memory ones.

use std::collections::HashMap;

use agentic_core::task_queue::{OutcomeStatus, TaskStore};
use sea_orm::{DatabaseConnection, DbErr};

use super::run_record::queue_store_err;

use super::{ChildResult, TaskStatus};

/// The outcomes on record for the children `parent_id` is waiting on **now**.
///
/// `agentic_task_outcomes` keeps every outcome a parent has ever been sent,
/// and a parent that delegates more than once — an automation does, once per
/// step — still has the rows from its earlier delegations. Only the children
/// of the delegation it is parked at count. Counting all of them made a parent
/// whose one child was still running read as "every child in" (one old outcome
/// against one expected child), and recovery resumed it with an answer
/// aggregated from children that had not reported.
///
/// Every outcome the store returns has a terminal status: a row whose status
/// names none is skipped, with a warning, by the store's adapter
/// (`outcomes_for_parent`), so that child stays live.
pub(super) async fn completed_children(
    store: &dyn TaskStore<DatabaseConnection>,
    db: &DatabaseConnection,
    parent_id: &str,
    child_task_ids: &[String],
) -> Result<HashMap<String, ChildResult>, DbErr> {
    let outcomes = store
        .outcomes_for_parent(db, parent_id)
        .await
        .map_err(queue_store_err)?;
    Ok(outcomes
        .into_iter()
        .filter(|o| child_task_ids.contains(&o.child_id))
        .map(|o| {
            let result = child_result_from_outcome(o.status, o.answer.unwrap_or_default());
            (o.child_id, result)
        })
        .collect())
}

/// The fan-out result an `agentic_task_outcomes` row stands for.
/// `cancelled` and `timed_out` are failures to the parent, as they are on the
/// live path.
fn child_result_from_outcome(status: OutcomeStatus, answer: String) -> ChildResult {
    match status {
        OutcomeStatus::Done => ChildResult::Done(answer),
        OutcomeStatus::Failed | OutcomeStatus::Cancelled | OutcomeStatus::TimedOut => {
            ChildResult::Failed(answer)
        }
    }
}

/// How the parent's resume reads a fan-out: `"failed"` if any child failed,
/// else `"done"` — what the live `AllDone` path reports.
pub(super) fn fanout_status(completed: &HashMap<String, ChildResult>) -> &'static str {
    if completed
        .values()
        .any(|r| matches!(r, ChildResult::Failed(_)))
    {
        "failed"
    } else {
        "done"
    }
}

/// The in-memory status for a persisted `task_status` that is terminal, or
/// `None` for one that is live or needs the tree to interpret.
pub(super) fn terminal_status(task_status: Option<&str>) -> Option<TaskStatus> {
    match task_status {
        Some("done") => Some(TaskStatus::Done),
        // Cancelled and timed-out tasks are `Failed` in memory, as live.
        Some("failed" | "cancelled" | "timed_out") => Some(TaskStatus::Failed),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A live status cannot reach this mapping: the store's adapter skips
    /// such a row (`tests/integration/outcome_status_skip_test.rs`).
    #[test]
    fn every_outcome_status_maps() {
        assert!(matches!(
            child_result_from_outcome(OutcomeStatus::Done, "a".into()),
            ChildResult::Done(a) if a == "a"
        ));
        for failed in [
            OutcomeStatus::Failed,
            OutcomeStatus::Cancelled,
            OutcomeStatus::TimedOut,
        ] {
            assert!(
                matches!(
                    child_result_from_outcome(failed, "why".into()),
                    ChildResult::Failed(m) if m == "why"
                ),
                "{failed:?}"
            );
        }
    }

    #[test]
    fn every_terminal_task_status_is_terminal_in_memory() {
        assert!(matches!(
            terminal_status(Some("done")),
            Some(TaskStatus::Done)
        ));
        for failed in ["failed", "cancelled", "timed_out"] {
            assert!(
                matches!(terminal_status(Some(failed)), Some(TaskStatus::Failed)),
                "{failed}"
            );
        }
        for live in [
            Some("running"),
            Some("delegating"),
            Some("awaiting_input"),
            None,
        ] {
            assert!(terminal_status(live).is_none(), "{live:?}");
        }
    }

    #[test]
    fn a_fan_out_with_any_failed_child_resumes_as_failed() {
        let mut completed = HashMap::new();
        completed.insert("a".to_string(), ChildResult::Done("ok".into()));
        assert_eq!(fanout_status(&completed), "done");
        completed.insert("b".to_string(), ChildResult::Failed("no".into()));
        assert_eq!(fanout_status(&completed), "failed");
    }
}
