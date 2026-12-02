//! A run's resume checkpoint (ruling R-a4): each finished batch's scenario totals, saved
//! atomically and read back per `(candidate, scenario)` pair.

use entity::decision_run_scenario_metrics;
use oxy_decision::hooks::{BatchKey, BatchTotals};
use sea_orm::sea_query::OnConflict;
use sea_orm::{
    ActiveValue::Set, ColumnTrait, DatabaseConnection, DbErr, EntityTrait, QueryFilter,
    TransactionTrait,
};
use uuid::Uuid;

use super::TOTALS_CHUNK;

/// Save one finished batch's totals atomically, in one transaction. Idempotent: pairs
/// already stored are kept (a retry of the same batch writes the same numbers).
pub async fn save_batch(
    db: &DatabaseConnection,
    run_id: Uuid,
    totals: &BatchTotals,
) -> Result<(), DbErr> {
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
                    }
                })
            })
        })
        .collect();
    if rows.is_empty() {
        return Ok(());
    }
    let txn = db.begin().await?;
    for chunk in rows.chunks(TOTALS_CHUNK) {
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
    txn.commit().await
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
