//! The run ledger over `airdynamic_watermarks` and `airdynamic_check_summaries`.
//!
//! # Why every write is one statement
//!
//! Two pods can run the same world. `SELECT` then `UPDATE` leaves a window in which both see a
//! free lease (or the same last stamp) and both proceed. So `claim` is one
//! `INSERT … ON CONFLICT DO UPDATE … WHERE <lease free or expired>`, and `stamp` and `advance`
//! are each one `UPDATE … WHERE run_id = <claim> AND lease_until > now()`: the row lock
//! Postgres takes for the write serializes racers, and the `WHERE` is re-checked against the
//! committed row, so a loser changes nothing and gets no row back.
//!
//! # Whose clock
//!
//! Lease expiry is Postgres `now()`, one authority across pods whatever their clocks say.
//! Only `stamp` takes the engine's clock reading, because the stamp orders run write times.

use super::{db_error, hash16};
use oxy_airdynamic::ports::PortError;
use oxy_airdynamic::ports::control::{
    AdvanceOutcome, Claim, ClaimOutcome, ModuleBuild, RunLedger, ScoreJob, StampOutcome,
};
use oxy_airdynamic::ports::store::RunRef;
use oxy_airdynamic::rows::CheckSummary;
use sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, FromQueryResult, Statement, Value};
use std::sync::Arc;
use uuid::Uuid;

/// How long a claim holds the lease, in seconds. A backstop for a run that dies: there is no
/// release call, so a run that fails before `advance` blocks its world until this passes.
pub const LEASE_SECS: i64 = 900;

/// A `Busy` claim whose holder vanished between the upsert and the read is retried this many
/// times before it answers `Busy` anyway.
const CLAIM_ATTEMPTS: usize = 3;

/// The run ledger: the single-flight lease, the watermark, the stamp floor and check summaries.
#[derive(Debug, Clone)]
pub struct PostgresRunLedger {
    db: DatabaseConnection,
    /// Who holds a lease this ledger takes, for an operator reading the row: the pod's name
    /// where there is one. Nothing decides on it.
    lease_owner: String,
}

impl PostgresRunLedger {
    pub fn new(db: DatabaseConnection) -> Self {
        let lease_owner = std::env::var("HOSTNAME").unwrap_or_else(|_| "unknown".to_owned());
        Self { db, lease_owner }
    }

    fn stmt(sql: &str, values: Vec<Value>) -> Statement {
        Statement::from_sql_and_values(DbBackend::Postgres, sql, values)
    }

    /// The production build of the job's world, or `None` before one is published.
    async fn production_build(&self, job: &ScoreJob) -> Result<Option<ModuleBuild>, PortError> {
        let row = BuildRow::find_by_statement(Self::stmt(
            "SELECT b.id, b.schema_hash, b.store_key \
             FROM airdynamic_environments e \
             JOIN airdynamic_builds b ON b.id = e.build_id \
             WHERE e.workspace_id = $1 AND e.world = $2 AND e.environment = 'production'",
            vec![job.workspace_id.into(), job.world.to_string().into()],
        ))
        .one(&self.db)
        .await
        .map_err(|e| db_error("read the production build", e))?;
        let Some(row) = row else { return Ok(None) };
        // A hash that will not parse is no build, not a failed claim: an `observe: exact`
        // world needs none and the claim cannot tell the kinds apart. A module world then
        // stops on `NoBuild`, which is not retried.
        let Some(schema_hash) = hash16(&row.schema_hash) else {
            tracing::warn!(build = %row.id, "airdynamic build has a malformed schema_hash; claiming with no build");
            return Ok(None);
        };
        // A store key that will not parse keeps the build: the module runner refuses it by
        // name (`build has no store key`), and an `observe: exact` world never reads it.
        let store_key = Uuid::parse_str(&row.store_key).ok();
        if store_key.is_none() {
            tracing::warn!(build = %row.id, "airdynamic build has a malformed store_key; claiming it with no key");
        }
        Ok(Some(ModuleBuild {
            id: Arc::from(row.id.to_string()),
            schema_hash,
            store_key,
        }))
    }

    /// Takes the lease when it is free or expired. `None` when another run holds it.
    async fn take_lease(
        &self,
        job: &ScoreJob,
        run_id: &str,
    ) -> Result<Option<LeaseRow>, PortError> {
        LeaseRow::find_by_statement(Self::stmt(
            "INSERT INTO airdynamic_watermarks AS w \
                 (workspace_id, world, world_kind, run_id, lease_owner, lease_until, updated_at) \
             VALUES ($1, $2, $3, $4, $5, now() + make_interval(secs => $6), now()) \
             ON CONFLICT (workspace_id, world, world_kind) DO UPDATE \
                 SET run_id = EXCLUDED.run_id, \
                     lease_owner = EXCLUDED.lease_owner, \
                     lease_until = EXCLUDED.lease_until, \
                     updated_at = EXCLUDED.updated_at \
                 WHERE w.lease_until IS NULL OR w.lease_until < now() \
             RETURNING w.live_watermark, \
                 (extract(epoch FROM w.lease_until) * 1000000)::bigint AS lease_until_us",
            vec![
                job.workspace_id.into(),
                job.world.to_string().into(),
                job.world_kind.as_str().into(),
                run_id.into(),
                self.lease_owner.as_str().into(),
                (LEASE_SECS as f64).into(),
            ],
        ))
        .one(&self.db)
        .await
        .map_err(|e| db_error("claim the lease", e))
    }

    /// Microseconds left on the held lease, at least 1; `None` when it is no longer held.
    async fn time_left(&self, job: &ScoreJob) -> Result<Option<i64>, PortError> {
        let row = TimeLeftRow::find_by_statement(Self::stmt(
            "SELECT GREATEST(1, (extract(epoch FROM (lease_until - now())) * 1000000)::bigint) \
                 AS retry_after_us \
             FROM airdynamic_watermarks \
             WHERE workspace_id = $1 AND world = $2 AND world_kind = $3 \
               AND lease_until IS NOT NULL AND lease_until >= now()",
            key(job),
        ))
        .one(&self.db)
        .await
        .map_err(|e| db_error("read the lease", e))?;
        Ok(row.map(|r| r.retry_after_us))
    }
}

fn key(job: &ScoreJob) -> Vec<Value> {
    vec![
        job.workspace_id.into(),
        job.world.to_string().into(),
        job.world_kind.as_str().into(),
    ]
}

#[derive(Debug, FromQueryResult)]
struct BuildRow {
    id: Uuid,
    schema_hash: String,
    store_key: String,
}

#[derive(Debug, FromQueryResult)]
struct LeaseRow {
    live_watermark: Option<i64>,
    lease_until_us: i64,
}

#[derive(Debug, FromQueryResult)]
struct TimeLeftRow {
    retry_after_us: i64,
}

#[derive(Debug, FromQueryResult)]
struct StampRow {
    last_written_at: i64,
}

#[async_trait::async_trait]
impl RunLedger for PostgresRunLedger {
    /// The revision and build are read before the lease is taken: there is no release, so an
    /// error after taking it would block the world for [`LEASE_SECS`].
    async fn claim(&self, job: &ScoreJob) -> Result<ClaimOutcome, PortError> {
        let revision = oxy_compile::served_revision::promoted_revision(&self.db, job.workspace_id)
            .await
            .map_err(|e| db_error("read the promoted revision", e))?
            .ok_or_else(|| PortError::Unavailable("workspace has no promoted revision".into()))?;
        let build = self.production_build(job).await?;
        let run_id = Uuid::now_v7().to_string();
        for _ in 0..CLAIM_ATTEMPTS {
            if let Some(lease) = self.take_lease(job, &run_id).await? {
                return Ok(ClaimOutcome::Claimed(Claim {
                    run_id: Arc::from(run_id),
                    revision: Arc::from(revision.to_string()),
                    build,
                    watermark: lease.live_watermark,
                    lease_until_us: lease.lease_until_us,
                }));
            }
            if let Some(retry_after_us) = self.time_left(job).await? {
                return Ok(ClaimOutcome::Busy { retry_after_us });
            }
            // The holder advanced or expired between the two statements: try again.
        }
        Ok(ClaimOutcome::Busy {
            retry_after_us: 1_000_000,
        })
    }

    async fn advance(
        &self,
        job: &ScoreJob,
        claim: &Claim,
        watermark: i64,
    ) -> Result<AdvanceOutcome, PortError> {
        let mut values = key(job);
        values.extend([claim.run_id.to_string().into(), watermark.into()]);
        let res = self
            .db
            .execute_raw(Self::stmt(
                "UPDATE airdynamic_watermarks \
                 SET live_watermark = GREATEST(COALESCE(live_watermark, $5), $5), \
                     run_id = NULL, lease_until = NULL, updated_at = now() \
                 WHERE workspace_id = $1 AND world = $2 AND world_kind = $3 \
                   AND run_id = $4 AND lease_until > now()",
                values,
            ))
            .await
            .map_err(|e| db_error("advance the watermark", e))?;
        Ok(match res.rows_affected() {
            0 => AdvanceOutcome::LeaseLost,
            _ => AdvanceOutcome::Advanced,
        })
    }

    async fn stamp(
        &self,
        job: &ScoreJob,
        claim: &Claim,
        now_us: i64,
    ) -> Result<StampOutcome, PortError> {
        let mut values = key(job);
        values.extend([claim.run_id.to_string().into(), now_us.into()]);
        // `GREATEST` ignores NULL, so the first stamp takes `$5`.
        let row = StampRow::find_by_statement(Self::stmt(
            "UPDATE airdynamic_watermarks \
             SET last_written_at = GREATEST($5, last_written_at + 1), updated_at = now() \
             WHERE workspace_id = $1 AND world = $2 AND world_kind = $3 \
               AND run_id = $4 AND lease_until > now() \
             RETURNING last_written_at",
            values,
        ))
        .one(&self.db)
        .await
        .map_err(|e| db_error("stamp the run", e))?;
        Ok(match row {
            Some(r) => StampOutcome::Stamped(r.last_written_at),
            None => StampOutcome::LeaseLost,
        })
    }

    /// One statement per chunk of the summary, keyed so a repeat inserts nothing. Never
    /// conditional on the lease.
    async fn record_checks(&self, run: &RunRef, s: &CheckSummary) -> Result<(), PortError> {
        let rows: Vec<usize> = (0..s.check.len()).collect();
        for chunk in rows.chunks(SUMMARY_CHUNK) {
            self.db
                .execute_raw(summary_insert(run, s, chunk))
                .await
                .map_err(|e| db_error("record the check summary", e))?;
        }
        Ok(())
    }
}

/// Summary rows per `INSERT`, well inside Postgres's 65,535 bind parameters.
const SUMMARY_CHUNK: usize = 1_000;

/// `INSERT … ON CONFLICT DO NOTHING` of summary rows `rows`.
fn summary_insert(run: &RunRef, s: &CheckSummary, rows: &[usize]) -> Statement {
    let mut tuples = Vec::with_capacity(rows.len());
    let mut values: Vec<Value> = vec![
        run.workspace_id.into(),
        run.world.to_string().into(),
        run.stamp.world_kind.as_str().into(),
        run.run_id.to_string().into(),
    ];
    for &i in rows {
        let p = values.len();
        tuples.push(format!(
            "($1, $2, $3, $4, ${}, ${}, ${}, ${}, now())",
            p + 1,
            p + 2,
            p + 3,
            p + 4
        ));
        values.extend(summary_values(s, i));
    }
    let sql = format!(
        "INSERT INTO airdynamic_check_summaries \
             (workspace_id, world, world_kind, run_id, check_code, target, producer, count, \
              written_at) \
         VALUES {} \
         ON CONFLICT DO NOTHING",
        tuples.join(", ")
    );
    PostgresRunLedger::stmt(&sql, values)
}

/// Row `i` of a summary: `check_code`, `target` and `producer`, and the count, saturated into
/// `bigint`. An absent target or producer is stored as `''` (the key columns are `NOT NULL`, so
/// the key is total), and it reads back as `None`. So `None` and a name of `""` share one key
/// and both read back as `None`.
fn summary_values(s: &CheckSummary, i: usize) -> [Value; 4] {
    let target = s.target[i]
        .as_ref()
        .map(|t| t.0.to_string())
        .unwrap_or_default();
    let producer = s.producer[i].as_deref().unwrap_or_default().to_owned();
    let count = i64::try_from(s.count[i]).unwrap_or(i64::MAX);
    [
        s.check[i].as_str().into(),
        target.into(),
        producer.into(),
        count.into(),
    ]
}
