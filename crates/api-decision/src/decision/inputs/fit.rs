//! One entity's projection fit (R-b1), on its group's grid.
//!
//! The history comes zero-filled (a bucket with no row sold nothing, ruling B5′), so every
//! grid step is a reading and `fit_projection`'s gap fill invents nothing: its mask and
//! residuals index the grid itself, and only a `fit_only_when` step goes without a residual.

use oxy_decision::DecisionError;
use oxy_decision::spec::StepUnit;
use oxy_forecast::{
    DEFAULT_INTERVAL_LEVEL, Granularity, ProjectError, ProjectInputs, fit_projection,
};

use super::grid::Grid;
use super::params::refuse;
use super::regress::{self, EntityX};

/// One entity's fit, on the grid.
#[derive(Debug, Clone, PartialEq)]
pub struct Fitted {
    /// `horizon` long, from the run's first step.
    pub point: Vec<f64>,
    /// Per grid step; `None` where `fit_only_when` masked it.
    pub residuals: Vec<Option<f64>>,
    /// The longest seasonal period, in steps (R-b3's block).
    pub season: usize,
    /// Each regressor's fitted effect, in `regressors` order (empty without them).
    pub effects: Vec<f64>,
}

fn granularity(unit: StepUnit) -> Granularity {
    match unit {
        StepUnit::Week => Granularity::Week,
        _ => Granularity::Day,
    }
}

/// Fit `history` (one value per `grid` step) under `mask`.
pub fn entity(
    (input, entity): (&str, &str),
    grid: &Grid,
    history: &[f64],
    mask: Option<&[bool]>,
    (horizon, x): (usize, Option<&EntityX>),
) -> Result<Fitted, DecisionError> {
    if grid.unit == StepUnit::Hour {
        return super::hourly::entity((input, entity), grid, history, mask, (horizon, x));
    }
    let granularity = granularity(grid.unit);
    let rows: Vec<_> = (history.iter().enumerate())
        .map(|(i, v)| (grid.at(i).date(), *v))
        .collect();
    let run = |mask: Option<&[bool]>| {
        let inputs = ProjectInputs {
            history: &rows,
            granularity,
            seasonal_periods: vec![],
            horizon,
            interval_level: DEFAULT_INTERVAL_LEVEL,
        };
        fit_projection(inputs, mask).map_err(|e| why(input, entity, e))
    };
    let (fit, effects) = match x {
        Some(x) => regress::project(history, mask, x, run)?,
        None => (run(mask)?, vec![]),
    };
    if fit.residuals.len() != grid.len || fit.point.len() != horizon {
        return Err(refuse(
            input,
            entity,
            format!(
                "the fit returned {} residuals and {} points for {} steps of history and a \
                 horizon of {horizon}",
                fit.residuals.len(),
                fit.point.len(),
                grid.len
            ),
        ));
    }
    Ok(Fitted {
        season: fit.periods.iter().copied().max().unwrap_or(1),
        point: fit.point,
        residuals: fit.residuals,
        effects,
    })
}

/// The refusal of an entity with `got` usable buckets of history under the fit floor.
pub fn under_floor(input: &str, entity: &str, got: usize, needed: usize) -> DecisionError {
    refuse(
        input,
        entity,
        format!(
            "{got} usable bucket(s) of history (after censoring) is under the fit floor of \
             {needed} (8 seasonal cycles); widen `lookback` or wait for more history"
        ),
    )
}

fn why(input: &str, entity: &str, e: ProjectError) -> DecisionError {
    match e {
        ProjectError::NotEnoughHistory { needed, got } => under_floor(input, entity, got, needed),
        e => refuse(input, entity, e.to_string()),
    }
}
