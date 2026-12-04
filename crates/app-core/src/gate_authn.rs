//! The kernel's authentication ports (`contracts_authz::{RequestAuthenticator,
//! TokenFacts}`) over `oxy-auth`: the one implementation of each, which a
//! surface hands a domain that authenticates a request itself (the custom-app
//! gate, domain CA5). Here, not in `oxy-auth`, because every surface names this
//! crate and none may name a sibling, and because `oxy-auth` naming the
//! contract would lengthen the dependency chain past the depth ratchet.
//!
//! What crosses the port is the projection authorization is built from, never
//! this crate's user or credential: the identity, the credential's id and its
//! [`credential_parts`], and the user's row. The domain attaches the credential
//! to the row it read (and cached) and fills the user's fields in, which is
//! `oxy_auth::caller_parts` of that user with the credential attached
//! (`oxy_auth`'s `caller_tests`).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use contracts_authz::{
    AuthRefused, Authenticated, AuthzError, CredentialView, RequestAuthenticator, TokenFacts,
    UserLookupError, UserRow,
};
use entity::platform_db::InstalledPlatformDb;
use oxy_authz::{Identity, SandboxAgent};
use oxy_shared::errors::OxyError;
use uuid::Uuid;

use oxy_auth::authenticator::Authenticator;
use oxy_auth::built_in::BuiltInAuthenticator;
use oxy_auth::credential_parts;
use oxy_auth::ports::AuthPlatform;
use oxy_auth::user::UserService;

/// Authenticates through [`BuiltInAuthenticator`] on `platform`, and reads
/// users through [`UserService::find_user_by_identity`].
#[derive(Clone)]
pub struct PlatformAuthenticator {
    platform: AuthPlatform,
}

impl PlatformAuthenticator {
    pub fn new(platform: AuthPlatform) -> Self {
        Self { platform }
    }
}

/// The authenticator over `platform`, as every surface's gate is handed it.
/// Production passes this process's platform database and master key
/// (`AuthPlatform::new(oxy_platform::ProcessPlatformDb)`); the caller builds it,
/// so this crate names no platform adapter (domain S2-f).
pub fn request_authenticator(platform: AuthPlatform) -> std::sync::Arc<dyn RequestAuthenticator> {
    std::sync::Arc::new(PlatformAuthenticator::new(platform))
}

#[async_trait]
impl RequestAuthenticator for PlatformAuthenticator {
    async fn authenticate(
        &self,
        headers: &axum::http::HeaderMap,
        sandbox_agent: SandboxAgent,
    ) -> Result<Authenticated, AuthRefused> {
        let (identity, credential) =
            BuiltInAuthenticator::new(sandbox_agent, self.platform.clone())
                .authenticate_with_credential(headers)
                .await
                .map_err(|e| AuthRefused(e.to_string()))?;
        Ok(Authenticated {
            identity,
            credential: credential.map(|c| CredentialView {
                token_id: c.token_id,
                parts: credential_parts(&c),
            }),
        })
    }

    async fn user_by_identity(
        &self,
        identity: &Identity,
    ) -> Result<Option<UserRow>, UserLookupError> {
        let user = UserService::find_user_by_identity(self.platform.clone(), identity)
            .await
            .map_err(|e| lookup_error(&e))?;
        Ok(user.map(|user| UserRow {
            id: user.id,
            email: user.email,
            name: user.name,
            picture: user.picture,
            status: match user.status {
                entity::users::UserStatus::Active => contracts_authz::UserStatus::Active,
                entity::users::UserStatus::Deleted => contracts_authz::UserStatus::Deleted,
            },
        }))
    }
}

/// A failed user read, classified as the gate's codes are. Building the pool
/// failing arrives as `Database`, and `find_user_by_identity` connects first,
/// so that is a connect failure, not a bad query.
pub fn lookup_error(e: &OxyError) -> UserLookupError {
    match e {
        OxyError::DatabaseUnreachable(_) | OxyError::Database(_) => {
            UserLookupError::Unreachable(e.to_string())
        }
        _ => UserLookupError::Query(e.to_string()),
    }
}

/// A token's own grants, from `api_token_grants`, read over the platform
/// database the process installed (`oxy_platform::ProcessPlatformDb`), which
/// it opens itself (domain T0-c1): the port takes no database.
pub struct TokenGrantFacts;

#[async_trait]
impl TokenFacts for TokenGrantFacts {
    async fn staging_since(
        &self,
        token_id: Uuid,
        app_id: Uuid,
    ) -> Result<Option<DateTime<Utc>>, AuthzError> {
        let unavailable = |e: &dyn std::fmt::Display| AuthzError::Unavailable(e.to_string());
        let db = InstalledPlatformDb::<OxyError>::shared()
            .connect()
            .await
            .map_err(|e| unavailable(&e))?;
        oxy_auth::token::sandbox::staging_since(&db, token_id, app_id)
            .await
            .map_err(|e| unavailable(&e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Which `OxyError` is which failure code: a pool that cannot be built and
    /// a reset connection are unreachable, anything else is a query.
    #[test]
    fn a_pool_that_cannot_be_built_reads_as_unreachable() {
        let unreachable = |e: OxyError| matches!(lookup_error(&e), UserLookupError::Unreachable(_));
        assert!(unreachable(OxyError::Database("pool timed out".into())));
        assert!(unreachable(OxyError::DatabaseUnreachable("reset".into())));
        assert!(!unreachable(OxyError::DBError("syntax error".into())));
    }
}
