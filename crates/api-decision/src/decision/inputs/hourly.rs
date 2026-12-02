//! An hourly `projection`: the entity's daily totals fitted as a daily projection, the
//! forecast day split across its hours by the entity's own weekday × hour shares.
//!
//! An hourly series is sparse (a kitchen is closed most hours) and noisy hour to hour, so
//! fitting it directly needs 24- and 168-step seasons on long histories. A daily fit plus a
//! profile is how restaurant forecasts are built, and it reuses `fit_projection` as is.
//! A day is the grid's calendar day: the warehouse's own timestamps, so a store's local
//! business day when its hours are local. Only whole days of the grid count; the partial
//! days at either end carry no residual.

use chrono::{Datelike, Duration, NaiveDate, NaiveTime, Timelike};
use oxy_decision::DecisionError;
use oxy_forecast::{
    DEFAULT_INTERVAL_LEVEL, Granularity, ProjectError, ProjectInputs, fit_projection,
};

use super::fit::{Fitted, under_floor};
use super::grid::Grid;
use super::params::refuse;
use super::regress::{self, EntityX};

/// Whole days of an hourly grid: the first day's index and how many there are.
struct Days {
    first: NaiveDate,
    offset: usize,
    count: usize,
}

impl Days {
    fn of(grid: &Grid) -> Self {
        let start = grid.start;
        let first = match start.hour() {
            0 => start.date(),
            _ => start.date() + Duration::days(1),
        };
        let offset = (first.and_time(NaiveTime::MIN) - start).num_hours().max(0) as usize;
        let count = grid.len.saturating_sub(offset) / 24;
        Self {
            first,
            offset,
            count,
        }
    }

    fn hours(&self, j: usize) -> std::ops::Range<usize> {
        let at = self.offset + 24 * j;
        at..at + 24
    }

    fn date(&self, j: usize) -> NaiveDate {
        self.first + Duration::days(j as i64)
    }
}

/// Each weekday's share of its day per hour, from the whole unmasked days; a weekday with
/// nothing sold takes the share of all days, and a history with nothing sold is flat.
fn profile(days: &Days, history: &[f64], keep: &[bool]) -> [[f64; 24]; 7] {
    let (mut hour, mut total) = ([[0.0; 24]; 7], [0.0; 7]);
    for j in (0..days.count).filter(|j| keep[*j]) {
        let wd = days.date(j).weekday().num_days_from_monday() as usize;
        for (h, i) in days.hours(j).enumerate() {
            hour[wd][h] += history[i];
            total[wd] += history[i];
        }
    }
    let all_total: f64 = total.iter().sum();
    let all: [f64; 24] = std::array::from_fn(|h| match all_total > 0.0 {
        true => hour.iter().map(|w| w[h]).sum::<f64>() / all_total,
        false => 1.0 / 24.0,
    });
    std::array::from_fn(|wd| match total[wd] > 0.0 {
        true => std::array::from_fn(|h| hour[wd][h] / total[wd]),
        false => all,
    })
}

/// Hourly regressors as daily ones: each whole day's mean, and each forecast day's mean
/// over its hours inside the horizon (the first day starts `into_day` hours in).
fn daily_x(days: &Days, x: &EntityX, into_day: usize, horizon_days: usize) -> EntityX {
    let mean = |v: &[f64]| match v.is_empty() {
        true => 0.0,
        false => v.iter().sum::<f64>() / v.len() as f64,
    };
    let history = (x.history.iter())
        .map(|col| (0..days.count).map(|j| mean(&col[days.hours(j)])).collect())
        .collect();
    let future = (x.future.iter())
        .map(|col| {
            (0..horizon_days)
                .map(|d| {
                    let from = (24 * d).saturating_sub(into_day).min(col.len());
                    let to = (24 * (d + 1)).saturating_sub(into_day).min(col.len());
                    mean(&col[from..to])
                })
                .collect()
        })
        .collect();
    EntityX { history, future }
}

/// Each hour's residual: its reading minus its day's fitted total (the day's total less the
/// day's residual) times the hour's share; `None` for a day the fit left out.
fn hourly_residuals(
    days: &Days,
    (daily, total): (&[Option<f64>], &[f64]),
    history: &[f64],
    share: &dyn Fn(NaiveDate, usize) -> f64,
) -> Vec<Option<f64>> {
    let mut residuals = vec![None; history.len()];
    for (j, r) in daily.iter().enumerate().take(days.count) {
        let Some(r) = r else { continue };
        let fitted = total[j] - r;
        for (h, i) in days.hours(j).enumerate() {
            residuals[i] = Some(history[i] - fitted * share(days.date(j), h));
        }
    }
    residuals
}

/// Fit an hourly `history` (one value per `grid` step) under `mask`.
pub fn entity(
    (input, entity): (&str, &str),
    grid: &Grid,
    history: &[f64],
    mask: Option<&[bool]>,
    (horizon, x): (usize, Option<&EntityX>),
) -> Result<Fitted, DecisionError> {
    let days = Days::of(grid);
    let total: Vec<f64> = (0..days.count)
        .map(|j| days.hours(j).map(|i| history[i]).sum())
        .collect();
    let keep: Vec<bool> = (0..days.count)
        .map(|j| mask.is_none_or(|m| days.hours(j).all(|i| m[i])))
        .collect();
    let rows: Vec<_> = (0..days.count).map(|j| (days.date(j), total[j])).collect();
    // The horizon starts at the grid's end, an hour into the day after the last whole one.
    let into_day = grid.at(grid.len).hour() as usize;
    let horizon_days = (into_day + horizon).div_ceil(24).max(1);
    let run = |m: Option<&[bool]>| {
        let inputs = ProjectInputs {
            history: &rows,
            granularity: Granularity::Day,
            seasonal_periods: vec![],
            horizon: horizon_days,
            interval_level: DEFAULT_INTERVAL_LEVEL,
        };
        fit_projection(inputs, m).map_err(|e| why(input, entity, e))
    };
    let day_mask = mask.map(|_| keep.as_slice());
    let (fit, effects) = match x {
        Some(x) => {
            let daily = daily_x(&days, x, into_day, horizon_days);
            regress::project(&total, day_mask, &daily, run)?
        }
        None => (run(day_mask)?, vec![]),
    };
    if fit.residuals.len() != days.count {
        return Err(refuse(
            input,
            entity,
            format!(
                "the daily fit returned {} residuals for {} whole days",
                fit.residuals.len(),
                days.count
            ),
        ));
    }
    let shares = profile(&days, history, &keep);
    let share =
        |date: NaiveDate, h: usize| shares[date.weekday().num_days_from_monday() as usize][h];

    let point = (0..horizon)
        .map(|t| {
            let at = grid.at(grid.len + t);
            fit.point[(into_day + t) / 24] * share(at.date(), at.hour() as usize)
        })
        .collect();
    let residuals = hourly_residuals(&days, (&fit.residuals, &total), history, &share);
    Ok(Fitted {
        point,
        residuals,
        season: 24 * fit.periods.iter().copied().max().unwrap_or(1),
        effects,
    })
}

/// The daily fit's refusal, counted in the grid's hours.
fn why(input: &str, entity: &str, e: ProjectError) -> DecisionError {
    match e {
        ProjectError::NotEnoughHistory { needed, got } => {
            under_floor(input, entity, got * 24, needed * 24)
        }
        e => refuse(input, entity, e.to_string()),
    }
}
