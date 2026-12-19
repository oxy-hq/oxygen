//! [`LiveAirhouse`]: the process's Airhouse, through the shared tenant clients
//! (`airhouse::tenant`), as `oxy_decision.run_detail`'s sink reaches it.
//!
//! - DDL runs once per process and workspace, as `Admin`.
//! - Writes and the store's reads run as `Writer` on the serving pool: a reader on another pool
//!   can answer from an older snapshot, and the record path decides first-seen from its
//!   read-back of a re-send.
//! - The HTTP read routes read as `Reader` on the analytics pool.
//!
//! Every connection mints as `SystemPurpose::AgenticBackground`.

use super::ddl::DDL;
use super::{AirhouseSql, StoreError};
use airhouse::tenant::client::{Pool, TenantClient, tenant_client};
use airhouse::tenant::{self as cam, AirhouseError};
use airhouse::{SystemPurpose, UserRole};
use async_trait::async_trait;
use std::collections::HashSet;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tokio_postgres::SimpleQueryMessage;
use uuid::Uuid;

/// The production [`AirhouseSql`].
pub struct LiveAirhouse;

/// Workspaces whose DDL this process already ran.
fn ensured() -> &'static Mutex<HashSet<Uuid>> {
    static E: OnceLock<Mutex<HashSet<Uuid>>> = OnceLock::new();
    E.get_or_init(Default::default)
}

/// Whether a statement failed because a table or the schema is not there: Postgres'
/// `undefined_table` (42P01) or `invalid_schema_name` (3F000), or DuckDB's text for the same.
fn is_missing_relation(sqlstate: Option<&str>, message: &str) -> bool {
    matches!(sqlstate, Some("42P01" | "3F000"))
        || oxy_shared::ducklake_sql::is_missing_table(message, "oxy_airdynamic")
}

/// Drop `ws` from `set`, so the next call re-runs the DDL.
fn forget_in(set: &Mutex<HashSet<Uuid>>, ws: Uuid) {
    set.lock().expect("ensured set").remove(&ws);
}

/// A statement for `ws` failed: when the schema or a table is gone (dropped, or a catalog
/// reset), the cached "DDL ran" is stale, so forget it.
fn note_failure(ws: Uuid, e: &tokio_postgres::Error) {
    let code = e.as_db_error().map(|db| db.code().code());
    if is_missing_relation(code, &pg_detail(e)) {
        tracing::warn!(workspace = %ws, "airdynamic schema missing: DDL runs again on the next call");
        forget_in(ensured(), ws);
    }
}

/// Airhouse is off here, or the workspace has no tenant. Only the broker's own tenant-missing
/// text counts; an Airhouse admin 404 is a fault, not absence.
fn is_no_tenant(e: &AirhouseError) -> bool {
    match e {
        AirhouseError::Disabled => true,
        AirhouseError::Mint(why) => why.starts_with("airhouse tenant for workspace"),
        _ => false,
    }
}

fn store_error(e: AirhouseError) -> StoreError {
    match is_no_tenant(&e) {
        true => StoreError::NoAirhouse,
        false => StoreError::Failed(e.to_string()),
    }
}

/// The server's own text for a failure: for logs and for matching only, since it can echo org
/// values; it never goes into a [`StoreError`].
fn pg_detail(e: &tokio_postgres::Error) -> String {
    match e.as_db_error() {
        Some(db) => format!("[{}] {}", db.code().code(), db.message()),
        None => e.to_string(),
    }
}

/// Class 22 (data exception) and class 23 (integrity constraint violation) never clear on a
/// retry; anything else (a dropped connection, a timeout, an unknown server error) may.
fn is_permanent(sqlstate: &str) -> bool {
    sqlstate.starts_with("22") || sqlstate.starts_with("23")
}

/// A failed statement as a [`StoreError`]: `Refused` when the server's SQLSTATE says the same
/// statement fails the same way every time, else `Failed`, which the run retries.
fn statement_error(what: &str, e: &tokio_postgres::Error) -> StoreError {
    tracing::warn!(error = %pg_detail(e), "airdynamic airhouse: {what}");
    let code = e.as_db_error().map(|db| db.code().code());
    let why = match code {
        Some(c) => format!("{what}: failed (SQLSTATE {c})"),
        None => format!("{what}: failed"),
    };
    match code {
        Some(c) if is_permanent(c) => StoreError::Refused(why),
        _ => StoreError::Failed(why),
    }
}

async fn client(
    ws: Uuid,
    role: UserRole,
    ttl: Duration,
    pool: Pool,
) -> Result<Arc<TenantClient>, StoreError> {
    tenant_client(ws, role, SystemPurpose::AgenticBackground, ttl, pool)
        .await
        .map_err(store_error)
}

/// One `SELECT`'s rows as text. With `missing_is_empty`, a statement failing on a table not
/// created yet reads as no rows: only the read routes take that, since the match is loose
/// (any "does not exist" naming the schema) and a store read must fail rather than see an
/// empty world.
async fn select(
    c: &TenantClient,
    ws: Uuid,
    sql: &str,
    missing_is_empty: bool,
) -> Result<Vec<Vec<Option<String>>>, StoreError> {
    let messages = match c.simple_query(sql).await {
        Ok(m) => m,
        Err(e) => {
            note_failure(ws, &e);
            let code = e.as_db_error().map(|db| db.code().code());
            let missing = is_missing_relation(code, &pg_detail(&e));
            return match missing_is_empty && missing {
                true => Ok(vec![]),
                false => Err(statement_error("airdynamic read", &e)),
            };
        }
    };
    Ok(messages
        .into_iter()
        .filter_map(|m| match m {
            SimpleQueryMessage::Row(r) => {
                Some((0..r.len()).map(|i| r.get(i).map(str::to_string)).collect())
            }
            _ => None,
        })
        .collect())
}

#[async_trait]
impl AirhouseSql for LiveAirhouse {
    async fn ensure(&self, ws: Uuid) -> Result<(), StoreError> {
        if ensured().lock().expect("ensured set").contains(&ws) {
            return Ok(());
        }
        let admin = cam::connect(
            ws,
            UserRole::Admin,
            SystemPurpose::AgenticBackground,
            cam::ingest_ttl(),
        )
        .await
        .map_err(store_error)?;
        for ddl in DDL {
            admin
                .simple_query(ddl)
                .await
                .map_err(|e| statement_error("airdynamic DDL", &e))?;
        }
        ensured().lock().expect("ensured set").insert(ws);
        Ok(())
    }

    async fn exec(&self, ws: Uuid, sql: &str) -> Result<(), StoreError> {
        let writer = client(ws, UserRole::Writer, cam::ingest_ttl(), Pool::Serving).await?;
        writer.simple_query(sql).await.map(|_| ()).map_err(|e| {
            note_failure(ws, &e);
            statement_error("airdynamic write", &e)
        })
    }

    async fn query(&self, ws: Uuid, sql: &str) -> Result<Vec<Vec<Option<String>>>, StoreError> {
        let writer = client(ws, UserRole::Writer, cam::ingest_ttl(), Pool::Serving).await?;
        select(&writer, ws, sql, false).await
    }

    async fn query_routes(
        &self,
        ws: Uuid,
        sql: &str,
    ) -> Result<Vec<Vec<Option<String>>>, StoreError> {
        let reader = client(ws, UserRole::Reader, cam::read_ttl(), Pool::Analytics).await?;
        select(&reader, ws, sql, true).await
    }
}

#[cfg(test)]
mod tests {
    use super::{forget_in, is_missing_relation, is_permanent};
    use std::collections::HashSet;
    use std::sync::Mutex;
    use uuid::Uuid;

    #[test]
    fn a_missing_relation_is_recognised_by_code_or_text() {
        assert!(is_missing_relation(Some("42P01"), ""));
        assert!(is_missing_relation(Some("3F000"), ""));
        assert!(is_missing_relation(
            None,
            "Catalog Error: Table with name predictions does not exist in oxy_airdynamic"
        ));
        assert!(!is_missing_relation(Some("22003"), "value out of range"));
        assert!(!is_missing_relation(None, "connection reset"));
    }

    #[test]
    fn forgetting_a_workspace_leaves_the_others() {
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        let set = Mutex::new(HashSet::from([a, b]));
        forget_in(&set, a);
        let left = set.lock().unwrap();
        assert!(!left.contains(&a) && left.contains(&b));
    }

    #[test]
    fn data_and_integrity_errors_are_permanent() {
        for code in ["22003", "22P02", "22008", "23505", "23502"] {
            assert!(is_permanent(code), "{code}");
        }
        for code in ["08006", "57014", "53300", "42P01", "XX000", "40001"] {
            assert!(!is_permanent(code), "{code}");
        }
    }
}
