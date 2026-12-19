//! The model registry over `airdynamic_models`: identity only, never weights or an org fact.
//!
//! Insert-if-absent, then read back by the unique identity. The read is a second statement on
//! purpose: it takes a fresh snapshot, so it sees a row another pod inserted while this insert
//! waited on it, which a `RETURNING` (or a CTE's snapshot) would miss.

use super::db_error;
use oxy_airdynamic::ports::PortError;
use oxy_airdynamic::ports::control::{ModelIdentity, ModelRegistry};
use sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, FromQueryResult, Statement, Value};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

/// Every phase-1a producer is a model trained outside Oxygen.
const MODEL_KIND: &str = "external";

/// Identities per statement, well inside Postgres's 65,535 bind parameters.
const CHUNK: usize = 1_000;

/// The model registry over `airdynamic_models`.
#[derive(Debug, Clone)]
pub struct PostgresModelRegistry {
    db: DatabaseConnection,
}

impl PostgresModelRegistry {
    pub fn new(db: DatabaseConnection) -> Self {
        Self { db }
    }

    async fn insert_absent(&self, ws: Uuid, ids: &[&ModelIdentity]) -> Result<(), PortError> {
        let mut values: Vec<Value> = vec![ws.into(), MODEL_KIND.into()];
        let mut tuples = Vec::with_capacity(ids.len());
        for id in ids {
            let p = values.len();
            tuples.push(format!(
                "(${}, $1, ${}, ${}, ${}, ${}, $2, now())",
                p + 1,
                p + 2,
                p + 3,
                p + 4,
                p + 5
            ));
            values.push(Uuid::now_v7().into());
            values.extend(identity_values(id));
        }
        let sql = format!(
            "INSERT INTO airdynamic_models \
                 (model_id, workspace_id, world, producer, model_version, config_hash, \
                  model_kind, created_at) \
             VALUES {} \
             ON CONFLICT (workspace_id, world, producer, model_version, config_hash) DO NOTHING",
            tuples.join(", ")
        );
        self.db
            .execute_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                sql,
                values,
            ))
            .await
            .map_err(|e| db_error("register models", e))?;
        Ok(())
    }

    async fn ids_of(
        &self,
        ws: Uuid,
        ids: &[&ModelIdentity],
    ) -> Result<Vec<(ModelIdentity, Uuid)>, PortError> {
        let mut values: Vec<Value> = vec![ws.into()];
        let mut tuples = Vec::with_capacity(ids.len());
        for id in ids {
            let p = values.len();
            tuples.push(format!("(${}, ${}, ${}, ${})", p + 1, p + 2, p + 3, p + 4));
            values.extend(identity_values(id));
        }
        let sql = format!(
            "SELECT model_id, world, producer, model_version, config_hash FROM airdynamic_models \
             WHERE workspace_id = $1 \
               AND (world, producer, model_version, config_hash) IN ({})",
            tuples.join(", ")
        );
        let rows = ModelRow::find_by_statement(Statement::from_sql_and_values(
            DbBackend::Postgres,
            sql,
            values,
        ))
        .all(&self.db)
        .await
        .map_err(|e| db_error("read model ids", e))?;
        Ok(rows.into_iter().map(ModelRow::into_pair).collect())
    }
}

fn identity_values(id: &ModelIdentity) -> [Value; 4] {
    [
        id.world.to_string().into(),
        id.producer.to_string().into(),
        id.model_version.to_string().into(),
        id.config_hash.to_string().into(),
    ]
}

#[derive(Debug, FromQueryResult)]
struct ModelRow {
    model_id: Uuid,
    world: String,
    producer: String,
    model_version: String,
    config_hash: String,
}

impl ModelRow {
    fn into_pair(self) -> (ModelIdentity, Uuid) {
        let id = ModelIdentity {
            world: self.world.into(),
            producer: self.producer.into(),
            model_version: self.model_version.into(),
            config_hash: self.config_hash.into(),
        };
        (id, self.model_id)
    }
}

#[async_trait::async_trait]
impl ModelRegistry for PostgresModelRegistry {
    async fn upsert(
        &self,
        workspace_id: Uuid,
        ids: &[ModelIdentity],
    ) -> Result<Vec<Uuid>, PortError> {
        let distinct: Vec<&ModelIdentity> =
            ids.iter().collect::<BTreeSet<_>>().into_iter().collect();
        let mut found = BTreeMap::new();
        for chunk in distinct.chunks(CHUNK) {
            self.insert_absent(workspace_id, chunk).await?;
            found.extend(self.ids_of(workspace_id, chunk).await?);
        }
        ids.iter()
            .map(|id| {
                found.get(id).copied().ok_or_else(|| {
                    PortError::Unavailable("a registered model was not read back".into())
                })
            })
            .collect()
    }
}
