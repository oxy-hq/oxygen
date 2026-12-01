//! The driven port the camera domain keeps and reads org secrets through:
//! the workspace's UniFi API key, and the Slack bot token an operator alert
//! is posted with.
//!
//! A port, not a call to `oxy_platform::secrets::OrgSecretsService`, because
//! this crate is a domain and the platform's secret store is infrastructure
//! beside it (domain phase, wave D). The adapter is a newtype over that
//! service, `oxy_api_cameras::org_secrets::PlatformOrgSecrets`, handed in as a
//! required argument, so no secret can be stored or read without one.

use std::sync::Arc;

use async_trait::async_trait;
use oxy_shared::errors::OxyError;
use uuid::Uuid;

/// An org's encrypted secrets: by name to write, by id to read and delete.
#[async_trait]
pub trait OrgSecretStore: Send + Sync {
    /// Encrypt `plaintext` and store it as `org_id`'s secret `name`, replacing
    /// any value it held. The secret's id, the same one on every replace.
    async fn upsert(&self, org_id: Uuid, name: &str, plaintext: &str) -> Result<Uuid, OxyError>;

    /// The decrypted value of the secret `id`. `Err` when there is no such
    /// secret or it cannot be decrypted.
    async fn get_by_id(&self, id: Uuid) -> Result<String, OxyError>;

    /// Delete the secret `id`.
    async fn delete(&self, id: Uuid) -> Result<(), OxyError>;
}

/// The store as the alerter and the routes hold it.
pub type SharedOrgSecretStore = Arc<dyn OrgSecretStore>;
