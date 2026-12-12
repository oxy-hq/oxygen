//! [`UsageSink`] over the workspace's Airhouse: the one implementation of the
//! port the custom-app usage drain, backfill, purge and reads go through
//! (domain CA8). Moved here from `oxy_custom_apps::usage_airhouse` so the
//! domain names no Airhouse client; its body is unchanged.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use airhouse::entity::tenants::{self, TenantStatus};
use async_trait::async_trait;
use oxy_custom_apps::usage_airhouse::{
    CREATE_TABLE, SinkError, SqlRows, UsageFact, UsageSink, delete_app_sql, insert_sql,
};
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};
use tokio_postgres::SimpleQueryMessage;
use uuid::Uuid;

/// How long "this workspace has (no) Airhouse tenant" is remembered.
const TENANT_CACHE_TTL: Duration = Duration::from_secs(60);
/// Most characters of an Airhouse error put in a log line.
const ERROR_LOG_MAX: usize = 500;

/// Appends through the camera fleet's persistent per-tenant Airhouse clients
/// (`airhouse::tenant`), minted as [`airhouse::SystemPurpose::UsageIngest`].
#[derive(Default)]
pub struct AirhouseUsageSink {
    /// Workspace → (checked at, has an active tenant).
    tenants: Mutex<HashMap<Uuid, (Instant, bool)>>,
    /// One cell per workspace, filled once its table has been created or found.
    /// The map lock is held only to fetch the cell, never across network I/O,
    /// so a workspace whose Airhouse hangs delays no other workspace; the cell
    /// itself single-flights the first create, and stays empty (so the next
    /// batch retries) when the create fails or is cut off by the append timeout.
    ensured: Mutex<HashMap<Uuid, Arc<tokio::sync::OnceCell<()>>>>,
}

impl AirhouseUsageSink {
    async fn has_tenant(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
    ) -> Result<bool, SinkError> {
        if let Some((at, has)) = self
            .tenants
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&workspace_id)
            .copied()
            && at.elapsed() < TENANT_CACHE_TTL
        {
            return Ok(has);
        }
        let has = tenants::Entity::find()
            .filter(tenants::Column::WorkspaceId.eq(workspace_id))
            .filter(tenants::Column::Status.eq(TenantStatus::Active))
            .one(db)
            .await
            .map_err(|e| SinkError::Failed(format!("tenant lookup failed: {e}")))?
            .is_some();
        self.tenants
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(workspace_id, (Instant::now(), has));
        Ok(has)
    }

    async fn ensure_table(&self, workspace_id: Uuid) -> Result<(), SinkError> {
        let cell = Arc::clone(
            self.ensured
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .entry(workspace_id)
                .or_default(),
        );
        cell.get_or_try_init(|| async {
            let admin = airhouse::tenant::connect(
                workspace_id,
                airhouse::UserRole::Admin,
                airhouse::SystemPurpose::UsageIngest,
                airhouse::tenant::ingest_ttl(),
            )
            .await
            .map_err(|e| SinkError::Failed(truncate(e.to_string())))?;
            admin
                .simple_query(CREATE_TABLE)
                .await
                .map_err(|e| SinkError::Failed(truncate(pg_text(&e))))?;
            Ok(())
        })
        .await
        .map(|_| ())
    }
}

#[async_trait]
impl UsageSink for AirhouseUsageSink {
    fn enabled(&self) -> bool {
        airhouse::token_broker().is_some()
    }

    async fn append(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
        facts: &[UsageFact],
    ) -> Result<(), SinkError> {
        let Some(sql) = insert_sql(facts) else {
            return Ok(());
        };
        if !self.has_tenant(db, workspace_id).await? {
            return Err(SinkError::NotConfigured);
        }
        self.ensure_table(workspace_id).await?;
        let client = airhouse::tenant::client::tenant_client(
            workspace_id,
            airhouse::UserRole::Writer,
            airhouse::SystemPurpose::UsageIngest,
            airhouse::tenant::ingest_ttl(),
            airhouse::tenant::client::Pool::Serving,
        )
        .await
        .map_err(|e| SinkError::Failed(truncate(e.to_string())))?;
        client
            .simple_query(&sql)
            .await
            .map_err(|e| SinkError::Failed(truncate(pg_text(&e))))?;
        Ok(())
    }

    async fn prepare(&self, db: &DatabaseConnection, workspace_id: Uuid) -> Result<(), SinkError> {
        if !self.has_tenant(db, workspace_id).await? {
            return Err(SinkError::NotConfigured);
        }
        self.ensure_table(workspace_id).await
    }

    async fn delete_app(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
        app_id: Uuid,
    ) -> Result<(), SinkError> {
        if !self.has_tenant(db, workspace_id).await? {
            return Err(SinkError::NotConfigured);
        }
        // The table first, so a workspace that never got a fact answers "no
        // rows" instead of "no such table" and the delete can be told apart
        // from a failure.
        self.ensure_table(workspace_id).await?;
        // Admin, as the DDL is: the delete is the platform's, not a Writer's.
        let admin = airhouse::tenant::connect(
            workspace_id,
            airhouse::UserRole::Admin,
            airhouse::SystemPurpose::UsageIngest,
            airhouse::tenant::ingest_ttl(),
        )
        .await
        .map_err(|e| SinkError::Failed(truncate(e.to_string())))?;
        admin
            .simple_query(&delete_app_sql(app_id))
            .await
            .map_err(|e| SinkError::Failed(truncate(pg_text(&e))))?;
        Ok(())
    }

    async fn query(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
        sql: &str,
    ) -> Result<SqlRows, SinkError> {
        if !self.has_tenant(db, workspace_id).await? {
            return Err(SinkError::NotConfigured);
        }
        // The analytics pool when there is one, so a person opening the tab
        // never contends with the drain's inserts on the serving pool.
        let client = airhouse::tenant::client::tenant_client(
            workspace_id,
            airhouse::UserRole::Reader,
            airhouse::SystemPurpose::UsageRead,
            airhouse::tenant::read_ttl(),
            airhouse::tenant::client::Pool::Analytics,
        )
        .await
        .map_err(|e| SinkError::Failed(truncate(e.to_string())))?;
        let messages = client
            .simple_query(sql)
            .await
            .map_err(|e| SinkError::Failed(truncate(pg_text(&e))))?;
        let mut out = SqlRows::default();
        for message in messages {
            if let SimpleQueryMessage::Row(row) = message {
                if out.columns.is_empty() {
                    out.columns = row.columns().iter().map(|c| c.name().to_string()).collect();
                }
                out.rows.push(
                    (0..row.len())
                        .map(|i| row.get(i).map(str::to_string))
                        .collect(),
                );
            }
        }
        Ok(out)
    }
}

/// The server's message with its SQLSTATE, not `tokio_postgres`'s "db error".
/// `DETAIL` is left out: Postgres puts the offending row there.
fn pg_text(e: &tokio_postgres::Error) -> String {
    match e.as_db_error() {
        Some(db) => format!("[{}] {}", db.code().code(), db.message()),
        None => e.to_string(),
    }
}

fn truncate(mut text: String) -> String {
    if text.len() > ERROR_LOG_MAX {
        let cut = (0..=ERROR_LOG_MAX)
            .rev()
            .find(|i| text.is_char_boundary(*i))
            .unwrap_or(0);
        text.truncate(cut);
        text.push('…');
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_errors_are_cut_on_a_character_boundary() {
        let cut = truncate("é".repeat(ERROR_LOG_MAX));
        assert!(cut.ends_with('…'));
        assert!(cut.len() <= ERROR_LOG_MAX + '…'.len_utf8());
    }
}
