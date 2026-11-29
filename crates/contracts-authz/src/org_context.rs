//! The request-scoped org context: which org a request targets and the
//! caller's membership in it. `oxy_server_authz::org_context::org_middleware`
//! loads it into the request's extensions, and its extractor and the role
//! guards read it there. The type sits in the port crate (depth D5) so a crate
//! that only reads it (app-core's `subscription_guard`) needs no dependency on
//! `oxy-server-authz`.

#[derive(Clone, Debug)]
pub struct OrgContext {
    pub org: entity::organizations::Model,
    pub membership: entity::org_members::Model,
    /// `true` when `membership` is a synthetic Owner row injected because
    /// the caller is a Global Owner or Global Admin but NOT a real member
    /// of `org`. Per-org handlers that need to stay strictly within
    /// real-membership semantics (e.g. self-serve billing operations on a
    /// foreign org) should check this and reject. Defaults to `false`.
    pub is_global_override: bool,
}
