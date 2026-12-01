//! The adapter for `oxy_slack::secrets::OrgSecretStore`: the org's encrypted
//! secrets, through the platform's `OrgSecretsService`.

use async_trait::async_trait;
use oxy_platform::secrets::OrgSecretsService;
use oxy_shared::errors::OxyError;
use oxy_slack::secrets::OrgSecretStore;
use uuid::Uuid;

/// Keeps and reads the bot token in the platform's org secrets.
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
