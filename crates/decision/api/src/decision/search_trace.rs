//! How an `optimize` reached its pick: `GET …/decisions/runs/{run_id}/search`.
//!
//! Nothing new is stored. The search is a pure function of the spec at the run's revision,
//! the baseline and the totals it recorded, and every search batch's totals are already
//! kept in `decision_run_scenario_metrics` (the resume checkpoint, ruling R-a4), cut
//! candidates included. Replaying them through the engine's own search
//! ([`oxy_decision::search::search_trace`]) walks the same rounds: the scenario prefix each
//! ranked on, every survivor's score on it, and who went on.
//!
//! The baseline is the stored `baseline` candidate's parameters, so the trace is ready once
//! the run's results are stored (done, partial). The rounds are a ranking over every
//! entity, so a narrowed caller gets none of it (ruling B15), with the poll's note.

use std::collections::HashMap;

use entity::{decision_run_candidates, decision_run_scenario_metrics, decision_runs};
use oxy_authz::Principal;
use oxy_decision::BatchTotals;
use oxy_decision::DecisionSpec;
use oxy_decision::search::{Candidate, SearchTrace, search_trace, searched_per_entity};
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QuerySelect};
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

use super::codec::{decode_candidate, encode_candidate};
use super::reach::{EntityPlaces, NOTE_AGGREGATES_UNCONFIRMED, coverage, entity_scope};
use super::results::score_json;
use super::{definition, store};

#[derive(Debug, thiserror::Error)]
pub enum TraceError {
    #[error("only an optimize run searches")]
    NotOptimize,
    #[error("the search can be traced once the run's results are stored")]
    NotReady,
    #[error("the decision changed since the run started; its search cannot be replayed")]
    SpecChanged,
    #[error(
        "this run tuned each item's settings on its own, one item at a time, so it has no \
         rounds to show"
    )]
    PerEntity,
    #[error(
        "this run's per-scenario totals were removed by retention, so its search can no longer \
         be replayed; its results and candidates are kept"
    )]
    Pruned,
    #[error("{0}")]
    Internal(String),
}

/// `GET …/runs/{run_id}/search`. `trace` is `null` when withheld, and `reach` says why.
#[derive(Debug, Serialize)]
pub struct TraceView {
    pub trace: Option<TraceBody>,
    pub reach: Option<String>,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct TraceBody {
    /// A grid scores every candidate on every scenario in one round; halving cuts by half.
    pub method: &'static str,
    pub scenarios: u32,
    pub top_k: usize,
    /// The search reached its end; `false` when the run stopped mid-round.
    pub finished: bool,
    pub rounds: Vec<RoundView>,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct RoundView {
    /// The scenario prefix `0..scenarios` this round ranked on.
    pub scenarios: u32,
    pub complete: bool,
    /// Best first.
    pub entries: Vec<EntryView>,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct EntryView {
    /// The search's own id; 0 is the baseline.
    pub candidate: usize,
    /// The stored candidate this is (`decision_run_candidates.ordinal`), when it was kept:
    /// the baseline, a top candidate or an infeasible one. `null` for one the search cut.
    pub ordinal: Option<i32>,
    pub role: Option<String>,
    pub parameters: Value,
    pub score: Value,
    pub scenarios_scored: usize,
    /// It went on to the next round, or, in the last, it is one of the top.
    pub kept: bool,
}

/// What `user` may see of `run`'s search: the trace, or, when the run reaches past them
/// (or their reach cannot be confirmed), only the note that withholds it.
pub async fn traced(
    db: &DatabaseConnection,
    org_id: Uuid,
    user: &impl Principal,
    run: &decision_runs::Model,
    places: &dyn EntityPlaces,
) -> Result<TraceView, TraceError> {
    let note = match entity_scope(db, org_id, user, run, places).await {
        Ok(scope) => coverage(run, &scope, places)
            .await
            .note()
            .map(str::to_string),
        Err(why) => {
            tracing::warn!(run_id = %run.run_id, error = %why,
                "decision search trace: reach scope failed; trace withheld");
            Some(NOTE_AGGREGATES_UNCONFIRMED.to_string())
        }
    };
    if let Some(note) = note {
        return Ok(TraceView {
            trace: None,
            reach: Some(note),
        });
    }
    let body = trace(db, run).await?;
    Ok(TraceView {
        trace: Some(body),
        reach: None,
    })
}

/// The rounds `run`'s search walked.
pub async fn trace(
    db: &DatabaseConnection,
    run: &decision_runs::Model,
) -> Result<TraceBody, TraceError> {
    if run.mode != "optimize" {
        return Err(TraceError::NotOptimize);
    }
    if run.metrics_pruned_at.is_some() {
        return Err(TraceError::Pruned);
    }
    let internal =
        |what: &'static str| move |e: sea_orm::DbErr| TraceError::Internal(format!("{what}: {e}"));
    let stored = store::list_candidates(db, run.run_id)
        .await
        .map_err(internal("read the run's candidates"))?;
    let Some(baseline) = stored.iter().find(|c| c.role == "baseline") else {
        return Err(TraceError::NotReady);
    };
    let def = definition::load(run.revision_id, &run.decision_name)
        .await
        .map_err(TraceError::Internal)?;
    if def.spec_hash != run.spec_hash {
        return Err(TraceError::SpecChanged);
    }
    let spec = searched_spec(def.spec, &run.request)?;
    let live = baseline
        .parameters
        .as_object()
        .ok_or_else(|| TraceError::Internal("the baseline's parameters are not an object".into()))
        .and_then(|p| encode_candidate(&spec, p).map_err(TraceError::Internal))?;
    let totals = totals(db, run)
        .await
        .map_err(internal("read the run's scores"))?;
    let traced = search_trace(&spec, &live, totals)
        .map_err(|e| TraceError::Internal(format!("replay the search: {e}")))?;
    let kept = stored_by_candidate(&spec, &stored);
    view(&spec, traced, &kept)
}

/// The spec the run searched: the definition's, plus the levers its request held (a
/// `hold`, or the held side of a comparison), as `run::prepare` builds it. Held levers
/// shrink the space, so replaying without them would put stored scores on other settings.
/// A run that tuned per-entity parameters searched one item at a time, not in rounds.
pub(crate) fn searched_spec(
    mut spec: DecisionSpec,
    request: &Value,
) -> Result<DecisionSpec, TraceError> {
    let hold = (request
        .get("hold")
        .and_then(Value::as_array)
        .into_iter()
        .flatten())
    .filter_map(Value::as_str)
    .map(str::to_string);
    spec.held.extend(hold);
    match searched_per_entity(&spec).is_empty() {
        true => Ok(spec),
        false => Err(TraceError::PerEntity),
    }
}

/// A candidate as a hashable key: its encoded values, by name. Matching on this rather
/// than on JSON text keeps a stored row (whose `jsonb` keys come back in Postgres's order)
/// equal to the same candidate decoded from the search (alphabetical).
pub(crate) type CandidateKey = Vec<(String, u64)>;

pub(crate) fn candidate_key(c: &Candidate) -> CandidateKey {
    // `+ 0.0` folds -0.0 into 0.0, so the two bit patterns of zero match.
    (c.iter())
        .map(|(k, v)| (k.clone(), (v + 0.0).to_bits()))
        .collect()
}

/// Each stored candidate's `(ordinal, role)`, by its encoded parameters. A row that does
/// not encode under the spec (it cannot, at the same `spec_hash`) is left out.
pub(crate) fn stored_by_candidate(
    spec: &oxy_decision::DecisionSpec,
    stored: &[decision_run_candidates::Model],
) -> HashMap<CandidateKey, (i32, String)> {
    (stored.iter())
        .filter_map(|c| {
            let encoded = encode_candidate(spec, c.parameters.as_object()?).ok()?;
            Some((candidate_key(&encoded), (c.ordinal, c.role.clone())))
        })
        .collect()
}

/// Every search batch's saved totals for `run`, by candidate and scenario.
async fn totals(
    db: &DatabaseConnection,
    run: &decision_runs::Model,
) -> Result<BatchTotals, sea_orm::DbErr> {
    use decision_run_scenario_metrics::Column;
    // Only the four columns the replay reads, as tuples: no model per row.
    let rows: Vec<(i32, i32, String, f64)> = decision_run_scenario_metrics::Entity::find()
        .select_only()
        .columns([
            Column::CandidateId,
            Column::Scenario,
            Column::Metric,
            Column::Total,
        ])
        .filter(Column::RunId.eq(run.run_id))
        .into_tuple()
        .all(db)
        .await?;
    let mut out = BatchTotals::new();
    for (candidate, scenario, metric, total) in rows {
        out.entry(candidate.max(0) as usize)
            .or_default()
            .entry(scenario.max(0) as u32)
            .or_default()
            .insert(metric, total);
    }
    Ok(out)
}

fn view(
    spec: &oxy_decision::DecisionSpec,
    t: SearchTrace,
    kept: &HashMap<CandidateKey, (i32, String)>,
) -> Result<TraceBody, TraceError> {
    let mut parameters: HashMap<usize, Value> = HashMap::new();
    for (id, c) in &t.candidates {
        let json = decode_candidate(spec, c).map_err(TraceError::Internal)?;
        parameters.insert(*id, Value::Object(json));
    }
    let rounds = (t.rounds.into_iter())
        .map(|r| RoundView {
            scenarios: r.scenarios,
            complete: r.complete,
            entries: (r.entries.into_iter())
                .map(|e| {
                    let params = parameters.get(&e.id).cloned().unwrap_or(Value::Null);
                    let stored =
                        (t.candidates.get(&e.id)).and_then(|c| kept.get(&candidate_key(c)));
                    EntryView {
                        candidate: e.id,
                        ordinal: stored.map(|s| s.0),
                        role: stored.map(|s| s.1.clone()),
                        parameters: params,
                        score: score_json(&e.score),
                        scenarios_scored: e.scenarios_scored,
                        kept: e.kept,
                    }
                })
                .collect(),
        })
        .collect();
    Ok(TraceBody {
        method: if t.grid { "grid" } else { "halving" },
        scenarios: t.scenarios,
        top_k: t.top_k,
        finished: t.finished,
        rounds,
    })
}
