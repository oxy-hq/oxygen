//! `GET` and `PUT /admin/v1/tenants/{id}/maintenance`, and
//! `POST .../maintenance/run`: pause, resume or move up a tenant's maintenance.

use chrono::Utc;
use oxy_http::SendGuarded;
use serde_json::json;

use super::AirhouseAdminClient;
use crate::admin::maintenance::{MaintenanceError, Pause, TenantMaintenance, refusal, validate};

impl AirhouseAdminClient {
    /// Whether the tenant's maintenance is paused, and any pending run request.
    pub async fn tenant_maintenance(
        &self,
        tenant: &str,
    ) -> Result<TenantMaintenance, MaintenanceError> {
        let request = self.client.get(self.maintenance_url(tenant, ""));
        self.maintenance_call(request).await
    }

    /// Pause the tenant's maintenance, or replace the reason and expiry of a
    /// pause in force. A value the engine would refuse is refused here, before
    /// any request.
    pub async fn pause_tenant_maintenance(
        &self,
        tenant: &str,
        pause: Pause,
    ) -> Result<TenantMaintenance, MaintenanceError> {
        let pause = validate(pause, Utc::now()).map_err(MaintenanceError::Invalid)?;
        let mut body = json!({
            "paused": true,
            "reason": pause.reason,
            "paused_by": pause.paused_by,
        });
        // Left out, not null, for a pause with no end.
        if let Some(until) = pause.paused_until {
            body["paused_until"] = json!(until);
        }
        let request = self
            .client
            .put(self.maintenance_url(tenant, ""))
            .json(&body);
        self.maintenance_call(request).await
    }

    /// End the tenant's pause. A tenant that is not paused stays not paused.
    pub async fn resume_tenant_maintenance(
        &self,
        tenant: &str,
    ) -> Result<TenantMaintenance, MaintenanceError> {
        let request = self
            .client
            .put(self.maintenance_url(tenant, ""))
            .json(&json!({ "paused": false }));
        self.maintenance_call(request).await
    }

    /// Ask for the tenant to be maintained first in the next cycle. Nothing runs
    /// in the request; a paused tenant is [`MaintenanceError::Paused`].
    pub async fn run_tenant_maintenance(
        &self,
        tenant: &str,
    ) -> Result<TenantMaintenance, MaintenanceError> {
        let request = self.client.post(self.maintenance_url(tenant, "/run"));
        self.maintenance_call(request).await
    }

    fn maintenance_url(&self, tenant: &str, tail: &str) -> String {
        self.url(&format!("/tenants/{tenant}/maintenance{tail}"))
    }

    /// A success (`200`, or `202` for a run) is the state; anything else is
    /// [`refusal`] of its status and body.
    async fn maintenance_call(
        &self,
        request: reqwest::RequestBuilder,
    ) -> Result<TenantMaintenance, MaintenanceError> {
        let resp = request
            .bearer_auth(&self.token)
            .send_guarded()
            .await
            .map_err(|e| MaintenanceError::Upstream(e.to_string()))?;
        let status = resp.status();
        if status.is_success() {
            return resp.json::<TenantMaintenance>().await.map_err(|e| {
                MaintenanceError::Upstream(format!(
                    "Airhouse sent a maintenance state Oxy cannot read: {e}"
                ))
            });
        }
        // A body that cannot be read leaves the status to speak.
        let body = resp.text().await.unwrap_or_default();
        Err(refusal(status.as_u16(), &body))
    }
}
