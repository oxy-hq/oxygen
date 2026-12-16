//! Unit tests for [`super`]: the cutoff, the batching decisions and the
//! statements' invariants. The sweep against real tables and a real org store
//! is `tests/integration/inbox_retention.rs`.

use chrono::TimeZone;

use super::*;

#[test]
fn the_cutoff_is_the_window_before_now() {
    let now = Utc.with_ymd_and_hms(2026, 12, 16, 8, 30, 0).unwrap();
    assert_eq!(
        cutoff(now, 30),
        Utc.with_ymd_and_hms(2026, 11, 16, 8, 30, 0).unwrap()
    );
    assert_eq!(
        cutoff(now, 1),
        Utc.with_ymd_and_hms(2026, 12, 15, 8, 30, 0).unwrap()
    );
    // The longest window the boot config hands in is a date, not an overflow.
    assert!(cutoff(now, 36_500) < Utc.with_ymd_and_hms(1930, 1, 1, 0, 0, 0).unwrap());
}

/// Refused before any statement: the connection here is not a database.
#[tokio::test]
async fn a_zero_day_window_is_refused() {
    let db = DatabaseConnection::default();
    let refused = sweep_once(&db, Utc::now(), 0).await.unwrap_err();
    assert!(refused.to_string().contains("0-day window"), "{refused}");
}

#[test]
fn a_batch_takes_sends_while_their_recipients_fit() {
    assert_eq!(within_recipient_cap(&[], 10), 0);
    assert_eq!(within_recipient_cap(&[3, 3, 3], 10), 3);
    assert_eq!(within_recipient_cap(&[4, 4, 4], 10), 2);
    // Exactly at the cap still fits.
    assert_eq!(within_recipient_cap(&[5, 5, 1], 10), 2);
    // One send larger than the cap is taken alone, so a batch always moves.
    assert_eq!(within_recipient_cap(&[50, 1], 10), 1);
    // A send that told nobody costs nothing.
    assert_eq!(within_recipient_cap(&[0, 0, 10, 0], 10), 4);
}

#[test]
fn a_step_stops_on_a_short_read_or_a_spent_budget() {
    let budget = Duration::from_secs(60);
    let early = Duration::from_secs(1);
    // A full read: more may be waiting.
    assert!(more_to_do(200, 200, 200, early, budget));
    // A short read that took everything: done.
    assert!(!more_to_do(12, 200, 12, early, budget));
    assert!(!more_to_do(0, 200, 0, early, budget));
    // A short read the recipient cap cut: the rest is still waiting.
    assert!(more_to_do(12, 200, 3, early, budget));
    // The budget ends any step.
    assert!(!more_to_do(200, 200, 200, budget, budget));
}

#[test]
fn content_is_grouped_per_org_once_each() {
    let (a, b) = (Uuid::from_u128(1), Uuid::from_u128(2));
    let (x, y) = (Uuid::from_u128(10), Uuid::from_u128(11));
    let row = |id: u128, org_id, content| Expiring {
        id: Uuid::from_u128(id),
        org_id,
        content,
    };
    let rows = [
        row(100, a, Some(x)),
        // Two inbox rows of one send share its content.
        row(101, a, Some(x)),
        row(102, a, Some(y)),
        // A platform notice or a legacy row: no store to visit.
        row(103, b, None),
    ];
    let by_org = content_by_org(&rows);
    assert_eq!(
        by_org.len(),
        1,
        "an org with no content is not connected to"
    );
    assert_eq!(by_org[&a], vec![x, y]);
}

/// The send and its inbox rows go in one statement, so the idempotency key is
/// never gone while the notification is, and a platform notice's key is kept.
#[test]
fn a_send_and_its_rows_go_together_and_platform_keys_are_kept() {
    assert!(DELETE_SENDS_SQL.contains("DELETE FROM notifications WHERE message_id = ANY($1"));
    assert!(DELETE_SENDS_SQL.contains("DELETE FROM notification_sends WHERE id = ANY($1"));
    for sql in [DELETE_SENDS_SQL, DELETE_STRAGGLERS_SQL] {
        assert!(
            sql.contains("INSERT INTO notification_notices_told"),
            "{sql}"
        );
        assert!(sql.contains("kind LIKE 'oxy.%'"), "{sql}");
        assert!(sql.contains("ON CONFLICT DO NOTHING"), "{sql}");
    }
}

/// Both reads walk a keyset in the order their index serves, so a held org's
/// rows are passed over rather than read again forever.
#[test]
fn the_reads_walk_a_keyset_past_the_cutoff() {
    assert!(EXPIRED_SENDS_SQL.contains("created_at < $1 AND (created_at, id) > ($2, $3)"));
    assert!(EXPIRED_SENDS_SQL.contains("ORDER BY created_at, id"));
    assert!(STRAGGLERS_SQL.contains("n.created_at < $1 AND (n.created_at, n.id) > ($2, $3)"));
    assert!(STRAGGLERS_SQL.contains("ORDER BY n.created_at, n.id"));
    // A straggler is a row no send leads to: one with a send goes in step 1.
    assert!(STRAGGLERS_SQL.contains("NOT EXISTS (SELECT 1 FROM notification_sends"));
}

/// Review F1: a store that hangs is cut at the timeout and held, it is not
/// asked again in a later batch of the same pass, and the other orgs' rows
/// still go.
#[tokio::test(start_paused = true)]
async fn a_stalled_store_is_held_once_per_pass_and_the_rest_still_go() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let (stalled, fine) = (Uuid::from_u128(1), Uuid::from_u128(2));
    let row = |id: u128, org: Uuid| Expiring {
        id: Uuid::from_u128(id),
        org_id: org,
        content: Some(Uuid::from_u128(id + 100)),
    };
    let asked_stalled = AtomicUsize::new(0);
    let delete = |org: Uuid, ids: Vec<Uuid>| {
        if org == stalled {
            asked_stalled.fetch_add(1, Ordering::SeqCst);
        }
        async move {
            if org == stalled {
                std::future::pending::<()>().await;
            }
            Ok(ids.len() as u64)
        }
    };
    let mut pass = Pass::default();
    let timeout = std::time::Duration::from_secs(10);

    let first = cleared_with(&[row(1, stalled), row(2, fine)], &mut pass, timeout, delete).await;
    assert_eq!(
        first,
        vec![Uuid::from_u128(2)],
        "the stalled org's row is kept"
    );
    let second = cleared_with(&[row(3, stalled), row(4, fine)], &mut pass, timeout, delete).await;
    assert_eq!(second, vec![Uuid::from_u128(4)]);

    assert_eq!(
        asked_stalled.load(Ordering::SeqCst),
        1,
        "a held org is asked once per pass"
    );
    assert!(pass.held.contains(&stalled));
    assert_eq!(pass.stats.held, 1);
    assert_eq!(pass.stats.contents, 2);
}
