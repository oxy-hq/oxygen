//! **Authentication, as a domain asks for it**: a driven port in the kernel,
//! implemented by `oxy-auth` (T1) directly, so a domain that authenticates a
//! request itself (the custom-app gate) names no authentication crate
//! (domain CA5, DOMAIN-DESIGN §20.6).
//!
//! The port hands back only what authorization is built from: the request's
//! [`Identity`], and for a key or token its id and the [`CallerParts`] the
//! credential projects to (`oxy_auth::credential_parts`), with the user's two
//! fields left for the domain to fill once it has read the user
//! (`oxy_auth::with_user`). No role, flag or standing is decided here: the
//! domain builds a [`crate::Caller`] from the parts, and `oxy-authz` answers.

use crate::roles::UserStatus;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use oxy_authz::{CallerParts, Identity, SandboxAgent};
use uuid::Uuid;

/// What authenticating a request found.
#[derive(Clone, Debug)]
pub struct Authenticated {
    pub identity: Identity,
    /// The key or token the request presented; `None` for a session.
    pub credential: Option<CredentialView>,
}

/// A presented credential, as authorization reads it.
#[derive(Clone, Debug)]
pub struct CredentialView {
    /// `api_tokens.id`.
    pub token_id: Uuid,
    /// Everything the credential contributes to its caller; `user_id` and
    /// `email` are empty until the domain fills them in.
    pub parts: CallerParts,
}

impl CredentialView {
    /// Whether the credential is a sandbox agent token: the reach it carries
    /// says so, exactly as `CredentialContext::is_sandbox_agent` does.
    pub fn is_sandbox_agent(&self) -> bool {
        self.parts
            .token
            .as_ref()
            .is_some_and(|token| token.reach.sandbox_agent.is_some())
    }
}

/// The `users` row a credential names, without the credential.
#[derive(Clone, Debug)]
pub struct UserRow {
    pub id: Uuid,
    /// `None` for a frontline worker enrolled without a mailbox.
    pub email: Option<String>,
    pub name: String,
    pub picture: Option<String>,
    pub status: UserStatus,
}

/// Why a request did not authenticate: the authenticator's message, for the
/// operator's log line ("no cookie" vs "stale JWT").
#[derive(Clone, Debug)]
pub struct AuthRefused(pub String);

/// Why a user could not be read, classified as the gate's failure codes are:
/// the database could not be reached, or a query failed. Each carries the
/// underlying error's text for the log.
#[derive(Clone, Debug, thiserror::Error)]
pub enum UserLookupError {
    #[error("{0}")]
    Unreachable(String),
    #[error("{0}")]
    Query(String),
}

/// Authenticates a request's headers and reads the user a credential names.
#[async_trait]
pub trait RequestAuthenticator: Send + Sync {
    /// The session cookie or bearer token on `headers`, before any database
    /// read of the app. `sandbox_agent` is this entry point's answer to a
    /// sandbox agent token.
    async fn authenticate(
        &self,
        headers: &http::HeaderMap,
        sandbox_agent: SandboxAgent,
    ) -> Result<Authenticated, AuthRefused>;

    /// The user `identity` names, and whether that user may be let in: an
    /// account that is not active (a deleted user whose session or token is
    /// still live) is [`UserLookup::NotActive`], refused as `/api`'s
    /// `auth_middleware` refuses it, never handed back as a row to admit.
    async fn user_by_identity(&self, identity: &Identity) -> Result<UserLookup, UserLookupError>;
}

/// What reading the user a credential names found.
///
/// Three outcomes, not an `Option` of a row that carries its status: the row
/// used to come back with `status` set and the custom-app gate never read it,
/// so a deleted user's live session was admitted there while `/api` refused
/// it. A caller now cannot reach a row without having handled the account
/// that is not active.
#[derive(Clone, Debug)]
pub enum UserLookup {
    /// An active user: the only row a door may admit.
    Active(UserRow),
    /// The credential names nobody (a dangling token, a user id with no row).
    Nobody,
    /// The user exists and is not active. `/api` answers this `403`; the
    /// implementation has logged the refusal, with `/api`'s reason.
    NotActive { user_id: Uuid, status: UserStatus },
}

/// The facts of a credential's own grants a domain reads after authentication.
#[async_trait]
pub trait TokenFacts: Send + Sync {
    /// When the token was granted `app_id`'s staging (its earliest live
    /// `app_staging` grant); `None` for a token that holds none.
    ///
    /// The implementation opens the platform database itself (domain T0-c1);
    /// a failed open or read is [`crate::AuthzError::Unavailable`].
    async fn staging_since(
        &self,
        token_id: Uuid,
        app_id: Uuid,
    ) -> Result<Option<DateTime<Utc>>, crate::AuthzError>;
}
