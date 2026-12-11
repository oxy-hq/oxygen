//! The call trace of one Oxy Function invocation as it is stored and served:
//! every `ctx.*` host call it made, as a timed record, for the console's
//! waterfall. Plain data, one copy: the collector that fills it is
//! `oxy_custom_apps_runtime::call_trace`, the store that keeps it
//! `oxy_custom_apps::call_trace_store`, and the console's read-backs read it
//! (custom-apps functions split F3b).
//!
//! **What a record holds is a subset of what that op's platform span already
//! records, never more**: the registry op and family, the start offset from
//! the invocation's zero, the duration, a status, the fixed `error.type`
//! facet, and the identifiers the span carries — a SQL verb and table, a
//! fetch's host and method, a namespace, a count. The gate that keeps it so is
//! the collector's (`CallTrace::record`).

use serde::{Deserialize, Serialize};

/// The version of the stored `{"v":…,"calls":[…]}` document.
pub const TRACE_VERSION: u64 = 1;

/// How one call ended.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CallStatus {
    #[default]
    Ok,
    /// Failed: the app's error, the platform's, or an upstream 5xx.
    Error,
    /// Held by a non-production environment's policy (it did not run).
    Held,
    /// Refused by the environment's policy.
    Refused,
}

/// One kept call, as stored and served.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallRecord {
    /// Arrival order at the broker, from 0.
    pub seq: u32,
    pub op: String,
    pub family: String,
    /// Milliseconds from the invocation's zero (`InvocationMeters::start`).
    pub start_ms: u32,
    pub duration_ms: u32,
    pub status: CallStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verb: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows_truncated: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_status: Option<u16>,
}

/// The trace once the invocation has settled.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallSnapshot {
    /// Sorted by `(start_ms, seq)`.
    pub calls: Vec<CallRecord>,
    pub total_calls: u32,
    pub dropped: u32,
    pub unfinished: u32,
}

impl CallSnapshot {
    /// The stored document.
    pub fn document(&self) -> serde_json::Value {
        serde_json::json!({ "v": TRACE_VERSION, "calls": self.calls })
    }
}

/// The calls of a stored document. A version this binary does not know, or a
/// malformed document, reads as no calls rather than failing the read.
pub fn calls_of(document: &serde_json::Value) -> Vec<CallRecord> {
    if document.get("v").and_then(|v| v.as_u64()) != Some(TRACE_VERSION) {
        return Vec::new();
    }
    document
        .get("calls")
        .and_then(|c| serde_json::from_value(c.clone()).ok())
        .unwrap_or_default()
}

#[cfg(test)]
#[path = "call_trace_tests.rs"]
mod tests;
