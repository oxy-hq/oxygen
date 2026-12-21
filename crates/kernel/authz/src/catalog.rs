//! What the model says about itself, for a console to show: each role, each
//! capability, and what kind of thing each action is asked of.
//!
//! Static data read off the model's own enums, so a page that lists it cannot
//! drift from the code that decides. The wording is the one copy a screen shows.

use super::{Action, Cap, PlatformRole};

/// What an [`Action`] is asked of: the kind of resource its call sites build.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum TargetKind {
    /// Oxy itself, the platform singleton.
    Platform,
    Org,
    Workspace,
    App,
    /// A resource the console cannot name by one id: a partner, a git namespace.
    Other,
}

impl TargetKind {
    pub fn as_str(self) -> &'static str {
        match self {
            TargetKind::Platform => "platform",
            TargetKind::Org => "org",
            TargetKind::Workspace => "workspace",
            TargetKind::App => "app",
            TargetKind::Other => "other",
        }
    }

    pub fn from_id(id: &str) -> Option<TargetKind> {
        [
            TargetKind::Platform,
            TargetKind::Org,
            TargetKind::Workspace,
            TargetKind::App,
            TargetKind::Other,
        ]
        .into_iter()
        .find(|kind| kind.as_str() == id)
    }
}

impl Action {
    /// The stable id (the one in the `authz` tracing output).
    pub fn id(self) -> &'static str {
        self.as_str()
    }

    /// Parse an id back. `None` for an unknown one.
    pub fn from_id(id: &str) -> Option<Action> {
        Action::ALL.into_iter().find(|a| a.as_str() == id)
    }

    /// The kind of resource the action is asked of. No wildcard: a new action
    /// must say.
    pub fn target(self) -> TargetKind {
        match self {
            Action::OrgRead
            | Action::MemberInvite
            | Action::MemberSetRole
            | Action::MemberRemove
            | Action::ManageLocations
            | Action::ManageOrgRoles
            | Action::ManageDocuments
            | Action::ManageAssignments
            | Action::FrontlineDeviceManage
            | Action::ServiceAccountManage
            | Action::TokenInventoryView
            | Action::TokenGrantRevoke
            | Action::TokenPolicyManage
            | Action::OrgBilling
            | Action::OrgOwnerManage
            | Action::OrgReadStrict
            | Action::WorkspaceProvision => TargetKind::Org,
            Action::WorkspaceManage
            | Action::WorkspaceEdit
            | Action::SourceUploadReport
            | Action::ExperimentPrice
            | Action::ExperimentAuthor
            | Action::ExperimentRegister
            | Action::ExperimentApplyWriteBack
            | Action::ExperimentAbort
            | Action::WorkspaceDataAccess
            | Action::WorkspaceRename
            | Action::WorkspaceOxyAccess
            | Action::WorkspacePreview
            | Action::SecretCopy
            | Action::FactoryUse
            | Action::CompileCheck
            | Action::AirdynamicRead
            | Action::AirdynamicRecord
            | Action::AirdynamicRescore => TargetKind::Workspace,
            Action::AppAccess
            | Action::AppCall
            | Action::AppAdmin
            | Action::AppAccessManage
            | Action::AppNonProduction
            | Action::AppEventsManage
            | Action::AppCheck
            | Action::AppCheckProduction
            | Action::AppPromoteOverride
            | Action::KioskDeviceCall => TargetKind::App,
            Action::NamespaceDelete
            | Action::PartnerManageMembers
            | Action::PartnerManageApps
            | Action::PartnerDevelopApps
            | Action::PartnerViewAudit
            | Action::PartnerManageBilling
            | Action::PartnerManageSecrets
            | Action::PartnerCreateOrgs
            | Action::PartnerManageOrgSettings
            | Action::PartnerManageOltp => TargetKind::Other,
            Action::PlatformOltp
            | Action::PlatformAirhouse
            | Action::PlatformOps
            | Action::PlatformApps
            | Action::PlatformExplorer
            | Action::PlatformAudit
            | Action::PlatformOrgs
            | Action::PlatformOrgCreate
            | Action::PlatformUsers
            | Action::PlatformPartners
            | Action::PlatformOperate
            | Action::PlatformGrants
            | Action::PlatformOwnerOnly => TargetKind::Platform,
        }
    }
}

impl PlatformRole {
    pub fn label(self) -> &'static str {
        match self {
            PlatformRole::GlobalAdmin => "Global Admin",
            PlatformRole::AppOperator => "App Operator",
            PlatformRole::AppChecker => "App Checker",
        }
    }

    pub fn summary(self) -> &'static str {
        match self {
            PlatformRole::GlobalAdmin => {
                "Oxy operations: every capability except platform billing, over the orgs the grant reaches."
            }
            PlatformRole::AppOperator => "Ships and develops custom apps, and nothing else.",
            PlatformRole::AppChecker => {
                "Runs the promote checks: reads an app's staging and production, read-only. A service's standing, never a person's."
            }
        }
    }
}

impl Cap {
    pub fn label(self) -> &'static str {
        match self {
            Cap::ManageMembers => "Manage members",
            Cap::ManageApps => "Manage apps",
            Cap::DevelopApps => "Develop apps",
            Cap::ViewAudit => "View audit log",
            Cap::ManageBilling => "Manage billing",
            Cap::ManageSecrets => "Manage secrets",
            Cap::CreateOrgs => "Create orgs",
            Cap::ManageOrgSettings => "Manage org settings",
            Cap::ViewTenants => "View tenants",
            Cap::ManagePartners => "Manage partners",
            Cap::OperatePlatform => "Operate platform",
            Cap::ManagePlatformGrants => "Manage platform grants",
            Cap::CheckApps => "Check apps",
        }
    }

    pub fn summary(self) -> &'static str {
        match self {
            Cap::ManageMembers => "Invite, re-role and remove org members.",
            Cap::ManageApps => {
                "Custom-app lifecycle: create, publish, roll back, delete, and decide who may open one."
            }
            Cap::DevelopApps => {
                "Read a custom app's data plane: live queries and the app's own data."
            }
            Cap::ViewAudit => "Read the audit log.",
            Cap::ManageBilling => {
                "Billing. For a partner only: platform billing belongs to the Global Owner."
            }
            Cap::ManageSecrets => "Manage secrets.",
            Cap::CreateOrgs => "Create a tenant org.",
            Cap::ManageOrgSettings => {
                "Org settings and workspaces, including org deletion and ownership transfer."
            }
            Cap::ViewTenants => "Read-only reach into a tenant the person is not a member of.",
            Cap::ManagePartners => "Administer the partner registry.",
            Cap::OperatePlatform => {
                "Oxy's own machinery: worker fleet, compiles, routing, metrics and health."
            }
            Cap::ManagePlatformGrants => {
                "Issue, re-role and revoke other people's staff standing, never at or above the holder's own."
            }
            Cap::CheckApps => {
                "Read a custom app's staging and production and record what its checks found."
            }
        }
    }

    /// Whether a partner may hold it: the first eight, one to one with the
    /// partner ceiling. No wildcard, so a new capability must say.
    pub fn partner_grantable(self) -> bool {
        match self {
            Cap::ManageMembers
            | Cap::ManageApps
            | Cap::DevelopApps
            | Cap::ViewAudit
            | Cap::ManageBilling
            | Cap::ManageSecrets
            | Cap::CreateOrgs
            | Cap::ManageOrgSettings => true,
            Cap::ViewTenants
            | Cap::ManagePartners
            | Cap::OperatePlatform
            | Cap::ManagePlatformGrants
            | Cap::CheckApps => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;
    use crate::Ring;

    #[test]
    fn every_id_is_unique() {
        let roles: HashSet<_> = PlatformRole::ALL.iter().map(|r| r.as_str()).collect();
        assert_eq!(roles.len(), PlatformRole::ALL.len());
        let caps: HashSet<_> = Cap::ALL.iter().map(|c| c.as_str()).collect();
        assert_eq!(caps.len(), Cap::ALL.len());
        let actions: HashSet<_> = Action::ALL.iter().map(|a| a.id()).collect();
        assert_eq!(actions.len(), Action::ALL.len());
    }

    #[test]
    fn every_role_cap_is_in_the_vocabulary() {
        for role in PlatformRole::ALL {
            for cap in role.caps() {
                assert!(Cap::ALL.contains(&cap), "{role:?} holds {cap:?}");
            }
        }
    }

    #[test]
    fn every_role_and_cap_has_words() {
        for role in PlatformRole::ALL {
            assert!(!role.label().is_empty() && role.summary().ends_with('.'));
        }
        for cap in Cap::ALL {
            assert!(!cap.label().is_empty() && cap.summary().ends_with('.'));
        }
    }

    #[test]
    fn partner_capabilities_are_the_first_eight() {
        let partner: Vec<_> = Cap::ALL.iter().filter(|c| c.partner_grantable()).collect();
        assert_eq!(partner, Cap::ALL.iter().take(8).collect::<Vec<_>>());
    }

    #[test]
    fn action_ids_round_trip() {
        for action in Action::ALL {
            assert_eq!(Action::from_id(action.id()), Some(action));
        }
        assert_eq!(Action::from_id("no_such_action"), None);
    }

    #[test]
    fn the_target_agrees_with_the_ring() {
        for action in Action::ALL {
            let platform_ring = matches!(
                action.ring(),
                Ring::PlatformAny | Ring::PlatformCap(_) | Ring::GlobalOwnerOnly
            );
            assert_eq!(
                action.target() == TargetKind::Platform,
                platform_ring,
                "{action:?}"
            );
            if matches!(action.ring(), Ring::PartnerCap(_)) {
                assert_eq!(action.target(), TargetKind::Other, "{action:?}");
            }
        }
    }
}
