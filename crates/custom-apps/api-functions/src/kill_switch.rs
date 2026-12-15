//! The custom-app kill switches this crate reads at its doors
//! (`oxy_feature_flags::{PAUSE_APP_FUNCTIONS, PAUSE_APP_WEBHOOKS}`): per-org
//! flags an operator turns on to stop an org's functions or its webhook
//! intake during an incident, with no deploy and no database edit.
//!
//! **On means stopped**, so every way a flag read can fail (a cache not loaded
//! yet, the flag's own switch off, rules this build cannot read) serves off
//! and the door stays open. A switch reaches every pod within the flag
//! refresh (`OXY_FEATURE_FLAG_REFRESH_MS`, 15 s by default).
//!
//! A refusal is a `503` with [`RETRY_AFTER_SECS`] in `Retry-After`: the
//! service is up, this work is held back, and a sender that retries gets
//! through once the switch is off. Runbook: `internal-docs/feature-flags.md`,
//! "Kill switches".

use axum::http::{HeaderValue, header};
use axum::response::Response;
use oxy_shared::feature_flags::{FeatureFlags, FlagScope};
use uuid::Uuid;

/// What a refusal asks a sender to wait. Longer than the flag refresh, so a
/// retry after a switch is turned off finds it off on every pod; short
/// enough that a provider retrying on its own backoff loses no events.
pub const RETRY_AFTER_SECS: u64 = 60;

/// Whether `switch` stops `org_id`. `flags` is the process's port
/// (`oxy_feature_flags::port()`) at a door, a fake in a test.
pub fn stops(flags: &dyn FeatureFlags, switch: &'static str, org_id: Uuid) -> bool {
    flags.enabled(switch, FlagScope::Org(org_id))
}

/// `response` with the kill switches' `Retry-After`.
pub fn with_retry_after(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(header::RETRY_AFTER, HeaderValue::from(RETRY_AFTER_SECS));
    response
}

#[cfg(test)]
pub(crate) mod fake {
    //! A [`FeatureFlags`] that stops the orgs it is given, and only for the
    //! one switch.

    use oxy_shared::feature_flags::{FeatureFlags, FlagScope};
    use uuid::Uuid;

    pub(crate) struct Stopped {
        pub switch: &'static str,
        pub orgs: Vec<Uuid>,
    }

    impl FeatureFlags for Stopped {
        fn enabled(&self, key: &'static str, scope: FlagScope) -> bool {
            match scope {
                FlagScope::Org(org) => key == self.switch && self.orgs.contains(&org),
                FlagScope::Global => false,
            }
        }

        fn rollout_on(&self, _flag: &'static str) -> bool {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use axum::http::StatusCode;
    use axum::response::IntoResponse;
    use oxy_feature_flags::{PAUSE_APP_FUNCTIONS, PAUSE_APP_WEBHOOKS};

    use super::*;

    #[test]
    fn a_switch_stops_the_org_it_names_and_no_other() {
        let (stopped, other) = (Uuid::new_v4(), Uuid::new_v4());
        let flags = fake::Stopped {
            switch: PAUSE_APP_FUNCTIONS,
            orgs: vec![stopped],
        };
        assert!(stops(&flags, PAUSE_APP_FUNCTIONS, stopped));
        assert!(!stops(&flags, PAUSE_APP_FUNCTIONS, other));
        assert!(
            !stops(&flags, PAUSE_APP_WEBHOOKS, stopped),
            "each switch is its own: stopping functions leaves webhooks on"
        );
    }

    #[test]
    fn the_process_port_serves_off_before_anything_is_loaded() {
        // No cache, no rows: the registry default, which for a kill switch
        // must be off, or a pod that has not loaded flags yet stops everyone.
        let org = Uuid::new_v4();
        for switch in [PAUSE_APP_FUNCTIONS, PAUSE_APP_WEBHOOKS] {
            assert!(!stops(oxy_feature_flags::port(), switch, org), "{switch}");
        }
    }

    #[test]
    fn a_refusal_says_when_to_come_back() {
        let response = with_retry_after(StatusCode::SERVICE_UNAVAILABLE.into_response());
        assert_eq!(
            response.headers().get(header::RETRY_AFTER).unwrap(),
            &RETRY_AFTER_SECS.to_string()
        );
    }
}
