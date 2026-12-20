//! `GET …/{world}/scores`: the point-forecast and calibration summary per (target, producer,
//! model version, horizon), over each prediction's winning score (`super` has which).
//!
//! Over the group's `n` scores, `n_informative` of them informative (`ι = 1`), design §8.3:
//! - `vwe = Σ wι|r| / Σ wιȳ`, `w` the row's `value_weight` ([`weight`] has the rule for a row
//!   without one); `null` when the denominator is zero;
//! - `bias = −Σ ιr / n_ι`, forecast minus actual (positive over-forecasts); `null` when
//!   `n_ι = 0`;
//! - `mean_log_score` over the informative rows that have one, `null` when any row has zero
//!   mass (`n_zero_mass > 0`), since its score is `−∞` (design §L3-2a);
//! - `pit_mean` and `pit_var` (the population variance, `var_pop`, not the sample one) of the randomized PIT `p` (`pit_u`) over the
//!   informative rows, uniform on `[0, 1]` for a calibrated producer: mean `0.5`, variance
//!   `1/12`. A non-informative row carries a PIT and a log score too (its interval holds
//!   nearly all the mass), but design §8.3 leaves `ι = 0` out of scoring, so they are left
//!   out here as in VWE and bias.
//!
//! Sums and counts are SQL's; every ratio is taken here.

use super::{RouteReader, Slice, ratio, winners};
use crate::store::{Row, in_list, parse_all};
use oxy_airdynamic::ports::PortError;
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ScoreRow {
    pub target: String,
    pub producer: String,
    pub model_version: String,
    pub horizon: u32,
    pub n: u64,
    pub vwe: Option<f64>,
    pub bias: Option<f64>,
    pub mean_log_score: Option<f64>,
    pub n_zero_mass: u64,
    pub n_informative: u64,
    pub pit_mean: Option<f64>,
    /// The PIT's population variance (`1/12` when calibrated).
    pub pit_var: Option<f64>,
}

const KEY: &str = "target, producer, model_version, horizon";

/// A row's VWE weight `w`, as SQL. A target the world declares a `value_weight` for weighs each
/// row by it, and a row with none (the measure was absent or not positive for that key) is left
/// out of both VWE sums: `w` is `NULL`, so both products are, and `sum` skips them. Weighing it
/// `1` would mix a unit weight with real margins. A target with no declared `value_weight`
/// keeps `COALESCE(value_weight, 1.0)`: its rows carry none, so each weighs `1` and its VWE is
/// WAPE.
fn weight(weighted: &[&str]) -> String {
    const UNWEIGHTED: &str = "COALESCE(value_weight, 1.0)";
    match weighted.is_empty() {
        true => UNWEIGHTED.to_string(),
        false => format!(
            "(CASE WHEN {} THEN value_weight ELSE {UNWEIGHTED} END)",
            in_list("target", weighted.iter().copied())
        ),
    }
}

/// The aggregate per group: the key, `n`, `n_ι`, VWE's two sums, `Σ ιr`, the mean log score,
/// `n_zero_mass`, then the PIT's mean and variance. `weighted` names the targets the world
/// declares a `value_weight` for.
fn select(world: &str, slice: &Slice, weighted: &[&str]) -> String {
    let w = weight(weighted);
    let cols = [
        "target".to_string(),
        "producer".to_string(),
        "model_version".to_string(),
        "horizon".to_string(),
        "count(*)".to_string(),
        "sum(CASE WHEN informative THEN 1 ELSE 0 END)".to_string(),
        format!("sum(CASE WHEN informative THEN {w} * abs(residual) END)"),
        format!("sum(CASE WHEN informative THEN {w} * y_ref END)"),
        "sum(CASE WHEN informative THEN residual END)".to_string(),
        "avg(CASE WHEN informative THEN log_score END)".to_string(),
        "sum(CASE WHEN zero_mass THEN 1 ELSE 0 END)".to_string(),
        "avg(CASE WHEN informative THEN pit_u END)".to_string(),
        "var_pop(CASE WHEN informative THEN pit_u END)".to_string(),
    ];
    let cols: Vec<String> = cols
        .iter()
        .map(|c| format!("CAST({c} AS VARCHAR)"))
        .collect();
    format!(
        "SELECT {} FROM {} AS s GROUP BY {KEY} ORDER BY {KEY}",
        cols.join(", "),
        winners(world, slice)
    )
}

fn parse(r: &Row<'_>) -> Result<ScoreRow, PortError> {
    let n_informative: u64 = r.num(5)?;
    let n_zero_mass: u64 = r.num(10)?;
    let residuals: Option<f64> = r.opt_num(8)?;
    let mean_log_score = match n_zero_mass {
        0 => r.opt_num(9)?,
        _ => None,
    };
    Ok(ScoreRow {
        target: r.text(0)?.to_string(),
        producer: r.text(1)?.to_string(),
        model_version: r.text(2)?.to_string(),
        horizon: r.num(3)?,
        n: r.num(4)?,
        vwe: ratio(r.opt_num(6)?, r.opt_num(7)?),
        bias: ratio(residuals.map(|s| -s), Some(n_informative as f64)),
        mean_log_score,
        n_zero_mass,
        n_informative,
        pit_mean: r.opt_num(11)?,
        pit_var: r.opt_num(12)?,
    })
}

/// The scores of `world` in `slice`, one row per group, sorted by its key; `weighted` names the
/// targets the world declares a `value_weight` for ([`weight`]).
pub async fn read(
    r: &RouteReader<'_>,
    world: &str,
    slice: &Slice,
    weighted: &[&str],
) -> Result<Vec<ScoreRow>, PortError> {
    let sql = select(world, slice, weighted);
    parse_all("scores", &r.rows(&sql).await?, parse)
}

#[cfg(test)]
mod tests {
    use super::weight;

    #[test]
    fn a_declared_weight_never_falls_back_to_one() {
        assert_eq!(weight(&[]), "COALESCE(value_weight, 1.0)");
        let w = weight(&["units"]);
        assert!(
            w.contains("target IN ('units') THEN value_weight ELSE"),
            "{w}"
        );
    }
}
