//! The **authorization enforcement driver port**: what a domain enforces
//! through. It was the crate `contracts-authz` until domain V3-f (2026-12-04)
//! folded it in here; every item it exported at its root is re-exported at
//! `oxy_authz`'s, so `contracts_authz::X` became `oxy_authz::X`.
//!
//! Three crates hold authorization, one tier each (`internal-docs/crate-tiers.md`,
//! "Where authn and authz live"):
//!
//! * `oxy-authz` (T0, this crate) is the model, the one exhaustive `allows()`,
//!   and, in this module, the port a **domain** enforces through, so that it
//!   needs neither `oxy-server-authz` (a domain-to-domain edge the tiers
//!   forbid) nor `oxy-authn`.
//! * `oxy-server-authz` (T2) is enforcement: it loads the facts, reads platform
//!   and partner standing and assume-role sessions, holds the guards, and
//!   implements [`AuthzEnforcer`].
//!
//! It holds:
//!
//! * [`Caller`]: the authenticated principal as plain values, with the pure
//!   reads of what its credential carries (ceilings, `carries_*`, the service
//!   account and sandbox agent branches, the synthesized service-account
//!   membership, the token's expiry). It is built from [`CallerParts`], which
//!   [`crate::caller_parts`] projects from the request's [`crate::AuthenticatedUser`]
//!   and [`crate::CredentialContext`] (in this crate's `principal` module since Q1 P5).
//!   `oxy_server_authz::Caller` wraps it and keeps the extractor and the
//!   request-extension plumbing.
//! * [`cap_org_role`] and [`cap_workspace_role`]: a tenant role under the
//!   token's ceiling (moved from `oxy_server_authz` in C3a).
//! * [`AuthzEnforcer`]: the driver trait, one method per enforcement read a
//!   domain makes, assume-role included. `oxy-server-authz` implements it by
//!   delegating to its existing functions, and the host keeps the one
//!   implementation on `AppState`.
//! * The values those reads answer: [`PlatformFlags`] and [`Checked`],
//!   [`ActingAs`], [`PartnerReach`] and [`AuthzError`].
//! * The enforcer travels **on the caller** ([`Caller::authz`]): every constructor
//!   takes it, so a domain holding a caller can enforce without `AppState`, and
//!   a missing wire is a compile error (C3a).
//! * [`EffectiveWorkspaceRole`]: the resolved workspace role, carried as a
//!   request extension. A plain key: the extractor a handler takes it through is
//!   `oxy_workspace_request::workspace_role::WorkspaceRoleExtractor`.
//! * The authn port ([`authn`]): [`RequestAuthenticator`] and the plain values
//!   it answers, and the role and org-row shapes it reads ([`roles`],
//!   [`org_context`]), owned here since V3-e2 so nothing names `entity`.
//!
//! What it needs beyond the model's `uuid` + `tracing`: `chrono` (a token's
//! expiry and a synthesized membership's timestamps), `serde` (the roles
//! serialize as the stored enums do), `async-trait` and `thiserror`, and
//! `http` (types only) for the request extensions two trait methods read. It
//! never names `axum`, `sea-orm` or `entity` (`crates/authz/CLAUDE.md`).

mod assume;
pub mod authn;
mod caller;
mod caller_parts;
mod enforcer;
mod enforcer_handle;
mod error;
mod grant_memo;
pub mod org_context;
mod partner;
mod platform;
mod role_cap;
pub mod roles;
pub mod workspace_role;

pub use assume::ActingAs;
pub use authn::{
    AuthRefused, Authenticated, CredentialView, RequestAuthenticator, TokenFacts, UserLookup,
    UserLookupError, UserRow,
};
pub use caller::Caller;
pub use caller_parts::{CallerAccount, CallerParts, CallerToken, UnixTime};
pub use enforcer::{AuthzEnforcer, Enforce};
pub use error::AuthzError;
pub use grant_memo::GrantMemo;
pub use org_context::{OrgContext, OrgMembership, OrgRow};
pub use partner::PartnerReach;
pub use platform::{Checked, PlatformFlags};
pub use role_cap::{cap_org_role, cap_workspace_role};
pub use roles::{OrgRole, UserStatus, WorkspaceRole};
pub use workspace_role::EffectiveWorkspaceRole;
