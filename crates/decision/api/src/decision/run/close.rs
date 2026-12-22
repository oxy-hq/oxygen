//! How an attempt's engine ended, and what the run stores of it: candidates, sensitivity,
//! a backtest's report, detail and input notes.

use std::time::Instant;

use oxy_decision::DetailRow;
use uuid::Uuid;

use super::super::airdynamic_record;
use super::super::backtest::{self, Plan};
use super::super::detail::{DETAIL_WRITE_TIMEOUT, write_detail};
use super::super::engine::{self, Circumstances, EngineEnd, EngineError};
use super::super::executor::{Deps, closing};
use super::super::inputs::InputNotes;
use super::super::payload::DecisionRunPayload;
use super::super::{results, store};
use super::errors::internal;
use super::{Attempt, Closing};

/// How the engine ended, and what the run stores of it. A run that ends without results
/// (failed, cancelled) writes no `input_notes`.
pub(super) async fn finish(
    a: &Attempt<'_>,
    spec: &oxy_decision::DecisionSpec,
    planned: Option<i32>,
    (result, batches_done, loaded): (Result<EngineEnd, EngineError>, i32, usize),
    (notes, backtest): (InputNotes, Option<Plan>),
) -> Result<Closing, Closing> {
    if a.superseded.load(std::sync::atomic::Ordering::SeqCst) {
        return Ok(Closing::Superseded);
    }
    let now = Circumstances {
        cancelled: a.cancel.is_cancelled(),
        past_deadline: Instant::now() >= a.deadline,
        crashed: a.deps.fault.crashed(),
    };
    let ending = engine::ending(&result, now);
    let outcome = match result {
        Ok(end) if engine::keeps_results(&ending) => {
            let ran = (end, planned, batches_done);
            let mut o = outcome(a.deps, a.p, spec, ran, backtest.as_ref()).await?;
            for v in [o.sensitivity.as_mut(), o.backtest.as_mut()]
                .into_iter()
                .flatten()
            {
                results::annotate_edges(v, &notes.edges);
            }
            let input_notes = notes.into_column(loaded > 0);
            Some(store::Outcome { input_notes, ..o })
        }
        _ => None,
    };
    Ok(closing(ending, outcome, batches_done))
}

/// The engine's result as the run's rows, its detail written to the sink.
async fn outcome(
    deps: &Deps,
    p: &DecisionRunPayload,
    spec: &oxy_decision::DecisionSpec,
    (end, planned, counted): (EngineEnd, Option<i32>, i32),
    backtest: Option<&Plan>,
) -> Result<store::Outcome, Closing> {
    let batches_done = engine::batches_done(end.partial(), planned, counted);
    warn_floored(p, end.causal_floor_hits());
    let (candidates, sensitivity, detail) = match &end {
        EngineEnd::Evaluated(r) => (results::evaluated(spec, r), None, r.detail_rows.as_ref()),
        EngineEnd::Optimized(r) => (
            results::optimized(spec, r),
            Some(results::sensitivity(spec, r)),
            r.detail.as_ref(),
        ),
    };
    let candidates = candidates.map_err(|e| internal(p.run_id, "storing candidates", e))?;
    let backtest = match (&end, backtest) {
        (EngineEnd::Evaluated(r), Some(plan)) => backtest::compare::report(plan, spec, r),
        _ => None,
    };
    let recording = match airdynamic_record::records(spec, p.mode, p.environment) {
        true => (entity_member(deps, p, spec).await)
            .and_then(|m| airdynamic_record::recording(spec, p, detail, m)),
        false => None,
    };
    let detail_status = match p.keep_detail {
        true => Some(detail_status(deps, p.workspace_id, p.run_id, detail).await),
        false => None,
    };
    Ok(store::Outcome {
        candidates,
        sensitivity,
        batches_done,
        detail_status,
        input_notes: None,
        backtest,
        recording,
    })
}

/// How long a recording run waits on the semantic model for its entities' member before its
/// `done` write goes ahead without the record.
const KEY_MEMBER_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// The member a recording run's entities are (`EntityLister::key_member`), or `None`, logged,
/// when it cannot be told within [`KEY_MEMBER_TIMEOUT`]: the run records nothing then, and
/// stands.
async fn entity_member(
    deps: &Deps,
    p: &DecisionRunPayload,
    spec: &oxy_decision::DecisionSpec,
) -> Option<String> {
    let lookup = (deps.entities).key_member(p.workspace_id, p.revision_id, &spec.entities);
    let found = tokio::time::timeout(KEY_MEMBER_TIMEOUT, lookup)
        .await
        .unwrap_or_else(|_| Err(format!("timed out after {KEY_MEMBER_TIMEOUT:?}")));
    found
        .inspect_err(|e| {
            tracing::warn!(
                workspace_id = %p.workspace_id,
                run_id = %p.run_id,
                error = %e,
                "airdynamic record: the entity key's semantic member could not be told; \
                 nothing recorded"
            )
        })
        .ok()
}

/// A `multiply` causal edge floored an input at 0 (ruling R28): the model likely
/// misstates the edge. `optimize` also stores the counts in its sensitivity.
fn warn_floored(p: &DecisionRunPayload, hits: &std::collections::BTreeMap<String, u64>) {
    if !hits.is_empty() {
        tracing::warn!(
            run_id = %p.run_id,
            decision = %p.decision_name,
            causal_floor_hits = ?hits,
            "decision run: a multiply causal edge drove an input below 0; floored at 0"
        );
    }
}

async fn detail_status(
    deps: &Deps,
    workspace_id: Uuid,
    run_id: Uuid,
    rows: Option<&Vec<DetailRow>>,
) -> String {
    write_detail(
        deps.sink.as_ref(),
        workspace_id,
        run_id,
        rows,
        DETAIL_WRITE_TIMEOUT,
    )
    .await
}
