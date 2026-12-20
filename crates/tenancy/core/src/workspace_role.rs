//! The role a person holds on a workspace: what their org role gives them,
//! raised by a row on the workspace when there is one.

use entity::org_members::OrgRole;
use entity::workspace_members::WorkspaceRole;

/// The workspace role an org role gives, down the org to workspace hierarchy.
pub fn derived(role: &OrgRole) -> WorkspaceRole {
    match role {
        OrgRole::Owner => WorkspaceRole::Owner,
        OrgRole::Admin => WorkspaceRole::Admin,
        OrgRole::Member => WorkspaceRole::Member,
    }
}

fn rank(role: &WorkspaceRole) -> u8 {
    match role {
        WorkspaceRole::Owner => 3,
        WorkspaceRole::Admin => 2,
        WorkspaceRole::Member => 1,
        WorkspaceRole::Viewer => 0,
    }
}

/// The role on a workspace, and where it comes from: `"override"` (a row on the
/// workspace) or `"org"`. A row only ever raises the org's role, so it counts
/// only when it is higher.
pub fn effective(org_role: &OrgRole, row: Option<&WorkspaceRole>) -> (WorkspaceRole, &'static str) {
    let from_org = derived(org_role);
    match row {
        Some(r) if rank(r) > rank(&from_org) => (r.clone(), "override"),
        _ => (from_org, "org"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_workspace_row_counts_only_when_it_raises_the_org_role() {
        let (role, source) = effective(&OrgRole::Member, Some(&WorkspaceRole::Admin));
        assert_eq!((role.as_str(), source), ("admin", "override"));
        let (role, source) = effective(&OrgRole::Admin, Some(&WorkspaceRole::Member));
        assert_eq!((role.as_str(), source), ("admin", "org"));
        let (role, source) = effective(&OrgRole::Owner, None);
        assert_eq!((role.as_str(), source), ("owner", "org"));
        let (role, source) = effective(&OrgRole::Member, Some(&WorkspaceRole::Viewer));
        assert_eq!((role.as_str(), source), ("member", "org"));
    }
}
