//! The forecast every policy sees, frozen at t0 (design §4.5, global constraint of phase 2b:
//! a policy never sees a sampled future).
//!
//! Each `projection` / `forecast` input contributes its point path per entity under its own
//! name, and the spec's `quantiles` of its sampled paths per step under `<input>.p<k>`
//! (`k` = quantile × 100). The sampled paths are the very ones the run will draw: `path` for
//! scenarios `0..spec.scenarios` on the `input_stream` the engine's `materialize` uses. A
//! source counts a path's negative draws once per (entity, scenario), so the later
//! materialization does not count them again.

use std::collections::BTreeMap;

use oxy_decision::metrics::quantile;
use oxy_decision::seed::input_stream;
use oxy_decision::{DecisionError, DecisionSpec, Forecast};

use super::BuiltSource;
use super::params::refuse;

/// Per input, per entity, the point path (at least as long as the horizon).
pub type Points = BTreeMap<String, BTreeMap<String, Vec<f64>>>;

/// The frozen view: `None` when no input has a point path.
pub fn frozen(
    spec: &DecisionSpec,
    entities: &[String],
    points: &Points,
    sources: &BTreeMap<String, BuiltSource>,
) -> Result<Option<Forecast>, DecisionError> {
    let steps = spec.horizon.length;
    let mut series = BTreeMap::new();
    for (input, by_entity) in points {
        let mut point = Vec::with_capacity(entities.len() * steps);
        let mut bands: Vec<Vec<f64>> = vec![Vec::new(); spec.quantiles.len()];
        for entity in entities {
            let p = by_entity
                .get(entity)
                .filter(|p| p.len() >= steps)
                .ok_or_else(|| refuse(input, entity, "no point forecast over the horizon"))?;
            point.extend_from_slice(&p[..steps]);
            let source = sources
                .get(input)
                .ok_or_else(|| refuse(input, entity, "no source for the forecast view"))?;
            let paths = (0..spec.scenarios)
                .map(|s| {
                    let mut rng = input_stream(spec.seed, input, entity, s);
                    source.path(input, entity, s, &mut rng, steps)
                })
                .collect::<Result<Vec<_>, _>>()?;
            for k in 0..steps {
                let mut across: Vec<f64> = paths.iter().map(|p| p[k]).collect();
                across.sort_by(f64::total_cmp);
                for (band, q) in bands.iter_mut().zip(&spec.quantiles) {
                    band.push(quantile(&across, *q).unwrap_or(f64::NAN));
                }
            }
        }
        series.insert(input.clone(), point);
        for (band, q) in bands.into_iter().zip(&spec.quantiles) {
            series.insert(format!("{input}.p{}", (q * 100.0).round() as i64), band);
        }
    }
    Ok((!series.is_empty()).then_some(Forecast { steps, series }))
}
