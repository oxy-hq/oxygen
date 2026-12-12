//! One reading of a series.

use chrono::{DateTime, Utc};

/// A single time-series observation, ordered ascending by timestamp.
#[derive(Debug, Clone, Copy)]
pub struct Observation {
    pub timestamp: DateTime<Utc>,
    pub value: f64,
    /// True when the warehouse returned no row for this bucket and the loader
    /// invented one to keep the series uniformly spaced (see
    /// `service::fill_gaps`). Such a bucket carries a value of `0.0` that means
    /// "no data", not "measured zero" — the gates in [`crate::gates`] must
    /// never treat it as evidence about what this metric normally does.
    pub imputed: bool,
}

impl Observation {
    /// A bucket the warehouse actually returned.
    pub fn measured(timestamp: DateTime<Utc>, value: f64) -> Self {
        Self {
            timestamp,
            value,
            imputed: false,
        }
    }

    /// A bucket invented by the loader to close a gap in the series.
    pub fn filled(timestamp: DateTime<Utc>) -> Self {
        Self {
            timestamp,
            value: 0.0,
            imputed: true,
        }
    }
}
