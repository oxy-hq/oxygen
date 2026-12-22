//! The scored points a scan keeps besides its anomalies: the hold-out buckets
//! the model scored, and the forecast ahead of the last complete bucket.

use augurs_core::{Fit, Predict};
use augurs_ets::{AutoETS, trend::AutoETSTrendModel};
use augurs_mstl::MSTLModel;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::config::{Direction, MonitorEntry};
use crate::detect::{DetectError, DetectedAnomaly, Observation};
use crate::service::{Coverage, SegmentScan, advance_period, resolve_local_midnight};

/// One scored point of the fit: the model's expectation for a bucket and the
/// prediction interval around it, whether or not the bucket was flagged.
///
/// A point whose `expected`, `lower` or `upper` is not finite (an unbounded
/// interval, a missing forecast value) is dropped where points are built, so a
/// `ScoredPoint` always carries three finite numbers.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ScoredPoint {
    pub period_start: DateTime<Utc>,
    pub expected: f64,
    pub lower: f64,
    pub upper: f64,
}

impl ScoredPoint {
    /// `self` if all three numbers are finite.
    pub(crate) fn finite(self) -> Option<Self> {
        [self.expected, self.lower, self.upper]
            .iter()
            .all(|v| v.is_finite())
            .then_some(self)
    }
}

/// The MSTL + AutoETS model every fit here uses ("ZZN": automatic error and
/// trend, no seasonal component, because seasonality lives in MSTL).
pub(super) fn build_model(periods: &[usize]) -> Result<MSTLModel<AutoETSTrendModel>, DetectError> {
    let ets = AutoETS::new(1, "ZZN").map_err(|e| DetectError::Fit(e.to_string()))?;
    Ok(MSTLModel::new(
        periods.to_vec(),
        AutoETSTrendModel::from(ets),
    ))
}

#[cfg(test)]
thread_local! {
    /// Fits run on this thread, so a test can assert a path fitted once.
    pub(crate) static FITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Forecast `steps` buckets past the end of `series`, fitting on every bucket
/// of it, with the same model the detector uses. Returns `(expected, lower,
/// upper)` per step at `level`.
pub fn forecast_ahead(
    series: &[f64],
    entry: &MonitorEntry,
    steps: usize,
    level: f64,
) -> Result<Vec<(f64, f64, f64)>, DetectError> {
    if steps == 0 {
        return Ok(Vec::new());
    }
    let periods = entry.effective_seasonality();
    if periods.is_empty() {
        return Err(DetectError::NoPeriods);
    }
    let max_period = *periods.iter().max().unwrap_or(&1);
    let needed = (max_period * 2).max(10);
    if series.len() < needed {
        return Err(DetectError::SeriesTooShort {
            needed,
            got: series.len(),
        });
    }
    count_fit();
    let fitted = build_model(&periods)?
        .fit(series)
        .map_err(|e| DetectError::Fit(e.to_string()))?;
    let forecast = fitted
        .predict(steps, Some(level))
        .map_err(|e| DetectError::Predict(e.to_string()))?;
    Ok((0..steps)
        .map(|i| {
            let (lower, upper) = interval_at(&forecast, i);
            (
                forecast.point.get(i).copied().unwrap_or(f64::NAN),
                lower,
                upper,
            )
        })
        .collect())
}

fn interval_at(forecast: &augurs_core::Forecast, i: usize) -> (f64, f64) {
    match forecast.intervals.as_ref() {
        Some(iv) => (
            iv.lower.get(i).copied().unwrap_or(f64::NEG_INFINITY),
            iv.upper.get(i).copied().unwrap_or(f64::INFINITY),
        ),
        None => (f64::NEG_INFINITY, f64::INFINITY),
    }
}

/// Every test bucket with the model's expectation for it, flagged or not.
pub(crate) fn holdout_points(
    test: &[Observation],
    forecast: &augurs_core::Forecast,
) -> Vec<ScoredPoint> {
    test.iter()
        .enumerate()
        .filter_map(|(i, obs)| {
            let (lower, upper) = interval_at(forecast, i);
            ScoredPoint {
                period_start: obs.timestamp,
                expected: forecast.point.get(i).copied().unwrap_or(f64::NAN),
                lower,
                upper,
            }
            .finite()
        })
        .collect()
}

#[cfg(test)]
thread_local! {
    /// Makes the next forward fits fail, so a test can prove a failed forecast
    /// never fails a scan.
    pub(crate) static FAIL_AHEAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Count one model fit on this thread; a no-op outside tests.
#[cfg(test)]
pub(crate) fn count_fit() {
    FITS.with(|f| f.set(f.get() + 1));
}

#[cfg(not(test))]
pub(crate) fn count_fit() {}

/// The forecast `steps` buckets past the last complete one, fitted on every
/// complete bucket (gaps imputed the way the detector's own fit does). Each
/// bucket starts where the series' own calendar says the next one does.
///
/// Unlike the hold-out fit, which trains on the train slice only, this fit
/// trains on every complete bucket.
pub(crate) fn ahead_points(
    observations: &[Observation],
    entry: &MonitorEntry,
    steps: usize,
    tz: chrono_tz::Tz,
) -> Result<Vec<ScoredPoint>, DetectError> {
    let Some(last) = observations.last().filter(|_| steps > 0) else {
        return Ok(vec![]);
    };
    #[cfg(test)]
    if FAIL_AHEAD.with(|f| f.get()) {
        return Err(DetectError::Fit("forced by test".into()));
    }
    let values = crate::gates::robust_training_values(observations, &entry.effective_seasonality());
    let forecast = forecast_ahead(&values, entry, steps, crate::detect::INTERVAL_LEVEL)?;
    let mut date = last.timestamp.with_timezone(&tz).date_naive();
    Ok(forecast
        .into_iter()
        .filter_map(|(expected, lower, upper)| {
            date = advance_period(date, entry.granularity);
            ScoredPoint {
                period_start: resolve_local_midnight(date, tz),
                expected,
                lower,
                upper,
            }
            .finite()
        })
        .collect())
}

impl SegmentScan {
    /// A scored scan, keeping only the flagged buckets `direction` asks for.
    pub(crate) fn scored(
        detection: crate::detect::Detection,
        ahead: Vec<ScoredPoint>,
        direction: Direction,
        coverage: Coverage,
    ) -> Self {
        Self {
            anomalies: keep_direction(detection.anomalies, direction),
            coverage,
            holdout: detection.holdout,
            test_start: detection.test_start,
            ahead,
            ahead_failed: false,
        }
    }

    /// A scan that scored nothing.
    pub(crate) fn unscored(coverage: Coverage) -> Self {
        Self {
            anomalies: vec![],
            coverage,
            holdout: vec![],
            test_start: None,
            ahead: vec![],
            ahead_failed: false,
        }
    }
}

/// Keep the flagged buckets the monitor's `direction` asks for.
fn keep_direction(
    mut anomalies: Vec<DetectedAnomaly>,
    direction: Direction,
) -> Vec<DetectedAnomaly> {
    anomalies.retain(|a| match direction {
        Direction::Both => true,
        Direction::Decrease => a.residual < 0.0,
        Direction::Increase => a.residual > 0.0,
    });
    anomalies
}
