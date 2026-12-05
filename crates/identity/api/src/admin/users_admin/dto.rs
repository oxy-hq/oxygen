//! Wire types of the user directory: the rows, the detail pane, the request bodies.

use oxy_surface_core::pagination::{self};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// A partner this user operates.
///
/// Not email-keyed: a partner's operators are ordinary members of the partner ORG,
/// so this resolves through `org_members` → `partner_role_bindings` (a row = access).
/// There is one operator role, so the reference is just the partner's identity.
#[derive(Serialize, Clone)]
pub struct UserPartnerRef {
    pub id: Uuid,
    pub name: String,
}

#[derive(Serialize)]
pub struct AdminUserRow {
    pub id: Uuid,
    pub email: String,
    pub name: String,
    pub status: String,
    pub created_at: String,
    pub last_login_at: String,
    /// Holds a platform grant of ANY role. Kept for existing consumers; it cannot
    /// distinguish a Global Admin from an App Operator, which is why the two fields
    /// below exist.
    pub is_app_admin: bool,
    /// The platform role they hold (`global_admin` | `app_operator`), or `None` for a
    /// non-staff user. This is the column the directory actually shows: "is staff" is
    /// no longer a rank, so a boolean cannot answer "what can this person do".
    pub platform_role: Option<String>,
    /// `true` = the grant reaches every org. Meaningless when `platform_role` is None.
    pub platform_scope_all: bool,
    /// How many orgs a bounded grant reaches. 0 when unbounded or non-staff.
    pub platform_scope_org_count: usize,
    pub org_count: i64,
    /// An org-owned **service account**, not a person: a `users` row with no
    /// address and no login, listed and labelled rather than hidden
    /// (API-tokens design §3.3). Its `email` is its account name, and it is
    /// in no org by membership — so `org_count` is 0 by design.
    pub is_service_account: bool,
    /// Partners this user administers. Non-empty ⇒ they are a **Partner Admin**,
    /// a delegated cross-org authority that is invisible from `org_count` alone.
    pub partners: Vec<UserPartnerRef>,
    /// Their highest role across their orgs ("owner" | "admin" | "member"), so
    /// the directory shows tenant *hierarchy*, not just a membership count.
    pub top_org_role: Option<String>,
}

#[derive(Serialize)]
pub struct AdminUserDetail {
    pub id: Uuid,
    pub email: String,
    pub name: String,
    pub status: String,
    pub created_at: String,
    pub last_login_at: String,
    pub picture: Option<String>,
    pub email_verified: bool,
    pub is_app_admin: bool,
    pub org_memberships: Vec<UserOrgMembership>,
    pub workspace_memberships: Vec<UserWorkspaceMembership>,
    /// Outstanding invitations addressed to this user's email — access they
    /// have been offered but not taken up. Answers "why can't they get in?"
    /// when the membership list is empty.
    pub invitations: Vec<UserInvitation>,
    /// Partners this user operates (drives the "Operates" section of the pane).
    pub partners: Vec<UserPartnerRef>,
}

#[derive(Serialize)]
pub struct UserOrgMembership {
    pub org_id: Uuid,
    pub org_slug: String,
    pub org_name: String,
    pub role: String,
    pub joined_at: String,
}

#[derive(Serialize)]
pub struct UserWorkspaceMembership {
    pub workspace_id: Uuid,
    pub workspace_name: String,
    pub role: String,
    pub joined_at: String,
}

/// An outstanding invitation, matched to the user by **email** rather than by
/// user id — invitations predate the account and may never get one. Most
/// people stuck behind a lapsed invite have no `users` row at all, so this
/// section shows what a membership list structurally can't.
#[derive(Serialize)]
pub struct UserInvitation {
    pub id: Uuid,
    pub org_id: Uuid,
    pub org_slug: String,
    pub org_name: String,
    pub role: String,
    pub created_at: String,
    pub expires_at: String,
    /// Derived from `expires_at`, never from `status` — nothing transitions a
    /// row to `expired`, so a lapsed invite still reports itself as pending.
    pub is_expired: bool,
}

#[derive(Deserialize)]
pub struct ListUsersQuery {
    pub search: Option<String>,
    pub status: Option<String>,
    /// Narrow to a role. `global_admin` / `app_operator` select one platform grant;
    /// `staff` selects any. Applied BEFORE pagination — see `emails_with_platform_role`.
    pub role: Option<String>,
    /// `no-org`: active people in no org — signed up and landed nowhere. Service
    /// accounts are left out: they belong to no org by design. Any other value is a 400,
    /// so a typo cannot quietly list everyone.
    pub filter: Option<String>,
    pub page: Option<u64>,
    pub page_size: Option<u64>,
}

/// `?filter=no-org`, the only list filter `GET /admin/users` understands. Home's "active
/// users in no org" finding links the Users list here with exactly this value.
pub const NO_ORG_FILTER: &str = "no-org";

/// The header carrying how many users match, before paging: what "1–50 of 1,240" needs.
/// The one name every counted admin list answers with (`Paged::with_total`).
pub const TOTAL_COUNT_HEADER: &str = pagination::TOTAL_COUNT_HEADER;

#[derive(Deserialize)]
pub struct SetStatusBody {
    pub status: String,
}

#[derive(Deserialize)]
pub struct AddToOrgBody {
    pub org_id: Uuid,
    pub role: String,
}

#[derive(Deserialize)]
pub struct UpdateRoleBody {
    pub role: String,
}

/// The platform grant behind a row, if any — role and reach, not just "is staff".
#[derive(Clone)]
pub struct PlatformGrantRef {
    pub role: String,
    pub scope_all: bool,
    pub scope_org_count: usize,
}
