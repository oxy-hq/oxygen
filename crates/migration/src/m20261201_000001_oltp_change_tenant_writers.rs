//! OLTP change stream relay, platform side: `oltp_change_tenant_writers`,
//! which org ships each writer's schema (`oltp_<writer>`) into each Airhouse
//! tenant.
//!
//! A workspace normally has an Airhouse tenant of its own, but a deployment's
//! `airhouse_tenants` can bind two workspaces to one tenant (the staging org
//! that reads production's Airhouse). Two orgs whose apps share a writer name
//! would then ship one `oltp_<writer>` schema from two relays, each under its
//! own lease, interleaving their change tables and each reading the other's
//! `_progress`. The first org whose relay reaches a (tenant, writer) claims
//! it here; any other org reaching it is held, naming the owner.
//!
//! An org's rows go with it (`ON DELETE CASCADE`). Deleting a row by hand
//! releases a claim: the next org to reach the pair claims it.
//!
//! Additive and revert-safe: a new table a binary one release back never
//! reads.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

const UP_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS oltp_change_tenant_writers (
    tenant_id TEXT NOT NULL,
    writer TEXT NOT NULL,
    org_id UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    claimed_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (tenant_id, writer)
);
"#;

const DOWN_SQL: &str = "DROP TABLE IF EXISTS oltp_change_tenant_writers";

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.get_connection().execute_unprepared(UP_SQL).await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(DOWN_SQL)
            .await?;
        Ok(())
    }
}
