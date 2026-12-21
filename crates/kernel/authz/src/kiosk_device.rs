//! A bound frontline **device** as a principal: a store till calling a custom
//! app's function with its own short-lived device token, nobody signed in.
//!
//! # Why a principal of its own
//!
//! A device is not a person, a token on a person, a service account or the
//! platform, and none of their standings fits it: a person's would make a till
//! an org member (Airhouse settings, member lists, every app of the org), a
//! service account's would make it one too, and the system's is the org
//! owner's. So it is decided here, from one fact — which device, of which org,
//! granted which apps — and **never** through [`crate::PrincipalFacts`]: the
//! ring of [`Action::KioskDeviceCall`] admits no fact a person can hold, and
//! [`KioskDeviceReach::allows`] refuses every other action. The two together are
//! what keeps a device off every other surface by construction, not by each
//! route remembering it exists.
//!
//! # What the shipped check is
//!
//! The gate (`oxy_custom_apps::device`) admits a device only when its row is
//! bound and unrevoked, the token was minted from its current secret, the app
//! is of its org, and an org admin granted it the app
//! (`org_kiosk_device_apps`). That is `existing_allow`; this is the model it is
//! differenced against, and enforcement is `existing_allow && allows(..)`.

use uuid::Uuid;

use crate::{Action, Resource, ResourceKind};

/// What a device may reach: itself, its org, and the apps an org admin
/// granted it. Loaded per request from the device's row and its grants, never
/// cached, so a revoke or a removed grant holds on the next call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KioskDeviceReach {
    pub device_id: Uuid,
    pub org_id: Uuid,
    pub apps: Vec<Uuid>,
}

impl KioskDeviceReach {
    /// Whether this device may take `action` on `resource`.
    ///
    /// One action, on one kind of resource: [`Action::KioskDeviceCall`] on an
    /// **app** of the device's own org that it was granted, at production (a
    /// resource naming no environment, or [`crate::EnvFacet::Production`]).
    /// Every other action is refused, listed by name with no wildcard, so a new
    /// action fails to compile here until someone decides it — and the answer
    /// to write is `false`.
    pub fn allows(&self, action: Action, resource: &Resource) -> bool {
        match action {
            Action::KioskDeviceCall => {
                resource.kind == ResourceKind::App
                    && resource.org_id == self.org_id
                    && self.apps.contains(&resource.id)
                    && matches!(
                        resource.environment,
                        None | Some(crate::EnvFacet::Production)
                    )
            }
            Action::OrgRead
            | Action::ManageLocations
            | Action::ManageOrgRoles
            | Action::ManageDocuments
            | Action::ManageAssignments
            | Action::FrontlineDeviceManage
            | Action::ServiceAccountManage
            | Action::TokenInventoryView
            | Action::TokenGrantRevoke
            | Action::TokenPolicyManage
            | Action::MemberInvite
            | Action::MemberSetRole
            | Action::MemberRemove
            | Action::OrgBilling
            | Action::OrgOwnerManage
            | Action::OrgReadStrict
            | Action::WorkspaceManage
            | Action::WorkspaceEdit
            | Action::SourceUploadReport
            | Action::ExperimentPrice
            | Action::ExperimentAuthor
            | Action::ExperimentRegister
            | Action::ExperimentApplyWriteBack
            | Action::ExperimentAbort
            | Action::AirdynamicRead
            | Action::AirdynamicRecord
            | Action::AirdynamicRescore
            | Action::AppAccess
            | Action::AppCall
            | Action::WorkspaceDataAccess
            | Action::AppAdmin
            | Action::AppAccessManage
            | Action::AppNonProduction
            | Action::AppEventsManage
            | Action::AppCheck
            | Action::AppCheckProduction
            | Action::AppPromoteOverride
            | Action::WorkspaceRename
            | Action::NamespaceDelete
            | Action::WorkspaceOxyAccess
            | Action::WorkspacePreview
            | Action::WorkspaceProvision
            | Action::SecretCopy
            | Action::FactoryUse
            | Action::CompileCheck
            | Action::PartnerManageMembers
            | Action::PartnerManageApps
            | Action::PartnerDevelopApps
            | Action::PartnerViewAudit
            | Action::PartnerManageBilling
            | Action::PartnerManageSecrets
            | Action::PartnerCreateOrgs
            | Action::PartnerManageOrgSettings
            | Action::PartnerManageOltp
            | Action::PlatformOltp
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
            | Action::PlatformOwnerOnly => false,
        }
    }
}

#[cfg(test)]
#[path = "kiosk_device_tests.rs"]
mod tests;
