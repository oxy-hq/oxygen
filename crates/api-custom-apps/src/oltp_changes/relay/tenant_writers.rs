//! Which org ships each writer's schema into each Airhouse tenant
//! (`oltp_change_tenant_writers`).
//!
//! A deployment can bind workspaces of two orgs to one Airhouse tenant (a
//! staging org reading production's Airhouse). Two such orgs with an app of
//! the same slug have the same writer, and so would ship one `oltp_<writer>`
//! schema from two relays under two leases: their change tables interleave,
//! and each reads the other's `_progress`, so the restore check misfires.
//! The first org whose relay reaches a (tenant, writer) claims it, and keeps
//! it through resyncs and generation bumps, which never touch this table; any
//! other org reaching it is held (`HoldKind::Tenant`). Deleting the row by
//! hand releases the claim. An org's rows go with the org.
//!
//! One statement per writer per pass, whether or not the tenant is shared: a
//! claim taken only once sharing was seen would go to whichever relay passed
//! first after it, not to the org that had been shipping.

use sea_orm::{ConnectionTrait, DatabaseBackend, DbErr, Statement};
use uuid::Uuid;

/// Who owns a writer's schema in a workspace's Airhouse tenant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claim {
    /// `airhouse_tenants.airhouse_tenant_id`.
    pub tenant_id: String,
    /// The org that first reached (tenant, writer).
    pub owner: Uuid,
    /// The owner's slug, for a hold's reason.
    pub owner_slug: String,
}

/// `$1 workspace, $2 writer, $3 org`: claim (tenant, writer) for the org
/// unless claimed, and read the owner. No row when the workspace has no
/// active tenant row (a test sink's Airhouse, say): nothing to claim. The
/// owner reads null when another relay's claim committed after this
/// statement's snapshot; the caller reads again.
const CLAIM_SQL: &str = "WITH tenant AS ( \
       SELECT airhouse_tenant_id AS id FROM airhouse_tenants \
        WHERE workspace_id = $1 AND status = 'active' \
        ORDER BY created_at LIMIT 1), \
     claimed AS ( \
       INSERT INTO oltp_change_tenant_writers (tenant_id, writer, org_id) \
       SELECT id, $2, $3 FROM tenant \
       ON CONFLICT (tenant_id, writer) DO NOTHING \
       RETURNING org_id), \
     owner AS ( \
       SELECT COALESCE( \
         (SELECT org_id FROM claimed), \
         (SELECT w.org_id FROM oltp_change_tenant_writers w JOIN tenant t ON w.tenant_id = t.id \
           WHERE w.writer = $2)) AS org_id) \
     SELECT t.id AS tenant_id, o.org_id AS owner, org.slug AS owner_slug \
       FROM tenant t CROSS JOIN owner o \
       LEFT JOIN organizations org ON org.id = o.org_id";

/// Claim `writer`'s schema in `workspace_id`'s Airhouse tenant for `org_id`,
/// unless another org has, and say who owns it. `None` when the workspace
/// has no active tenant row.
pub async fn claim(
    db: &impl ConnectionTrait,
    workspace_id: Uuid,
    writer: &str,
    org_id: Uuid,
) -> Result<Option<Claim>, DbErr> {
    // A claim another relay committed during this statement is invisible to
    // it; the second read sees it.
    for _ in 0..2 {
        let row = db
            .query_one_raw(Statement::from_sql_and_values(
                DatabaseBackend::Postgres,
                CLAIM_SQL,
                [workspace_id.into(), writer.into(), org_id.into()],
            ))
            .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let owner: Option<Uuid> = row.try_get("", "owner")?;
        if let Some(owner) = owner {
            let owner_slug: Option<String> = row.try_get("", "owner_slug")?;
            return Ok(Some(Claim {
                tenant_id: row.try_get("", "tenant_id")?,
                owner,
                owner_slug: owner_slug.unwrap_or_else(|| owner.to_string()),
            }));
        }
    }
    Err(DbErr::Custom(format!(
        "the Airhouse tenant claim of writer {writer} has no owner after two reads"
    )))
}
