//! The adapter for `oxy_cameras::ports::org_secrets::OrgSecretStore`: the
//! org's encrypted secrets, through the platform's `OrgSecretsService`.
//!
//! In the domain's surface crate (domain phase, wave D), beside the routes
//! that keep the UniFi API key; `oxy-server` builds it with [`shared`] and
//! hands it to the operator routes (`router::workspace`) and to the alerter
//! (`commands::serve_background`), which reads the Slack bot token with it.

use std::sync::Arc;

use async_trait::async_trait;
use oxy_cameras::ports::org_secrets::{OrgSecretStore, SharedOrgSecretStore};
use oxy_platform::secrets::OrgSecretsService;
use oxy_shared::errors::OxyError;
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

    async fn delete(&self, id: Uuid) -> Result<(), OxyError> {
        OrgSecretsService::delete(id).await
    }
}

/// The store both camera call sites take.
pub fn shared() -> SharedOrgSecretStore {
    Arc::new(PlatformOrgSecrets)
}
