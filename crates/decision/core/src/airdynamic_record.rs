//! Decision runs as an Airdynamic producer (plan 4, Call 64): the pure half, the
//! [`commands`] a recording run's baseline `outputs.*` rows become. `oxy-api-decision`'s
//! `airdynamic_record` decides which runs record, reads [`RunFacts`] off the run's row and
//! queues each command.

use std::collections::BTreeMap;

use oxy_airdynamic_wire::command::{
    At, CommandGrain, CommandRow, Dist, RecordCommand, chunk, decision_producer, hex,
};
use oxy_airdynamic_wire::hash::h128;
use oxy_airdynamic_wire::world::Step;
use oxy_decision_wire::limits::quantile_key;
use uuid::Uuid;

use crate::DetailRow;
use crate::spec::{DecisionSpec, StepUnit};

/// The detail field prefix of a run's outputs.
pub const OUTPUT_PREFIX: &str = "outputs.";

/// What a command says of the run that made it, read off its row once it is closed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunFacts {
    pub workspace_id: Uuid,
    pub decision_name: String,
    /// UTC microseconds.
    pub issued_at_us: i64,
    pub spec_hash: String,
    pub module_hash: String,
    pub current_parameters_hash: String,
}

/// R10: lowercase hex of `h128(module_hash ‖ current_parameters_hash)`. Both are hex
/// sha256, fixed-length, so the concatenation is unambiguous.
pub fn config_hash(module_hash: &str, current_parameters_hash: &str) -> String {
    let joined = [module_hash.as_bytes(), current_parameters_hash.as_bytes()].concat();
    hex(&h128(&joined))
}

fn step_of(unit: StepUnit) -> Step {
    match unit {
        StepUnit::Hour => Step::Hour,
        StepUnit::Day => Step::Day,
        StepUnit::Week => Step::Week,
    }
}

/// A row's `k`; every row [`command_row`] builds is an offset.
fn offset(at: &At) -> u32 {
    match at {
        At::Offset { k } => *k,
        At::PeriodStart { .. } => 0,
    }
}

/// One baseline output row as a command row, or `None` when it cannot be one: not an
/// output, a step past `u32`, or a quantile missing, not finite, or out of order (A5).
fn command_row(r: &DetailRow, entity_key: &str, levels: &[f64]) -> Option<CommandRow> {
    let series = r.field.strip_prefix(OUTPUT_PREFIX)?;
    let k = u32::try_from(r.t).ok()?;
    let q = (levels.iter())
        .map(|l| r.quantiles.get(&quantile_key(*l)).copied().flatten())
        .collect::<Option<Vec<f64>>>()?;
    let ok = Dist::quantiles_ok(levels, &q) && Dist::q_ordered(&q);
    ok.then(|| CommandRow {
        series: series.to_string(),
        dims: BTreeMap::from([(entity_key.to_string(), r.entity.clone())]),
        at: At::Offset { k },
        dist: Dist::Quantiles {
            levels: levels.to_vec(),
            q,
        },
        issued_at_us: None,
    })
}

/// The commands a run records: candidate 0's `outputs.<name>` rows, each one
/// `{series: <name>, dims: {<entity_member>: entity}, at: Offset { k: t }}` with the run's
/// quantiles, in the rows' order, [`chunk`]ed. None when no row survives. Rows that cannot be
/// recorded are dropped and counted in one log line.
///
/// `grain.timezone` is `None`: a step here is an offset from `issued_at`, a UTC instant, and
/// the router places `At::Offset` rows with `to_step(grain, issued_at) + k` in the world's own
/// timezone. Its zone check only guards `PeriodStart` rows, whose `local` is civil time in the
/// producer's zone (A4); `Some` of any zone would make every world in another zone refuse
/// these rows.
///
/// `entity_member` is the run's recording's entity member: `entities.key` [`qualify`]d
/// against the topic's view (`view.dim`), never the bare `entities.key`, which no world's
/// `grain.entity` equals.
///
/// [`qualify`]: crate::entities::qualify
pub fn commands(
    run: &RunFacts,
    spec: &DecisionSpec,
    entity_member: &str,
    rows: &[DetailRow],
) -> Vec<RecordCommand> {
    let levels = &spec.quantiles;
    let usable = Dist::levels_ok(levels);
    let outputs = rows
        .iter()
        .filter(|r| r.candidate == 0 && r.field.starts_with(OUTPUT_PREFIX));
    let (mut kept, mut dropped) = (Vec::new(), 0usize);
    for r in outputs {
        match usable
            .then(|| command_row(r, entity_member, levels))
            .flatten()
        {
            Some(row) => kept.push(row),
            None => dropped += 1,
        }
    }
    if dropped > 0 {
        tracing::info!(
            workspace_id = %run.workspace_id,
            decision = %run.decision_name,
            dropped,
            "airdynamic record: dropped {dropped} decision output rows (a quantile missing, \
             not finite or out of order)"
        );
    }
    if kept.is_empty() {
        return Vec::new();
    }
    // A stable order whatever order the engine summarized in: series, then entity, then step.
    kept.sort_by(|a, b| {
        (a.series.as_str(), &a.dims, offset(&a.at)).cmp(&(
            b.series.as_str(),
            &b.dims,
            offset(&b.at),
        ))
    });
    chunk(RecordCommand {
        workspace_id: run.workspace_id,
        producer: decision_producer(&run.decision_name),
        model_version: run.spec_hash.clone(),
        config_hash: config_hash(&run.module_hash, &run.current_parameters_hash),
        issued_at_us: run.issued_at_us,
        grain: CommandGrain {
            step: step_of(spec.horizon.step),
            timezone: None,
        },
        rows: kept,
    })
}

#[cfg(test)]
mod tests;
