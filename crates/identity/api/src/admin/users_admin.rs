//! `/api/admin/users/*` — the cross-tenant user directory.
//!
//! Surfaces users across orgs so operators can search by email, inspect their org
//! memberships, and run targeted actions (deactivate, change role, remove from org).
//! An unbounded grant and the Global Owner see every user; a grant bounded to some
//! orgs sees their members, and only those orgs' rows of them (`admin::user_scope`).
//!
//! **Gated by `cap(Action::PlatformUsers)`, not OXY_OWNER** — the doc said owner-only
//! long after that stopped being true, which mattered here more than most: this is the
//! file whose membership writes needed their own scope fence precisely because
//! non-owner, possibly BOUNDED staff reach it. A header claiming they can't is the
//! reason nobody went looking.
//!
//! One file per concern: `dto` (the wire types), `list`, `detail`, `status`,
//! `memberships` and `support` (errors, the last-owner rule), with `page_lookups`
//! holding the directory's per-page lookups. The handlers and types the tests and
//! the router name are re-exported here.

use axum::Router;
use axum::routing::{delete, get, patch, post};

mod access;
mod access_apps;
mod access_dto;
mod access_orgs;
mod detail;
mod directory;
mod dto;
mod list;
mod membership_ops;
mod memberships;
mod page_lookups;
mod status;
mod support;

pub use access::get_user_access;
pub use access_dto::UserAccess;
pub use detail::{get_user_detail, list_org_memberships};
pub use dto::{
    AddToOrgBody, AdminUserDetail, AdminUserRow, ListUsersQuery, NO_ORG_FILTER, PlatformGrantRef,
    SetStatusBody, TOTAL_COUNT_HEADER, UpdateRoleBody, UserInvitation, UserOrgMembership,
    UserPartnerRef, UserWorkspaceMembership,
};
pub use list::list_users;
pub use memberships::{add_to_org, remove_from_org, revoke_user_invitation, update_role};
pub use status::set_user_status;

pub(crate) fn router() -> Router {
    Router::new()
        .route("/users", get(list_users))
        .route("/users/{user_id}", get(get_user_detail))
        .route("/users/{user_id}/access", get(get_user_access))
        .route("/users/{user_id}/status", patch(set_user_status))
        .route(
            "/users/{user_id}/org-memberships",
            post(add_to_org).get(list_org_memberships),
        )
        .route(
            "/users/{user_id}/org-memberships/{org_id}",
            patch(update_role).delete(remove_from_org),
        )
        .route(
            "/users/{user_id}/invitations/{invitation_id}",
            delete(revoke_user_invitation),
        )
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use entity::org_members::OrgRole;
    use entity::users::UserStatus;
    use uuid::Uuid;

    use super::support::would_strand_owner;

    #[test]
    fn set_status_body_parses_active() {
        let parsed = UserStatus::from_str("active");
        assert!(parsed.is_ok());
        assert!(matches!(parsed.unwrap(), UserStatus::Active));
    }

    #[test]
    fn set_status_body_parses_deleted() {
        let parsed = UserStatus::from_str("deleted");
        assert!(parsed.is_ok());
        assert!(matches!(parsed.unwrap(), UserStatus::Deleted));
    }

    #[test]
    fn set_status_body_rejects_unknown() {
        assert!(UserStatus::from_str("suspended").is_err());
    }

    #[test]
    fn add_to_org_rejects_unknown_role() {
        assert!(OrgRole::from_str("not-a-role").is_err());
    }

    #[test]
    fn add_to_org_accepts_owner_admin_member() {
        assert!(matches!(
            OrgRole::from_str("owner").unwrap(),
            OrgRole::Owner
        ));
        assert!(matches!(
            OrgRole::from_str("admin").unwrap(),
            OrgRole::Admin
        ));
        assert!(matches!(
            OrgRole::from_str("member").unwrap(),
            OrgRole::Member
        ));
    }

    // ---------------- last-owner guard ----------------

    #[test]
    fn last_owner_guard_blocks_demote_when_only_owner() {
        let only_owner = Uuid::new_v4();
        let owners = vec![only_owner];
        assert!(
            would_strand_owner(&owners, only_owner, Some(&OrgRole::Admin)),
            "must block demote to Admin when only one owner exists"
        );
        assert!(
            would_strand_owner(&owners, only_owner, Some(&OrgRole::Member)),
            "must block demote to Member when only one owner exists"
        );
    }

    #[test]
    fn last_owner_guard_blocks_remove_when_only_owner() {
        let only_owner = Uuid::new_v4();
        let owners = vec![only_owner];
        assert!(
            would_strand_owner(&owners, only_owner, None),
            "must block remove when only one owner exists"
        );
    }

    #[test]
    fn last_owner_guard_allows_demote_when_fallback_owner_exists() {
        let target = Uuid::new_v4();
        let other = Uuid::new_v4();
        let owners = vec![target, other];
        assert!(
            !would_strand_owner(&owners, target, Some(&OrgRole::Admin)),
            "must allow demote when another Owner remains"
        );
        assert!(
            !would_strand_owner(&owners, target, None),
            "must allow remove when another Owner remains"
        );
    }

    #[test]
    fn last_owner_guard_ignores_non_owner_target() {
        let owner = Uuid::new_v4();
        let target = Uuid::new_v4();
        let owners = vec![owner];
        assert!(
            !would_strand_owner(&owners, target, Some(&OrgRole::Admin)),
            "non-owner demote must never be blocked"
        );
        assert!(
            !would_strand_owner(&owners, target, None),
            "non-owner remove must never be blocked"
        );
    }

    #[test]
    fn last_owner_guard_allows_no_op_promote_to_owner() {
        let only_owner = Uuid::new_v4();
        let owners = vec![only_owner];
        assert!(
            !would_strand_owner(&owners, only_owner, Some(&OrgRole::Owner)),
            "must allow updating the last owner to Owner (no-op)"
        );
    }
}
