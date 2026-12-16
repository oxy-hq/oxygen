//! The preview schema registry (`workspace_preview_schemas`) and shadow map
//! (`workspace_preview_tables`, which lives in `airhouse::preview_sql::registry`
//! and is re-exported here): which Airhouse schemas a preview may have, until
//! when, and which relations it created in them. Plain Postgres; safe on any
//! pod.
//!
//! **Registry first, and never adopt what was there first.** A preview schema
//! is created only by [`ensure_schema`]: it writes the schema's row, claims
//! the create once Airhouse says the schema is absent, and only then sends a
//! **strict** `CREATE SCHEMA` (no `IF NOT EXISTS`), recording
//! `schema_created_at` when that succeeds. So every schema a preview created
//! has a row saying so, and the TTL drop (`previews::maintenance`,
//! `previews::drop`) drops only those. A schema of that name that was already
//! there (a customer's `preview_<key>__marketing`, made by hand) is found by
//! that check: its row is **refused** and the write is refused with it, for
//! good.
//! A customer schema called `preview_notes` never gets a row at all.
//!
//! **The clock.** A row expires [`schema_ttl`] after its preview last wrote.
//! What a preview run does, in order (phase 2b S8/S9 wire these):
//! 1. run start → [`touch_key`] (also releases a drop that was claimed but has
//!    not run, so the run keeps its schemas);
//! 2. per step, `airhouse::preview_sql::registry::load_shadow` once and keep the map; run
//!    `airhouse::preview_sql::rewrite` with it;
//! 3. for each `Prelude::EnsureSchema { live, .. }` the rewrite returns →
//!    [`ensure_schema`] with `live` (through `oxy_api_previews::ddl_airhouse::AirhousePreviewDdl`).
//!    This **replaces** sending `Prelude::statement` for that prelude: a
//!    preview schema created any other way has no row saying the preview made
//!    it, and is never dropped;
//! 4. probe the live tables each `Prelude::CopyOnWrite` names and build the
//!    step's `copy_plan`s (reads only; nothing sent to the preview yet);
//! 5. **record before sending**: `airhouse::preview_sql::registry::record_step(before, &rewrite, &copies)`
//!    writes every shadow-map change the step will make, and returns the map
//!    after it. Every relation the step creates must be recorded, and recorded
//!    **before** its DDL is sent: the drop drops only recorded relations and
//!    leaves a schema holding anything else in place, so a crash between the
//!    DDL and a record written afterwards would leak the schema. The other
//!    order is harmless — a recorded relation that never came to exist is
//!    simply not there to drop;
//! 6. send each copy statement, then the rewritten SQL (each statement
//!    `verify`-ed with the workspace catalog). A step that fails here has
//!    recorded relations it may not have made; a later step reading one fails
//!    as it would on a missing table, which ends the run;
//! 7. run finish → [`touch_key`].
//!
//! Deleting the preview (`service::delete`: [`expire_key`], plus cancelling its
//! queued runs) makes its schemas due at the next sweep.
//!
//! **Lock order.** Anything that locks these rows in one transaction takes
//! registry rows (`workspace_preview_schemas`, in `schema_name` order) before
//! shadow-map rows (`workspace_preview_tables`). [`ensure_schema`] holds no
//! row lock across Airhouse: each of its statements commits on its own
//! ([`claim`]).
//!
//! **The key lock keeps writes out of a running drop.** The TTL drop
//! (`oxy_api_previews::drop`) holds the advisory lock [`key_lock`] names, as a
//! session lock with no transaction open, from reading its claim until it has
//! recorded what its DDL did. The two writes that let a drop's claim go,
//! [`touch_key`] and [`ensure_schema`]'s re-arm, take the same key as a
//! transaction lock first, so a write to that key waits for a running drop
//! and then finds its rows dropped (and starts them over), or gets in before
//! it and makes it skip them. Without that, a write could release the claim
//! mid-drop, record and create relations in a schema the drop is emptying,
//! and have them dropped, deleted from the shadow map or the schema refused.
//!
//! **A schema the preview created but had not recorded** (its `CREATE SCHEMA`
//! response was lost, or the creator was cut off) is not refused: the row's
//! claim (`schema_claimed_at`) says a creator vouched for it, so the next
//! write adopts it. Only a schema there before the claim is refused.

use std::time::Duration;

use oxy_sql_rules::preview_sql::{PreviewNamespace, Refused};
use sea_orm::{
    ConnectionTrait, DatabaseBackend, DatabaseConnection, DbErr, Statement, TransactionSession,
    TransactionTrait,
};
use uuid::Uuid;

// The shadow map (`load_shadow`, `upsert_shadow`, `record_step`, …) is
// `airhouse::preview_sql::registry`'s, where the custom-app surface uses it
// too; its callers name it there (the re-exports here went in domain D).

use super::ddl::{PreviewDdlError, SchemaCreator, well_formed};

mod claim;

pub use claim::CLAIM_HELD;

pub const TTL_ENV: &str = "OXY_PREVIEW_SCHEMA_TTL_HOURS";
const DEFAULT_TTL_HOURS: u64 = 72;

/// How long a preview's schemas outlive its last write:
/// `OXY_PREVIEW_SCHEMA_TTL_HOURS`, default 72, at least one hour.
pub fn schema_ttl() -> Duration {
    let hours = std::env::var(TTL_ENV)
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(DEFAULT_TTL_HOURS)
        .max(1);
    Duration::from_secs(hours * 3600)
}

#[derive(Debug, thiserror::Error)]
pub enum RegistryError {
    /// Nothing may be written there: the live schema has no preview stand-in
    /// (`preview_…`, `…__…`, not `[a-z0-9_]`), or the schema is not the
    /// preview's (it already existed, or holds relations the preview did not
    /// create). The write must be refused, not retried.
    #[error(transparent)]
    Refused(#[from] Refused),
    #[error("database error: {0}")]
    Db(#[from] DbErr),
    /// The row is written; creating the schema failed. Retrying is safe.
    #[error("creating the preview schema: {0}")]
    Ddl(PreviewDdlError),
}

/// The advisory-lock text that keeps one preview key's writes out of a drop of
/// its schemas (the module docs, "The key lock"). Hashed by Postgres as
/// `hashtextextended(text, 0)`, the key `oxy_platform::db::AdvisoryKey::Text`
/// takes, so the drop's session lock and [`KEY_LOCK_SQL`] are the same lock.
pub fn key_lock(workspace_id: Uuid, preview_key: &str) -> String {
    format!("preview-schemas:{workspace_id}:{preview_key}")
}

/// A writer's side of [`key_lock`]: held to the end of its transaction, and
/// waits while a drop of the key holds it.
const KEY_LOCK_SQL: &str = "SELECT pg_advisory_xact_lock(hashtextextended($1, 0))";

/// Take [`key_lock`] for the rest of `txn`'s transaction.
async fn hold_key_lock<C: ConnectionTrait>(
    txn: &C,
    workspace_id: Uuid,
    preview_key: &str,
) -> Result<(), DbErr> {
    exec(
        txn,
        KEY_LOCK_SQL,
        vec![key_lock(workspace_id, preview_key).into()],
    )
    .await
    .map(|_| ())
}

/// Register `ns`'s stand-in for `live_schema`, or re-arm its row: expiry
/// `ttl` from now, not dropped, no drop claimed. A row re-armed after a drop
/// starts over (new creator run, not created or claimed yet, no attempts). A refused row
/// is left as it is and returns nothing. Returns whether the preview already
/// created the schema.
const ARM_SQL: &str = "\
    INSERT INTO workspace_preview_schemas AS s \
        (workspace_id, schema_name, preview_key, live_schema, created_by_run_id, expires_at) \
    VALUES ($1, $2, $3, $4, $5, now() + ($6::bigint * interval '1 second')) \
    ON CONFLICT (workspace_id, schema_name) DO UPDATE SET \
        created_by_run_id = CASE WHEN s.dropped_at IS NULL THEN s.created_by_run_id \
                                 ELSE EXCLUDED.created_by_run_id END, \
        created_at = CASE WHEN s.dropped_at IS NULL THEN s.created_at ELSE now() END, \
        schema_created_at = CASE WHEN s.dropped_at IS NULL THEN s.schema_created_at END, \
        schema_claimed_at = CASE WHEN s.dropped_at IS NULL THEN s.schema_claimed_at END, \
        drop_attempts = CASE WHEN s.dropped_at IS NULL THEN s.drop_attempts ELSE 0 END, \
        last_written_at = now(), expires_at = EXCLUDED.expires_at, \
        dropped_at = NULL, drop_run_id = NULL, drop_claimed_at = NULL \
    WHERE s.refused_at IS NULL \
    RETURNING (schema_created_at IS NOT NULL) AS created";

/// The only way a preview schema comes to exist. In order:
/// 1. the name must be one the DDL port accepts — no row is written otherwise;
/// 2. the registry row is written (and committed: `db` is a connection, never
///    a transaction a caller could roll back after the schema exists);
/// 3. when the row says the preview has not created the schema yet, the first
///    create is claimed and run ([`claim`]): Airhouse is asked whether the
///    schema is there, the row is claimed in a committed statement, a strict
///    `CREATE SCHEMA` is sent through `ddl`, and `schema_created_at` recorded.
///    No control-plane transaction is open while Airhouse works.
///
/// A schema that is there before the row is claimed is someone else's: its
/// row is refused and so is this write (`RegistryError::Refused`), now and
/// every time after. A schema there once the row is claimed is the claim's
/// (two concurrent first writes, or a creator cut off after Airhouse made it)
/// and is adopted. A failed create leaves the row claimed and uncreated, and a
/// retry creates or adopts. Returns the schema name.
pub async fn ensure_schema(
    db: &DatabaseConnection,
    ddl: &dyn SchemaCreator,
    workspace_id: Uuid,
    ns: &PreviewNamespace,
    live_schema: &str,
    run_id: &str,
    ttl: Duration,
) -> Result<String, RegistryError> {
    let schema = ns.schema_for(live_schema)?;
    well_formed(ns, &schema)?;
    let live = live_schema.to_ascii_lowercase();
    if arm_row(db, workspace_id, ns, &schema, &live, run_id, ttl).await? {
        return Ok(schema);
    }
    claim::create_claimed(db, ddl, workspace_id, &schema).await?;
    Ok(schema)
}

/// [`ARM_SQL`], under [`key_lock`] (it lets a drop's claim go): `true` when
/// the preview already created the schema.
async fn arm_row(
    db: &DatabaseConnection,
    workspace_id: Uuid,
    ns: &PreviewNamespace,
    schema: &str,
    live: &str,
    run_id: &str,
    ttl: Duration,
) -> Result<bool, RegistryError> {
    let txn = db.begin().await?;
    hold_key_lock(&txn, workspace_id, ns.key()).await?;
    let row = txn
        .query_one_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            ARM_SQL,
            [
                workspace_id.into(),
                schema.into(),
                ns.key().into(),
                live.into(),
                run_id.into(),
                ttl_secs(ttl).into(),
            ],
        ))
        .await?;
    txn.commit().await?;
    match row {
        Some(row) => Ok(row.try_get::<bool>("", "created")?),
        None => Err(Refused(refusal(db, workspace_id, schema).await?).into()),
    }
}

/// Why a refused row was refused, for the error the write gets.
async fn refusal(
    db: &DatabaseConnection,
    workspace_id: Uuid,
    schema: &str,
) -> Result<String, DbErr> {
    let row = db
        .query_one_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT refused_reason FROM workspace_preview_schemas \
             WHERE workspace_id = $1 AND schema_name = $2",
            [workspace_id.into(), schema.into()],
        ))
        .await?;
    let reason: Option<String> = row
        .map(|r| r.try_get("", "refused_reason"))
        .transpose()?
        .flatten();
    Ok(format!(
        "{schema:?} is not the preview's to write into: {}",
        reason.as_deref().unwrap_or("refused")
    ))
}

/// Mark a schema as not the preview's to touch any more: never written into,
/// claimed or dropped again. The drop's refusal, for a schema the preview
/// created that also holds relations it did not; [`ensure_schema`]'s own
/// refusal goes through `claim::REFUSE_UNCLAIMED_SQL` instead.
pub async fn refuse<C: ConnectionTrait>(
    db: &C,
    workspace_id: Uuid,
    schema: &str,
    reason: &str,
) -> Result<(), DbErr> {
    exec(
        db,
        "UPDATE workspace_preview_schemas \
         SET refused_at = now(), refused_reason = $3, drop_run_id = NULL, drop_claimed_at = NULL \
         WHERE workspace_id = $1 AND schema_name = $2 AND refused_at IS NULL",
        vec![workspace_id.into(), schema.into(), reason.into()],
    )
    .await
    .map(|_| ())
}

/// The preview wrote (or a run started or finished): push every live schema of
/// the key `ttl` into the future, and release a drop that was claimed but has
/// not started (the drop reads its claim under [`key_lock`], so it then skips
/// the schema). Under [`key_lock`], so a touch while a drop of the key runs
/// waits for it, then touches only what the drop left live. In a transaction
/// of its own, or a savepoint of the caller's (whose transaction then keeps
/// the lock to its end). Returns the rows touched.
pub async fn touch_key<C: ConnectionTrait + TransactionTrait>(
    db: &C,
    workspace_id: Uuid,
    preview_key: &str,
    ttl: Duration,
) -> Result<u64, DbErr> {
    let txn = db.begin().await?;
    hold_key_lock(&txn, workspace_id, preview_key).await?;
    // Rows locked in `schema_name` order (the registry's lock order), so a
    // touch never deadlocks against a claim of the same key.
    let touched = exec(
        &txn,
        "UPDATE workspace_preview_schemas t \
         SET last_written_at = now(), expires_at = now() + ($3::bigint * interval '1 second'), \
             drop_run_id = NULL, drop_claimed_at = NULL \
         WHERE (t.workspace_id, t.schema_name) IN ( \
             SELECT s.workspace_id, s.schema_name FROM workspace_preview_schemas s \
             WHERE s.workspace_id = $1 AND s.preview_key = $2 AND s.dropped_at IS NULL \
               AND s.refused_at IS NULL \
             ORDER BY s.schema_name FOR UPDATE)",
        vec![
            workspace_id.into(),
            preview_key.into(),
            ttl_secs(ttl).into(),
        ],
    )
    .await?;
    txn.commit().await?;
    Ok(touched)
}

/// The preview was deleted: its schemas are due now, and the next sweep
/// queues their drop. Returns the rows expired.
pub async fn expire_key<C: ConnectionTrait>(
    db: &C,
    workspace_id: Uuid,
    preview_key: &str,
) -> Result<u64, DbErr> {
    exec(
        db,
        "UPDATE workspace_preview_schemas SET expires_at = now() \
         WHERE workspace_id = $1 AND preview_key = $2 AND dropped_at IS NULL \
           AND refused_at IS NULL AND expires_at > now()",
        vec![workspace_id.into(), preview_key.into()],
    )
    .await
}

fn ttl_secs(ttl: Duration) -> i64 {
    i64::try_from(ttl.as_secs()).unwrap_or(i64::MAX)
}

async fn exec<C: ConnectionTrait>(
    db: &C,
    sql: &str,
    values: Vec<sea_orm::Value>,
) -> Result<u64, DbErr> {
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        sql,
        values,
    ))
    .await
    .map(|r| r.rows_affected())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One lock per preview key: another key, or the same key in another
    /// workspace, never waits on it.
    #[test]
    fn the_key_lock_names_one_key_of_one_workspace() {
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        let lock = key_lock(a, "feat_je_v2_92a1b7");
        assert_eq!(lock, key_lock(a, "feat_je_v2_92a1b7"));
        assert_ne!(lock, key_lock(a, "feat_je_v3_000000"));
        assert_ne!(lock, key_lock(b, "feat_je_v2_92a1b7"));
        assert!(KEY_LOCK_SQL.contains("pg_advisory_xact_lock(hashtextextended($1, 0))"));
    }

    #[test]
    #[serial_test::serial]
    fn the_ttl_defaults_to_three_days_and_is_at_least_an_hour() {
        // SAFETY: serialised with every other env-mutating test in this binary.
        unsafe { std::env::remove_var(TTL_ENV) };
        assert_eq!(schema_ttl(), Duration::from_secs(72 * 3600));
        unsafe { std::env::set_var(TTL_ENV, "0") };
        assert_eq!(schema_ttl(), Duration::from_secs(3600));
        unsafe { std::env::set_var(TTL_ENV, "not a number") };
        assert_eq!(schema_ttl(), Duration::from_secs(72 * 3600));
        unsafe { std::env::remove_var(TTL_ENV) };
    }
}
