//! The isolated agent's run tokens, kept where every worker can read them.
//!
//! A run's token is minted by the worker that runs the task, but the guest
//! calls the model proxy through one Service address that balances across all
//! workers, so any worker's proxy must accept it. Each token is a row in
//! `isolation_run_tokens` (`internal-docs/isolation-port.md`, "The model
//! proxy"):
//!
//! - **The row holds the SHA-256 of the token, never the token.** The raw token
//!   is 256 random bits, so a hash is enough to look it up and a read of the
//!   table is no use to a caller. The token lives in the guest's process memory
//!   (stdin to a shell variable) and nowhere else: not argv, env, a log line or
//!   a column.
//! - **The run, org and workspace come from the row**, never the request: the
//!   proxy picks the key and bills the spend from what the row says.
//! - **A token is good until `expires_at`** (the run's TTL, at most 15
//!   minutes) **and until `revoked_at`**: the executor sets it when the run
//!   ends, however it ends. A worker that dies mid-run cannot revoke, so expiry
//!   is the bound.
//! - **The run's own tally** (calls and tokens) is summed in the same row by
//!   whichever worker served each call, so the run's report is right wherever
//!   its calls landed.
//!
//! A lookup that cannot be answered refuses the call ([`TokenError::Unavailable`]):
//! nothing falls back to accepting a token it could not check.

use std::sync::Arc;

use agentic_core::llm::LlmCallUsage;
use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement, Value};
use serde_json::{Value as Json, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// What a token stands for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunScope {
    pub run_id: String,
    pub org_id: Uuid,
    pub workspace_id: Uuid,
}

/// A run's model calls, summed over every worker that served one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunTally {
    pub calls: u64,
    pub failed: u64,
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
}

impl RunTally {
    pub fn to_json(&self) -> Json {
        json!({
            "calls": self.calls,
            "failed_calls": self.failed,
            "input_tokens": self.input,
            "output_tokens": self.output,
            "cache_read_tokens": self.cache_read,
            "cache_write_tokens": self.cache_write,
        })
    }
}

/// Why a token was refused. The caller is told only "unauthorized" (or, for
/// `Unavailable`, that the proxy cannot check right now).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenError {
    Unknown,
    Expired,
    Revoked,
    Unavailable,
}

/// A token row as stored.
#[derive(Clone, Debug)]
pub struct StoredToken {
    pub hash: [u8; 32],
    pub scope: RunScope,
    pub expires_at: DateTime<Utc>,
    pub revoked_at: Option<DateTime<Utc>>,
}

/// A fresh token: 256 random bits (two v4 UUIDs, from the OS).
pub fn new_token() -> String {
    format!(
        "oxrun_{}{}",
        Uuid::new_v4().simple(),
        Uuid::new_v4().simple()
    )
}

/// What is stored in place of a token.
pub fn hash_token(token: &str) -> [u8; 32] {
    Sha256::digest(token.as_bytes()).into()
}

/// Equal bytes, in time that does not depend on where they first differ.
fn same_hash(a: &[u8; 32], b: &[u8; 32]) -> bool {
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Where run tokens and tallies live. One production implementation
/// ([`PgRunTokens`]); a test shares one value between two proxies.
#[async_trait]
pub trait RunTokenStore: Send + Sync {
    /// Record a token for `scope`, good until `expires_at`.
    async fn insert(
        &self,
        hash: [u8; 32],
        scope: &RunScope,
        expires_at: DateTime<Utc>,
    ) -> Result<(), String>;
    /// The row for `hash`, if any.
    async fn fetch(&self, hash: &[u8; 32]) -> Result<Option<StoredToken>, String>;
    /// End every token of `run_id` now.
    async fn revoke_run(&self, run_id: &str, now: DateTime<Utc>) -> Result<(), String>;
    /// Add one call's counts to the token's run.
    async fn add_usage(&self, hash: &[u8; 32], usage: &LlmCallUsage) -> Result<(), String>;
    /// The run's counts so far.
    async fn tally(&self, run_id: &str) -> Result<RunTally, String>;
}

/// Mint a token for `scope`, valid for `ttl` from `now`. The token is returned
/// once; only its hash is stored.
pub async fn mint(
    store: &dyn RunTokenStore,
    scope: &RunScope,
    ttl: Duration,
    now: DateTime<Utc>,
) -> Result<String, String> {
    let token = new_token();
    store.insert(hash_token(&token), scope, now + ttl).await?;
    Ok(token)
}

/// The row behind `token` at `now`, if it is live: known, not revoked, not
/// expired.
pub async fn verify(
    store: &dyn RunTokenStore,
    token: &str,
    now: DateTime<Utc>,
) -> Result<([u8; 32], RunScope), TokenError> {
    let hash = hash_token(token);
    let row = match store.fetch(&hash).await {
        Ok(Some(row)) => row,
        Ok(None) => return Err(TokenError::Unknown),
        Err(e) => {
            tracing::warn!(error = %e, "isolation run token lookup failed");
            return Err(TokenError::Unavailable);
        }
    };
    if !same_hash(&row.hash, &hash) {
        return Err(TokenError::Unknown);
    }
    if row.revoked_at.is_some_and(|at| at <= now) {
        return Err(TokenError::Revoked);
    }
    if row.expires_at <= now {
        return Err(TokenError::Expired);
    }
    Ok((hash, row.scope))
}

/// The store over Oxy's Postgres.
pub struct PgRunTokens {
    /// `None`: the process's pool, looked up at each call (a router is built
    /// before any request has a connection to hand over).
    db: Option<DatabaseConnection>,
}

/// Rows are pruned this long after they expire. A row is a run's model-call
/// tally as well as its token, and the staff console's Sandboxes page
/// (`oxy-api-admin`'s `isolation_runs`) reads the tally for as long as the run
/// itself is kept: `OXY_RUN_RETENTION_DAYS`' default, 90. An expired row
/// authenticates nothing, so keeping it costs only its row.
const RETENTION_DAYS: i64 = 90;

impl PgRunTokens {
    /// The store over the process's connection pool.
    pub fn process_pool() -> Arc<dyn RunTokenStore> {
        Arc::new(Self { db: None })
    }

    /// The store over `db`.
    pub fn over(db: DatabaseConnection) -> Arc<dyn RunTokenStore> {
        Arc::new(Self { db: Some(db) })
    }

    async fn db(&self) -> Result<DatabaseConnection, String> {
        match &self.db {
            Some(db) => Ok(db.clone()),
            None => oxy_platform::db::establish_connection()
                .await
                .map_err(|e| e.to_string()),
        }
    }

    async fn exec(&self, sql: &str, values: Vec<Value>) -> Result<(), String> {
        let db = self.db().await?;
        db.execute_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            sql,
            values,
        ))
        .await
        .map(|_| ())
        .map_err(|e| e.to_string())
    }
}

fn count(n: u64) -> Value {
    Value::BigInt(Some(i64::try_from(n).unwrap_or(i64::MAX)))
}

#[async_trait]
impl RunTokenStore for PgRunTokens {
    async fn insert(
        &self,
        hash: [u8; 32],
        scope: &RunScope,
        expires_at: DateTime<Utc>,
    ) -> Result<(), String> {
        // Old rows leave as new ones arrive, so the table stays small.
        self.exec(
            "DELETE FROM isolation_run_tokens WHERE expires_at < now() - make_interval(days => $1)",
            vec![Value::Int(Some(RETENTION_DAYS as i32))],
        )
        .await?;
        self.exec(
            "INSERT INTO isolation_run_tokens (token_hash, run_id, org_id, workspace_id, expires_at) \
             VALUES ($1, $2, $3, $4, $5)",
            vec![
                hash.to_vec().into(),
                scope.run_id.clone().into(),
                scope.org_id.into(),
                scope.workspace_id.into(),
                expires_at.into(),
            ],
        )
        .await
    }

    async fn fetch(&self, hash: &[u8; 32]) -> Result<Option<StoredToken>, String> {
        let db = self.db().await?;
        let row = db
            .query_one_raw(Statement::from_sql_and_values(
                DatabaseBackend::Postgres,
                "SELECT token_hash, run_id, org_id, workspace_id, expires_at, revoked_at \
                 FROM isolation_run_tokens WHERE token_hash = $1",
                [hash.to_vec().into()],
            ))
            .await
            .map_err(|e| e.to_string())?;
        let Some(row) = row else { return Ok(None) };
        let err = |e: sea_orm::DbErr| e.to_string();
        let stored: Vec<u8> = row.try_get("", "token_hash").map_err(err)?;
        let hash: [u8; 32] = stored
            .try_into()
            .map_err(|_| "a stored token hash is not 32 bytes".to_string())?;
        Ok(Some(StoredToken {
            hash,
            scope: RunScope {
                run_id: row.try_get("", "run_id").map_err(err)?,
                org_id: row.try_get("", "org_id").map_err(err)?,
                workspace_id: row.try_get("", "workspace_id").map_err(err)?,
            },
            expires_at: row.try_get("", "expires_at").map_err(err)?,
            revoked_at: row.try_get("", "revoked_at").map_err(err)?,
        }))
    }

    async fn revoke_run(&self, run_id: &str, now: DateTime<Utc>) -> Result<(), String> {
        self.exec(
            "UPDATE isolation_run_tokens SET revoked_at = $2 WHERE run_id = $1 AND revoked_at IS NULL",
            vec![run_id.into(), now.into()],
        )
        .await
    }

    async fn add_usage(&self, hash: &[u8; 32], usage: &LlmCallUsage) -> Result<(), String> {
        self.exec(
            "UPDATE isolation_run_tokens SET calls = calls + 1, failed_calls = failed_calls + $2, \
             input_tokens = input_tokens + $3, output_tokens = output_tokens + $4, \
             cache_read_tokens = cache_read_tokens + $5, cache_write_tokens = cache_write_tokens + $6 \
             WHERE token_hash = $1",
            vec![
                hash.to_vec().into(),
                count(u64::from(usage.failed)),
                count(usage.input_tokens),
                count(usage.output_tokens),
                count(usage.cache_read_tokens),
                count(usage.cache_write_tokens),
            ],
        )
        .await
    }

    async fn tally(&self, run_id: &str) -> Result<RunTally, String> {
        let db = self.db().await?;
        let row = db
            .query_one_raw(Statement::from_sql_and_values(
                DatabaseBackend::Postgres,
                "SELECT COALESCE(SUM(calls), 0)::BIGINT AS calls, \
                        COALESCE(SUM(failed_calls), 0)::BIGINT AS failed, \
                        COALESCE(SUM(input_tokens), 0)::BIGINT AS input, \
                        COALESCE(SUM(output_tokens), 0)::BIGINT AS output, \
                        COALESCE(SUM(cache_read_tokens), 0)::BIGINT AS cache_read, \
                        COALESCE(SUM(cache_write_tokens), 0)::BIGINT AS cache_write \
                 FROM isolation_run_tokens WHERE run_id = $1",
                [run_id.into()],
            ))
            .await
            .map_err(|e| e.to_string())?;
        let Some(row) = row else {
            return Ok(RunTally::default());
        };
        let get = |name: &str| -> Result<u64, String> {
            let n: i64 = row.try_get("", name).map_err(|e| e.to_string())?;
            Ok(u64::try_from(n).unwrap_or(0))
        };
        Ok(RunTally {
            calls: get("calls")?,
            failed: get("failed")?,
            input: get("input")?,
            output: get("output")?,
            cache_read: get("cache_read")?,
            cache_write: get("cache_write")?,
        })
    }
}
