//! Toast's API gateway as one workspace calls it.
//!
//! Every tenant's reconcile run calls the same gateway (`ws-api.toasttab.com`
//! unless the integration names another), so its circuit breaker is keyed on
//! the workspace as well as the host (`SendGuarded::send_guarded_for`). The
//! breaker counts only calls that got no answer (a connection failure or a
//! timeout), not a 401 or a 5xx, so a tenant's bad credentials never counted;
//! but a report that times out for one tenant (a large management group, a
//! slow poll) would otherwise have paused the gateway for every tenant.

use oxy_http::{SendError, SendGuarded};

/// The gateway, the client calling it and the workspace it calls for.
pub(super) struct Gateway<'a> {
    http: &'a reqwest::Client,
    base_url: &'a str,
    workspace_id: uuid::Uuid,
}

impl<'a> Gateway<'a> {
    pub(super) fn new(
        http: &'a reqwest::Client,
        base_url: &'a str,
        workspace_id: uuid::Uuid,
    ) -> Self {
        Self {
            http,
            base_url,
            workspace_id,
        }
    }

    /// `POST {base_url}{path}`.
    pub(super) fn post(&self, path: &str) -> reqwest::RequestBuilder {
        self.http.post(format!("{}{path}", self.base_url))
    }

    /// `GET {base_url}{path}`.
    pub(super) fn get(&self, path: &str) -> reqwest::RequestBuilder {
        self.http.get(format!("{}{path}", self.base_url))
    }

    /// Send through this workspace's breaker for the gateway's host.
    pub(super) async fn send(
        &self,
        request: reqwest::RequestBuilder,
    ) -> Result<reqwest::Response, SendError> {
        request.send_guarded_for(self.workspace_id).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A loopback URL nothing listens on: every call fails to connect.
    fn closed_port_url() -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        drop(listener);
        format!("http://127.0.0.1:{port}")
    }

    #[tokio::test]
    async fn one_workspace_failing_does_not_pause_the_gateway_for_another() {
        let http = oxy_http::client();
        let base_url = closed_port_url();
        let failing = Gateway::new(&http, &base_url, uuid::Uuid::from_u128(1));
        let other = Gateway::new(&http, &base_url, uuid::Uuid::from_u128(2));

        for _ in 0..oxy_http::breaker::FAILURES_TO_OPEN {
            let err = failing.send(failing.get("/x")).await.unwrap_err();
            assert!(err.is_connect(), "sent and refused by the OS: {err}");
        }
        let err = failing.send(failing.get("/x")).await.unwrap_err();
        assert!(
            err.is_open(),
            "the failing workspace's breaker is open: {err}"
        );

        let err = other.send(other.get("/x")).await.unwrap_err();
        assert!(
            err.is_connect(),
            "another workspace still reaches the host itself: {err}"
        );
    }
}
