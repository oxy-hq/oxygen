//! A task's history: the `agentic_task_transitions` rows written by the trigger on
//! every status, claim-epoch or retry-attempt change of a queue row, each named by what
//! happened ([`classify`]) so the debug panel can tell a retry from a lost claim.
//!
//! Read by `GET /admin/internal-jobs/tasks/{task_id}`; the task is scope-fenced by the
//! caller before anything here runs.

use chrono::{DateTime, FixedOffset};
use sea_orm::{DatabaseBackend, DatabaseConnection, DbErr, FromQueryResult, Statement};
use serde::Serialize;

/// The most transitions a task's panel shows: the latest.
pub(super) const MAX_TRANSITIONS: usize = 200;

/// A row as stored.
#[derive(Debug, Clone, FromQueryResult)]
pub(super) struct TransitionRaw {
    id: i64,
    at: DateTime<FixedOffset>,
    from_status: Option<String>,
    to_status: String,
    worker_id: Option<String>,
    claim_epoch: i64,
    claim_count: i32,
    retry_attempt: i32,
    available_at: Option<DateTime<FixedOffset>>,
    elapsed_ms: Option<i64>,
    detail: Option<String>,
}

/// A transition, named.
#[derive(Debug, Serialize)]
pub struct TransitionDto {
    pub id: i64,
    pub at: DateTime<FixedOffset>,
    pub from_status: Option<String>,
    pub to_status: String,
    pub event: &'static str,
    pub worker_id: Option<String>,
    pub claim_count: i32,
    pub retry_attempt: i32,
    pub elapsed_ms: Option<i64>,
    pub detail: Option<String>,
}

/// How far past `at` an `available_at` must be for a `claimed -> queued` to read as a
/// deliberate deferral rather than an immediate release.
const DEFERRED_AFTER_MS: i64 = 1_000;

/// What a `claimed -> queued` transition was, from the one before it.
fn classify_requeue(t: &TransitionRaw, prev: Option<&TransitionRaw>) -> &'static str {
    if prev.is_some_and(|p| t.retry_attempt > p.retry_attempt) {
        return "retry_scheduled";
    }
    let deferred = t
        .available_at
        .is_some_and(|a| a.signed_duration_since(t.at).num_milliseconds() > DEFERRED_AFTER_MS);
    if deferred {
        return "deferred";
    }
    if prev.is_some_and(|p| t.claim_count < p.claim_count) {
        return "released";
    }
    "lost_claim"
}

/// Name a transition from itself and the one before it in order (`None` for the
/// first). Pure: the arms are the contract the web app's labels are written against.
///
/// * no `from` status: `enqueued`;
/// * `queued -> claimed`: `claimed`;
/// * the same status on both sides with a different claim epoch than the previous
///   transition: `adopted` (a live claim handed to another process);
/// * into `completed`, `failed`, `cancelled`: the same word; into `dead`: `dead_lettered`;
/// * `claimed -> queued`: `retry_scheduled`, `deferred`, `released` or `lost_claim`;
/// * `dead -> queued`: `revived`; `failed | completed | cancelled -> queued`: `requeued`;
/// * anything else: `other`.
pub(super) fn classify(t: &TransitionRaw, prev: Option<&TransitionRaw>) -> &'static str {
    let Some(from) = t.from_status.as_deref() else {
        return "enqueued";
    };
    let to = t.to_status.as_str();
    if from == "queued" && to == "claimed" {
        return "claimed";
    }
    if is_adoption(from, t, prev) {
        return "adopted";
    }
    ended(to).unwrap_or_else(|| requeue_event(from, to, t, prev))
}

/// The same status on both sides, under a different claim epoch than the previous
/// transition's: a live claim handed to another process.
fn is_adoption(from: &str, t: &TransitionRaw, prev: Option<&TransitionRaw>) -> bool {
    from == t.to_status && prev.is_some_and(|p| p.claim_epoch != t.claim_epoch)
}

/// The event for a transition INTO a terminal status.
fn ended(to: &str) -> Option<&'static str> {
    match to {
        "completed" => Some("completed"),
        "failed" => Some("failed"),
        "cancelled" => Some("cancelled"),
        "dead" => Some("dead_lettered"),
        _ => None,
    }
}

/// The event for a transition into `queued`; `other` for any pair nothing names.
fn requeue_event(
    from: &str,
    to: &str,
    t: &TransitionRaw,
    prev: Option<&TransitionRaw>,
) -> &'static str {
    match (from, to) {
        ("claimed", "queued") => classify_requeue(t, prev),
        ("dead", "queued") => "revived",
        ("failed" | "completed" | "cancelled", "queued") => "requeued",
        _ => "other",
    }
}

/// Name every transition of `rows` (oldest first) from its predecessor. When `rows`
/// holds `MAX_TRANSITIONS + 1` the first is context only: it names the second and is
/// dropped from the answer.
pub(super) fn to_dtos(rows: Vec<TransitionRaw>) -> Vec<TransitionDto> {
    let skip = rows.len().saturating_sub(MAX_TRANSITIONS);
    let mut out = Vec::with_capacity(rows.len() - skip);
    for (i, row) in rows.iter().enumerate().skip(skip) {
        let prev = i.checked_sub(1).map(|p| &rows[p]);
        out.push(TransitionDto {
            id: row.id,
            at: row.at,
            from_status: row.from_status.clone(),
            to_status: row.to_status.clone(),
            event: classify(row, prev),
            worker_id: row.worker_id.clone(),
            claim_count: row.claim_count,
            retry_attempt: row.retry_attempt,
            elapsed_ms: row.elapsed_ms,
            detail: row.detail.clone(),
        });
    }
    out
}

/// The latest [`MAX_TRANSITIONS`] transitions of `task_id`, oldest first, named. One
/// more is read so the oldest shown has a predecessor to be named from.
pub(super) async fn load_transitions(
    db: &DatabaseConnection,
    task_id: &str,
) -> Result<Vec<TransitionDto>, DbErr> {
    let mut rows = TransitionRaw::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT id, \"at\", from_status, to_status, worker_id, claim_epoch, claim_count, \
                retry_attempt, available_at, elapsed_ms, detail \
         FROM agentic_task_transitions \
         WHERE task_id = $1 \
         ORDER BY id DESC \
         LIMIT $2",
        [task_id.into(), (MAX_TRANSITIONS as i64 + 1).into()],
    ))
    .all(db)
    .await?;
    rows.reverse();
    Ok(to_dtos(rows))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(secs: i64) -> DateTime<FixedOffset> {
        DateTime::from_timestamp(1_800_000_000 + secs, 0)
            .unwrap()
            .fixed_offset()
    }

    /// A transition at `t=secs` with every counter zero.
    fn tr(from: Option<&str>, to: &str, secs: i64) -> TransitionRaw {
        TransitionRaw {
            id: secs,
            at: at(secs),
            from_status: from.map(str::to_string),
            to_status: to.to_string(),
            worker_id: None,
            claim_epoch: 0,
            claim_count: 0,
            retry_attempt: 0,
            available_at: None,
            elapsed_ms: None,
            detail: None,
        }
    }

    #[test]
    fn a_row_with_no_from_status_is_its_enqueue() {
        assert_eq!(classify(&tr(None, "queued", 0), None), "enqueued");
    }

    #[test]
    fn queued_to_claimed_is_a_claim() {
        let prev = tr(None, "queued", 0);
        assert_eq!(
            classify(&tr(Some("queued"), "claimed", 1), Some(&prev)),
            "claimed"
        );
    }

    #[test]
    fn the_same_status_with_a_new_claim_epoch_is_an_adoption() {
        let mut prev = tr(Some("queued"), "claimed", 1);
        prev.claim_epoch = 1;
        let mut t = tr(Some("claimed"), "claimed", 2);
        t.claim_epoch = 2;
        assert_eq!(classify(&t, Some(&prev)), "adopted");
    }

    #[test]
    fn the_same_status_with_the_same_epoch_is_nothing_we_name() {
        let mut prev = tr(Some("queued"), "claimed", 1);
        prev.claim_epoch = 2;
        let mut t = tr(Some("claimed"), "claimed", 2);
        t.claim_epoch = 2;
        assert_eq!(classify(&t, Some(&prev)), "other");
    }

    #[test]
    fn each_terminal_status_is_named_for_itself() {
        let prev = tr(Some("queued"), "claimed", 1);
        assert_eq!(
            classify(&tr(Some("claimed"), "completed", 2), Some(&prev)),
            "completed"
        );
        assert_eq!(
            classify(&tr(Some("claimed"), "failed", 2), Some(&prev)),
            "failed"
        );
        assert_eq!(
            classify(&tr(Some("claimed"), "cancelled", 2), Some(&prev)),
            "cancelled"
        );
        assert_eq!(
            classify(&tr(Some("claimed"), "dead", 2), Some(&prev)),
            "dead_lettered"
        );
    }

    #[test]
    fn a_requeue_that_spent_a_retry_is_a_scheduled_retry() {
        let prev = tr(Some("queued"), "claimed", 1);
        let mut t = tr(Some("claimed"), "queued", 2);
        t.retry_attempt = 1;
        // It also lowers nothing and defers nothing: the retry wins on its own.
        assert_eq!(classify(&t, Some(&prev)), "retry_scheduled");
    }

    #[test]
    fn a_requeue_with_a_later_available_at_is_a_deferral() {
        let prev = tr(Some("queued"), "claimed", 1);
        let mut t = tr(Some("claimed"), "queued", 2);
        t.available_at = Some(at(2 + 30));
        assert_eq!(classify(&t, Some(&prev)), "deferred");
    }

    #[test]
    fn an_available_at_within_a_second_is_not_a_deferral() {
        let mut prev = tr(Some("queued"), "claimed", 1);
        prev.claim_count = 1;
        let mut t = tr(Some("claimed"), "queued", 2);
        t.claim_count = 0;
        // Exactly one second after `at` is not MORE than a second.
        t.available_at = Some(at(2 + 1));
        assert_eq!(classify(&t, Some(&prev)), "released");
    }

    #[test]
    fn a_requeue_that_lowered_the_claim_count_is_a_release() {
        let mut prev = tr(Some("queued"), "claimed", 1);
        prev.claim_count = 2;
        let mut t = tr(Some("claimed"), "queued", 2);
        t.claim_count = 1;
        assert_eq!(classify(&t, Some(&prev)), "released");
    }

    #[test]
    fn a_requeue_that_changed_nothing_else_is_a_lost_claim() {
        let mut prev = tr(Some("queued"), "claimed", 1);
        prev.claim_count = 1;
        let mut t = tr(Some("claimed"), "queued", 2);
        t.claim_count = 1;
        assert_eq!(classify(&t, Some(&prev)), "lost_claim");
        // With nothing before it there is nothing to compare: still a lost claim.
        assert_eq!(classify(&t, None), "lost_claim");
    }

    #[test]
    fn a_dead_task_going_back_to_queued_is_a_revival() {
        let prev = tr(Some("claimed"), "dead", 1);
        assert_eq!(
            classify(&tr(Some("dead"), "queued", 2), Some(&prev)),
            "revived"
        );
    }

    #[test]
    fn a_finished_task_going_back_to_queued_is_a_requeue() {
        for from in ["failed", "completed", "cancelled"] {
            let prev = tr(Some("claimed"), from, 1);
            assert_eq!(
                classify(&tr(Some(from), "queued", 2), Some(&prev)),
                "requeued",
                "{from}"
            );
        }
    }

    #[test]
    fn a_pair_no_arm_names_is_other() {
        let prev = tr(None, "queued", 0);
        assert_eq!(
            classify(&tr(Some("queued"), "cancelled_x", 1), Some(&prev)),
            "other"
        );
        assert_eq!(
            classify(&tr(Some("queued"), "queued", 1), Some(&prev)),
            "other"
        );
    }

    #[test]
    fn the_extra_context_row_names_the_oldest_shown_and_is_dropped() {
        let mut rows = vec![tr(None, "queued", 0)];
        // 200 more, so the first is the 201st-newest.
        for i in 1..=MAX_TRANSITIONS as i64 {
            let mut t = tr(Some("queued"), "claimed", i);
            t.claim_epoch = i;
            rows.push(t);
        }
        let dtos = to_dtos(rows);
        assert_eq!(dtos.len(), MAX_TRANSITIONS);
        assert_eq!(dtos[0].id, 1, "the context row is not shown");
        assert_eq!(dtos[0].event, "claimed");
        assert_eq!(dtos.last().map(|d| d.id), Some(MAX_TRANSITIONS as i64));
    }

    #[test]
    fn fewer_than_the_cap_are_all_shown_oldest_first() {
        let rows = vec![
            tr(None, "queued", 0),
            tr(Some("queued"), "claimed", 1),
            tr(Some("claimed"), "completed", 2),
        ];
        let events: Vec<&str> = to_dtos(rows).iter().map(|d| d.event).collect();
        assert_eq!(events, vec!["enqueued", "claimed", "completed"]);
    }
}
