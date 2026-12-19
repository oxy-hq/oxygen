//! A text cell holding `\0` cannot cross Airhouse's simple-query path: the client refuses the
//! statement before it is sent, the same way on every retry. So `append` refuses such a row
//! up front, naming the field, rather than failing as an unavailable store the run retries.

use oxy_airdynamic::batch::{ModelRef, PredictionBatch, ScoreBatch};
use oxy_airdynamic::ports::PortError;
use oxy_airdynamic::ports::store::{RunRef, SupportBins};
use oxy_airdynamic::rows::RunRows;

fn none_nul<'a>(field: &str, cells: impl IntoIterator<Item = &'a str>) -> Result<(), PortError> {
    match cells.into_iter().any(|c| c.contains('\0')) {
        true => Err(PortError::Refused(format!(
            "{field} holds a NUL character, which Airhouse cannot store"
        ))),
        false => Ok(()),
    }
}

fn models<'a>(field: &str, m: &'a [ModelRef]) -> Result<(), PortError> {
    let cells = m
        .iter()
        .flat_map(|m| [&*m.family, &*m.version, &*m.config_hash]);
    none_nul(field, cells)
}

/// The run's own text: world, run id and stamp.
pub(super) fn run_text(run: &RunRef) -> Result<(), PortError> {
    none_nul("world", [&*run.world])?;
    none_nul("run_id", [&*run.run_id])?;
    let s = &run.stamp;
    none_nul("stamp", [&*s.revision, &*s.module_build, &*s.kernel])
}

fn prediction_text(p: &PredictionBatch) -> Result<(), PortError> {
    none_nul("predictions.series", p.series.iter().map(|s| &*s.0))?;
    none_nul("predictions.target", p.target.iter().map(|t| &*t.0))?;
    models("predictions.producer", &p.producer)
}

fn score_text(s: &ScoreBatch) -> Result<(), PortError> {
    none_nul("scores.series", s.series.iter().map(|k| &*k.0))?;
    none_nul("scores.group", s.group.iter().flatten().map(|g| &**g))?;
    none_nul("scores.target", s.target.iter().map(|t| &*t.0))?;
    models("scores.producer", &s.producer)?;
    let st = &s.stamp;
    none_nul(
        "scores.stamp",
        [&*st.revision, &*st.module_build, &*st.kernel],
    )
}

/// Observation, state and decision text.
fn l1_text(rows: &RunRows<'_>) -> Result<(), PortError> {
    let (o, st, d) = (rows.observations, rows.state, rows.decisions);
    none_nul("observations.series", o.series.iter().map(|s| &*s.0))?;
    none_nul("observations.target", o.target.iter().map(|t| &*t.0))?;
    none_nul("state.series", st.series.iter().map(|s| &*s.0))?;
    none_nul("state.feature", st.feature.iter().map(|f| &*f.0))?;
    none_nul("decisions.series", d.series.iter().map(|s| &*s.0))?;
    none_nul("decisions.action", d.action.iter().map(|a| &*a.0))?;
    none_nul("decisions.arm", d.arm.iter().flatten().map(|a| &**a))?;
    none_nul(
        "decisions.policy_version",
        d.policy_version.iter().map(|p| &**p),
    )
}

fn finding_text(rows: &RunRows<'_>) -> Result<(), PortError> {
    let f = rows.findings;
    none_nul("findings.target", f.target.iter().flatten().map(|t| &*t.0))?;
    none_nul(
        "findings.producer",
        f.producer.iter().flatten().map(|p| &**p),
    )?;
    none_nul("findings.series", f.series.iter().flatten().map(|s| &*s.0))
}

/// Every text cell `append` would write, `\0`-free.
pub(super) fn check(run: &RunRef, rows: &RunRows<'_>) -> Result<(), PortError> {
    run_text(run)?;
    l1_text(rows)?;
    rows.predictions.iter().try_for_each(prediction_text)?;
    score_text(rows.scores)?;
    finding_text(rows)
}

/// Every text cell a support put would write, `\0`-free.
pub(super) fn support(run: &RunRef, b: &SupportBins) -> Result<(), PortError> {
    run_text(run)?;
    none_nul("support.producer", [&*b.producer, &*b.model_version])?;
    none_nul("support.features", b.features.iter().map(|f| &*f.0))?;
    let pairs = b.pairs.iter().flat_map(|(a, c)| [&*a.0, &*c.0]);
    none_nul("support.pairs", pairs)
}
