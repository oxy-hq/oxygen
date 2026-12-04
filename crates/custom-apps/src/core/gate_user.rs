//! **Who a custom-app request is**, as the gate admitted them: the user's row
//! and, for a key or token, the credential they presented, with the
//! [`RequestPrincipal`] authorization reads built from both (domain CA5).
//!
//! The gate authenticates through the kernel's
//! [`RequestAuthenticator`](contracts_authz::RequestAuthenticator) port, so it
//! never holds `oxy-auth`'s user: it reads the row, keeps it in the 60 s user
//! cache **without** the credential, and attaches the credential the request
//! arrived with afterwards ([`GateUser::new`]). The field names are the ones
//! `AuthenticatedUser` had, so a handler reading `ctx.user.id`, `.email`,
//! `.name`, `.picture` or `.credential` reads them unchanged.

use std::sync::Arc;

use contracts_authz::UserStatus;
use contracts_authz::{AuthzEnforcer, CredentialView, RequestAuthenticator, UserRow};
use oxy_authz::{CallerParts, Principal, RequestPrincipal};
use uuid::Uuid;

/// The signed-in user of a custom-app request.
#[derive(Clone, Debug)]
pub struct GateUser {
    pub id: Uuid,
    /// `None` for a frontline worker enrolled without a mailbox.
    pub email: Option<String>,
    pub name: String,
    pub picture: Option<String>,
    pub status: UserStatus,
    /// The key or token **this request** authenticated with; `None` for a
    /// session.
    pub credential: Option<CredentialView>,
    principal: RequestPrincipal,
}

impl GateUser {
    /// `row` with the credential the request arrived with: the caller parts
    /// are the credential's (`oxy_auth::credential_parts`) with the row's id
    /// and address, which is `oxy_auth::caller_parts` of the user with that
    /// credential attached (pinned by `oxy_auth`'s `caller_tests`).
    pub fn new(row: UserRow, credential: Option<CredentialView>) -> Self {
        let parts = CallerParts {
            user_id: row.id,
            email: row.email.clone().unwrap_or_default(),
            ..credential
                .as_ref()
                .map(|c| c.parts.clone())
                .unwrap_or_default()
        };
        // `AuthenticatedUser::label`'s rule: the address, else the name.
        let label = row.email.clone().unwrap_or_else(|| row.name.clone());
        let UserRow {
            id,
            email,
            name,
            picture,
            status,
        } = row;
        Self {
            id,
            email,
            name,
            picture,
            status,
            credential,
            principal: RequestPrincipal::new(parts, label),
        }
    }

    /// What authorization reads of this user and credential.
    pub fn principal(&self) -> &RequestPrincipal {
        &self.principal
    }

    /// A label for logs: the address, else the name. Never used to resolve a
    /// user.
    pub fn label(&self) -> &str {
        self.principal.label()
    }

    /// The caller this user is, enforced through `authz`.
    pub fn caller(&self, authz: Arc<dyn AuthzEnforcer>) -> contracts_authz::Caller {
        contracts_authz::Caller::from_parts(self.caller_parts(None), authz)
    }

    /// The token id, when the credential is a sandbox agent token.
    pub fn sandbox_agent_token(&self) -> Option<Uuid> {
        self.credential
            .as_ref()
            .filter(|c| c.is_sandbox_agent())
            .map(|c| c.token_id)
    }
}

impl Principal for GateUser {
    type Credential = std::convert::Infallible;

    fn user_id(&self) -> Uuid {
        self.id
    }

    fn label(&self) -> &str {
        self.principal.label()
    }

    fn caller_parts(&self, _credential: Option<&Self::Credential>) -> CallerParts {
        self.principal.parts().clone()
    }
}

/// What the gate authenticates through: the enforcer the caller is built
/// with, the authentication port, the hosts the request's app is named in
/// (an org subdomain's `Referer`), the platform database the gate and the
/// resolver read through, and the Sentry mark. All required; the surface
/// supplies them (`ServerAuthz`, `oxy_app_core::gate_authn::PlatformAuthenticator`,
/// this process's `HostsConfig`, `oxy_platform::ProcessPlatformDb` and
/// `oxy_telemetry::sentry_filter::mark_custom_app_surface`).
#[derive(Clone)]
pub struct GateAuth {
    pub authz: Arc<dyn AuthzEnforcer>,
    pub authn: Arc<dyn RequestAuthenticator>,
    pub hosts: Arc<oxy_shared::hosts::HostsConfig>,
    /// The platform database (domain CA10): what the gate and the resolver
    /// connect through, so this crate names no platform crate.
    pub platform: crate::PlatformDatabase,
    /// Tags this request's Sentry hub as a custom app's, called first in the
    /// gate (domain CA10): a plain `fn` the surface hands in, so this crate
    /// names no telemetry crate and no surface can forget the tag.
    pub mark_surface: fn(),
}
