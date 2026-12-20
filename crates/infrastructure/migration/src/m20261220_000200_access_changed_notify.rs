use sea_orm_migration::prelude::*;

/// Tells every replica when a row that decides who can open what changed.
///
/// Each replica caches access verdicts (the platform-admin grant, and each
/// person's reach to each custom app). A write clears the cache of the replica
/// that served it; the others kept the old answer until the cache expired, so
/// a revoked person kept their reach for that long. These triggers `NOTIFY`
/// `oxy_access_changed` after any write to the rows the verdicts are built
/// from, whichever process made it, and every replica clears its caches on
/// the signal (`crates/server/src/access_changed_listener.rs`).
///
/// A signal, never a gate: the payload is only the table's name, a missed one
/// is bounded by the cache's own expiry, and nothing reads the notification to
/// decide access.
///
/// Statement-level, so a bulk write is one notification. None of these tables
/// is written per request.
///
/// **Rollback-safe**: a trigger only sends a notification, which nothing
/// reads on the previous binary. **Idempotent**: the function is replaced and
/// each trigger dropped before it is created. `down` removes them.
#[derive(DeriveMigrationName)]
pub struct Migration;

pub const CHANNEL: &str = "oxy_access_changed";

/// Every table whose writes signal, any statement.
pub const TABLES: &[&str] = &[
    "app_admins",
    "app_admin_scope_orgs",
    "org_members",
    "org_teams",
    "org_team_members",
    "org_frontline_members",
    "workspace_members",
    "workspace_factory_grants",
    "app_members",
    "app_team_grants",
    "partner_orgs",
    "partner_grants",
    "partner_role_bindings",
    "partner_capabilities",
];

fn trigger_name(table: &str) -> String {
    format!("{table}_access_changed")
}

/// The function and one trigger per table, plus `apps`, which signals only on
/// a visibility change or a delete (the table is also written by every publish).
pub fn up_sql() -> String {
    let mut sql = format!(
        "CREATE OR REPLACE FUNCTION oxy_notify_access_changed() RETURNS trigger AS $$\n\
         BEGIN\n  PERFORM pg_notify('{CHANNEL}', TG_TABLE_NAME);\n  RETURN NULL;\nEND;\n\
         $$ LANGUAGE plpgsql;\n"
    );
    for table in TABLES {
        let name = trigger_name(table);
        sql.push_str(&format!(
            "DROP TRIGGER IF EXISTS {name} ON {table};\n\
             CREATE TRIGGER {name} AFTER INSERT OR UPDATE OR DELETE ON {table}\n  \
             FOR EACH STATEMENT EXECUTE FUNCTION oxy_notify_access_changed();\n"
        ));
    }
    sql.push_str(
        "DROP TRIGGER IF EXISTS apps_access_changed_update ON apps;\n\
         CREATE TRIGGER apps_access_changed_update AFTER UPDATE OF visibility ON apps\n  \
         FOR EACH STATEMENT EXECUTE FUNCTION oxy_notify_access_changed();\n\
         DROP TRIGGER IF EXISTS apps_access_changed_delete ON apps;\n\
         CREATE TRIGGER apps_access_changed_delete AFTER DELETE ON apps\n  \
         FOR EACH STATEMENT EXECUTE FUNCTION oxy_notify_access_changed();\n",
    );
    sql
}

pub fn down_sql() -> String {
    let mut sql = String::new();
    for table in TABLES {
        sql.push_str(&format!(
            "DROP TRIGGER IF EXISTS {} ON {table};\n",
            trigger_name(table)
        ));
    }
    sql.push_str(
        "DROP TRIGGER IF EXISTS apps_access_changed_update ON apps;\n\
         DROP TRIGGER IF EXISTS apps_access_changed_delete ON apps;\n\
         DROP FUNCTION IF EXISTS oxy_notify_access_changed();\n",
    );
    sql
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(&up_sql())
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(&down_sql())
            .await?;
        Ok(())
    }
}
