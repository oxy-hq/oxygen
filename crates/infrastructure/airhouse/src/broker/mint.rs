//! One mint against the Airhouse admin API, retried through its rate limit.

use std::time::Duration;

use rand::RngExt;
use tracing::warn;

use super::{AirhouseTokenBroker, BrokerError, BrokerSubject};
use crate::admin::{AirhouseError, EphemeralCredential, MintClaims, UserRole};

const RATE_LIMIT_BACKOFFS: &[Duration] = &[
    Duration::from_millis(100),
    Duration::from_millis(500),
    Duration::from_secs(2),
];

impl AirhouseTokenBroker {
    pub(super) async fn mint_with_retry(
        &self,
        tenant_id: &str,
        sa_bearer: &str,
        subject: &BrokerSubject,
        role: UserRole,
        ttl: Duration,
    ) -> Result<EphemeralCredential, BrokerError> {
        let ttl_secs = ttl.as_secs().min(i32::MAX as u64) as i32;
        let subject_str = subject.audit_subject();
        let write_schemas = subject.write_schemas(role);
        let shared_session = subject.shared_session();
        let uncached_reads = subject.uncached_reads();
        let claims = MintClaims {
            write_schemas: write_schemas.as_deref(),
            shared_session,
            uncached_reads,
            read_only: subject.read_only(),
        };

        let mut attempt = 0;
        loop {
            match self
                .client
                .mint_token(tenant_id, sa_bearer, &subject_str, role, ttl_secs, claims)
                .await
            {
                Ok(cred) => {
                    // An Airhouse older than the claim ignores it and does not
                    // echo it. The client-side check on the pooled connector
                    // (`AirhouseConnector::shared_session`) still holds, so
                    // this is worth knowing, not worth refusing.
                    if shared_session && !cred.shared_session {
                        warn!(
                            tenant_id = %tenant_id,
                            "airhouse ignored the shared_session claim; only the client-side \
                             session-state check applies to this pooled credential"
                        );
                    }
                    // Without it, a table watch still works, but a commit made
                    // through another Airhouse pod can reach it up to that
                    // pod's cache TTL late.
                    if uncached_reads && !cred.uncached_reads {
                        warn!(
                            tenant_id = %tenant_id,
                            "airhouse ignored the uncached_reads claim; this credential's reads \
                             may be served from a pod's result cache"
                        );
                    }
                    return Ok(cred);
                }
                Err(AirhouseError::RateLimited(msg)) => {
                    if attempt >= RATE_LIMIT_BACKOFFS.len() {
                        warn!(
                            tenant_id = %tenant_id,
                            attempts = attempt + 1,
                            "airhouse mint hit rate-limit ceiling: {msg}"
                        );
                        return Err(BrokerError::RateLimitExceeded(attempt));
                    }
                    let delay = jittered(RATE_LIMIT_BACKOFFS[attempt]);
                    warn!(
                        tenant_id = %tenant_id,
                        attempt = attempt + 1,
                        delay_ms = delay.as_millis() as u64,
                        "airhouse mint rate-limited; backing off"
                    );
                    crate::metrics::broker_rate_limit_backoff();
                    tokio::time::sleep(delay).await;
                    attempt += 1;
                }
                Err(e) => return Err(e.into()),
            }
        }
    }
}

/// Add ±20% jitter so retries from N parallel callers don't synchronise
/// on the next allowed mint slot.
pub(super) fn jittered(base: Duration) -> Duration {
    let base_ms = base.as_millis() as i64;
    let jitter_range = (base_ms / 5).max(1);
    let mut rng = rand::rng();
    let delta: i64 = rng.random_range(-jitter_range..=jitter_range);
    Duration::from_millis(((base_ms + delta).max(0)) as u64)
}
