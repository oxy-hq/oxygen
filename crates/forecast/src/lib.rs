//! Forecasting math shared by anomaly monitoring and the decision engine: the projection
//! fit (MSTL over ETS), the trust gates on a training window, and the calendar buckets
//! both read series in. Pure: no database, no semantic model, nothing internal below it.

pub mod forecast;
pub mod gates;
mod granularity;
mod observation;
pub mod period;

pub use forecast::{
    DEFAULT_INTERVAL_LEVEL, ProjectError, ProjectInputs, ProjectedBucket, ProjectionFit,
    fit_projection, project,
};
pub use gates::min_history_buckets;
pub use granularity::Granularity;
pub use observation::Observation;
