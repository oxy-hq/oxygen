//! How long a bucket is.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Granularity {
    Day,
    Week,
    Month,
}

impl Granularity {
    /// String matching airlayer's `TimeDimensionQuery::granularity` field.
    pub fn airlayer_str(self) -> &'static str {
        match self {
            Granularity::Day => "day",
            Granularity::Week => "week",
            Granularity::Month => "month",
        }
    }

    /// Default seasonal periods when the user doesn't override.
    /// Single-period defaults — daily gets weekly, weekly gets monthly-ish,
    /// monthly gets yearly. Multi-seasonality (e.g. day + week + year) is
    /// available by overriding `seasonality` in the YAML.
    pub fn default_seasonality(self) -> Vec<usize> {
        match self {
            Granularity::Day => vec![7],
            Granularity::Week => vec![4],
            Granularity::Month => vec![12],
        }
    }
}
