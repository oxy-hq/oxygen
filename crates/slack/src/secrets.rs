//! The driven port an installation's bot token is kept and read through: the
//! org's encrypted secrets.
//!
//! A port, not a call to `oxy_platform::secrets::OrgSecretsService`, because
//! this crate is a domain and the platform's secret store is infrastructure
//! beside it (domain phase, wave D). The adapter is a newtype over that service
//! in each crate that reads or writes the token through this crate
//! (`oxy-api-slack`; notifications and insights delivery reach it through
//! `crate::delivery`, which `oxy-server` builds over that adapter), handed in
//! as a required argument, so no token can be stored or read without one.

use async_trait::async_trait;
use oxy_shared::errors::OxyError;
use uuid::Uuid;

/// An org's encrypted secrets, by name to write and by id to read.
#[async_trait]
pub trait OrgSecretStore: Send + Sync {
    /// Encrypt `plaintext` and store it as `org_id`'s secret `name`, replacing
    /// any value it held. The secret's id, the same one on every replace.
    async fn upsert(&self, org_id: Uuid, name: &str, plaintext: &str) -> Result<Uuid, OxyError>;

    /// The decrypted value of the secret `id`. `Err` when there is no such
    /// secret or it cannot be decrypted.
    async fn get_by_id(&self, id: Uuid) -> Result<String, OxyError>;
}
