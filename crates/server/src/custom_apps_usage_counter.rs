//! [`UsageCounter`] over `oxy-authn`'s usage accumulator: the one
//! implementation of the port through which the custom-app routes that
//! authenticate inline (`/fn`, `/logs`, `/invocations`) count a request against
//! the new-format API token it used, as `/api`'s usage layer counts the rest.
//!
//! Moved here from `oxy-api-custom-apps`' `usage::usage_probe` (custom-apps
//! split C7-prep): the function route (serve) and the log reads (admin) both
//! count, a surface may not name another, and the count names `oxy-authn` and
//! `oxy-telemetry`, which the custom-apps core does not. The probe's own
//! decision (whether the request presents such a token, and the scope the
//! resolver notes the token in) is `oxy_custom_apps::usage_probe`'s.

use oxy_authn::token::usage::{self, UsageSample};
use oxy_custom_apps::usage_probe::{CountedRequest, UsageCounter};
use oxy_telemetry::http_trace::RequestTokenId;

/// This process's accumulator, which the `/api` usage layer feeds too.
pub struct AuthnUsageCounter;

impl UsageCounter for AuthnUsageCounter {
    fn count(&self, request: CountedRequest, response: &mut axum::http::Extensions) {
        response.insert(RequestTokenId(request.token_id.to_string()));
        usage::record(UsageSample {
            token_id: request.token_id,
            status: request.status,
            ip: request.ip,
            user_agent: request.user_agent,
            route: Some(request.route.to_string()),
            at: chrono::Utc::now(),
        });
    }
}

/// The API-token usage count on the routes that authenticate inline
/// (`oxy_custom_apps::usage_probe::UsageCounter`) over `oxy-authn`'s usage
/// accumulator: the one implementation, which the function route and the log
/// reads each take from this door (custom-apps split C7-prep).
pub fn custom_apps_usage_counter() -> std::sync::Arc<dyn UsageCounter> {
    std::sync::Arc::new(AuthnUsageCounter)
}
