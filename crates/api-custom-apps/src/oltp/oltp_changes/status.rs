//! The rows waiting in an app's store's `oxy_changes.log`, as staff read them
//! (`oxyc oltp changes status --backlog`). The backlog is the store's, and
//! opening it wakes a suspended compute, which is why the caller asks for it on
//! purpose (`?backlog=true`) rather than getting it with every status. The
//! org's mark and the writer's holds are the platform database's, and
//! `oxy-custom-apps-data`'s (`oltp_changes::status`) since custom-apps split
//! C5-prep; the console reaches this read through the `OltpChangeStatus` port.

use std::collections::BTreeMap;

use oxy_oltp::changes::pin_session_sql;
use oxy_oltp::connect::pg_detail;
use sea_orm::DatabaseConnection;
use uuid::Uuid;

use super::owner::{current_tenant, owner_client};
use super::relay::{BASELINE_STATEMENT_TIMEOUT, BEGIN_LOCK_TIMEOUT};

/// `$1 writer`: the writer's rows waiting in the log, by table.
const BACKLOG_SQL: &str = "SELECT table_name, count(*)::bigint AS rows FROM oxy_changes.log \
     WHERE writer = $1::text GROUP BY table_name ORDER BY table_name";

/// The rows `writer` has waiting in `org_id`'s store, by table, read as the
/// store's owner under the baselines' statement timeout, so a long log cannot
/// hold the request. An org with no store that captures has nothing waiting.
pub async fn backlog(
    db: &DatabaseConnection,
    org_id: Uuid,
    writer: &str,
) -> Result<BTreeMap<String, i64>, String> {
    let Some(tenant) = current_tenant(db, org_id, false).await? else {
        return Ok(BTreeMap::new());
    };
    let mut owner = owner_client(&tenant, "oxy_changes status").await?;
    let doing = |e: tokio_postgres::Error| format!("read the change log: {}", pg_detail(&e));
    let txn = owner.transaction().await.map_err(doing)?;
    let pin = pin_session_sql(BEGIN_LOCK_TIMEOUT, BASELINE_STATEMENT_TIMEOUT);
    txn.batch_execute(&pin).await.map_err(doing)?;
    let rows = txn.query(BACKLOG_SQL, &[&writer]).await.map_err(doing)?;
    txn.commit().await.map_err(doing)?;
    rows.iter()
        .map(|row| {
            let table: String = row.try_get("table_name").map_err(doing)?;
            let count: i64 = row.try_get("rows").map_err(doing)?;
            Ok((table, count))
        })
        .collect()
}
