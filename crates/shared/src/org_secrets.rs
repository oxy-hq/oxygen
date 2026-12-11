//! The org-secrets port: an org's encrypted secrets, as a domain keeps and
//! reads them (the Slack bot token, the cameras' UniFi API key).
//!
//! A driven port several domains share with one shape, so it lives in the
//! kernel and the infrastructure implements it directly
//! (`oxy_platform::secrets::PlatformOrgSecretStore`, over the `org_secrets`
//! table). A domain never names `oxy-platform`: it is handed an
//! [`OrgSecretStore`] as a required argument, so no secret can be stored or
//! read without one, and its tests can hand it a fake.

use std::sync::Arc;

use async_trait::async_trait;
use uuid::Uuid;

use crate::errors::OxyError;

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

/// The store as a long-lived holder (a router extension, a background task)
/// keeps it.
pub type SharedOrgSecretStore = Arc<dyn OrgSecretStore>;
