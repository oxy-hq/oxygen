//! The platform database port alias and the compiled-revision resolver's
//! wiring, which every surface names.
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

/// The compiled-revision resolver, as `AppState::compiled_revisions` and every
/// `RuntimeHost` hold it: `crate::compiled_reader`'s `AppCoreRevisions`
/// behind the `oxy_compile::CompiledRevisions` port (depth E10). The one
/// production implementation, so a host wires this and nothing else.
pub fn compiled_revisions() -> std::sync::Arc<dyn oxy_compile::CompiledRevisions> {
    std::sync::Arc::new(crate::compiled_reader::AppCoreRevisions)
}
