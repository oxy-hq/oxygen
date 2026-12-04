//! The request-scoped org context: which org a request targets and the
//! caller's membership in it. `oxy_server_authz::org_context::org_middleware`
//! loads it into the request's extensions, and its extractor and the role
//! guards read it there. The type sits in the port crate (depth D5) so a crate
//! that only reads it needs no dependency on `oxy-server-authz`.

use chrono::{DateTime, FixedOffset};
use uuid::Uuid;

use crate::roles::OrgRole;

#[derive(Clone, Debug)]
pub struct OrgContext {
    pub org: OrgRow,
    pub membership: OrgMembership,
    /// `true` when `membership` is a synthetic Owner row injected because
    /// the caller is a Global Owner or Global Admin but NOT a real member
    /// of `org`. Per-org handlers that need to stay strictly within
    /// real-membership semantics (e.g. self-serve billing operations on a
    /// foreign org) should check this and reject. Defaults to `false`.
    pub is_global_override: bool,
}

/// The org a request targets: the `organizations` row, as the contract's own
/// shape (domain V3-e2). The loader (`oxy_server_authz::org_context`) builds
/// it from the stored row, every column copied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrgRow {
    pub id: Uuid,
    pub name: String,
    pub slug: String,
    /// The uploaded logo's bytes, if any (served by its own endpoint).
    pub logo: Option<Vec<u8>>,
    /// The logo's content type, set together with it.
    pub logo_content_type: Option<String>,
    pub created_at: DateTime<FixedOffset>,
    pub updated_at: DateTime<FixedOffset>,
}

/// The caller's membership in [`OrgRow`]: the `org_members` row as the
/// contract's own shape, or a synthesized one (nil `id`) for an operator
/// override, an assumed role or a service account (domain V3-e2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrgMembership {
    pub id: Uuid,
    pub org_id: Uuid,
    pub user_id: Uuid,
    pub role: OrgRole,
    pub created_at: DateTime<FixedOffset>,
    pub updated_at: DateTime<FixedOffset>,
}
