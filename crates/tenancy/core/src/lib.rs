//! Tenancy domain logic shared across bounded contexts.
//!
//! A domain crate in the sense of `internal-docs/domain-boundaries.md` rule S3:
//! it sits below `oxy-app` and every `api-*` surface, so a surface that needs
//! tenancy behavior imports it from here rather than reaching into another
//! surface or into `oxy-app`. It holds no routes and no handlers.
//!
//! [`membership`] is the driven adapter behind the kernel's membership port
//! (`oxy_shared::domain::tenancy`), which `oxy-server` wires. [`user_labels`]
//! resolves the users a listing names to their display labels (from
//! `oxy-identity`, custom-apps split C6-prep). [`workspace_role`] is the role an org
//! role gives on a workspace, raised by a row on it.

pub mod membership;
pub mod org_teams;
pub mod removal;
pub mod user_labels;
pub mod workspace_role;
