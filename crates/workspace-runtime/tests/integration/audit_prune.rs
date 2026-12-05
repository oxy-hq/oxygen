//! The audit retention prune deletes in bounded batches rather than in one
//! unbounded statement (`oxy_surface_core::audit::prune_older_than`).
//!
//! What is worth pinning is the *bound*: a pass takes at most
//! `batch * max_batches` rows however many are past the cutoff, so a backlog
//! can never become one hours-long delete holding a row lock on everything.
//! An unbounded `DELETE ... WHERE created_at < cutoff` passes every
//! "did the old rows go?" assertion, so that one alone would not have caught
//! the shape this replaced.
//!
//! Runs against a real migrated table, so it goes through the append-only
//! trigger (`m20260908_000001_audit_events_append_only`) too: the prune is the
//! one caller allowed to delete, and these fail if the per-batch handling of
//! that flag regresses.
//!
//! **Each test takes its own database** (`fresh_db`), unlike its neighbour
//! `audit_append_only`, which shares one. The prune's cutoff is global, so on a
//! shared database two of these drain each other's rows under nextest's
//! parallelism — which is how the first version of this file failed — and the
//! counts below could not be exact.

use crate::common::{Schema, fresh_db};
use oxy_surface_core::audit;
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement};
use uuid::Uuid;

/// Rows are backdated this far, and pruned with a shorter window.
const BACKDATE_DAYS: i64 = 400;
const RETAIN_DAYS: i64 = 365;

/// Insert `count` backdated rows under `org`. `audit::record` stamps `now()`, so
/// the age has to come from a direct insert; `hash` stays NULL, which is the
/// unchained shape the table already allows.
async fn insert_backdated(db: &DatabaseConnection, org: Uuid, count: i64) {
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "INSERT INTO audit_events \
             (id, created_at, actor_email, actor_type, action, outcome, metadata, org_id) \
         SELECT gen_random_uuid(), now() - ($1::bigint * interval '1 day'), \
                'prune@audit.test', 'system', 'test.prune', 'success', '{}'::jsonb, $2 \
         FROM generate_series(1, $3)",
        [BACKDATE_DAYS.into(), org.into(), count.into()],
    ))
    .await
    .expect("insert backdated audit rows");
}

async fn total_rows(db: &DatabaseConnection) -> i64 {
    db.query_all_raw(Statement::from_string(
        DatabaseBackend::Postgres,
        "SELECT count(*) AS n FROM audit_events",
    ))
    .await
    .expect("count")
    .first()
    .expect("one row")
    .try_get::<i64>("", "n")
    .expect("n")
}

#[tokio::test]
async fn a_pass_takes_at_most_batch_times_max_batches_rows() {
    let (db, _url) = fresh_db(Schema::Central).await;
    insert_backdated(&db, Uuid::new_v4(), 7).await;
    assert_eq!(total_rows(&db).await, 7);

    // Two rows a batch, two batches: four rows, and the pass stops — though
    // seven are past the cutoff. This is what an unbounded delete fails.
    let pruned = audit::prune_older_than_in_batches(&db, RETAIN_DAYS, 2, 2)
        .await
        .expect("capped prune");
    assert_eq!(pruned, 4, "a pass must stop at batch * max_batches");
    assert_eq!(
        total_rows(&db).await,
        3,
        "the rows the cap left must still be there"
    );

    // The next pass continues from where that one stopped; nothing is stranded.
    // Batches of two over three rows is two statements, the last one short.
    let pruned = audit::prune_older_than_in_batches(&db, RETAIN_DAYS, 2, 100)
        .await
        .expect("draining prune");
    assert_eq!(pruned, 3, "every row past the cutoff goes");
    assert_eq!(total_rows(&db).await, 0);

    // Idempotent: a pass with nothing to do takes nothing and does not fail.
    assert_eq!(
        audit::prune_older_than(&db, RETAIN_DAYS)
            .await
            .expect("empty prune"),
        0
    );
}

#[tokio::test]
async fn the_batched_delete_still_honours_the_cutoff() {
    let (db, _url) = fresh_db(Schema::Central).await;
    let org = Uuid::new_v4();
    insert_backdated(&db, org, 5).await;
    // A row inside the window, written the ordinary way, must survive: batching
    // has to keep honouring the cutoff, not just the bound.
    audit::record(
        &db,
        audit::AuditEntry::new("keep@audit.test", "test.prune_keeps").org(org),
    )
    .await
    .expect("record");

    let pruned = audit::prune_older_than_in_batches(&db, RETAIN_DAYS, 2, 100)
        .await
        .expect("batched prune");
    assert_eq!(pruned, 5, "only the rows past the cutoff go");
    assert_eq!(
        total_rows(&db).await,
        1,
        "the row inside the window must not be touched"
    );

    // Pruning oldest-first leaves each org's retained rows a suffix of its
    // chain, so verification still has an anchor it can trust.
    let report = audit::verify_chain(&db, org).await.expect("verify");
    assert!(report.intact, "{report:?}");
    assert_eq!(report.events, 1);
}
