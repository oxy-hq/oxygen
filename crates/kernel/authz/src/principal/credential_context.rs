//! The request marker: the credential an authenticated request carries.
//!
//! Moved here from `oxy_authn::token::credential` (Q1 P5). Admitting a stored
//! token row into one stays in `oxy-authn` (`token::admission`), with the row
//! helpers (`AccountLink::of`, `row_is_legacy`) and the presented-format
//! mapping (`presented_as`, `expected_for`), which need `TokenFormat`.

use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::{
    AccountStanding, AppPublishGrant, AppReach, AppSandboxGrant, PlatformStanding,
    SandboxAgentReach, SandboxApp, StoredKind, TokenGrant, TokenReach,
};

/// Request-extension marker: this request authenticated with an API token or
/// key, not a browser session. Sits next to the unchanged
/// `AuthenticatedUser`, so no existing handler changes.
///
/// Its presence is what a session-only route refuses, and what later phases
/// narrow by. It never carries the token itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CredentialContext {
    /// `api_tokens.id`. For a legacy key this equals its `api_keys.id`.
    pub token_id: Uuid,
    pub kind: StoredKind,
    pub principal_user_id: Uuid,
    pub all_access: bool,
    pub platform: bool,
    pub partner: bool,
    /// For audit metadata (design §3.7): the name and the non-secret prefix.
    pub name: String,
    pub display_prefix: String,
    /// The live workspace grants of a token with `all_access = false`. Empty
    /// for an all-access token.
    pub grants: Vec<TokenGrant>,
    /// The live `app_publish` grants of a token with `all_access = false`.
    /// Empty for an all-access token.
    pub app_publish: Vec<AppPublishGrant>,
    /// The apps a **sandbox agent token** is granted: its live `app_sandbox`
    /// grants whose app still exists in the org the grant names. Empty for
    /// every other kind. For this kind [`Self::grants`] holds one workspace
    /// grant per app here, on the workspace the app is published from now
    /// (`place_sandbox_apps`).
    pub app_sandbox: Vec<AppSandboxGrant>,
    /// Orgs this token reaches nothing in: ones that ended its reach (a
    /// revoked org-wide grant), and — added by the store after admission —
    /// ones whose token policy it violates (`oxy_authn::token::policy`).
    pub blocked_orgs: Vec<Uuid>,
    /// Set for a token that acts as a service account (`service_account` or
    /// `ci`): the account's standing, read from its row when the request
    /// authenticated — never from the cache.
    pub service_account: Option<AccountStanding>,
    /// When the credential expires; `None` for never. What the
    /// `X-Oxy-Token-Expiration` response header reports.
    pub expires_at: Option<DateTime<Utc>>,
    /// Set for an **app's** credential ([`StoredKind::App`]): the app and the
    /// actions an org admin approved for it, read from their live rows for the
    /// one host op it is built for. `None` for every other kind.
    pub app_access: Option<AppReach>,
    /// Set for a configured **service** ([`StoredKind::Service`], `oxysvc_`):
    /// the platform standing its entry holds, copied from the process's
    /// service registry once, when the request authenticated
    /// (`oxy_authn::token::service::ServiceToken::credential`). `None` for every
    /// other kind. It rides here so the caller projection ([`crate::caller_parts`])
    /// reads no process global.
    ///
    /// **Private**: a `CredentialContext` can't be written as a struct literal
    /// outside this module. Everything else builds one from
    /// [`CredentialFields`], which has no standing to give; only
    /// [`Self::with_service_standing`] attaches one, and a guard pins its one
    /// caller (`crates/tooling/guards`, `caller_has_pinned_constructors`). Read it with
    /// [`Self::service_standing`].
    service_standing: Option<PlatformStanding>,
}

/// Every field of a [`CredentialContext`] but the service standing: how one
/// is built. `CredentialContext::from(CredentialFields { .. })` carries no
/// standing, whoever builds it; the fields mean what they mean there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CredentialFields {
    /// `api_tokens.id`. For a legacy key this equals its `api_keys.id`.
    pub token_id: Uuid,
    pub kind: StoredKind,
    pub principal_user_id: Uuid,
    pub all_access: bool,
    pub platform: bool,
    pub partner: bool,
    /// For audit metadata (design §3.7): the name and the non-secret prefix.
    pub name: String,
    pub display_prefix: String,
    /// The live workspace grants of a token with `all_access = false`. Empty
    /// for an all-access token.
    pub grants: Vec<TokenGrant>,
    /// The live `app_publish` grants of a token with `all_access = false`.
    /// Empty for an all-access token.
    pub app_publish: Vec<AppPublishGrant>,
    /// The apps a **sandbox agent token** is granted: its live `app_sandbox`
    /// grants whose app still exists in the org the grant names. Empty for
    /// every other kind. For this kind [`Self::grants`] holds one workspace
    /// grant per app here, on the workspace the app is published from now
    /// (`place_sandbox_apps`).
    pub app_sandbox: Vec<AppSandboxGrant>,
    /// Orgs this token reaches nothing in: ones that ended its reach (a
    /// revoked org-wide grant), and — added by the store after admission —
    /// ones whose token policy it violates (`oxy_authn::token::policy`).
    pub blocked_orgs: Vec<Uuid>,
    /// Set for a token that acts as a service account (`service_account` or
    /// `ci`): the account's standing, read from its row when the request
    /// authenticated — never from the cache.
    pub service_account: Option<AccountStanding>,
    /// When the credential expires; `None` for never. What the
    /// `X-Oxy-Token-Expiration` response header reports.
    pub expires_at: Option<DateTime<Utc>>,
    /// Set for an **app's** credential ([`StoredKind::App`]): the app and the
    /// actions an org admin approved for it, read from their live rows for the
    /// one host op it is built for. `None` for every other kind.
    pub app_access: Option<AppReach>,
}

impl From<CredentialFields> for CredentialContext {
    fn from(fields: CredentialFields) -> Self {
        let CredentialFields {
            token_id,
            kind,
            principal_user_id,
            all_access,
            platform,
            partner,
            name,
            display_prefix,
            grants,
            app_publish,
            app_sandbox,
            blocked_orgs,
            service_account,
            expires_at,
            app_access,
        } = fields;
        Self {
            token_id,
            kind,
            principal_user_id,
            all_access,
            platform,
            partner,
            name,
            display_prefix,
            grants,
            app_publish,
            app_sandbox,
            blocked_orgs,
            service_account,
            expires_at,
            app_access,
            service_standing: None,
        }
    }
}

impl CredentialContext {
    /// A configured service's platform standing: `Some` only on the
    /// credential `oxy_authn::token::service::ServiceToken::credential` built.
    pub fn service_standing(&self) -> Option<PlatformStanding> {
        self.service_standing.clone()
    }

    /// This credential, carrying `standing`.
    ///
    /// **A door, not a convenience.** A standing attached here is what the
    /// caller projection hands authorization as a configured service's
    /// platform standing, so a credential given an invented one holds whatever
    /// it claims. It is public only because its one honest caller, the
    /// service-token path (`oxy_authn::token::service`), is another crate; it
    /// was crate-visible while this type lived there (Q1 P4a), and the move to
    /// the kernel (Q1 P5) traded that compile-time seal for a guard:
    /// `caller_has_pinned_constructors` in `crates/tooling/guards` pins the set of files
    /// that call it to that one.
    pub fn with_service_standing(mut self, standing: PlatformStanding) -> Self {
        self.service_standing = Some(standing);
        self
    }

    /// What this credential narrows its bearer to.
    ///
    /// Always `Some`. It used to be `None` for a legacy key, the one credential
    /// that narrowed nothing and decided exactly as a browser session did;
    /// legacy keys are gone and admission refuses their rows, so every
    /// credential that gets this far narrows something.
    pub fn reach(&self) -> Option<TokenReach> {
        // A service account is grant-bound and holds no standing, whatever its
        // row says: admission refuses a row that claims otherwise, and this
        // does not rely on it having done so.
        let account = self.is_service_account();
        // A sandbox agent token is never all-access and carries no partner
        // standing, by the same rule: admission refuses a row that claims
        // either, and this does not rely on it having done so. It always
        // carries the sandbox fact — with no app, when it has no live grant —
        // so nothing about it is ever decided as a plain grant-bound token.
        let sandbox = self.is_sandbox_agent();
        Some(TokenReach {
            all_access: self.all_access && !account && !sandbox,
            platform: self.platform && !account,
            partner: self.partner && !account && !sandbox,
            grants: self.grants.clone(),
            blocked_orgs: self.blocked_orgs.clone(),
            sandbox_agent: sandbox.then(|| SandboxAgentReach {
                token_id: self.token_id,
                apps: self
                    .app_sandbox
                    .iter()
                    .map(|g| SandboxApp {
                        app_id: g.app_id,
                        org_id: g.org_id,
                        staging: g.staging,
                    })
                    .collect(),
            }),
            // An app's credential always carries the app fact, empty when no
            // approval was read, so it is never decided as a plain grant-bound
            // account token. No other kind carries one, whatever the field holds.
            app: (self.kind == StoredKind::App).then(|| {
                self.app_access.clone().unwrap_or(AppReach {
                    app_id: Uuid::nil(),
                    grants: Vec::new(),
                })
            }),
            // A CI run token, and only that kind: the one fact the compile check's
            // account term reads (`oxy_authz::Action::CompileCheck`). The account's
            // own `oxy_sat_` token is not one.
            ci_run: self.kind == StoredKind::Ci,
        })
    }

    /// Whether the credential is an app's own ([`StoredKind::App`]).
    pub fn is_app(&self) -> bool {
        self.kind == StoredKind::App
    }

    /// Whether the credential is a sandbox agent token (`oxy_sbx_`): its
    /// minter, confined to the sandbox loop on the apps it names.
    pub fn is_sandbox_agent(&self) -> bool {
        self.kind == StoredKind::SandboxAgent
    }

    /// Whether an `app_sandbox` grant names this app.
    pub fn sandboxes_app(&self, app_id: Uuid) -> bool {
        self.app_sandbox.iter().any(|g| g.app_id == app_id)
    }

    /// Whether the token was granted this app's staging as well as its
    /// sandboxes: an `app_staging` grant beside the `app_sandbox` one.
    pub fn stages_app(&self, app_id: Uuid) -> bool {
        self.app_sandbox
            .iter()
            .any(|g| g.app_id == app_id && g.staging)
    }

    /// Whether the token was granted staging of any app. What a check made
    /// before the app is known reads (`custom_apps_sandbox_publish::PublishCredential::of`).
    pub fn stages_any_app(&self) -> bool {
        self.app_sandbox.iter().any(|g| g.staging)
    }

    /// Whether the credential is a configured service (`oxysvc_`,
    /// `oxy_authn::token::service`): no stored row, so nothing to count usage against.
    pub fn is_service(&self) -> bool {
        self.kind == StoredKind::Service
    }

    /// Whether the credential acts as an org's service account rather than as
    /// a person: an account's own token, or one a trust policy minted for it.
    pub fn is_service_account(&self) -> bool {
        self.kind.acts_as_account()
    }

    /// Whether the credential holds any `app_publish` grant. One that does is
    /// confined, on the custom-apps surface, to the apps it names.
    pub fn holds_app_publish(&self) -> bool {
        !self.app_publish.is_empty()
    }

    /// Whether an `app_publish` grant names this app.
    pub fn publishes_app(&self, app_id: Uuid) -> bool {
        self.app_publish.iter().any(|g| g.app_id == app_id)
    }
}
