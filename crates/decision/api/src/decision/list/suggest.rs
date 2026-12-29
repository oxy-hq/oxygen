//! A listed run's row, and its suggestion: the best `optimize` candidate against the
//! baseline. The suggestion is a cross-entity aggregate and a ranking, so it is withheld
//! from a caller the run reaches past (R35, ruling B15), on the same [`coverage`] question
//! the poll route asks, with the scopes resolved once each on a page ([`Scopes`]).

use std::collections::HashMap;

use entity::{decision_run_candidates, decision_runs};
use oxy_authz::Principal;
use sea_orm::sea_query::Expr;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder, QuerySelect};
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

use super::{ListError, RunListItem, internal};
use crate::decision::detail::DetailStatus;
use crate::decision::reach::{EntityPlaces, NOTE_AGGREGATES_UNCONFIRMED, Scopes, coverage};
use crate::decision::read::Progress;

/// An `optimize`'s best candidate against the baseline.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Suggestion {
    /// The then-live parameters (the baseline's).
    pub baseline: Value,
    /// The best feasible candidate's parameters.
    pub parameters: Value,
    /// Its paired comparison with the baseline, per metric.
    pub vs_baseline: Option<Value>,
    /// Its goal score.
    pub score: Value,
}

/// The baseline and the best `top` candidate of each run, by run.
async fn best_pairs(
    db: &DatabaseConnection,
    run_ids: &[Uuid],
) -> Result<HashMap<Uuid, Suggestion>, ListError> {
    let rows = decision_run_candidates::Entity::find()
        .filter(decision_run_candidates::Column::RunId.is_in(run_ids.to_vec()))
        .filter(decision_run_candidates::Column::Role.is_in(["baseline", "top"]))
        .order_by_asc(decision_run_candidates::Column::Ordinal)
        .all(db)
        .await
        .map_err(internal("read the runs' best candidates"))?;
    let mut baseline: HashMap<Uuid, Value> = HashMap::new();
    let mut best: HashMap<Uuid, decision_run_candidates::Model> = HashMap::new();
    for c in rows {
        match c.role.as_str() {
            "baseline" => {
                baseline.insert(c.run_id, c.parameters);
            }
            // Ordered by ordinal: the first `top` is the best.
            _ => {
                best.entry(c.run_id).or_insert(c);
            }
        }
    }
    Ok((best.into_iter())
        .filter_map(|(run, top)| {
            Some((
                run,
                Suggestion {
                    baseline: baseline.remove(&run)?,
                    parameters: top.parameters,
                    vs_baseline: top.vs_baseline,
                    score: top.score,
                },
            ))
        })
        .collect())
}

/// Stored candidates per run.
async fn candidate_counts(
    db: &DatabaseConnection,
    run_ids: &[Uuid],
) -> Result<HashMap<Uuid, u64>, ListError> {
    let rows: Vec<(Uuid, i64)> = decision_run_candidates::Entity::find()
        .select_only()
        .column(decision_run_candidates::Column::RunId)
        .column_as(Expr::cust("COUNT(*)"), "n")
        .filter(decision_run_candidates::Column::RunId.is_in(run_ids.to_vec()))
        .group_by(decision_run_candidates::Column::RunId)
        .into_tuple()
        .all(db)
        .await
        .map_err(internal("count the runs' candidates"))?;
    Ok(rows
        .into_iter()
        .map(|(r, n)| (r, n.max(0) as u64))
        .collect())
}

/// The suggestion `run` may show its caller, or the note that withholds it.
async fn shown(
    scopes: &mut Scopes<'_, impl Principal>,
    run: &decision_runs::Model,
    suggestion: Suggestion,
    places: &dyn EntityPlaces,
) -> (Option<Suggestion>, Option<String>) {
    let note = match scopes.of(run).await {
        Ok(scope) => coverage(run, &scope, places).await.note(),
        Err(why) => {
            tracing::warn!(run_id = %run.run_id, error = %why,
                "decision runs list: reach scope failed; suggestion withheld");
            Some(NOTE_AGGREGATES_UNCONFIRMED)
        }
    };
    match note {
        None => (Some(suggestion), None),
        Some(note) => (None, Some(note.to_string())),
    }
}

fn item(r: decision_runs::Model, candidates: u64) -> RunListItem {
    RunListItem {
        run_id: r.run_id,
        decision: r.decision_name,
        app: r.app_slug,
        environment: r.environment,
        mode: r.mode,
        status: r.status,
        progress: Progress {
            batches_done: r.batches_done,
            batches_planned: r.batches_planned,
        },
        partial_reason: r.partial_reason,
        error: r.error,
        // Never the row count: it is `(1 + top k) × entities × steps × fields`, so it tells
        // how many candidates ranked top, which the poll route hides from a narrowed caller.
        // The list only needs to know whether detail was written.
        detail_status: DetailStatus::uncounted(r.detail_status),
        candidates,
        suggestion: None,
        reach: None,
        queued_at: r.queued_at.to_rfc3339(),
        started_at: r.started_at.map(|t| t.to_rfc3339()),
        finished_at: r.finished_at.map(|t| t.to_rfc3339()),
    }
}

/// The page's rows, each with its suggestion when the caller may see it.
pub(super) async fn items(
    db: &DatabaseConnection,
    org_id: Uuid,
    user: &impl Principal,
    rows: Vec<decision_runs::Model>,
    places: &dyn EntityPlaces,
) -> Result<Vec<RunListItem>, ListError> {
    let ids: Vec<Uuid> = rows.iter().map(|r| r.run_id).collect();
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let counts = candidate_counts(db, &ids).await?;
    let mut best = best_pairs(db, &ids).await?;
    let mut scopes = Scopes::new(db, (org_id, user), places);
    let mut out = Vec::with_capacity(rows.len());
    for run in rows {
        let suggestion = best.remove(&run.run_id);
        let (shown, reach) = match suggestion {
            Some(s) => shown(&mut scopes, &run, s, places).await,
            None => (None, None),
        };
        let count = counts.get(&run.run_id).copied().unwrap_or(0);
        out.push(RunListItem {
            suggestion: shown,
            reach,
            ..item(run, count)
        });
    }
    Ok(out)
}
