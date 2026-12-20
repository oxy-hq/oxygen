//! Explain one decision: why a person may, or may not, do a thing.
//!
//! **The verdict is `allows()`, and nothing else.** This module states no rule. The
//! reason is found by ablation: the facts a person holds are split into closed groups
//! ([`FactGroup`]), each group is cleared in turn and the model is asked again, and a
//! group whose removal flips the answer is why the answer is what it is. A second,
//! hand-written explainer would drift from the model the week after it shipped, and an
//! explanation that disagrees with the decision is worse than none.
//!
//! What it cannot see: enforcement is `existing_allow && allows(..)`, so a route's own
//! check can still refuse what the model allows. Explain answers for the model only.
//!
//! Every field of [`PrincipalFacts`] is placed in a group by [`held`], which destructures
//! the struct with no `..`: a new fact that is not placed there does not compile.

use uuid::Uuid;

use super::{Action, PrincipalFacts, Resource, Ring, Scope, allows};

/// A set of facts that can carry authority. The unit ablation removes and keeps.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum FactGroup {
    GlobalOwner,
    PlatformGrant,
    Partner,
    OrgOwner,
    OrgAdmin,
    OrgMember,
    WorkspaceAdminOverride,
    FactoryGrant,
    AppGrant,
    AppAdminGrant,
    FrontlineOrg,
    FrontlineWorkspaceGrant,
    ServiceAccount,
    Token,
    KioskDevice,
}

impl FactGroup {
    pub const ALL: [FactGroup; 15] = [
        FactGroup::GlobalOwner,
        FactGroup::PlatformGrant,
        FactGroup::Partner,
        FactGroup::OrgOwner,
        FactGroup::OrgAdmin,
        FactGroup::OrgMember,
        FactGroup::WorkspaceAdminOverride,
        FactGroup::FactoryGrant,
        FactGroup::AppGrant,
        FactGroup::AppAdminGrant,
        FactGroup::FrontlineOrg,
        FactGroup::FrontlineWorkspaceGrant,
        FactGroup::ServiceAccount,
        FactGroup::Token,
        FactGroup::KioskDevice,
    ];

    /// The stable id (a wire contract with the console) and a generic plain phrase.
    fn info(self) -> (&'static str, &'static str) {
        // bca: suppress(cyclomatic) -- one arm per FactGroup, an exhaustive map the compiler checks
        match self {
            FactGroup::GlobalOwner => ("global_owner", "Global Owner of Oxy"),
            FactGroup::PlatformGrant => ("platform_grant", "Oxy staff grant"),
            FactGroup::Partner => ("partner", "Partner operator standing"),
            FactGroup::OrgOwner => ("org_owner", "Owner of an org"),
            FactGroup::OrgAdmin => ("org_admin", "Owner or admin of an org"),
            FactGroup::OrgMember => ("org_member", "Member of an org"),
            FactGroup::WorkspaceAdminOverride => (
                "workspace_admin_override",
                "Workspace admin set on the workspace itself",
            ),
            FactGroup::FactoryGrant => ("factory_grant", "Factory access granted on a workspace"),
            FactGroup::AppGrant => ("app_grant", "Access granted on an app"),
            FactGroup::AppAdminGrant => ("app_admin_grant", "Admin granted on an app"),
            FactGroup::FrontlineOrg => ("frontline_org", "Frontline worker of an org"),
            FactGroup::FrontlineWorkspaceGrant => (
                "frontline_workspace_grant",
                "Frontline access through an app of a workspace",
            ),
            FactGroup::ServiceAccount => ("service_account", "Service account of an org"),
            FactGroup::Token => ("token", "Credential that narrows the person"),
            FactGroup::KioskDevice => ("kiosk_device", "Bound frontline device"),
        }
    }

    pub fn as_str(self) -> &'static str {
        self.info().0
    }

    /// A short phrase naming the group without the facts behind it.
    pub fn label(self) -> &'static str {
        self.info().1
    }

    /// The phrase for this person and this target: "Owner of this org" when the set
    /// holds the resource's org, the staff grant's role and reach, otherwise the
    /// generic label.
    pub fn describe(self, facts: &PrincipalFacts, resource: &Resource) -> String {
        match self {
            FactGroup::PlatformGrant => platform_phrase(facts),
            FactGroup::OrgOwner => org_phrase(&facts.owned_orgs, resource, "Owner of"),
            FactGroup::OrgAdmin => org_phrase(&facts.admin_orgs, resource, "Owner or admin of"),
            FactGroup::OrgMember => org_phrase(&facts.member_orgs, resource, "Member of"),
            other => other.label().to_string(),
        }
    }
}

fn org_phrase(set: &[Uuid], resource: &Resource, lead: &str) -> String {
    if set.contains(&resource.org_id) {
        format!("{lead} this org")
    } else {
        format!("{lead} another org")
    }
}

fn platform_phrase(facts: &PrincipalFacts) -> String {
    let Some(standing) = &facts.platform else {
        return FactGroup::PlatformGrant.label().to_string();
    };
    let reach = match &standing.scope {
        Scope::All => "all orgs".to_string(),
        Scope::Orgs(orgs) => format!("{} org(s)", orgs.len()),
    };
    format!("Staff grant: {} over {reach}", standing.role.label())
}

/// Every group the facts hold something in. The exhaustive destructure is the guard:
/// a field added to [`PrincipalFacts`] without a group here fails to compile.
pub fn held(facts: &PrincipalFacts) -> Vec<FactGroup> {
    let PrincipalFacts {
        user_id: _,
        owned_orgs,
        admin_orgs,
        member_orgs,
        partners,
        ws_admin_override,
        factory_workspaces,
        app_memberships,
        frontline_orgs,
        frontline_workspace_grants,
        service_account,
        app_admin_memberships,
        platform,
        is_global_owner,
        token,
        kiosk_device,
    } = facts;
    let flags = [
        (FactGroup::GlobalOwner, *is_global_owner),
        (FactGroup::PlatformGrant, platform.is_some()),
        (FactGroup::Partner, !partners.is_empty()),
        (FactGroup::OrgOwner, !owned_orgs.is_empty()),
        (FactGroup::OrgAdmin, !admin_orgs.is_empty()),
        (FactGroup::OrgMember, !member_orgs.is_empty()),
        (
            FactGroup::WorkspaceAdminOverride,
            !ws_admin_override.is_empty(),
        ),
        (FactGroup::FactoryGrant, !factory_workspaces.is_empty()),
        (FactGroup::AppGrant, !app_memberships.is_empty()),
        (FactGroup::AppAdminGrant, !app_admin_memberships.is_empty()),
        (FactGroup::FrontlineOrg, !frontline_orgs.is_empty()),
        (
            FactGroup::FrontlineWorkspaceGrant,
            !frontline_workspace_grants.is_empty(),
        ),
        (FactGroup::ServiceAccount, service_account.is_some()),
        (FactGroup::Token, token.is_some()),
        (FactGroup::KioskDevice, kiosk_device.is_some()),
    ];
    flags
        .into_iter()
        .filter_map(|(group, is_held)| is_held.then_some(group))
        .collect()
}

/// Empty one group in place. Identity (`user_id`) is never a group and stays.
fn clear(facts: &mut PrincipalFacts, group: FactGroup) {
    // bca: suppress(cyclomatic) -- one arm per FactGroup, an exhaustive map the compiler checks
    match group {
        FactGroup::GlobalOwner => facts.is_global_owner = false,
        FactGroup::PlatformGrant => facts.platform = None,
        FactGroup::Partner => facts.partners.clear(),
        FactGroup::OrgOwner => facts.owned_orgs.clear(),
        FactGroup::OrgAdmin => facts.admin_orgs.clear(),
        FactGroup::OrgMember => facts.member_orgs.clear(),
        FactGroup::WorkspaceAdminOverride => facts.ws_admin_override.clear(),
        FactGroup::FactoryGrant => facts.factory_workspaces.clear(),
        FactGroup::AppGrant => facts.app_memberships.clear(),
        FactGroup::AppAdminGrant => facts.app_admin_memberships.clear(),
        FactGroup::FrontlineOrg => facts.frontline_orgs.clear(),
        FactGroup::FrontlineWorkspaceGrant => facts.frontline_workspace_grants.clear(),
        FactGroup::ServiceAccount => facts.service_account = None,
        FactGroup::Token => facts.token = None,
        FactGroup::KioskDevice => facts.kiosk_device = None,
    }
}

/// The facts with one group removed.
pub fn without(facts: &PrincipalFacts, group: FactGroup) -> PrincipalFacts {
    let mut copy = facts.clone();
    clear(&mut copy, group);
    copy
}

/// The facts with every group removed but one. The credential is a group too, so a
/// kept group is judged as a browser session would hold it.
pub fn only(facts: &PrincipalFacts, group: FactGroup) -> PrincipalFacts {
    let mut copy = facts.clone();
    for other in FactGroup::ALL.into_iter().filter(|g| *g != group) {
        clear(&mut copy, other);
    }
    copy
}

/// The answer, and the reason for it. See the module docs.
#[derive(Clone, Debug)]
pub struct Explanation {
    /// Exactly `allows(facts, action, resource)`.
    pub allowed: bool,
    pub action: Action,
    /// The ring's stable name, and one sentence on who it admits.
    pub ring: &'static str,
    pub admits: &'static str,
    /// An allow: groups whose removal alone turns it into a deny.
    pub necessary: Vec<FactGroup>,
    /// An allow: groups that allow when they are the only group kept.
    pub sufficient: Vec<FactGroup>,
    /// A deny: groups whose removal alone turns it into an allow.
    pub blocked_by: Vec<FactGroup>,
    /// Every group the person holds something in.
    pub holds: Vec<FactGroup>,
}

pub fn explain(facts: &PrincipalFacts, action: Action, resource: &Resource) -> Explanation {
    let allowed = allows(facts, action, resource);
    let holds = held(facts);
    let mut out = Explanation {
        allowed,
        action,
        ring: ring_name(action.ring()),
        admits: ring_admits(action.ring()),
        necessary: Vec::new(),
        sufficient: Vec::new(),
        blocked_by: Vec::new(),
        holds: holds.clone(),
    };
    for group in holds {
        if allowed {
            if !allows(&without(facts, group), action, resource) {
                out.necessary.push(group);
            }
            if allows(&only(facts, group), action, resource) {
                out.sufficient.push(group);
            }
        } else if allows(&without(facts, group), action, resource) {
            out.blocked_by.push(group);
        }
    }
    out
}

/// The ring's stable name. No wildcard: a new ring needs a name.
fn ring_name(ring: Ring) -> &'static str {
    // bca: suppress(cyclomatic) -- one arm per Ring, an exhaustive map the compiler checks
    match ring {
        Ring::Read => "read",
        Ring::MemberStrict => "member_strict",
        Ring::OrgAdmin => "org_admin",
        Ring::OrgAdminStrict => "org_admin_strict",
        Ring::OwnerOnly => "owner_only",
        Ring::WorkspaceAdmin => "workspace_admin",
        Ring::WorkspaceEdit => "workspace_edit",
        Ring::AppAccess => "app_access",
        Ring::WorkspaceData => "workspace_data",
        Ring::AppAdmin => "app_admin",
        Ring::AppGrant => "app_grant",
        Ring::OrgAdminOrCreator => "org_admin_or_creator",
        Ring::WorkspaceAdminStrict => "workspace_admin_strict",
        Ring::PartnerCap(_) => "partner_cap",
        Ring::StaffReach(_) => "staff_reach",
        Ring::StagingCheck(_) => "staging_check",
        Ring::ProductionCheck(_) => "production_check",
        Ring::PromoteOverride => "promote_override",
        Ring::Factory => "factory",
        Ring::CompileCheck => "compile_check",
        Ring::PlatformAny => "platform_any",
        Ring::PlatformCap(_) => "platform_cap",
        Ring::GlobalOwnerOnly => "global_owner_only",
        Ring::KioskDevice => "kiosk_device",
    }
}

/// One plain sentence per ring on who it admits, written from its arm in `allows()`.
/// No wildcard: a new ring needs a sentence.
fn ring_admits(ring: Ring) -> &'static str {
    // bca: suppress(cyclomatic) -- one arm per Ring, an exhaustive map the compiler checks
    match ring {
        Ring::Read => {
            "Any member of the org, or Oxy staff with tenant read access who are not members."
        }
        Ring::MemberStrict => {
            "A real member of the org. Staff and partners reaching in are not admitted."
        }
        Ring::OrgAdmin => {
            "An owner or admin of the org, an admin service account, a managing partner, or Oxy staff who are not members."
        }
        Ring::OrgAdminStrict => {
            "A real owner or admin of the org. Staff, partners and service accounts are not admitted."
        }
        Ring::OwnerOnly => {
            "An owner of the org, or Oxy staff who are not members and may manage org settings. Partners are not admitted."
        }
        Ring::WorkspaceAdmin => {
            "An owner or admin of the org, an admin set on the workspace, a managing partner, or Oxy staff who are not members."
        }
        Ring::WorkspaceEdit => {
            "Any member of the workspace's org above a viewer, a managing partner, or Oxy staff who are not members."
        }
        Ring::AppAccess => {
            "A member of the app's org (a restricted app also needs a grant on it), an org owner or admin, Oxy staff or a partner who may develop apps, or a frontline worker holding a grant."
        }
        Ring::WorkspaceData => {
            "A member of the workspace's org, Oxy staff or a partner who may develop apps, or a frontline worker with a grant on an app of the workspace."
        }
        Ring::AppAdmin => {
            "An owner or admin of the app's org, an admin granted on the app, or Oxy staff who may manage apps."
        }
        Ring::AppGrant => {
            "An owner or admin of the org, a partner who may manage apps, or Oxy staff who may manage apps."
        }
        Ring::OrgAdminOrCreator => {
            "An owner or admin of the org, whoever created the thing, a managing partner, or Oxy staff who are not members."
        }
        Ring::WorkspaceAdminStrict => {
            "A real owner or admin of the workspace. Staff and partners reaching in are not admitted."
        }
        Ring::PartnerCap(_) => {
            "The partner being acted as, when it holds the capability this action names over the client org."
        }
        Ring::StaffReach(_) => {
            "Oxy staff whose grant holds the capability this action names and reaches the org. Membership does not matter."
        }
        Ring::StagingCheck(_) => {
            "Oxy staff holding the check capability over the org, on an app's staging only."
        }
        Ring::ProductionCheck(_) => {
            "Oxy staff holding the check capability over the org, on an app's production only."
        }
        Ring::PromoteOverride => {
            "A real owner or admin of the app's org, or Oxy staff who are not members and may manage apps."
        }
        Ring::Factory => {
            "Oxy staff who may operate the platform over the org, an owner or admin of the org, or a member granted the Factory on this workspace."
        }
        Ring::CompileCheck => {
            "Someone who can use the Factory and edit the workspace, or the org's service account acting through a CI run token."
        }
        Ring::PlatformAny => "Anyone holding any Oxy staff standing.",
        Ring::PlatformCap(_) => {
            "Oxy staff whose grant holds the capability this action names. The grant's scope is not consulted at the door."
        }
        Ring::GlobalOwnerOnly => "The Global Owner of Oxy, and no one else.",
        Ring::KioskDevice => "A bound frontline device only. No person, token or staff standing.",
    }
}

#[cfg(test)]
#[path = "explain_tests.rs"]
mod tests;
