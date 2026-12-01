//! The adapter for `oxy_slack::secrets::OrgSecretStore`: the org's encrypted
//! secrets, through the platform's `OrgSecretsService`.
//!
//! It lives here, beside its caller ([`super::executor`]), rather than in
//! `oxy-api-slack`: a surface never imports another (S3). The bot token is
//! only read here, never written.

use async_trait::async_trait;
use oxy_platform::secrets::OrgSecretsService;
use oxy_shared::errors::OxyError;
use oxy_slack::secrets::OrgSecretStore;
use uuid::Uuid;

/// The org's secrets in the platform store.
pub struct PlatformOrgSecrets;

#[async_trait]
impl OrgSecretStore for PlatformOrgSecrets {
    async fn upsert(&self, org_id: Uuid, name: &str, plaintext: &str) -> Result<Uuid, OxyError> {
        OrgSecretsService::upsert(org_id, name, plaintext).await
    }

    async fn get_by_id(&self, id: Uuid) -> Result<String, OxyError> {
        OrgSecretsService::get_by_id(id).await
    }
}
