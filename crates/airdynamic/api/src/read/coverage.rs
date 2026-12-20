//! `GET …/{world}/coverage`: interval coverage per (target, producer, model version, horizon,
//! level), over the `coverage` cells of each prediction's winning score, read from that
//! score's run only (a re-score's levels replace the earlier run's, never add to them).
//!
//! Informative winners only (design §8.3: `ι = 0` leaves the coverage denominators). A cell is
//! `in`, `out` or `indet`; `n` counts `in` and `out`, `indet` is reported beside it and left
//! out, and `coverage = covered / n` with its 95% Wilson interval (`null` and `[0, 1]` when
//! `n = 0`).

use super::{RouteReader, Slice, real, winners};
use crate::store::sql::{cover_name, str_lit};
use crate::store::{Keyed, Row, parse_all};
use oxy_airdynamic::ports::PortError;
use oxy_airdynamic::score::wilson_interval;
use oxy_airdynamic_wire::codes::{CoverState, LevelMetric};
use serde::Serialize;

/// The normal quantile of a 95% interval.
pub const Z95: f64 = 1.959964;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CoverageRow {
    pub target: String,
    pub producer: String,
    pub model_version: String,
    pub horizon: u32,
    pub level: f64,
    pub n: u64,
    pub covered: u64,
    pub indet: u64,
    pub coverage: Option<f64>,
    pub coverage_lo: f64,
    pub coverage_hi: f64,
}

const KEY: &str = "s.target, s.producer, s.model_version, s.horizon, l.level";

/// `1` per cell in `state`, else `0`, summed.
fn count(state: CoverState) -> String {
    format!(
        "sum(CASE WHEN l.cover_state = {} THEN 1 ELSE 0 END)",
        str_lit(cover_name(state))
    )
}

fn select(world: &str, slice: &Slice) -> String {
    let levels = Keyed {
        table: "score_levels",
        key: "prediction_id, metric, level",
        filter: format!(
            "{} AND metric = {}",
            real(world).visible(),
            str_lit(LevelMetric::Coverage.as_str())
        ),
    }
    .deduped();
    let decided = format!("{} + {}", count(CoverState::In), count(CoverState::Out));
    let cols: Vec<String> = [
        "s.target",
        "s.producer",
        "s.model_version",
        "s.horizon",
        "l.level",
        &decided,
        &count(CoverState::In),
        &count(CoverState::Indet),
    ]
    .iter()
    .map(|c| format!("CAST({c} AS VARCHAR)"))
    .collect();
    format!(
        "SELECT {} FROM {} AS s JOIN {levels} AS l \
         ON l.prediction_id = s.prediction_id AND l.run_id = s.run_id \
         WHERE s.informative GROUP BY {KEY} ORDER BY {KEY}",
        cols.join(", "),
        winners(world, slice)
    )
}

fn parse(r: &Row<'_>) -> Result<CoverageRow, PortError> {
    let n: u64 = r.num(5)?;
    let covered: u64 = r.num(6)?;
    let (coverage_lo, coverage_hi) = wilson_interval(covered, n, Z95);
    Ok(CoverageRow {
        target: r.text(0)?.to_string(),
        producer: r.text(1)?.to_string(),
        model_version: r.text(2)?.to_string(),
        horizon: r.num(3)?,
        level: r.num(4)?,
        n,
        covered,
        indet: r.num(7)?,
        coverage: (n > 0).then(|| covered as f64 / n as f64),
        coverage_lo,
        coverage_hi,
    })
}

/// The coverage of `world` in `slice`, one row per group and level, sorted by that key.
pub async fn read(
    r: &RouteReader<'_>,
    world: &str,
    slice: &Slice,
) -> Result<Vec<CoverageRow>, PortError> {
    parse_all("coverage", &r.rows(&select(world, slice)).await?, parse)
}
