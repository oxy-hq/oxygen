//! The kernel's authentication ports (`oxy_authz::{RequestAuthenticator,
//! TokenFacts}`) over this crate: the one implementation of each, which a
//! surface hands a domain that authenticates a request itself (the custom-app
//! gate, domain CA5). It lived in `oxy-app-core` while the ports were in
//! `contracts-authz`, because naming that contract from here would have
//! lengthened the dependency chain past the depth ratchet. Since the contract
//! folded into `oxy-authz` (domain V3-f), this crate's edge to the ports is the
//! T1 → T0 one it already had, so authentication's adapter sits with
//! authentication (Q1 P2) and the depth stays 4.
//!
//! What crosses the port is the projection authorization is built from, never
//! this crate's user or credential: the identity, the credential's id and its
//! [`credential_parts`], and the user's row. The domain attaches the credential
//! to the row it read (and cached) and fills the user's fields in, which is
//! [`crate::caller_parts`] of that user with the credential attached
//! (`caller_tests`).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use entity::platform_db::InstalledPlatformDb;
use oxy_authz::{
    AuthRefused, Authenticated, AuthzError, CredentialView, RequestAuthenticator, TokenFacts,
    UserLookup, UserLookupError, UserRow,
};
use oxy_authz::{Identity, SandboxAgent};
use oxy_shared::errors::OxyError;
use uuid::Uuid;

use crate::authenticator::Authenticator;
use crate::built_in::BuiltInAuthenticator;
use crate::credential_parts;
use crate::ports::AuthPlatform;
use crate::user::UserService;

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

    async fn user_by_identity(&self, identity: &Identity) -> Result<UserLookup, UserLookupError> {
        let user = UserService::find_user_by_identity(self.platform.clone(), identity)
            .await
            .map_err(|e| lookup_error(&e))?;
        Ok(match user {
            None => UserLookup::Nobody,
            Some(user) => lookup_of(user),
        })
    }
}

/// The row a door may admit, or why not. An account that is not active is
/// refused here, once, for every custom-app door (the data-plane gate, the
/// bundle/function resolver, a sandbox agent token's minter, the app-events
/// API), with the reason `/api`'s `auth_middleware` logs for the same refusal.
fn lookup_of(user: crate::types::AuthenticatedUser) -> UserLookup {
    let status = match user.status {
        entity::users::UserStatus::Active => oxy_authz::UserStatus::Active,
        entity::users::UserStatus::Deleted => oxy_authz::UserStatus::Deleted,
    };
    if status != oxy_authz::UserStatus::Active {
        tracing::warn!(
            "Inactive user {} (status: {}) attempted to access protected route",
            user.label(),
            user.status.as_str()
        );
        return UserLookup::NotActive {
            user_id: user.id,
            status,
        };
    }
    UserLookup::Active(UserRow {
        id: user.id,
        email: user.email,
        name: user.name,
        picture: user.picture,
        status,
    })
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
        crate::token::sandbox::staging_since(&db, token_id, app_id)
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

    fn user(status: entity::users::UserStatus) -> crate::types::AuthenticatedUser {
        crate::types::AuthenticatedUser {
            id: Uuid::from_u128(0xDE1),
            email: Some("gone@oxy.tech".into()),
            name: "Gone".into(),
            picture: None,
            status,
            credential: None,
        }
    }

    /// The bug this port's outcome exists for: a deleted user's row came back
    /// as a row, and the custom-app gate admitted it. Only an active account
    /// is a row a door can admit; a deleted one is refused, by id.
    #[test]
    fn only_an_active_account_is_a_row_to_admit() {
        match lookup_of(user(entity::users::UserStatus::Active)) {
            UserLookup::Active(row) => {
                assert_eq!(row.id, Uuid::from_u128(0xDE1));
                assert_eq!(row.status, oxy_authz::UserStatus::Active);
            }
            other => panic!("an active user is admitted, got {other:?}"),
        }
        match lookup_of(user(entity::users::UserStatus::Deleted)) {
            UserLookup::NotActive { user_id, status } => {
                assert_eq!(user_id, Uuid::from_u128(0xDE1));
                assert_eq!(status, oxy_authz::UserStatus::Deleted);
            }
            other => panic!("a deleted user is refused, got {other:?}"),
        }
    }
}
