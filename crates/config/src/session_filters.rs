//! Session filters: the validated filter values a request carries. Moved from
//! `oxy_config_loader::adapters::session_filters` in depth G5b; `oxy` re-exports it at the
//! old path. The JSON-schema `FilterProcessor` that sat here lost its last
//! caller with the legacy connector (#4897) and was deleted in domain V3-d2.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::HashMap, ops::Deref};
use utoipa::ToSchema;

/// Type-safe wrapper for session filters that have been validated against JSON schemas
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SessionFilters(pub HashMap<String, Value>);

impl From<HashMap<String, Value>> for SessionFilters {
    fn from(map: HashMap<String, Value>) -> Self {
        Self(map)
    }
}

/// Allows compiler to convert SessionFilters to HashMap<String, Value>, while still
/// enforcing type safety. Necessary for more ergonomic API - i.e. `filters.get("key")` vs `filters.0.get("key")`
impl Deref for SessionFilters {
    type Target = HashMap<String, Value>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
