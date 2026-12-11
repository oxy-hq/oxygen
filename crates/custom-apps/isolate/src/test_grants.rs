//! The real host's `FunctionCapabilities` with every gate open, for the broker's
//! test doubles (`runtime::tests::MockHost`, `decision::ctx_tests::ReadsHost`).
//!
//! The same value as the host's own `#[cfg(test)]` constructor, which a
//! dependency's tests cannot reach: built here from its public fields, so the
//! broker's gate tests still run against the host's real refusal words
//! (custom-apps functions split F4).

use std::collections::{BTreeMap, BTreeSet};

use oxy_api_custom_apps_functions::custom_apps_functions::host::{
    FunctionCapabilities, WriterCapability,
};

/// Every gate open, for a test double that stands in for a manifest
/// declaring everything.
pub(crate) fn granting_everything() -> FunctionCapabilities {
    FunctionCapabilities {
        secrets_write: true,
        email_send: true,
        notify_kinds: Some(BTreeMap::from([("ping".to_string(), false)])),
        org_read: true,
        platform_facts: true,
        decisions: true,
        storage_read: true,
        storage_write: true,
        oltp: WriterCapability::resolve(true, "test-app"),
        airhouse: WriterCapability::resolve(true, "test-app"),
        events: Some(BTreeSet::from(["order.placed".to_string()])),
        events_writer: WriterCapability::resolve(true, "test-app"),
        calls: oxy_custom_apps::calls::DeclaredCalls {
            apps: [("other-app".to_string(), ["ping".to_string()].into())].into(),
        },
        frontline_devices: true,
        source_uploads: true,
        ..Default::default()
    }
}
