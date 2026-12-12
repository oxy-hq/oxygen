//! What production has today, for the change check to compare against: the
//! columns the live tables actually have (the workspace's Airhouse, read
//! through a Reader credential minted for `SystemPurpose::Preview`). The
//! stored schema Airway keeps per pipeline is Airway's own to read, behind
//! `AirwayRuns::check_change`.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use agentic_runtime::airway::change_check::{LiveColumn, LiveColumnReads, LiveRead};
use async_trait::async_trait;
use sea_orm::{DatabaseConnection, DbErr, EntityTrait};
use tokio::sync::{Mutex, OnceCell};
use tokio_postgres::SimpleQueryMessage;
use uuid::Uuid;

/// Bound on opening Airhouse (credential mint plus wire connect), and on each
/// column read. Generous against a cold DuckDB session; past it the pipeline's
/// drift is `Unevaluated`.
const AIRHOUSE_TIMEOUT: Duration = Duration::from_secs(30);

/// The columns under one live dataset. A trait so the check can be driven
/// without an Airhouse; production uses [`AirhouseLiveTables`].
#[async_trait]
pub trait LiveTables: Send + Sync {
    async fn columns(&self, dataset: &str) -> Result<Vec<LiveColumn>, String>;
}

/// The workspace's Airhouse, opened on first use — so a branch whose changed
/// pipelines never need a live read never mints a credential — and reused for
/// every dataset after. A failed open is remembered: the check reports it once
/// per pipeline rather than retrying the connection for each.
pub struct AirhouseLiveTables {
    workspace_id: Uuid,
    client: OnceCell<Result<tokio_postgres::Client, String>>,
}

impl AirhouseLiveTables {
    pub fn new(workspace_id: Uuid) -> Self {
        Self {
            workspace_id,
            client: OnceCell::new(),
        }
    }

    /// The mint and the wire connect, bounded together. Neither bounds itself:
    /// the Airhouse admin client has no request timeout, and
    /// `Config::connect_timeout` covers only TCP — a handshake HAProxy holds
    /// open stalls until its server timeout (see
    /// `airhouse::tenant::connect_timeout`). Unbounded, either leaves the
    /// check `pending` for as long as it stalls.
    async fn connect(&self) -> Result<tokio_postgres::Client, String> {
        tokio::time::timeout(AIRHOUSE_TIMEOUT, self.connect_unbounded())
            .await
            .map_err(|_| format!("opening Airhouse timed out after {AIRHOUSE_TIMEOUT:?}"))?
    }

    async fn connect_unbounded(&self) -> Result<tokio_postgres::Client, String> {
        // Reads belong on the analytics pool when there is one, as every other
        // Airhouse SELECT path routes them.
        let endpoint = airhouse::analytics_wire_endpoint()
            .or_else(airhouse::wire_endpoint)
            .ok_or("Airhouse is not configured on this deployment")?;
        let broker =
            airhouse::token_broker().ok_or("the Airhouse token broker is not initialised")?;
        let cred = broker
            .mint_for_system(
                self.workspace_id,
                airhouse::SystemPurpose::Preview,
                airhouse::UserRole::Reader,
                airhouse::DEFAULT_INTERNAL_TTL,
            )
            .await
            .map_err(|e| format!("minting a Reader credential: {e}"))?;
        let mut config = tokio_postgres::Config::new();
        config
            .host(&endpoint.host)
            .port(endpoint.port)
            .user(&cred.username)
            .password(&cred.password)
            .dbname(&cred.tenant);
        // Plaintext on the private network, as every Airhouse wire client is
        // (see `agentic_connector::airhouse`).
        let (client, connection) = config
            .connect(tokio_postgres::NoTls)
            .await
            .map_err(|e| format!("connecting to Airhouse: {e}"))?;
        tokio::spawn(async move {
            if let Err(e) = connection.await {
                tracing::debug!("previews: live-table connection ended: {e}");
            }
        });
        Ok(client)
    }
}

#[async_trait]
impl LiveTables for AirhouseLiveTables {
    async fn columns(&self, dataset: &str) -> Result<Vec<LiveColumn>, String> {
        let client = self
            .client
            .get_or_init(|| self.connect())
            .await
            .as_ref()
            .map_err(Clone::clone)?;
        // Simple protocol, as `agentic_connector::airhouse` uses: Airhouse's extended
        // protocol metadata does not round-trip through tokio-postgres. The
        // dataset is a spec field, so it is quoted as a literal, never spliced.
        let sql = format!(
            "SELECT table_name, column_name, data_type, is_nullable \
             FROM information_schema.columns WHERE table_schema = {} \
             ORDER BY table_name, ordinal_position",
            quote_literal(dataset)
        );
        let messages = tokio::time::timeout(AIRHOUSE_TIMEOUT, client.simple_query(&sql))
            .await
            .map_err(|_| {
                format!("reading information_schema.columns timed out after {AIRHOUSE_TIMEOUT:?}")
            })?
            .map_err(|e| format!("reading information_schema.columns: {e}"))?;
        Ok(messages.iter().filter_map(live_column).collect())
    }
}

fn live_column(msg: &SimpleQueryMessage) -> Option<LiveColumn> {
    let SimpleQueryMessage::Row(row) = msg else {
        return None;
    };
    Some(LiveColumn {
        table: row.get("table_name")?.to_string(),
        column: row.get("column_name")?.to_string(),
        data_type: row.get("data_type").unwrap_or_default().to_string(),
        nullable: row
            .get("is_nullable")
            .is_some_and(|v| v.eq_ignore_ascii_case("yes")),
    })
}

fn quote_literal(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// The check's live-column reads: only a database that is the promoted
/// revision's managed Airhouse is read, one read per dataset however many
/// pipelines land in it. Which databases those are is read on first need, so
/// a branch that needs no live read reads nothing.
pub(super) struct ManagedLiveReads<'a> {
    db: &'a DatabaseConnection,
    promoted: Option<Uuid>,
    live: &'a dyn LiveTables,
    managed: OnceCell<HashSet<String>>,
    reads: Mutex<HashMap<String, LiveRead>>,
}

impl<'a> ManagedLiveReads<'a> {
    pub(super) fn new(
        db: &'a DatabaseConnection,
        promoted: Option<Uuid>,
        live: &'a dyn LiveTables,
    ) -> Self {
        Self {
            db,
            promoted,
            live,
            managed: OnceCell::new(),
            reads: Mutex::new(HashMap::new()),
        }
    }
}

#[async_trait]
impl LiveColumnReads for ManagedLiveReads<'_> {
    async fn columns(&self, database: &str, dataset: &str) -> Result<LiveRead, DbErr> {
        let managed = self
            .managed
            .get_or_try_init(|| async {
                match self.promoted {
                    Some(rev) => managed_airhouse_databases(self.db, rev).await,
                    None => Ok(HashSet::new()),
                }
            })
            .await?;
        if !managed.contains(database) {
            return Ok(LiveRead::NotRead);
        }
        let mut reads = self.reads.lock().await;
        if let Some(read) = reads.get(dataset) {
            return Ok(read.clone());
        }
        let read = match self.live.columns(dataset).await {
            Ok(columns) => LiveRead::Columns(columns),
            Err(reason) => LiveRead::Unavailable(reason),
        };
        reads.insert(dataset.to_string(), read.clone());
        Ok(read)
    }
}

/// The `config.yml` databases of `revision` that are the workspace's own
/// managed Airhouse — the only destinations whose live tables the check can
/// read with a workspace credential.
pub(super) async fn managed_airhouse_databases(
    db: &DatabaseConnection,
    revision: Uuid,
) -> Result<HashSet<String>, DbErr> {
    let row = entity::workspace_compiled_configs::Entity::find_by_id(revision)
        .one(db)
        .await?;
    let databases = row.map(|r| r.databases).unwrap_or_default();
    Ok(databases
        .as_array()
        .into_iter()
        .flatten()
        .filter(|d| d.get("type").and_then(|t| t.as_str()) == Some("airhouse_managed"))
        .filter_map(|d| d.get("name").and_then(|n| n.as_str()).map(str::to_string))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dataset_is_quoted_as_a_literal() {
        assert_eq!(quote_literal("raw"), "'raw'");
        assert_eq!(
            quote_literal("x'; DROP TABLE t; --"),
            "'x''; DROP TABLE t; --'"
        );
    }
}
