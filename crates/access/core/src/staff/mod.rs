//! The staff console's row-level authorization: the half a capability gate
//! cannot answer, because `platform_cap_guard` decides on a nil-org
//! `Resource::platform()` and never sees the row.
//!
//! - [`admin_scope`]: the caller's reach, resolved once at the staff gate and
//!   handed to handlers as the `AdminScope` extractor, plus the path-id fence
//!   mounted over the whole console.
//! - [`scope`]: does a bounded grant reach this org (the fences, and a
//!   listing's scope)? The per-handler readers `AdminScope` replaces on the
//!   console; still the answer for routes outside the staff gate.
//! - [`org_filter`]: the registry listings' older, lenient org filter.
//! - [`delegation`]: may the caller write this grant? The transport half of
//!   `oxy_authz::may_delegate`.
//! - [`grant_expiry`]: a grant's end date, read and written beside the row.
//! - [`stored_grant`]: a grant as stored, and the delegation bound over it.
//!
//! Down from `oxy-app`'s `server::api::admin` in the admin split's PR 3, so the
//! sections that use them can leave `oxy-app` for their contexts' surfaces.

pub mod admin_scope;
pub mod delegation;
pub mod grant_expiry;
pub mod org_filter;
pub mod scope;
pub mod stored_grant;
