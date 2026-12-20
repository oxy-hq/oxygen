//! The write path: a run's batches as chunked `INSERT … VALUES` statements, one table at a
//! time, and the `run_commits` marker.
//!
//! Every row starts with the run's columns (`world`, `world_kind`, `run_id`, `written_at`).
//! A row with a `t` writes `target_time`, the step's local period start in the world's zone
//! ([`RunRef::grain`]), as a plain `TIMESTAMP` literal: the wall-clock start, never an instant
//! (a DST gap can skip it), so no session zone shifts it. It is `NULL` when the run has no grain
//! (a world whose stages do not share one) or the start falls outside years 1 to 9999.

mod scores;
mod support;
mod text;

use super::CHUNK_ROWS;
use super::sql::{
    bool_lit, censor_name, f64_lit, hex_lit, opt_f64_lit, opt_i64_lit, opt_str_lit, run_kind_name,
    str_lit, ts_lit,
};
use chrono::Datelike;
use oxy_airdynamic::batch::{
    DecisionBatch, ModelRef, ObservationBatch, PredictionBatch, StateBatch,
};
use oxy_airdynamic::error::KResult;
use oxy_airdynamic::grain::{Grain, step_local_start};
use oxy_airdynamic::ports::PortError;
use oxy_airdynamic::ports::store::{CommitInfo, RunRef, SupportBins};
use oxy_airdynamic::rows::{FindingBatch, RunRows};

/// Why `append` refuses rows of the detection and action layers.
pub(super) const PHASE_1B: &str = "detection and action rows are written from phase 1b";

/// The columns every table starts with.
const RUN_COLS: &str = "world, world_kind, run_id, written_at";

/// A table's name and the columns its rows fill, after [`RUN_COLS`].
pub(super) struct Table {
    pub name: &'static str,
    pub cols: &'static str,
}

const OBSERVATIONS: Table = Table {
    name: "observations",
    cols: "revision_id, series_key, target, t, target_time, lo, hi, censor_kind, obs_version, \
           observed_at",
};
const STATE_VALUES: Table = Table {
    name: "state_values",
    cols: "series_key, t, target_time, feature, value, available_at, observed_at",
};
const DECISIONS: Table = Table {
    name: "decisions",
    cols: "series_key, t, target_time, action, recommended, taken, propensity, arm, \
           policy_version, recorded_at, first_seen, mutated",
};
const PREDICTIONS: Table = Table {
    name: "predictions",
    cols: "source, prediction_id, series_key, target, t, target_time, issued_at, recorded_at, \
           horizon, model_id, producer, model_version, config_hash, point, epistemic_sd, prob, \
           backfill, support_violation",
};
const PREDICTION_QUANTILES: Table = Table {
    name: "prediction_quantiles",
    cols: "prediction_id, level, value, recorded_at",
};
const CHECKS: Table = Table {
    name: "checks",
    cols: "check_code, target, producer, series_key, t, target_time, count, value",
};
const RUN_COMMITS: Table = Table {
    name: "run_commits",
    cols: "kind, source, revision_id, module_build_id, kernel_version, watermark, committed_at",
};

/// The run's columns as one literal list, shared by every row it writes.
pub(super) struct Run<'a> {
    pub run: &'a RunRef,
    prefix: String,
}

impl<'a> Run<'a> {
    fn new(run: &'a RunRef) -> Self {
        let prefix = format!(
            "{}, {}, {}, {}",
            str_lit(&run.world),
            str_lit(run.stamp.world_kind.as_str()),
            str_lit(&run.run_id),
            run.written_at_us
        );
        Self { run, prefix }
    }

    /// One `VALUES` tuple: the run's columns, then `cells`.
    pub fn tuple(&self, cells: &[String]) -> String {
        format!("({}, {})", self.prefix, cells.join(", "))
    }

    /// The run's write time as a `TIMESTAMPTZ`.
    pub fn at(&self) -> String {
        ts_lit(self.run.written_at_us)
    }

    /// Step `t`'s `target_time` (module doc).
    pub fn target_time(&self, t: i64) -> String {
        target_time_lit(self.run.grain.as_ref(), t)
    }

    /// [`Run::target_time`] of an optional step.
    pub fn opt_target_time(&self, t: Option<i64>) -> String {
        t.map_or_else(|| "NULL".to_string(), |t| self.target_time(t))
    }
}

/// `TIMESTAMP '<local start>'`, or `NULL` without a grain or outside years 1 to 9999.
pub(super) fn target_time_lit(grain: Option<&Grain>, t: i64) -> String {
    let Some(g) = grain else {
        return "NULL".to_string();
    };
    let start = step_local_start(g, t);
    match (1..=9999).contains(&start.year()) {
        true => format!("TIMESTAMP '{}'", start.format("%Y-%m-%d %H:%M:%S")),
        false => "NULL".to_string(),
    }
}

/// `tuples` as `INSERT` statements into `table`, at most [`CHUNK_ROWS`] rows each.
pub(super) fn inserts(table: &Table, tuples: &[String]) -> Vec<String> {
    tuples
        .chunks(CHUNK_ROWS)
        .map(|chunk| {
            format!(
                "INSERT INTO oxy_airdynamic.{} ({RUN_COLS}, {}) VALUES\n{}",
                table.name,
                table.cols,
                chunk.join(",\n")
            )
        })
        .collect()
}

/// A producer's four columns: `model_id` (hex), `producer`, `model_version`, `config_hash`.
pub(super) fn model_cells(m: &ModelRef) -> [String; 4] {
    [
        format!("'{}'", m.model_id.simple()),
        str_lit(&m.family),
        str_lit(&m.version),
        str_lit(&m.config_hash),
    ]
}

fn refused(e: oxy_airdynamic::KernelError) -> PortError {
    PortError::Refused(e.to_string())
}

/// Every batch's shape, before anything is written.
fn check_shapes(rows: &RunRows<'_>) -> KResult<()> {
    rows.observations.check_shape()?;
    rows.state.check_shape()?;
    rows.decisions.check_shape()?;
    rows.predictions
        .iter()
        .try_for_each(PredictionBatch::check_shape)?;
    rows.scores.check_shape()?;
    rows.levels.check_shape()?;
    rows.findings.check_shape()
}

/// Every statement `append` sends, in order; refused, with nothing sent, when a batch is out of
/// shape, a text cell holds `\0`, or it carries detection or action rows.
pub(super) fn append_statements(
    run: &RunRef,
    rows: &RunRows<'_>,
) -> Result<Vec<String>, PortError> {
    if !rows.detection.is_empty() || !rows.actions.is_empty() {
        return Err(PortError::Refused(PHASE_1B.to_string()));
    }
    check_shapes(rows).map_err(refused)?;
    rows.predictions.iter().try_for_each(ascending_levels)?;
    check_finite(rows)?;
    text::check(run, rows)?;
    let r = Run::new(run);
    let mut out = inserts(&OBSERVATIONS, &observations(&r, rows.observations));
    out.extend(inserts(&STATE_VALUES, &state(&r, rows.state)));
    out.extend(inserts(&DECISIONS, &decisions(&r, rows.decisions)));
    for p in rows.predictions {
        out.extend(inserts(&PREDICTIONS, &predictions(&r, p)));
        out.extend(inserts(&PREDICTION_QUANTILES, &quantiles(&r, p)));
    }
    out.extend(scores::statements(&r, rows.scores, rows.levels));
    out.extend(inserts(&CHECKS, &checks(&r, rows.findings)));
    Ok(out)
}

/// Values the reader refuses as `NULL` (a measured state value, a taken action, a quantile)
/// must be finite: written as `NULL`, they would fail every later read, so refuse here.
fn check_finite(rows: &RunRows<'_>) -> Result<(), PortError> {
    let field = |name: &str| PortError::Refused(format!("{name} is not finite"));
    if !rows.state.value.iter().all(|v| v.is_finite()) {
        return Err(field("state_values.value"));
    }
    if !rows.decisions.taken.iter().all(|v| v.is_finite()) {
        return Err(field("decisions.taken"));
    }
    match rows
        .predictions
        .iter()
        .all(|p| p.q.iter().all(|v| v.is_finite()))
    {
        true => Ok(()),
        false => Err(field("prediction_quantiles.value")),
    }
}

/// A grid's levels strictly increase: a read returns them in ascending order, so any other
/// order would not round-trip (the engine's distributions require it too).
fn ascending_levels(p: &PredictionBatch) -> Result<(), PortError> {
    match p.levels.windows(2).all(|w| w[0] < w[1]) {
        true => Ok(()),
        false => Err(PortError::Refused(
            "a prediction grid's levels must be strictly increasing".to_string(),
        )),
    }
}

/// The statements that write `bins` under `run` (one support put); refused, with nothing
/// sent, when they are out of shape or a text cell holds `\0`.
pub(super) fn support_statements(
    run: &RunRef,
    bins: &SupportBins,
) -> Result<Vec<String>, PortError> {
    text::support(run, bins)?;
    support::statements(&Run::new(run), bins)
}

/// The `run_commits` marker; refused when the run's text holds `\0`.
pub(super) fn commit_statement(run: &RunRef, c: &CommitInfo) -> Result<String, PortError> {
    text::run_text(run)?;
    let r = Run::new(run);
    let cells = [
        str_lit(run_kind_name(run.kind)),
        str_lit(run.source.as_str()),
        str_lit(&run.stamp.revision),
        str_lit(&run.stamp.module_build),
        str_lit(&run.stamp.kernel),
        opt_i64_lit(c.watermark),
        ts_lit(c.committed_at_us),
    ];
    Ok(inserts(&RUN_COMMITS, &[r.tuple(&cells)]).remove(0))
}

fn observations(r: &Run<'_>, o: &ObservationBatch) -> Vec<String> {
    let revision = str_lit(&r.run.stamp.revision);
    (0..o.len())
        .map(|i| {
            r.tuple(&[
                revision.clone(),
                str_lit(&o.series[i].0),
                str_lit(&o.target[i].0),
                o.t[i].to_string(),
                r.target_time(o.t[i]),
                f64_lit(o.lo[i]),
                f64_lit(o.hi[i]),
                str_lit(censor_name(o.kind[i])),
                hex_lit(&o.obs_version[i]),
                ts_lit(o.observed_at[i]),
            ])
        })
        .collect()
}

fn state(r: &Run<'_>, s: &StateBatch) -> Vec<String> {
    (0..s.len())
        .map(|i| {
            r.tuple(&[
                str_lit(&s.series[i].0),
                s.t[i].to_string(),
                r.target_time(s.t[i]),
                str_lit(&s.feature[i].0),
                f64_lit(s.value[i]),
                ts_lit(s.available_at[i]),
                r.at(),
            ])
        })
        .collect()
}

fn decisions(r: &Run<'_>, d: &DecisionBatch) -> Vec<String> {
    (0..d.len())
        .map(|i| {
            r.tuple(&[
                str_lit(&d.series[i].0),
                d.t[i].to_string(),
                r.target_time(d.t[i]),
                str_lit(&d.action[i].0),
                opt_f64_lit(d.recommended[i]),
                f64_lit(d.taken[i]),
                opt_f64_lit(d.propensity[i]),
                opt_str_lit(d.arm[i].as_deref()),
                str_lit(&d.policy_version[i]),
                ts_lit(d.recorded_at[i]),
                bool_lit(d.first_seen[i]).to_string(),
                bool_lit(d.mutated[i]).to_string(),
            ])
        })
        .collect()
}

fn predictions(r: &Run<'_>, p: &PredictionBatch) -> Vec<String> {
    let source = str_lit(r.run.source.as_str());
    (0..p.len())
        .map(|i| {
            let [model_id, producer, version, config] = model_cells(&p.producer[i]);
            r.tuple(&[
                source.clone(),
                hex_lit(&p.id[i]),
                str_lit(&p.series[i].0),
                str_lit(&p.target[i].0),
                p.t[i].to_string(),
                r.target_time(p.t[i]),
                ts_lit(p.issued_at[i]),
                ts_lit(p.recorded_at[i]),
                p.horizon[i].to_string(),
                model_id,
                producer,
                version,
                config,
                opt_f64_lit(p.point[i]),
                opt_f64_lit(p.epistemic_sd[i]),
                opt_f64_lit(p.prob[i]),
                bool_lit(p.backfill[i]).to_string(),
                p.support_violation[i].to_string(),
            ])
        })
        .collect()
}

/// `levels × q`: row `i`'s quantile at level `k` is `q[i·K + k]`.
fn quantiles(r: &Run<'_>, p: &PredictionBatch) -> Vec<String> {
    let k = p.levels.len();
    (0..p.len())
        .flat_map(|i| {
            p.levels.iter().enumerate().map(move |(j, &level)| {
                r.tuple(&[
                    hex_lit(&p.id[i]),
                    f64_lit(level),
                    f64_lit(p.q[i * k + j]),
                    ts_lit(p.recorded_at[i]),
                ])
            })
        })
        .collect()
}

/// `count` saturates at `i64::MAX`, as the check summaries' sums do.
fn checks(r: &Run<'_>, f: &FindingBatch) -> Vec<String> {
    (0..f.len())
        .map(|i| {
            r.tuple(&[
                str_lit(f.check[i].as_str()),
                opt_str_lit(f.target[i].as_ref().map(|t| &*t.0)),
                opt_str_lit(f.producer[i].as_deref()),
                opt_str_lit(f.series[i].as_ref().map(|s| &*s.0)),
                opt_i64_lit(f.t[i]),
                r.opt_target_time(f.t[i]),
                i64::try_from(f.count[i]).unwrap_or(i64::MAX).to_string(),
                opt_f64_lit(f.value[i]),
            ])
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::target_time_lit;
    use oxy_airdynamic::grain::{Grain, local_to_step};
    use oxy_airdynamic_wire::world::Step;

    fn grain(step: Step, tz: &str) -> Grain {
        Grain {
            step,
            tz: tz.parse().unwrap(),
        }
    }

    fn day(y: i32, m: u32, d: u32) -> chrono::NaiveDateTime {
        chrono::NaiveDate::from_ymd_opt(y, m, d)
            .unwrap()
            .and_hms_opt(0, 0, 0)
            .unwrap()
    }

    #[test]
    fn target_time_is_the_local_period_start() {
        let tokyo = grain(Step::Day, "Asia/Tokyo");
        assert_eq!(
            target_time_lit(Some(&tokyo), 101),
            "TIMESTAMP '1970-04-12 00:00:00'"
        );
        // São Paulo skipped midnight on 2018-11-04: the day still starts at its wall-clock 00:00.
        let sp = grain(Step::Day, "America/Sao_Paulo");
        let t = local_to_step(&sp, day(2018, 11, 4));
        assert_eq!(
            target_time_lit(Some(&sp), t),
            "TIMESTAMP '2018-11-04 00:00:00'"
        );
        let hourly = grain(Step::Hour, "America/New_York");
        let t = local_to_step(&hourly, day(2026, 3, 8)) + 13;
        assert_eq!(
            target_time_lit(Some(&hourly), t),
            "TIMESTAMP '2026-03-08 13:00:00'"
        );
        let weekly = grain(Step::Week, "UTC");
        let t = local_to_step(&weekly, day(2026, 12, 17));
        assert_eq!(
            target_time_lit(Some(&weekly), t),
            "TIMESTAMP '2026-12-14 00:00:00'",
            "a week starts on Monday"
        );
    }

    #[test]
    fn no_grain_or_an_unwritable_start_is_null() {
        assert_eq!(target_time_lit(None, 101), "NULL");
        let utc = grain(Step::Day, "UTC");
        assert_eq!(target_time_lit(Some(&utc), i64::MIN), "NULL");
        assert_eq!(target_time_lit(Some(&utc), i64::MAX), "NULL");
    }
}
