//! A run's resume checkpoint (ruling R-a4): each finished batch's scenario totals, saved
//! atomically and read back per `(candidate, scenario)` pair, and each finished level of a
//! per-entity search (DE-24), read back per scenario.
//!
//! A level is stored as candidate [`LEVEL_ID_BASE`]` + level`, one row per scenario and
//! metric with every entity's number in `entity_totals`, so a level of 500 entities is no
//! more rows than one of two. Only a resume reads level rows: closing the run deletes them
//! ([`drop_levels`]).

use entity::{decision_run_scenario_metrics, decision_runs};
use oxy_decision::hooks::{BatchKey, BatchTotals, LevelKey, LevelTotals};
use sea_orm::sea_query::{Expr, OnConflict};
use sea_orm::{
    ActiveValue::Set, ColumnTrait, ConnectionTrait, DatabaseConnection, DbErr, EntityTrait,
    QueryFilter, Statement, TransactionTrait,
};
use uuid::Uuid;

use super::{Claimant, TOTALS_CHUNK, held};

/// Candidate ids from here on are a per-entity search's levels, not candidates: far past
/// any id a search gives (its `budget`).
const LEVEL_ID_BASE: i32 = 1 << 30;

/// About what a level's row takes beside its numbers: its key, twice (the primary key's index),
/// and the row header.
const LEVEL_ROW_BYTES: usize = 128;

/// The most bytes of levels in one `INSERT`.
const LEVEL_CHUNK_BYTES: usize = 4 << 20;

/// Save one finished batch's totals atomically, in one transaction. Idempotent: pairs
/// already stored are kept (a retry of the same batch writes the same numbers).
///
/// Fenced on `who`'s claim (DE-07): the transaction first locks the run row under the
/// fence, so a re-claim's [`super::mark_running`] waits for it, and once a re-claim holds
/// the run nothing more of this attempt's is saved. `false` when refused; nothing saved.
pub async fn save_batch(
    db: &DatabaseConnection,
    who: Claimant,
    totals: &BatchTotals,
) -> Result<bool, DbErr> {
    let run_id = who.run_id;
    let rows: Vec<decision_run_scenario_metrics::ActiveModel> = totals
        .iter()
        .flat_map(|(candidate, scenarios)| {
            scenarios.iter().flat_map(move |(scenario, metrics)| {
                metrics.iter().map(move |(metric, total)| {
                    decision_run_scenario_metrics::ActiveModel {
                        run_id: Set(run_id),
                        candidate_id: Set(*candidate as i32),
                        scenario: Set(*scenario as i32),
                        metric: Set(metric.clone()),
                        total: Set(*total),
                        entity_totals: Set(None),
                    }
                })
            })
        })
        .collect();
    insert_held(db, who, rows, TOTALS_CHUNK).await
}

/// Insert `rows`, `chunk` at a time, in one transaction while `who` holds the run. `false`
/// when refused; nothing saved.
async fn insert_held(
    db: &DatabaseConnection,
    who: Claimant,
    rows: Vec<decision_run_scenario_metrics::ActiveModel>,
    chunk: usize,
) -> Result<bool, DbErr> {
    let txn = db.begin().await?;
    // A no-op write that takes the row lock, only while `who` holds the run.
    let holds = held(who)
        .col_expr(
            decision_runs::Column::ClaimEpoch,
            Expr::col(decision_runs::Column::ClaimEpoch).into(),
        )
        .exec(&txn)
        .await?;
    if holds.rows_affected == 0 {
        txn.rollback().await?;
        return Ok(false);
    }
    for chunk in rows.chunks(chunk) {
        decision_run_scenario_metrics::Entity::insert_many(chunk.to_vec())
            .on_conflict(
                OnConflict::columns([
                    decision_run_scenario_metrics::Column::RunId,
                    decision_run_scenario_metrics::Column::CandidateId,
                    decision_run_scenario_metrics::Column::Scenario,
                    decision_run_scenario_metrics::Column::Metric,
                ])
                .do_nothing()
                .to_owned(),
            )
            .exec_without_returning(&txn)
            .await?;
    }
    txn.commit().await?;
    Ok(true)
}

/// The stored totals for `key`, only when EVERY `(candidate, scenario)` pair in it has rows.
/// A pair counts as present when it has at least one metric row (batches are saved
/// atomically). Looked up per pair, not by a batch hash, so a re-planned batch still hits.
pub async fn load_batch(
    db: &DatabaseConnection,
    run_id: Uuid,
    key: &BatchKey,
) -> Result<Option<BatchTotals>, DbErr> {
    use decision_run_scenario_metrics::Column;
    if key.candidates.is_empty() || key.scenarios.is_empty() {
        return Ok(None);
    }
    let rows = decision_run_scenario_metrics::Entity::find()
        .filter(Column::RunId.eq(run_id))
        .filter(Column::CandidateId.is_in(key.candidates.iter().map(|c| *c as i32)))
        .filter(Column::Scenario.is_in(key.scenarios.iter().map(|s| *s as i32)))
        .all(db)
        .await?;
    let mut out = BatchTotals::new();
    for r in rows {
        out.entry(r.candidate_id as usize)
            .or_default()
            .entry(r.scenario as u32)
            .or_default()
            .insert(r.metric, r.total);
    }
    let complete = key.candidates.iter().all(|c| {
        out.get(c)
            .is_some_and(|per| key.scenarios.iter().all(|s| per.contains_key(s)))
    });
    Ok(complete.then_some(out))
}

/// Save one finished batch of a per-entity level, fenced and idempotent as [`save_batch`].
pub async fn save_level(
    db: &DatabaseConnection,
    who: Claimant,
    level: usize,
    totals: &LevelTotals,
) -> Result<bool, DbErr> {
    let candidate_id = level_id(level)?;
    let rows: Vec<_> = (totals.iter())
        .flat_map(|(scenario, metrics)| metrics.iter().map(move |(m, v)| (scenario, m, v)))
        .map(
            |(scenario, metric, values)| decision_run_scenario_metrics::ActiveModel {
                run_id: Set(who.run_id),
                candidate_id: Set(candidate_id),
                scenario: Set(*scenario as i32),
                metric: Set(metric.clone()),
                total: Set(values.iter().sum()),
                entity_totals: Set(Some(to_bytes(values))),
            },
        )
        .collect();
    let widest = (level_bytes(totals) / rows.len().max(1)).max(1);
    let chunk = (LEVEL_CHUNK_BYTES / widest).clamp(1, TOTALS_CHUNK);
    insert_held(db, who, rows, chunk).await
}

/// What is stored of `key`'s scenarios; the engine reruns the batch unless it is whole.
pub async fn load_level(
    db: &DatabaseConnection,
    run_id: Uuid,
    key: &LevelKey,
) -> Result<LevelTotals, DbErr> {
    use decision_run_scenario_metrics::Column;
    let rows = decision_run_scenario_metrics::Entity::find()
        .filter(Column::RunId.eq(run_id))
        .filter(Column::CandidateId.eq(level_id(key.level)?))
        .filter(Column::Scenario.is_in(key.scenarios.iter().map(|s| *s as i32)))
        .all(db)
        .await?;
    let mut out = LevelTotals::new();
    for r in rows {
        if let Some(values) = r.entity_totals {
            let metrics = out.entry(r.scenario as u32).or_default();
            metrics.insert(r.metric, from_bytes(&values));
        }
    }
    Ok(out)
}

/// Delete `run_id`'s levels, in the transaction that closes it: nothing resumes a closed
/// run, and retention keeps the newest done run's totals whatever its age.
pub(super) async fn drop_levels(txn: &impl ConnectionTrait, run_id: Uuid) -> Result<(), DbErr> {
    use decision_run_scenario_metrics::Column;
    decision_run_scenario_metrics::Entity::delete_many()
        .filter(Column::RunId.eq(run_id))
        .filter(Column::CandidateId.gte(LEVEL_ID_BASE))
        .exec(txn)
        .await?;
    Ok(())
}

/// About what `totals` takes stored: its numbers, and [`LEVEL_ROW_BYTES`] a row.
pub fn level_bytes(totals: &LevelTotals) -> usize {
    let values = totals.values().flat_map(|metrics| metrics.values());
    values.map(|v| LEVEL_ROW_BYTES + size_of_val(&v[..])).sum()
}

/// [`level_bytes`] of every level `run_id` has stored.
pub async fn stored_level_bytes(db: &DatabaseConnection, run_id: Uuid) -> Result<usize, DbErr> {
    let sql = "SELECT COALESCE(SUM($3 + OCTET_LENGTH(entity_totals)), 0)::BIGINT AS bytes \
               FROM decision_run_scenario_metrics WHERE run_id = $1 AND candidate_id >= $2";
    let values = [
        run_id.into(),
        LEVEL_ID_BASE.into(),
        (LEVEL_ROW_BYTES as i64).into(),
    ];
    let statement = Statement::from_sql_and_values(db.get_database_backend(), sql, values);
    let bytes: i64 = match db.query_one_raw(statement).await? {
        Some(row) => row.try_get("", "bytes")?,
        None => 0,
    };
    Ok(usize::try_from(bytes).unwrap_or(usize::MAX))
}

fn level_id(level: usize) -> Result<i32, DbErr> {
    (i32::try_from(level).ok())
        .and_then(|level| LEVEL_ID_BASE.checked_add(level))
        .ok_or_else(|| DbErr::Custom(format!("level {level} is past the ids levels may take")))
}

/// Little-endian doubles, so a loaded total has the bits that were saved.
fn to_bytes(values: &[f64]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn from_bytes(bytes: &[u8]) -> Vec<f64> {
    let (doubles, _) = bytes.as_chunks::<8>();
    doubles.iter().map(|b| f64::from_le_bytes(*b)).collect()
}
