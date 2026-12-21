//! `GET` and `PUT /admin/v1/tenants/{id}/limits`: a tenant's query limits.
//! An Airhouse older than the feature answers `404` (or `405`) with no JSON
//! body, which is [`LimitsError::NoRoute`], not "no such tenant".

use oxy_http::SendGuarded;
use reqwest::StatusCode;

use super::AirhouseAdminClient;
use crate::admin::limits::{LimitOverrides, LimitsError, TenantLimits, refusal, validate};

impl AirhouseAdminClient {
    /// The tenant's override, the server defaults and what applies now.
    pub async fn tenant_limits(&self, tenant: &str) -> Result<TenantLimits, LimitsError> {
        let resp = self
            .client
            .get(self.url(&format!("/tenants/{tenant}/limits")))
            .bearer_auth(&self.token)
            .send_guarded()
            .await
            .map_err(|e| LimitsError::Upstream(e.to_string()))?;
        read_limits(resp).await
    }

    /// Replace the tenant's override: a limit that is `None` is cleared. A
    /// value outside the engine's absolute bounds is refused here, before any
    /// request.
    pub async fn set_tenant_limits(
        &self,
        tenant: &str,
        overrides: &LimitOverrides,
    ) -> Result<TenantLimits, LimitsError> {
        validate(overrides).map_err(LimitsError::Invalid)?;
        let resp = self
            .client
            .put(self.url(&format!("/tenants/{tenant}/limits")))
            .bearer_auth(&self.token)
            .json(overrides)
            .send_guarded()
            .await
            .map_err(|e| LimitsError::Upstream(e.to_string()))?;
        read_limits(resp).await
    }
}

/// A `200` is the limits; anything else is [`refusal`] of its status and body.
async fn read_limits(resp: reqwest::Response) -> Result<TenantLimits, LimitsError> {
    let status = resp.status();
    if status == StatusCode::OK {
        return resp.json::<TenantLimits>().await.map_err(|e| {
            LimitsError::Upstream(format!("Airhouse sent limits Oxy cannot read: {e}"))
        });
    }
    // A body that cannot be read leaves the status to speak.
    let body = resp.text().await.unwrap_or_default();
    Err(refusal(status.as_u16(), &body))
}
