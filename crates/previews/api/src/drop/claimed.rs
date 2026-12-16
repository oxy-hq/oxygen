//! The drop's Postgres side: read what this run claimed and what the preview
//! recorded, then write back what the drop did. No transaction is open while
//! Airhouse runs the DDL (gap G1, `internal-docs/postgres-session-limits.md`).
//!
//! **What keeps a write out.** The drop holds the preview key's advisory lock
//! (`oxy_previews::registry::key_lock`) as a session lock on a connection of
//! its own (`oxy_platform::db::SessionLock`), from reading its claim until its
//! outcome is committed. The writes that let a claim go (a run's start or
//! finish, `registry::touch_key`; a write's re-arm, `registry::ensure_schema`)
//! take the same key as a transaction lock, so they wait for the drop, as they
//! used to wait on the `FOR UPDATE` row lock it held in a transaction across
//! the DDL. A write that got in first released the claim, and the drop, which
//! reads its claim only once it holds the lock, skips the schema.
//!
//! **The outcome is what the DDL did, whatever the claim says by then.** The
//! sweep may release a claim while its drop runs (a claim older than six
//! hours, a run marked failed): a schema the drop emptied is closed anyway,
//! since leaving its row live would have the next write take a schema that is
//! gone for one it created. Only a row found never created is closed on the
//! condition that it still is (no create recorded or claimed since).

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use airhouse::preview_sql::PreviewNamespace;
use oxy_platform::db::{AdvisoryKey, SessionLock};
use sea_orm::{
    ConnectionTrait, DatabaseBackend, DatabaseConnection, DbErr, Statement, TransactionTrait,
};

use super::pass::{ClaimedSchema, drop_listed};
use super::{DropPayload, DropReport};
use crate::runs::TERMINAL_RUN_STATUSES;
use oxy_previews::ddl::SchemaDropper;
use oxy_previews::registry::{CLAIM_HELD, key_lock, refuse};

/// How long a drop waits for the key's lock. Writers hold it for one short
/// transaction; a longer wait is another drop of the same key, and this one
/// fails rather than queue behind it (its run fails, the sweep retries it, and
/// no attempt is counted).
const KEY_LOCK_WAIT: Duration = Duration::from_secs(120);

/// The rows this run still holds a claim on, read once the drop holds the
/// key's lock. A row whose first create is claimed but not recorded counts as
/// created: its creator was cut off, perhaps after Airhouse made the schema,
/// and a schema there under a held claim is the preview's
/// (`oxy_previews::registry`, `claim`). Absent, it is simply not there to drop.
fn claimed_sql() -> String {
    format!(
        "SELECT schema_name, live_schema, \
             (schema_created_at IS NOT NULL OR {CLAIM_HELD}) AS created \
         FROM workspace_preview_schemas \
         WHERE workspace_id = $1 AND preview_key = $2 AND schema_name = ANY($3) \
           AND dropped_at IS NULL AND refused_at IS NULL AND drop_run_id = $4 \
         ORDER BY schema_name"
    )
}

/// Every relation name the preview recorded, per live schema, **in any state**
/// — `dropped` included. The host records a step's changes before it sends
/// the step's SQL (`registry::record_step`), so a `dropped` entry can name a
/// relation whose `DROP` or `RENAME` never ran (the step crashed first): that
/// relation is still the preview's, and must not make the schema look like
/// someone else's.
const RECORDED_SQL: &str = "\
    SELECT live_schema, table_name FROM workspace_preview_tables \
    WHERE workspace_id = $1 AND preview_key = $2";

/// This run reached a worker: count the attempt on every row it still claims.
/// Its own statement, committed before the DDL, so a drop that crashes
/// mid-way still counts; a claim released stale or dead-lettered before any
/// worker ran it never does.
const COUNT_ATTEMPT_SQL: &str = "\
    UPDATE workspace_preview_schemas SET drop_attempts = drop_attempts + 1 \
    WHERE workspace_id = $1 AND preview_key = $2 AND schema_name = ANY($3) \
      AND dropped_at IS NULL AND refused_at IS NULL AND drop_run_id = $4";

/// Close the rows of schemas the drop removed: the DDL ran, so whatever the
/// claim says now, the schema is gone.
const CLOSE_DROPPED_SQL: &str = "\
    UPDATE workspace_preview_schemas SET dropped_at = now() \
    WHERE workspace_id = $1 AND preview_key = $2 AND schema_name = ANY($3) \
      AND dropped_at IS NULL \
    RETURNING schema_name";

/// Close the rows the drop found never created, while they still are: no
/// create recorded or claimed since the drop read them.
fn close_never_created_sql() -> String {
    format!(
        "UPDATE workspace_preview_schemas SET dropped_at = now() \
         WHERE workspace_id = $1 AND preview_key = $2 AND schema_name = ANY($3) \
           AND dropped_at IS NULL AND refused_at IS NULL \
           AND schema_created_at IS NULL AND NOT {CLAIM_HELD} \
         RETURNING schema_name"
    )
}

/// Drop what `run_id` claimed for `payload`'s key, then write the outcome back,
/// holding the key's lock throughout and no transaction across the DDL.
pub async fn drop_claimed(
    db: &DatabaseConnection,
    dropper: &dyn SchemaDropper,
    run_id: &str,
    payload: &DropPayload,
) -> Result<DropReport, DbErr> {
    let ns = PreviewNamespace::from_key(&payload.preview_key)
        .map_err(|e| DbErr::Custom(format!("drop payload: {e}")))?;
    let key = AdvisoryKey::Text(key_lock(payload.workspace_id, &payload.preview_key));
    let lock = SessionLock::acquire(db, key, KEY_LOCK_WAIT)
        .await
        .map_err(|e| DbErr::Custom(format!("preview schema drop: {e}")))?
        .ok_or_else(|| {
            DbErr::Custom(
                "another drop of this preview's schemas is still running; the next sweep \
                 retries"
                    .into(),
            )
        })?;
    let result = drop_locked(db, dropper, &ns, run_id, payload).await;
    lock.release().await;
    result
}

/// [`drop_claimed`] once the key's lock is held.
async fn drop_locked(
    db: &DatabaseConnection,
    dropper: &dyn SchemaDropper,
    ns: &PreviewNamespace,
    run_id: &str,
    payload: &DropPayload,
) -> Result<DropReport, DbErr> {
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        COUNT_ATTEMPT_SQL,
        [
            payload.workspace_id.into(),
            payload.preview_key.clone().into(),
            payload.schemas.clone().into(),
            run_id.into(),
        ],
    ))
    .await?;
    let claimed = read_claimed(db, run_id, payload).await?;
    let report = drop_listed(dropper, ns, &claimed, &payload.schemas).await;
    let txn = db.begin().await?;
    record(&txn, payload, &claimed, &report).await?;
    txn.commit().await?;
    Ok(report)
}

async fn read_claimed<C: ConnectionTrait>(
    db: &C,
    run_id: &str,
    payload: &DropPayload,
) -> Result<HashMap<String, ClaimedSchema>, DbErr> {
    let (ws, key) = (payload.workspace_id, payload.preview_key.clone());
    let rows = db
        .query_all_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            claimed_sql(),
            [
                ws.into(),
                key.clone().into(),
                payload.schemas.clone().into(),
                run_id.into(),
            ],
        ))
        .await?;
    let recorded_rows = db
        .query_all_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            RECORDED_SQL,
            [ws.into(), key.into()],
        ))
        .await?;
    let mut recorded: HashMap<String, HashSet<String>> = HashMap::new();
    for row in recorded_rows {
        let table: String = row.try_get("", "table_name")?;
        recorded
            .entry(row.try_get("", "live_schema")?)
            .or_default()
            .insert(table.to_ascii_lowercase());
    }
    let mut claimed = HashMap::new();
    for row in rows {
        let live_schema: String = row.try_get("", "live_schema")?;
        let schema = ClaimedSchema {
            created: row.try_get("", "created")?,
            recorded: recorded.remove(&live_schema).unwrap_or_default(),
            live_schema,
        };
        claimed.insert(row.try_get("", "schema_name")?, schema);
    }
    Ok(claimed)
}

/// Postgres after the DDL, in one short transaction:
/// - dropped schemas are closed (`dropped_at`), and ones the preview never
///   created are closed while they still are not;
/// - schemas holding relations the preview did not record, and claimed names
///   that are not well formed, are refused (never claimed again);
/// - the shadow-map rows of every schema closed or refused go (none of the
///   relations they name exist any more);
/// - once no live schema of the key is left, its Airway sample state and
///   finished leases go too (`$3` is the key's pipeline prefix,
///   `preview:<key>:`, matched with `left()`: `_` is a `LIKE` wildcard).
async fn record<C: ConnectionTrait>(
    db: &C,
    payload: &DropPayload,
    claimed: &HashMap<String, ClaimedSchema>,
    report: &DropReport,
) -> Result<(), DbErr> {
    let dropped: Vec<String> = report.dropped.iter().map(|(s, _)| s.clone()).collect();
    let mut closed = close(db, payload, CLOSE_DROPPED_SQL.to_string(), dropped).await?;
    closed.extend(
        close(
            db,
            payload,
            close_never_created_sql(),
            report.never_created.clone(),
        )
        .await?,
    );
    let refused = refusals(report, claimed);
    let ws = payload.workspace_id;
    let key = &payload.preview_key;
    for (schema, reason) in &refused {
        refuse(db, ws, schema, reason).await?;
    }
    let gone_live: Vec<String> = closed
        .iter()
        .chain(refused.iter().map(|(s, _)| s))
        .filter_map(|s| claimed.get(s).map(|c| c.live_schema.clone()))
        .collect();
    exec(
        db,
        "DELETE FROM workspace_preview_tables \
         WHERE workspace_id = $1 AND preview_key = $2 AND live_schema = ANY($3)",
        vec![ws.into(), key.clone().into(), gone_live.into()],
    )
    .await?;
    cleanup_airway(db, payload).await
}

/// The schemas to refuse, with why: those left in place because they hold
/// relations the preview did not record, and claimed names that are not well
/// formed. A name refused for want of a claim has no row of this run's.
fn refusals(
    report: &DropReport,
    claimed: &HashMap<String, ClaimedSchema>,
) -> Vec<(String, String)> {
    let mut refused: Vec<(String, String)> = report
        .orphaned
        .iter()
        .map(|(s, _, others)| {
            let reason = format!(
                "it holds relations the preview did not create ({}), so it was left in place",
                others.join(", ")
            );
            (s.clone(), reason)
        })
        .collect();
    refused.extend(
        report
            .refused
            .iter()
            .filter(|(s, _)| claimed.contains_key(s))
            .cloned(),
    );
    refused
}

/// Run one of the closing `UPDATE`s over `schemas`: the names it closed.
async fn close<C: ConnectionTrait>(
    db: &C,
    payload: &DropPayload,
    sql: String,
    schemas: Vec<String>,
) -> Result<Vec<String>, DbErr> {
    if schemas.is_empty() {
        return Ok(Vec::new());
    }
    let rows = db
        .query_all_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            sql,
            [
                payload.workspace_id.into(),
                payload.preview_key.clone().into(),
                schemas.into(),
            ],
        ))
        .await?;
    rows.iter()
        .map(|r| r.try_get::<String>("", "schema_name"))
        .collect()
}

async fn cleanup_airway<C: ConnectionTrait>(db: &C, payload: &DropPayload) -> Result<(), DbErr> {
    let none_left = "NOT EXISTS (SELECT 1 FROM workspace_preview_schemas s \
         WHERE s.workspace_id = $1 AND s.preview_key = $2 \
           AND s.dropped_at IS NULL AND s.refused_at IS NULL)";
    let statements = [
        format!(
            "DELETE FROM airway_workspace_pipeline_state \
             WHERE workspace_id = $1 AND left(pipeline_name, length($3)) = $3 AND {none_left}"
        ),
        format!(
            "DELETE FROM airway_pipeline_leases l \
             WHERE l.workspace_id = $1 AND left(l.pipeline_name, length($3)) = $3 \
               AND (l.expires_at < now() OR EXISTS (SELECT 1 FROM agentic_runs r \
                    WHERE r.id = l.run_id AND r.task_status IN {TERMINAL_RUN_STATUSES})) \
               AND {none_left}"
        ),
    ];
    let prefix = format!("preview:{}:", payload.preview_key);
    for sql in statements {
        exec(
            db,
            &sql,
            vec![
                payload.workspace_id.into(),
                payload.preview_key.clone().into(),
                prefix.clone().into(),
            ],
        )
        .await?;
    }
    Ok(())
}

async fn exec<C: ConnectionTrait>(
    db: &C,
    sql: &str,
    values: Vec<sea_orm::Value>,
) -> Result<(), DbErr> {
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        sql,
        values,
    ))
    .await
    .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn claimed(names: &[&str]) -> HashMap<String, ClaimedSchema> {
        names
            .iter()
            .map(|n| (n.to_string(), ClaimedSchema::default()))
            .collect()
    }

    /// The claim is read without a row lock: the key's session lock is what
    /// keeps writers out, and no transaction is open across the DDL.
    #[test]
    fn the_claim_is_read_without_a_row_lock() {
        let sql = claimed_sql();
        assert!(!sql.contains("FOR UPDATE"), "{sql}");
        assert!(sql.contains("drop_run_id = $4"), "{sql}");
        assert!(
            sql.contains(CLAIM_HELD),
            "a held create claim counts as created"
        );
    }

    /// A dropped schema's row is closed whatever its claim says by then; a row
    /// found never created is closed only while no create is recorded or
    /// claimed.
    #[test]
    fn closing_follows_what_the_ddl_did() {
        assert!(!CLOSE_DROPPED_SQL.contains("drop_run_id"));
        let never = close_never_created_sql();
        assert!(never.contains("schema_created_at IS NULL"), "{never}");
        assert!(never.contains(&format!("NOT {CLAIM_HELD}")), "{never}");
        assert!(!never.contains("drop_run_id"), "{never}");
    }

    /// Orphaned schemas are refused with the relations that kept them; a name
    /// refused because this run holds no claim on it has no row to refuse.
    #[test]
    fn refusals_cover_orphans_and_claimed_names_only() {
        let report = DropReport {
            orphaned: vec![("a".into(), 1, vec!["x".into(), "y".into()])],
            refused: vec![
                ("b".into(), "not well formed".into()),
                ("c".into(), "no registry row claimed by this drop".into()),
            ],
            ..Default::default()
        };
        let refused = refusals(&report, &claimed(&["a", "b"]));
        let names: Vec<&str> = refused.iter().map(|(s, _)| s.as_str()).collect();
        assert_eq!(names, ["a", "b"]);
        assert!(refused[0].1.contains("(x, y)"), "{}", refused[0].1);
    }
}
