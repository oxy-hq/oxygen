//! What the sweep publishes about the relay beyond the marks it goes
//! through: the production marks backed off after a failed pass, which are
//! not due and so never reach the sweep's loop, and the production holds.
//! One read of the platform database per sweep, never a store.

use oxy_telemetry::metrics::sources::OltpChangesBacklog;
use sea_orm::{ConnectionTrait, DatabaseBackend, DbErr, Statement};
use uuid::Uuid;

use super::PRODUCTION;

/// Per org with anything to report: whether its production mark is backed
/// off (`failures > 0`, `retry_after` ahead) and how many production holds it
/// has. Orgs with neither are left out, so the read stays small.
const BACKLOG_SQL: &str = "SELECT org_id, bool_or(failing) AS failing, sum(held)::bigint AS held \
     FROM ( \
        SELECT org_id, (failures > 0 AND retry_after > now()) AS failing, 0 AS held \
          FROM oltp_change_relays WHERE environment = $1 \
        UNION ALL \
        SELECT org_id, false, 1 FROM oltp_change_holds WHERE environment = $1 \
     ) org_health \
     GROUP BY org_id \
     HAVING bool_or(failing) OR sum(held) > 0";

/// The failing marks and the holds of production, counting only the orgs
/// `counted` admits: the sweep's own filter, so an org with `oltp_changes`
/// off counts no more here than it is swept.
pub async fn backlog(
    db: &impl ConnectionTrait,
    counted: impl Fn(Uuid) -> bool,
) -> Result<OltpChangesBacklog, DbErr> {
    let rows = db
        .query_all_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            BACKLOG_SQL,
            [PRODUCTION.into()],
        ))
        .await?;
    let mut backlog = OltpChangesBacklog::default();
    for row in &rows {
        let org_id: Uuid = row.try_get("", "org_id")?;
        if !counted(org_id) {
            continue;
        }
        let failing: bool = row.try_get("", "failing")?;
        let held: i64 = row.try_get("", "held")?;
        backlog.failing_orgs += u64::from(failing);
        backlog.held_tables += u64::try_from(held).unwrap_or(0);
    }
    Ok(backlog)
}
