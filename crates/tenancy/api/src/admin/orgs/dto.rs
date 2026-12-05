//! Wire types of the org staff surface.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Deserialize)]
pub struct AdminCreateOrgBody {
    /// Display name; also the slug source when `slug` is omitted.
    pub name: String,
    /// Optional explicit slug; derived from `name` when omitted/blank.
    pub slug: Option<String>,
    /// Email of the org owner to onboard.
    pub owner_email: String,
}

#[derive(Serialize)]
pub struct AdminCreateOrgResponse {
    pub org: AdminOrgMeta,
    /// `"seeded"` — the email was an existing user, added as Owner immediately.
    /// `"invited"` — an Owner-role invitation was created and emailed.
    pub owner_status: String,
    /// Echo of the (normalized) owner email so the UI can phrase the toast.
    pub owner_email: String,
}

/// The partner (if any) that manages an org — `id` is the partner's ORG id, since
/// a partner IS an org. `partner_orgs.managed_org_id` is UNIQUE, so an org has at
/// most one. Powers the partner chip + relationship strip in the admin tenants UI
/// without a per-row round-trip.
#[derive(Serialize, Clone)]
pub struct OrgPartnerRef {
    pub id: Uuid,
    pub name: String,
    pub slug: String,
}

#[derive(Serialize)]
pub struct AdminOrgMeta {
    pub id: Uuid,
    pub name: String,
    pub slug: String,
    pub created_at: String,
    pub member_count: i64,
    pub workspace_count: i64,
    pub owner_email: Option<String>,
    /// The partner that MANAGES this org, if any.
    pub partner: Option<OrgPartnerRef>,
    /// This org IS a partner (it holds a grant). Distinct from `partner` above,
    /// which is the org's *manager* — an org can be neither, either, or (in
    /// principle) both, and the Tenants directory lists partners separately, so
    /// the two facts must not be conflated.
    pub is_partner: bool,
}

#[derive(Serialize)]
pub struct AdminOrgDetail {
    pub id: Uuid,
    pub name: String,
    pub slug: String,
    pub created_at: String,
    pub updated_at: String,
    pub member_count: i64,
    pub workspace_count: i64,
    pub owner_email: Option<String>,
    pub owners: Vec<OrgUserSummary>,
    pub workspaces: Vec<OrgWorkspaceSummary>,
    pub partner: Option<OrgPartnerRef>,
}

#[derive(Serialize)]
pub struct OrgUserSummary {
    pub user_id: Uuid,
    pub email: String,
    pub name: String,
    pub role: String,
}

#[derive(Serialize)]
pub struct OrgWorkspaceSummary {
    pub id: Uuid,
    pub name: String,
    pub status: String,
    pub created_at: String,
}

#[derive(Deserialize, Default)]
pub struct ListMetaQuery {
    pub search: Option<String>,
    pub page: Option<u64>,
    pub page_size: Option<u64>,
    /// `customers` (no partner grant) or `partners` (holds one). Absent: every org.
    pub kind: Option<String>,
    /// `managed` (a partner operates it), `direct` (none does) or `empty` (no members).
    pub filter: Option<String>,
    /// Only the orgs this partner org manages.
    pub partner: Option<Uuid>,
}

#[derive(Deserialize)]
pub struct RenameOrgBody {
    pub name: Option<String>,
    pub slug: Option<String>,
}

#[derive(Deserialize)]
pub struct TransferOwnershipBody {
    pub new_owner_user_id: Uuid,
}
