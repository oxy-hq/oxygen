//! The semantic-query parameter types a config names (a `semantic_query`
//! task, a verified query) and the runtime builds queries from. Moved here from
//! `oxy::types` in depth G1 (wave G); `oxy::types` re-exports them.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use utoipa::ToSchema;

use crate::model::SemanticFilter;

#[derive(Serialize, ToSchema, JsonSchema, Clone, Debug, Hash)]
pub struct SemanticQueryOrder {
    pub field: String,
    pub direction: String,
}

impl<'de> Deserialize<'de> for SemanticQueryOrder {
    /// `direction` defaults to `asc` when read, as the runner has always done for an
    /// automation's `semantic_query` step. Written by hand rather than with
    /// `#[serde(default)]` so the generated schemas keep it required.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Wire {
            field: String,
            direction: Option<String>,
        }
        let wire = Wire::deserialize(deserializer)?;
        Ok(SemanticQueryOrder {
            field: wire.field,
            direction: wire.direction.unwrap_or_else(|| "asc".to_string()),
        })
    }
}

#[derive(Serialize, Deserialize, ToSchema, JsonSchema, Clone, Debug)]
pub struct SemanticQueryExport {
    pub path: String,
    pub format: String,
}

/// Time granularity options for time dimension queries
#[derive(Serialize, Deserialize, ToSchema, JsonSchema, Clone, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum TimeGranularity {
    Year,
    Quarter,
    Month,
    Week,
    Day,
    Hour,
    Minute,
    Second,
}

#[derive(Serialize, Deserialize, ToSchema, JsonSchema, Clone, Debug, PartialEq, Eq, Hash)]
#[serde(untagged)]
pub enum DateRange {
    /// Relative expression: "last week", "this month", "from 7 days ago to now"
    Relative(String),
    /// Array of 1-2 dates: ["2023-01-01"] or ["2023-01-01", "2023-12-31"]
    Dates(Vec<String>),
}

impl DateRange {
    /// Validates that the date range has valid structure (1-2 dates for Dates variant)
    pub fn validate(&self) -> Result<(), String> {
        match self {
            DateRange::Relative(_) => Ok(()),
            DateRange::Dates(dates) => {
                if dates.is_empty() {
                    Err("Date range must have at least 1 date".to_string())
                } else if dates.len() > 2 {
                    Err(format!(
                        "Date range must have at most 2 dates, got {}",
                        dates.len()
                    ))
                } else {
                    Ok(())
                }
            }
        }
    }

    /// Creates a single-date range (same start and end)
    pub fn single(date: String) -> Self {
        DateRange::Dates(vec![date])
    }

    /// Creates a date range from start to end
    pub fn range(from: String, to: String) -> Self {
        DateRange::Dates(vec![from, to])
    }

    /// Creates a relative date range expression
    pub fn relative(expr: impl Into<String>) -> Self {
        DateRange::Relative(expr.into())
    }
}

/// Time dimension for temporal queries with granularity and date range
#[derive(Serialize, Deserialize, ToSchema, JsonSchema, Clone, Debug, PartialEq, Eq, Hash)]
pub struct TimeDimension {
    /// Dimension name in format: <view_name>.<dimension_name>
    pub dimension: String,
    /// Time granularity for grouping (year, month, day, etc.)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub granularity: Option<TimeGranularity>,
}

impl TimeDimension {
    /// Validates the time dimension structure
    pub fn validate(&self) -> Result<(), String> {
        if self.dimension.is_empty() {
            return Err("Time dimension name cannot be empty".to_string());
        }

        Ok(())
    }
}

// Reusable set of semantic query parameters (mirrors task definition inputs)
#[derive(Serialize, Deserialize, ToSchema, JsonSchema, Clone, Debug, Default)]
pub struct SemanticQueryParams {
    #[serde(default)]
    pub topic: Option<String>,
    #[schemars(
        description = "List of measures to include in the query. Format: <view_name>.<measure_name>"
    )]
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub measures: Vec<String>,
    #[schemars(
        description = "List of dimensions to include in the query. Format: <view_name>.<dimension_name>"
    )]
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub dimensions: Vec<String>,
    #[schemars(
        description = "List of time dimensions with granularity and date range. Can only use with dimensions of type time or datetime. Format: <view_name>.<dimension_name>"
    )]
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub time_dimensions: Vec<TimeDimension>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub filters: Vec<SemanticFilter>,
    #[serde(skip_serializing_if = "Vec::is_empty", default, alias = "order")]
    pub orders: Vec<SemanticQueryOrder>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offset: Option<u64>,
    /// Variables for semantic model expressions (e.g. table names, column names, filters)
    #[schemars(
        description = "Variables to resolve in semantic model expressions. Use {{variables.variable_name}} syntax in semantic definitions."
    )]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variables: Option<HashMap<String, Value>>,
}

impl std::hash::Hash for SemanticQueryParams {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.topic.hash(state);
        self.measures.hash(state);
        self.dimensions.hash(state);
        for td in &self.time_dimensions {
            td.hash(state);
        }
        for filter in &self.filters {
            filter.hash(state);
        }
        for order in &self.orders {
            order.hash(state);
        }
        self.limit.hash(state);
        self.offset.hash(state);
        // Variables affect query results, so include them in hash
        if let Some(variables) = &self.variables {
            for (key, value) in variables {
                key.hash(state);
                value.to_string().hash(state); // Hash the JSON string representation
            }
        }
    }
}
