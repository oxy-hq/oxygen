//! `/api/admin/orgs/*` — staff meta surface for organizations.
//!
//! The bits the admin UI needs to provision and operate on a single
//! organization: create (+ onboard its owner), detail view, rename, transfer
//! ownership, and delete.
//!
//! These routes are merged into `admin::staff_surface`, which sits behind the
//! **permissive** outer guard (`oxy_owner_or_app_admin_guard_middleware`) plus
//! `block_admin_while_acting` — so they are reachable by Global Owners **and**
//! Global Admins (Oxy ops), matching the `adminOrAppAdmin` Tenants UI that
//! fronts them. Only `app_admins` escalates to owner-strict. Handlers
//! therefore assume a staff caller, not necessarily an OXY_OWNER.
//!
//! One file per concern: `dto` (wire types), `create` + `provision` (the handler and
//! the non-HTTP provisioning it calls), `list`, `detail`, `manage` (rename, delete,
//! transfer ownership), `roles` (the org's role map) and `support`. The handlers and
//! types the tests and the router name are re-exported here.

use axum::Router;
use axum::routing::{get, patch, post};

mod create;
mod detail;
mod dto;
mod list;
mod manage;
mod provision;
mod roles;
mod support;

pub use create::create_org;
pub use detail::get_org_detail;
pub use dto::{
    AdminCreateOrgBody, AdminCreateOrgResponse, AdminOrgDetail, AdminOrgMeta, ListMetaQuery,
    OrgPartnerRef, OrgUserSummary, OrgWorkspaceSummary, RenameOrgBody, TransferOwnershipBody,
};
pub use list::list_orgs_meta;
pub use manage::{delete_org, rename_org, transfer_ownership};
pub use roles::get_org_roles;

pub(crate) fn router() -> Router {
    Router::new()
        .route("/orgs", post(create_org))
        .route("/orgs-meta", get(list_orgs_meta))
        .route(
            "/orgs-meta/summary",
            get(super::directories::org_directory_summary),
        )
        .route("/orgs/{org_id}/detail", get(get_org_detail))
        .route("/orgs/{org_id}/roles", get(get_org_roles))
        .route(
            "/orgs/{org_id}/logo",
            get(crate::org_logo::admin_get_org_logo)
                .put(crate::org_logo::admin_upload_org_logo)
                .delete(crate::org_logo::admin_delete_org_logo),
        )
        .route("/orgs/{org_id}", patch(rename_org).delete(delete_org))
        .route(
            "/orgs/{org_id}/transfer-ownership",
            post(transfer_ownership),
        )
}
