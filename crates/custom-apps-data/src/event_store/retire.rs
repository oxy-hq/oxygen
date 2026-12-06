//! A sandbox teardown's part of the app events: everything its app published
//! there and was delivered there goes (app events design §6.7). Retention's
//! sweep, which ages production's events out, is the surface's
//! (`app_events::retention`).

use sea_orm::{
    ConnectionTrait, DatabaseBackend, DatabaseConnection, DbErr, Statement, TransactionTrait,
};
use uuid::Uuid;

/// Remove what `app_id` published in `environment`, and what its listeners
/// were delivered there, as a sandbox's teardown. Returns the rows deleted.
/// Refuses `production`, before anything is touched.
///
/// - The events the app published in that environment, with every delivery of
///   them (cascade).
/// - The deliveries to the app's own functions in that environment, whoever
///   published the event. Another app's event stays: it is that app's.
/// - A delivery's task still waiting is cancelled first, so a function does
///   not run into a sandbox that is gone.
/// - The org's outbox mark for the environment (R36), so a torn-down sandbox
///   leaves nothing for the relay sweep — unless another app of the org still
///   has an environment of that name not itself being deleted: marks are per
///   org and environment, and its outbox may still be waiting. Not counted in
///   the rows returned.
///
/// **The outbox is not touched here.** A non-production environment's events
/// are never in production's store (R12): they are held, or their bodies sit
/// in that environment's branch store, which the teardown drops as its last
/// data step (`teardown_branch::delete_env_branch`) with every row in it.
/// Bodies are deleted only where the platform reaches the store, as
/// retention's step 3 does; nothing reachable from here is left to delete.
pub async fn retire_environment_events(
    db: &DatabaseConnection,
    app_id: Uuid,
    environment: &str,
) -> Result<u64, DbErr> {
    // Production's events are retention's alone: a teardown never takes them.
    if environment == "production" {
        return Err(DbErr::Custom(
            "retire_environment_events refuses production: only a sandbox's teardown retires \
             an environment's events"
                .into(),
        ));
    }
    let txn = db.begin().await?;
    let values = || [app_id.into(), environment.into()];
    txn.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE agentic_task_queue \
            SET queue_status = 'cancelled', updated_at = now() \
          WHERE queue_status IN ('queued', 'claimed') \
            AND task_id IN ( \
                SELECT d.run_id FROM app_event_deliveries d \
                 WHERE d.run_id IS NOT NULL \
                   AND ((d.app_id = $1 AND d.environment = $2) \
                     OR d.event_id IN (SELECT id FROM app_events \
                                        WHERE source_app_id = $1 AND environment = $2)))",
        values(),
    ))
    .await?;
    let deliveries = txn
        .execute_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "DELETE FROM app_event_deliveries WHERE app_id = $1 AND environment = $2",
            values(),
        ))
        .await?
        .rows_affected();
    let events = txn
        .execute_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "DELETE FROM app_events WHERE source_app_id = $1 AND environment = $2",
            values(),
        ))
        .await?
        .rows_affected();
    txn.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "DELETE FROM app_event_outbox_marks m USING apps a \
          WHERE a.id = $1 AND m.org_id = a.org_id AND m.environment = $2 \
            AND NOT EXISTS ( \
                SELECT 1 FROM app_environments e JOIN apps o ON o.id = e.app_id \
                 WHERE o.org_id = a.org_id AND e.name = $2 AND e.app_id <> $1 \
                   AND e.deleting_at IS NULL)",
        values(),
    ))
    .await?;
    txn.commit().await?;
    Ok(deliveries + events)
}
