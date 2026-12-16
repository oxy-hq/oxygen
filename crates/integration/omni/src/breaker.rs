//! Omni calls go through the host's circuit breaker (`oxy_http::SendGuarded`).
//!
//! The Omni host is the one a workspace's integration names, so a call counts
//! against that tenant's own breaker when the caller says whose it is
//! ([`OmniApiClient::with_breaker_tenant`]), and against the budget of hosts
//! customers configured otherwise. A refusal is its own class,
//! [`OmniError::Paused`], which the retry policy does not retry: the breaker
//! already decided the host is down, and every retry inside its window would
//! be refused again without a request.

use oxy_http::SendGuarded;
use reqwest::RequestBuilder;

use crate::client::OmniApiClient;
use crate::error::OmniError;

impl OmniApiClient {
    /// Count this client's calls against `tenant`'s own breaker for the Omni
    /// host, so a host that stops answering one tenant's calls pauses only
    /// that tenant's.
    pub fn with_breaker_tenant(mut self, tenant: impl std::fmt::Display) -> Self {
        self.breaker_tenant = Some(tenant.to_string());
        self
    }

    /// Send through the Omni host's circuit breaker. A refusal is
    /// [`OmniError::Paused`]; a request that was sent and failed is
    /// [`OmniError::HttpError`], the class the retry policy reads.
    pub(crate) async fn send(
        &self,
        request: RequestBuilder,
    ) -> Result<reqwest::Response, OmniError> {
        let sent = match &self.breaker_tenant {
            Some(tenant) => request.send_guarded_for(tenant).await,
            None => request.send_guarded_configured().await,
        };
        Ok(sent?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resilience::RetryPolicy;

    /// A loopback URL nothing listens on: every call fails to connect.
    fn closed_port_url() -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        drop(listener);
        format!("http://127.0.0.1:{port}")
    }

    fn client_for(base_url: &str, tenant: &str) -> OmniApiClient {
        OmniApiClient::new(base_url.to_string(), "test-token-0123456789".to_string())
            .expect("valid config")
            .with_breaker_tenant(tenant)
    }

    async fn get(client: &OmniApiClient) -> OmniError {
        let url = format!("{}/api/v1/models", client.base_url());
        client
            .execute_request::<serde_json::Value>(client.authenticated_get(&url))
            .await
            .expect_err("nothing listens")
    }

    #[tokio::test]
    async fn a_host_that_stops_answering_pauses_only_its_tenants_calls() {
        let base_url = closed_port_url();
        let failing = client_for(&base_url, "workspace-a");
        for _ in 0..oxy_http::breaker::FAILURES_TO_OPEN {
            let err = get(&failing).await;
            assert!(
                matches!(&err, OmniError::HttpError(e) if e.is_connect()),
                "sent and refused by the OS: {err}"
            );
        }
        let err = get(&failing).await;
        assert!(
            matches!(err, OmniError::Paused { retry_after_secs, .. } if retry_after_secs >= 1),
            "the tenant's breaker is open: {err}"
        );
        assert!(!err.is_temporary(), "a pause is not retried in place");

        let other = client_for(&base_url, "workspace-b");
        let err = get(&other).await;
        assert!(
            matches!(&err, OmniError::HttpError(e) if e.is_connect()),
            "another tenant still reaches the host itself: {err}"
        );
    }

    #[tokio::test]
    async fn the_retry_policy_gives_up_on_a_pause_at_once() {
        let calls = std::sync::atomic::AtomicU32::new(0);
        let result: Result<(), OmniError> = RetryPolicy::default()
            .execute("paused", || {
                calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                async {
                    Err(OmniError::Paused {
                        host: "omni.example:443".to_string(),
                        retry_after_secs: 30,
                    })
                }
            })
            .await;
        assert!(matches!(result, Err(OmniError::Paused { .. })));
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    }
}
