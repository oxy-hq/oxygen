//! The page fences a deleted app left in Airhouse, and when they may go
//! (`internal-docs/2026-12-24-airconductor-pipelines-design.md` §5.7, §11.12).
//!
//! An app delete keeps the app's Airhouse schema, and with it each
//! pipeline's fence table `_aw_fence__<pipeline>`. A new app that takes the
//! slug writes to the same schema, starts at epoch 0, and would be refused by
//! a fence the dead app raised, until a reset raised it further. The fence
//! sweep (`oxy-server`'s `drivers::pipeline_fence_sweep`) clears those rows.
//! This module holds its Postgres side:
//!
//! - **The debt.** [`record_owed_in`] runs in the transaction that deletes the
//!   app, before its pipeline rows go, and writes one `pipeline_fence_debts`
//!   row naming the app's workspace, slug and the environments its pipelines
//!   ran in. An app whose pipelines never ran writes none. Apps deleted
//!   before this release have no row; their fences stay.
//! - **The grace period** ([`FENCE_GRACE`]) before a debt comes due (below).
//! - **The claim** ([`claim_due`]): a batch of due debts, each moved one
//!   [`CLAIM_LEASE_SECS`] out under `FOR UPDATE SKIP LOCKED`, so two nodes
//!   never sweep one debt at once and a sweep that dies retries after the
//!   lease. No transaction is held across the Airhouse work.
//! - **The owner's footprint** ([`owner_footprint`]): whether a live app that
//!   now writes the same schema ever reset or rewound a pipeline, and its
//!   highest state epoch there. The sweep keeps that app's fence when it did.
//! - **Other deleted apps in their grace** ([`deleted_in_grace`]): an app that
//!   took the slug and was deleted in turn may still have a page that can
//!   commit, so the sweep waits until its grace period is over too.
//!
//! **Why [`FENCE_GRACE`] is 24 hours.** After the delete, a page task of the
//! app that is claimed resolves its app first (`resolve_pipeline`), finds it
//! gone and ends before it mints a credential or reads Airhouse. Only an
//! attempt already past that point when the app was deleted can still
//! commit. The worker stops an attempt at its execution limit
//! (`agentic_core::execution_limit::DEFAULT_EXECUTION_LIMIT`, 6 h, for
//! `pipeline_page`, which has no row of its own) and lets go of it after the
//! stop grace (30 s). The stop does not reach `load_page`, so an attempt
//! inside it runs on, but every statement of its transaction is cut off at
//! Airway's statement timeout (300 s by default,
//! `AIRWAY_AIRHOUSE_STATEMENT_TIMEOUT_SECS`) and the transaction is tried at
//! most 8 times. A day is more than three execution limits, and is 288
//! statement timeouts of 300 s. The sweep refuses to run at all when the
//! worker's execution limits are off (`OXY_WORKER_EXECUTION_LIMITS=off`).
//!
//! The grace only matters for an attempt from before a reset. App delete never
//! raises the fence, and the fence refuses a page only when it is above the
//! page's epoch, so an attempt at the app's current epoch could commit with
//! the fence there or not.

use std::time::Duration;

use agentic_core::execution_limit::{DEFAULT_EXECUTION_LIMIT, DEFAULT_STOP_GRACE};
use sea_orm::{ConnectionTrait, DatabaseConnection, DbErr};
use uuid::Uuid;

use crate::pipeline_run_store::stmt;

/// How long after an app delete its fences may go (module docs).
pub const FENCE_GRACE: Duration = Duration::from_secs(24 * 60 * 60);
// At least three times what the worker lets one attempt run before it lets go.
const _: () = assert!(
    FENCE_GRACE.as_secs() >= 3 * (DEFAULT_EXECUTION_LIMIT.as_secs() + DEFAULT_STOP_GRACE.as_secs())
);

/// How many debts one sweep claims.
pub const FENCE_SWEEP_BATCH: i64 = 20;

/// How far a claim moves a debt out: the sweep's own budget for one debt.
pub const CLAIM_LEASE_SECS: i64 = 600;

/// Failed sweeps of one debt after which it is abandoned (about 4.7 days of
/// retries, as the usage purge's ledger does).
pub const MAX_ATTEMPTS: i32 = 24;

/// `last_error` is cut to this many characters.
const ERROR_MAX_CHARS: usize = 300;

/// The prefix of an app's page-path state rows: `app:<app_id>/`.
fn state_prefix(app_id: Uuid) -> String {
    format!(
        "{}{app_id}/",
        agentic_core::pipeline_task::APP_PIPELINE_STATE_PREFIX
    )
}

/// Record, on `conn` (the transaction that deletes the app, before its
/// pipeline rows go), the fences the app leaves: one row naming every
/// environment its runs or state rows name. `false` when it has none, and
/// for an app already recorded.
pub async fn record_owed_in<C: ConnectionTrait>(
    conn: &C,
    workspace_id: Uuid,
    app_id: Uuid,
    app_slug: &str,
) -> Result<bool, DbErr> {
    let written = conn
        .execute_raw(stmt(
            "INSERT INTO pipeline_fence_debts \
                 (app_id, workspace_id, app_slug, environments, deleted_at, next_attempt_at) \
             SELECT $1, $2, $3, to_jsonb(array_agg(DISTINCT e.env ORDER BY e.env)), now(), \
                    now() + make_interval(secs => $4) \
               FROM ( \
                 SELECT environment AS env FROM pipeline_runs WHERE app_id = $1 \
                 UNION \
                 SELECT split_part(substr(pipeline_name, length($5) + 1), '/', 1) \
                   FROM airway_workspace_pipeline_state \
                  WHERE workspace_id = $2 AND starts_with(pipeline_name, $5) \
               ) e \
             HAVING count(*) > 0 \
             ON CONFLICT (app_id) DO NOTHING",
            vec![
                app_id.into(),
                workspace_id.into(),
                app_slug.into(),
                (FENCE_GRACE.as_secs() as f64).into(),
                state_prefix(app_id).into(),
            ],
        ))
        .await?
        .rows_affected();
    Ok(written > 0)
}

/// A deleted app's fences, owed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FenceDebt {
    pub app_id: Uuid,
    pub workspace_id: Uuid,
    pub app_slug: String,
    /// `app_environments.name` values.
    pub environments: Vec<String>,
    pub attempts: i32,
}

/// Claim up to `limit` debts that are due: each moves [`CLAIM_LEASE_SECS`]
/// out, so no other sweep takes it until this one settles it or dies.
pub async fn claim_due(db: &DatabaseConnection, limit: i64) -> Result<Vec<FenceDebt>, DbErr> {
    let rows = db
        .query_all_raw(stmt(
            "UPDATE pipeline_fence_debts d \
                SET next_attempt_at = now() + make_interval(secs => $2) \
              WHERE d.app_id IN ( \
                SELECT app_id FROM pipeline_fence_debts \
                 WHERE cleared_at IS NULL AND abandoned_at IS NULL AND next_attempt_at <= now() \
                 ORDER BY next_attempt_at LIMIT $1 \
                   FOR UPDATE SKIP LOCKED) \
             RETURNING d.app_id, d.workspace_id, d.app_slug, d.environments, d.attempts",
            vec![limit.into(), (CLAIM_LEASE_SECS as f64).into()],
        ))
        .await?;
    rows.iter()
        .map(|r| {
            let environments: serde_json::Value = r.try_get("", "environments")?;
            Ok(FenceDebt {
                app_id: r.try_get("", "app_id")?,
                workspace_id: r.try_get("", "workspace_id")?,
                app_slug: r.try_get("", "app_slug")?,
                environments: serde_json::from_value(environments).unwrap_or_default(),
                attempts: r.try_get("", "attempts")?,
            })
        })
        .collect()
}

/// Close the debt: the app's fences are gone, or kept on purpose.
pub async fn clear(db: &DatabaseConnection, app_id: Uuid) -> Result<(), DbErr> {
    db.execute_raw(stmt(
        "UPDATE pipeline_fence_debts SET cleared_at = now(), last_error = NULL \
          WHERE app_id = $1 AND cleared_at IS NULL",
        vec![app_id.into()],
    ))
    .await
    .map(|_| ())
}

/// What recording a failed sweep did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// Tried again after a backoff.
    Retry { attempts: i32 },
    /// That was the last try: the debt stays, parked, for a person.
    Abandoned { attempts: i32 },
    /// Already closed; nothing changed.
    Settled,
}

/// Record a failed sweep of the debt: the next try waits
/// `min(5 min × 2^attempts, 6 h)`, and the [`MAX_ATTEMPTS`]-th failure parks
/// it.
pub async fn fail(db: &DatabaseConnection, app_id: Uuid, error: &str) -> Result<Failure, DbErr> {
    let error: String = error.chars().take(ERROR_MAX_CHARS).collect();
    let row = db
        .query_one_raw(stmt(
            "UPDATE pipeline_fence_debts \
                SET attempts = attempts + 1, \
                    next_attempt_at = now() + make_interval( \
                        secs => LEAST(300 * power(2, LEAST(attempts + 1, 20)), 21600)), \
                    last_error = $2, \
                    abandoned_at = CASE WHEN attempts + 1 >= $3 THEN now() END \
              WHERE app_id = $1 AND cleared_at IS NULL AND abandoned_at IS NULL \
             RETURNING attempts, abandoned_at IS NOT NULL AS abandoned",
            vec![app_id.into(), error.into(), MAX_ATTEMPTS.into()],
        ))
        .await?;
    let Some(row) = row else {
        return Ok(Failure::Settled);
    };
    let attempts: i32 = row.try_get("", "attempts")?;
    let abandoned: bool = row.try_get("", "abandoned")?;
    Ok(if abandoned {
        Failure::Abandoned { attempts }
    } else {
        Failure::Retry { attempts }
    })
}

/// The workspace's other deleted apps still inside their grace period:
/// `(app_id, slug)`. A page of one may still commit, so the fence of any
/// schema it wrote must stay for now.
pub async fn deleted_in_grace(
    db: &DatabaseConnection,
    workspace_id: Uuid,
    except: Uuid,
) -> Result<Vec<(Uuid, String)>, DbErr> {
    let rows = db
        .query_all_raw(stmt(
            "SELECT app_id, app_slug FROM pipeline_fence_debts \
              WHERE workspace_id = $1 AND app_id <> $2 \
                AND deleted_at + make_interval(secs => $3) > now()",
            vec![
                workspace_id.into(),
                except.into(),
                (FENCE_GRACE.as_secs() as f64).into(),
            ],
        ))
        .await?;
    rows.iter()
        .map(|r| Ok((r.try_get("", "app_id")?, r.try_get("", "app_slug")?)))
        .collect()
}

/// What a live app has done with a pipeline of the same name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Footprint {
    /// It has a reset or rewind run of the pipeline, in any environment and
    /// in any status. Run rows go only with the app or its sandbox.
    pub controls: bool,
    /// The highest epoch of its state rows for the pipeline; 0 with none.
    pub max_epoch: i64,
}

/// `app_id`'s footprint on `pipeline`, in any of its environments.
pub async fn owner_footprint(
    db: &DatabaseConnection,
    workspace_id: Uuid,
    app_id: Uuid,
    pipeline: &str,
) -> Result<Footprint, DbErr> {
    let row = db
        .query_one_raw(stmt(
            "SELECT EXISTS ( \
                      SELECT 1 FROM pipeline_runs \
                       WHERE app_id = $1 AND pipeline = $2 AND kind IN ('reset', 'rewind') \
                    ) AS controls, \
                    coalesce(( \
                      SELECT max(epoch) FROM airway_workspace_pipeline_state \
                       WHERE workspace_id = $3 AND starts_with(pipeline_name, $4) \
                         AND split_part(substr(pipeline_name, length($4) + 1), '/', 2) = $2 \
                    ), 0) AS max_epoch",
            vec![
                app_id.into(),
                pipeline.into(),
                workspace_id.into(),
                state_prefix(app_id).into(),
            ],
        ))
        .await?;
    let Some(row) = row else {
        return Ok(Footprint::default());
    };
    Ok(Footprint {
        controls: row.try_get("", "controls")?,
        max_epoch: row.try_get("", "max_epoch")?,
    })
}
