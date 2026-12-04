//! The caller's resolved workspace role, carried as a request extension. The
//! middleware that computes and inserts it (`workspace_middleware` in
//! `oxy-workspace-runtime`, and the local-mode context) needs `AppState`; this
//! module owns only the newtype.
//!
//! The writer and every reader (`oxy_server_authz::role_guards`) must name one
//! type, so it lives in the port crate. It is a plain key and names no web
//! framework: a handler takes it as a parameter through
//! `oxy_workspace_request::workspace_role::WorkspaceRoleExtractor`, which reads
//! this extension.

use crate::roles::WorkspaceRole;

/// The resolved workspace role for the current user.
#[derive(Clone, Debug)]
pub struct EffectiveWorkspaceRole(pub WorkspaceRole);
