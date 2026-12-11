//! Signing a browser in on a customer-owned domain: when its sessions end.
//!
//! The handoff itself (a domain token, its ticket, the redeem and the
//! logout) is authentication and lives in `oxy-authn`
//! (`oxy_authn::token::custom_domain_session`, which carries the threat model).
//! This module keeps the decision that belongs to the app: a domain's sessions
//! end when the domain is removed ([`super::remove`]), and an app's when it is
//! deleted or moved to another workspace ([`revoke_for_app`]). It reaches the
//! token store through [`DomainSessions`] (domain CA5). Every caller that ends
//! sessions is in `oxy-api-custom-apps` (the domain removal, the app move and
//! delete), the crate that holds the port's one implementation
//! (`OxyAuthDomainSessions`), so that surface hands its own adapter in at each
//! call rather than threading one from `oxy-server`. The domain still names
//! only the port, never `oxy-authn`.

use async_trait::async_trait;
use oxy_shared::errors::OxyError;
use sea_orm::{ConnectionTrait, DatabaseTransaction, TransactionTrait};
use uuid::Uuid;

/// The domain tokens of a custom domain, as the app domain ends them.
/// Implemented over `oxy-authn` by the surface (`OxyAuthDomainSessions`).
#[async_trait]
pub trait DomainSessions: Send + Sync {
    /// Revoke every live domain token of `domain`, by anyone, recording
    /// `reason`, inside the caller's transaction. The ids revoked.
    async fn revoke_domain(
        &self,
        txn: &DatabaseTransaction,
        domain: &str,
        (by, reason): (Option<Uuid>, &str),
    ) -> Result<Vec<Uuid>, OxyError>;

    /// Drop `ids` from this process's token cache, after the revoke commits.
    fn forget_tokens(&self, ids: &[Uuid]);
}

/// Why a domain's sessions were ended, as the visitor's token list shows it.
pub mod revoke_reason {
    pub const DOMAIN_REMOVED: &str = "custom domain removed";
    pub const APP_DELETED: &str = "app deleted";
    pub const APP_MOVED: &str = "app moved to another workspace";
}

/// What a revoke changed: the tokens it revoked and the domains whose routing
/// answer changed. The caches forget them only once the revoke has committed
/// ([`Revoked::forget`]); forgetting inside the transaction would let a request
/// in between re-cache a token that is still live in every other connection's
/// view, for the token cache's whole TTL.
#[must_use = "call forget() once the revoke has committed"]
#[derive(Debug, Default)]
pub struct Revoked {
    tokens: Vec<Uuid>,
    domains: Vec<String>,
}

impl Revoked {
    /// Drop the revoked tokens and the domains from this process's caches.
    /// Call after the transaction that revoked them commits.
    pub fn forget(self, sessions: &dyn DomainSessions, routes: &dyn super::DomainRoutes) {
        sessions.forget_tokens(&self.tokens);
        for domain in &self.domains {
            routes.invalidate(domain);
        }
    }

    /// How many tokens were revoked.
    pub fn token_count(&self) -> usize {
        self.tokens.len()
    }

    fn absorb(&mut self, other: Revoked) {
        self.tokens.extend(other.tokens);
        self.domains.extend(other.domains);
    }
}

/// Revoke every live domain token of `domain` (one of [`revoke_reason`] as
/// the reason). The caller forgets the result after commit.
///
/// The revoke runs in a transaction of `db`'s: a savepoint when `db` is
/// already one (a domain's removal, an app's move), so it still commits or
/// rolls back with the caller's.
pub async fn revoke_all<C>(
    db: &C,
    sessions: &dyn DomainSessions,
    domain: &str,
    (by, reason): (Option<Uuid>, &str),
) -> Result<Revoked, OxyError>
where
    C: ConnectionTrait + TransactionTrait<Transaction = DatabaseTransaction>,
{
    let txn = db
        .begin()
        .await
        .map_err(|e| OxyError::DBError(format!("revoke domain tokens: {e}")))?;
    let tokens = sessions.revoke_domain(&txn, domain, (by, reason)).await?;
    txn.commit()
        .await
        .map_err(|e| OxyError::DBError(format!("revoke domain tokens: {e}")))?;
    Ok(Revoked {
        tokens,
        domains: vec![domain.to_string()],
    })
}

/// Revoke the domain tokens of every domain `app_id` has verified — before the
/// app row is deleted (which cascades the domain rows away), or when the app
/// moves to another workspace (the tokens' grant names the old one).
pub async fn revoke_for_app<C>(
    db: &C,
    sessions: &dyn DomainSessions,
    app_id: Uuid,
    (by, reason): (Option<Uuid>, &str),
) -> Result<Revoked, OxyError>
where
    C: ConnectionTrait + TransactionTrait<Transaction = DatabaseTransaction>,
{
    let domains = super::list(db, app_id)
        .await
        .map_err(|e| OxyError::DBError(e.to_string()))?;
    // A pending claim never routed, so no session was ever opened on it: the
    // hostname's tokens, if any, belong to whichever app verified it.
    let mut revoked = Revoked::default();
    for row in domains.into_iter().filter(|row| row.verified_at.is_some()) {
        revoked.absorb(revoke_all(db, sessions, &row.domain, (by, reason)).await?);
    }
    Ok(revoked)
}
