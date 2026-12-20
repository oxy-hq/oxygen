//! Wire types of `GET /admin/users/{id}/access`: one person's access across every
//! tier, on one page.

use serde::Serialize;
use uuid::Uuid;

#[derive(Serialize)]
pub struct AccessUser {
    pub id: Uuid,
    pub email: String,
    pub name: String,
    pub status: String,
    pub last_login_at: String,
}

#[derive(Serialize)]
pub struct NamedOrg {
    pub id: Uuid,
    pub name: String,
}

/// The person's Oxy-staff grant as stored. An ended grant is still shown, flagged
/// `expired`: it gives no standing, and who used to hold it is evidence.
#[derive(Serialize)]
pub struct PlatformAccess {
    pub role: String,
    pub role_label: String,
    pub scope_all: bool,
    /// The orgs a bounded grant reaches, narrowed to the caller's own reach.
    pub scope_orgs: Vec<NamedOrg>,
    pub capabilities: Vec<&'static str>,
    pub expires_at: Option<String>,
    pub expired: bool,
}

#[derive(Serialize)]
pub struct PartnerAccess {
    pub partner_id: Uuid,
    pub partner_name: String,
    pub capabilities: Vec<&'static str>,
    pub client_orgs: usize,
}

#[derive(Serialize)]
pub struct WorkspaceAccess {
    pub id: Uuid,
    pub name: String,
    pub role: String,
    /// `org` when the org role gives it, `override` when a row on the workspace raises it.
    pub source: &'static str,
}

#[derive(Serialize)]
pub struct TeamRef {
    pub id: Uuid,
    pub name: String,
}

#[derive(Serialize, Clone)]
pub struct PositionAccess {
    pub role_id: Uuid,
    pub name: String,
    pub scope: String,
    pub location_id: Option<Uuid>,
    pub location_name: Option<String>,
}

#[derive(Serialize)]
pub struct AppAccess {
    pub app_id: Uuid,
    pub name: String,
    pub slug: String,
    /// `org` (any member) or `members` (a grant is needed).
    pub visibility: &'static str,
    /// `admin`, `member`, or `null` for an open app the person reaches by membership alone.
    pub role: Option<&'static str>,
    /// Why they reach it: `officer`, `direct`, `team`, or `open`.
    pub via: Vec<&'static str>,
}

#[derive(Serialize)]
pub struct OrgAccess {
    pub org_id: Uuid,
    pub org_name: String,
    pub role: String,
    pub workspaces: Vec<WorkspaceAccess>,
    pub factory_workspaces: Vec<Uuid>,
    pub teams: Vec<TeamRef>,
    pub positions: Vec<PositionAccess>,
    pub apps: Vec<AppAccess>,
}

#[derive(Serialize)]
pub struct FrontlineApp {
    pub app_id: Uuid,
    pub name: String,
}

#[derive(Serialize)]
pub struct FrontlineAccess {
    pub org_id: Uuid,
    pub org_name: String,
    pub status: String,
    pub apps: Vec<FrontlineApp>,
}

#[derive(Serialize)]
pub struct TokenAccess {
    pub total: u64,
    /// Not revoked and not expired.
    pub live: u64,
    /// Live tokens that carry the person's staff standing.
    pub platform: u64,
    /// Live tokens that carry the person's partner standing.
    pub partner: u64,
    pub last_used_at: Option<String>,
}

#[derive(Serialize)]
pub struct AssumeAccess {
    pub org_id: Uuid,
    pub org_name: String,
    pub started_at: String,
    pub expires_at: String,
}

#[derive(Serialize)]
pub struct UserAccess {
    pub user: AccessUser,
    pub is_global_owner: bool,
    pub platform: Option<PlatformAccess>,
    pub partners: Vec<PartnerAccess>,
    pub orgs: Vec<OrgAccess>,
    pub frontline: Vec<FrontlineAccess>,
    pub tokens: TokenAccess,
    pub assume: Vec<AssumeAccess>,
}
