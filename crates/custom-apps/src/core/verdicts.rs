//! "Is this app OK?" as the API edge says it: the `verdict` field on the
//! console's `/customer-apps` list rows and on the launcher's app cards, and
//! the port the launcher asks it through (custom-apps split C11 prep).
//!
//! The evaluator behind it is the console's (`oxy-api-custom-apps`'
//! `admin::apps::verdict`): it judges an app from the observability store with
//! the same rules as `GET /customer-apps/fleet-health`, and holds the one
//! process-wide cache and evaluation cap. A second surface must not copy that
//! state, so it asks through [`AppVerdicts`], whose one adapter is
//! `oxy-server`'s, over the console's evaluator. The wire type and the request
//! sit here, below both surfaces, so they can share them.

use std::collections::HashMap;

use serde::Serialize;
use uuid::Uuid;

/// `AppHealth` (`oxy_observability::fleet_health`) plus `draft`. The wire
/// values are `AppHealth`'s snake_case ones, plus `"draft"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ListVerdict {
    Down,
    Degraded,
    NotMeasured,
    Quiet,
    Operational,
    Draft,
}

/// An app the caller wants a verdict for.
#[derive(Debug, Clone, Copy)]
pub struct AppRef {
    pub id: Uuid,
    pub org_id: Uuid,
    pub published: bool,
}

/// A verdict per app, from the one evaluator every surface shares.
#[async_trait::async_trait]
pub trait AppVerdicts: Send + Sync {
    /// A verdict per app in `apps`. Every app asked about is in the result: a
    /// draft is `Draft`, an app the evaluator could not measure `NotMeasured`.
    /// Never fails: a slow store reads as `NotMeasured`, not as an error.
    async fn verdicts_for(&self, apps: &[AppRef]) -> HashMap<Uuid, ListVerdict>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wire_values_are_snake_case() {
        let wire = |v: ListVerdict| serde_json::to_string(&v).unwrap();
        assert_eq!(wire(ListVerdict::Down), "\"down\"");
        assert_eq!(wire(ListVerdict::Degraded), "\"degraded\"");
        assert_eq!(wire(ListVerdict::NotMeasured), "\"not_measured\"");
        assert_eq!(wire(ListVerdict::Quiet), "\"quiet\"");
        assert_eq!(wire(ListVerdict::Operational), "\"operational\"");
        assert_eq!(wire(ListVerdict::Draft), "\"draft\"");
    }
}
