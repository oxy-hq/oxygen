//! Why a publish was refused for want of access, said so the person reading
//! `oxyc`'s output can fix it.
//!
//! One `403` used to cover every path through `authorize_publish` with one
//! sentence: "has not granted Oxy access for workspace … (workspace settings →
//! Oxy access)". That named the switch for exactly one of them, staff locked
//! out of a workspace. A CI publish signed by GitHub OIDC is refused on the
//! org's **Partner app publishing** switch instead, so an owner who followed
//! the message turned on a setting the publish never reads, and the next run
//! failed the same way. Each refusal now names its own remedy.

use std::fmt;

use crate::custom_apps_publish_authz::PublishDenied;

/// What stopped a publish, as far as access goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccessRefusal {
    /// The org has not allowed publishing from outside it: a partner's, or the
    /// app's registered CI publisher. The org-level switch.
    PartnerPublishingOff,
    /// Staff, refused because the workspace turned Oxy staff access off.
    WorkspaceOxyAccessOff,
    /// A credential confined to apps (a CI publisher, an `app_publish` grant)
    /// whose apps do not include this one.
    CredentialForAnotherApp,
    /// A partner of the org, not assigned this client.
    PartnerNotAssigned,
    /// A partner assigned the client whose role lacks `manage_apps`.
    PartnerLacksManageApps,
    /// Not staff, not an owner or admin of the org, not a partner of it.
    NotAllowed,
}

impl fmt::Display for AccessRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::PartnerPublishingOff => {
                "the organization has not turned on Partner app publishing, which a partner's \
                 publish and the app's CI publisher both need: an owner or admin turns it on in \
                 Settings → Organization → General"
            }
            Self::WorkspaceOxyAccessOff => {
                "the workspace has turned off Oxy staff access: an owner turns it back on in the \
                 workspace's settings → Oxy access"
            }
            Self::CredentialForAnotherApp => {
                "this credential publishes only the apps it was issued for, and this app is not \
                 one of them"
            }
            Self::PartnerNotAssigned => {
                "you are a partner of this organization but not assigned to it: a partner admin \
                 assigns you"
            }
            Self::PartnerLacksManageApps => {
                "your partner role for this organization does not include managing apps"
            }
            Self::NotAllowed => {
                "only an owner or admin of the organization, or a partner it allows, can publish \
                 its apps"
            }
        })
    }
}

impl From<PublishDenied> for AccessRefusal {
    fn from(denied: PublishDenied) -> Self {
        match denied {
            PublishDenied::NotAuthorized => Self::NotAllowed,
            PublishDenied::NotAssignedToClient => Self::PartnerNotAssigned,
            PublishDenied::MissingManageApps => Self::PartnerLacksManageApps,
            PublishDenied::NoClientConsent => Self::PartnerPublishingOff,
            PublishDenied::StaffLockedOut => Self::WorkspaceOxyAccessOff,
        }
    }
}

/// The refusal for the app's registered CI publisher (a GitHub OIDC machine
/// token): the wrong app outranks the switch, since turning the switch on
/// would not let it publish an app it was not registered for.
pub fn for_ci_publisher(right_app: bool, consent: bool) -> Option<AccessRefusal> {
    match (right_app, consent) {
        (false, _) => Some(AccessRefusal::CredentialForAnotherApp),
        (true, false) => Some(AccessRefusal::PartnerPublishingOff),
        (true, true) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The case that sent an owner to the wrong setting: a CI publish for the
    /// right app, refused on consent, must name Partner app publishing and not
    /// the workspace's Oxy access.
    #[test]
    fn a_ci_publisher_refused_on_consent_names_partner_app_publishing() {
        let why = for_ci_publisher(true, false).expect("refused");
        let said = why.to_string();
        assert!(said.contains("Partner app publishing"), "{said}");
        assert!(said.contains("Settings → Organization → General"), "{said}");
        assert!(!said.contains("Oxy access"), "{said}");
    }

    #[test]
    fn a_ci_publisher_for_another_app_is_told_so_whatever_the_switch() {
        assert_eq!(
            for_ci_publisher(false, true),
            Some(AccessRefusal::CredentialForAnotherApp)
        );
        assert_eq!(
            for_ci_publisher(false, false),
            Some(AccessRefusal::CredentialForAnotherApp)
        );
        assert_eq!(for_ci_publisher(true, true), None);
    }

    #[test]
    fn every_decision_refusal_maps_to_its_own_remedy() {
        let cases = [
            (PublishDenied::NotAuthorized, AccessRefusal::NotAllowed),
            (
                PublishDenied::NotAssignedToClient,
                AccessRefusal::PartnerNotAssigned,
            ),
            (
                PublishDenied::MissingManageApps,
                AccessRefusal::PartnerLacksManageApps,
            ),
            (
                PublishDenied::NoClientConsent,
                AccessRefusal::PartnerPublishingOff,
            ),
            (
                PublishDenied::StaffLockedOut,
                AccessRefusal::WorkspaceOxyAccessOff,
            ),
        ];
        for (denied, want) in cases {
            assert_eq!(AccessRefusal::from(denied), want, "{denied:?}");
        }
    }

    /// Only staff locked out of a workspace is sent to the workspace's Oxy
    /// access setting.
    #[test]
    fn only_a_locked_out_workspace_names_oxy_access() {
        let all = [
            AccessRefusal::PartnerPublishingOff,
            AccessRefusal::WorkspaceOxyAccessOff,
            AccessRefusal::CredentialForAnotherApp,
            AccessRefusal::PartnerNotAssigned,
            AccessRefusal::PartnerLacksManageApps,
            AccessRefusal::NotAllowed,
        ];
        for why in all {
            let names_it = why.to_string().contains("Oxy access");
            assert_eq!(
                names_it,
                why == AccessRefusal::WorkspaceOxyAccessOff,
                "{why:?}"
            );
        }
    }
}
