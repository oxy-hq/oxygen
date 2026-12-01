//! Who a run was started for, as its `metadata` records it.
//!
//! Moved down from `agentic_pipeline::platform` (depth E6), which re-exports
//! it: run-metadata vocabulary, named by the workspace runtime that rebuilds
//! a requester's context without depending on the facade.

/// The person a run was started for, as its request resolved them.
///
/// Read back by whatever drives the run without that request — a queued
/// chat's driver, recovery — to build the context the request had: this user
/// as its subject, at this role. A driver's own context carries no subject,
/// and `airhouse_managed` mints a system Admin for that.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Requester {
    pub user_id: uuid::Uuid,
    /// The workspace role the request resolved (`owner`, `admin`, `member`,
    /// `viewer`), already capped by any API-token ceiling. `None` when the
    /// request resolved none; the run is then built with no role, which mints
    /// a Reader.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
}

impl Requester {
    /// The key the record sits under in `agentic_runs.metadata`.
    pub const KEY: &'static str = "requester";

    /// The value stored under [`Self::KEY`].
    pub fn to_metadata(&self) -> serde_json::Value {
        serde_json::json!(self)
    }

    /// The record a run carries. `Ok(None)` when it carries none — a run no
    /// request started, or one from before the record existed. A key that is
    /// present but does not read back is an error, not an absence: treating it
    /// as "none" would drive the run as the driver.
    pub fn recorded(metadata: Option<&serde_json::Value>) -> Result<Option<Self>, String> {
        let Some(value) = metadata.and_then(|m| m.get(Self::KEY)) else {
            return Ok(None);
        };
        serde_json::from_value(value.clone())
            .map(Some)
            .map_err(|e| format!("the run's `{}` record is unreadable: {e}", Self::KEY))
    }
}
