//! Compiled world definitions, read from `airdynamic_definitions`.
//!
//! The row stores the world file's YAML and the `schema_hash` it compiled to. The loader parses
//! it again and recomputes the hash: a row this binary cannot parse, or whose hash it computes
//! differently (the wire changed under it), is not compiled for this binary. That answers
//! `None`, which the run reports as the retryable `NotCompiled` until a recompile writes a row
//! it agrees with.

use super::{db_error, hash16};
use oxy_airdynamic::ports::PortError;
use oxy_airdynamic::ports::control::{CompiledWorld, DefinitionStore, PromotedWorlds};
use oxy_airdynamic_wire::world::{parse_world, schema_hash};
use sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, FromQueryResult, Statement};
use std::sync::Arc;
use uuid::Uuid;

/// The definition store over `airdynamic_definitions`.
#[derive(Debug, Clone)]
pub struct PostgresDefinitionStore {
    db: DatabaseConnection,
}

impl PostgresDefinitionStore {
    pub fn new(db: DatabaseConnection) -> Self {
        Self { db }
    }

    /// Whether `world` has a row at `revision` at all, compiled for this binary or not: what
    /// tells a world [`DefinitionStore::load`] answers `None` for because the row no longer
    /// parses or its hash drifted (not compiled, retryable) from one the revision lacks.
    pub async fn has_row(
        &self,
        workspace_id: Uuid,
        revision: Uuid,
        world: &str,
    ) -> Result<bool, PortError> {
        let row = self
            .db
            .query_one_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "SELECT 1 AS present FROM airdynamic_definitions \
                 WHERE revision_id = $1 AND world = $2 AND workspace_id = $3",
                [revision.into(), world.into(), workspace_id.into()],
            ))
            .await
            .map_err(|e| db_error("look for the world definition", e))?;
        Ok(row.is_some())
    }
}

#[derive(Debug, FromQueryResult)]
struct DefinitionRow {
    source: String,
    schema_hash: String,
}

#[async_trait::async_trait]
impl DefinitionStore for PostgresDefinitionStore {
    async fn load(
        &self,
        workspace_id: Uuid,
        revision: &str,
        world: &str,
    ) -> Result<Option<CompiledWorld>, PortError> {
        let revision_id = Uuid::parse_str(revision)
            .map_err(|_| PortError::Refused(format!("revision {revision:?} is not an id")))?;
        let row = DefinitionRow::find_by_statement(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT source, schema_hash FROM airdynamic_definitions \
             WHERE revision_id = $1 AND world = $2 AND workspace_id = $3",
            [revision_id.into(), world.into(), workspace_id.into()],
        ))
        .one(&self.db)
        .await
        .map_err(|e| db_error("read the world definition", e))?;
        Ok(row.and_then(|r| compiled(r, revision, world)))
    }

    async fn promoted_worlds(&self, workspace_id: Uuid) -> Result<PromotedWorlds, PortError> {
        let Some(revision) =
            oxy_compile::served_revision::promoted_revision(&self.db, workspace_id)
                .await
                .map_err(|e| PortError::Unavailable(format!("read the promoted revision: {e}")))?
        else {
            return Ok(PromotedWorlds::default());
        };
        let rev = revision.to_string();
        let rows = NamedDefinitionRow::find_by_statement(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT world, source, schema_hash FROM airdynamic_definitions \
             WHERE revision_id = $1 AND workspace_id = $2 ORDER BY world",
            [revision.into(), workspace_id.into()],
        ))
        .all(&self.db)
        .await
        .map_err(|e| db_error("read the world definitions", e))?;
        let mut out = PromotedWorlds::default();
        for r in rows {
            let row = DefinitionRow {
                source: r.source,
                schema_hash: r.schema_hash,
            };
            match compiled(row, &rev, &r.world) {
                Some(w) => out.worlds.push(w),
                None => out.not_compiled.push(r.world),
            }
        }
        Ok(out)
    }
}

#[derive(Debug, FromQueryResult)]
struct NamedDefinitionRow {
    world: String,
    source: String,
    schema_hash: String,
}

/// The row as this binary compiles it, or `None` when it cannot or computes another hash.
fn compiled(row: DefinitionRow, revision: &str, world: &str) -> Option<CompiledWorld> {
    let mut def = match parse_world(&row.source) {
        Ok(def) => def,
        Err(e) => {
            tracing::warn!(world, revision, error = %e, "airdynamic definition no longer parses");
            return None;
        }
    };
    let hash = schema_hash(&def);
    if hash16(&row.schema_hash) != Some(hash) {
        tracing::warn!(
            world,
            revision,
            stored = %row.schema_hash,
            computed = %hex::encode(hash),
            "airdynamic definition's schema_hash drifted"
        );
        return None;
    }
    def.revision = revision.to_owned();
    Some(CompiledWorld {
        def,
        revision: Arc::from(revision),
        schema_hash: hash,
    })
}
