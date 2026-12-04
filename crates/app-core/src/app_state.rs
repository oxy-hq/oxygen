//! The platform database port alias, which every surface names. (The
//! compiled-revision resolver's wiring, `compiled_revisions()`, was here until
//! domain S2-f2c moved it with `compiled_reader` into `oxy-compile-runtime`.)
//!
//! `AppState` itself, `BareAppStateParts`, `bare_app_state` and the
//! `FromRef<AppState>` impls are `oxy-server`'s `app_state` since domain S1-6c
//! (2026-12-04): only the composition root builds one. They were here from
//! decompose R0 (2026-11-23) until then.

/// The platform database port (`entity::platform_db::PlatformDb`): what the
/// authorization guards (`oxy-server-authz`) read the caller's facts through,
/// from router state. The same type as `oxy_server_authz::PlatformDatabase`.
pub type PlatformDatabase =
    std::sync::Arc<dyn entity::platform_db::PlatformDb<Error = oxy_shared::errors::OxyError>>;
