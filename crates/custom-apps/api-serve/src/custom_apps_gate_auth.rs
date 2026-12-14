//! What the serve surface authenticates through: the custom-app gate's auth
//! (the server's enforcer and oxy-authn's authenticator over this process's
//! platform), the auth port the browser-session and token checks take, and the
//! deployment's master key.
//!
//! **A twin, on purpose.** `oxy-api-custom-apps` states the same construction
//! in its `lib.rs` for the routes it kept, and `oxy-api-custom-apps-agent` in
//! its `custom_apps_gates`: a surface may not depend on a sibling surface
//! (custom-apps split C7 cut this crate out of `oxy-api-custom-apps`), and
//! every piece lives below all of them (`oxy_custom_apps::gate`,
//! `oxy_access`, `oxy-authn`, `oxy-platform`), so each states only the
//! composition. No authorization decision is made here: the enforcer is
//! `oxy_access::enforcer()`, the one every surface hands the gate.

use oxy_custom_apps::authenticate::AuthOutcome;

/// What the custom-app gate and resolver authenticate through (domain CA5).
pub(crate) fn gate_auth() -> oxy_custom_apps::gate::GateAuth {
    oxy_custom_apps::gate::GateAuth {
        authz: oxy_access::enforcer(),
        authn: oxy_authn::gate_authn::request_authenticator(auth_platform()),
        hosts: oxy_host_dispatch::hosts::current(),
        platform: platform_database(),
        mark_surface: oxy_telemetry::sentry_filter::mark_custom_app_surface,
    }
}

/// This process's platform database, as `oxy-custom-apps` connects to it: the
/// gate's, and the app-admin check's the session insights' reads make.
pub(crate) fn platform_database() -> oxy_custom_apps::PlatformDatabase {
    std::sync::Arc::new(oxy_platform::ProcessPlatformDb)
}

/// The auth port every `oxy-authn` entry point here is handed: this process's
/// platform database and master key (`oxy_platform::ProcessPlatformDb`).
pub(crate) fn auth_platform() -> oxy_authn::ports::AuthPlatform {
    oxy_authn::ports::AuthPlatform::new(oxy_platform::ProcessPlatformDb)
}

/// The deployment's master key, from which the read plane's per-org tag keys
/// derive (`oxy_custom_apps_data::read_plane_tag`): read here and handed in, so
/// the domain names no platform crate (domain CA7).
pub(crate) fn master_key() -> [u8; 32] {
    oxy_platform::secrets::get_encryption_key()
}

/// `oxy_custom_apps::authenticate::authenticate_and_authorize`, through
/// [`gate_auth`].
pub(crate) async fn authenticate_and_authorize(
    headers: &axum::http::HeaderMap,
    org_slug: &str,
    app_slug: &str,
    sandbox_agent: oxy_authn::token::SandboxAgent,
) -> Result<AuthOutcome, axum::http::StatusCode> {
    oxy_custom_apps::authenticate::authenticate_and_authorize(
        headers,
        org_slug,
        app_slug,
        sandbox_agent,
        gate_auth(),
    )
    .await
}
