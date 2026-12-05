//! [`DomainSessions`] over `oxy-authn`: the one implementation of the port
//! through which the app domain ends a custom domain's sessions (domain CA5).
//! The token mechanics are `oxy_authn::token::custom_domain_session`.

use async_trait::async_trait;
use oxy_authn::token::custom_domain_session;
use oxy_custom_apps::custom_domains::session::DomainSessions;
use oxy_shared::errors::OxyError;
use sea_orm::DatabaseTransaction;
use uuid::Uuid;

/// The domain tokens in `api_tokens`, and this process's token cache.
pub struct OxyAuthDomainSessions;

#[async_trait]
impl DomainSessions for OxyAuthDomainSessions {
    async fn revoke_domain(
        &self,
        txn: &DatabaseTransaction,
        domain: &str,
        (by, reason): (Option<Uuid>, &str),
    ) -> Result<Vec<Uuid>, OxyError> {
        custom_domain_session::revoke_domain(txn, domain, by, reason).await
    }

    fn forget_tokens(&self, ids: &[Uuid]) {
        custom_domain_session::forget_tokens(ids);
    }
}
