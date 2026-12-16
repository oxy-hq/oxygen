//! Org-scoped encrypted secret store.
//!
//! Backed by the `org_secrets` table, encrypted with AES-256-GCM using the
//! server's master key. Each row carries a `key_version`: 1 is sealed bound to
//! nothing, 2 is bound to its org and name (`super::binding`); both are read,
//! and which one a write makes is `binding::WRITE_BOUND`.

use std::sync::Arc;

use async_trait::async_trait;
use entity::org_secrets;
use entity::prelude::OrgSecrets;
use oxy_shared::errors::OxyError;
use oxy_shared::org_secrets::{OrgSecretStore, SharedOrgSecretStore};
use sea_orm::{ActiveModelTrait, ActiveValue, ColumnTrait, EntityTrait, QueryFilter};
use uuid::Uuid;

use crate::db::establish_connection;
use crate::secrets::{binding, get_encryption_key};

#[derive(Debug, Clone)]
pub struct OrgSecretsService;

impl OrgSecretsService {
    /// Upsert a secret under (org_id, name). Returns the secret id.
    pub async fn upsert(org_id: Uuid, name: &str, plaintext: &str) -> Result<Uuid, OxyError> {
        let (ciphertext, key_version) =
            binding::seal_org_secret(&get_encryption_key(), org_id, name, plaintext.as_bytes())?;
        let conn = establish_connection().await?;

        let existing = OrgSecrets::find()
            .filter(org_secrets::Column::OrgId.eq(org_id))
            .filter(org_secrets::Column::Name.eq(name))
            .one(&conn)
            .await
            .map_err(|e| OxyError::DBError(e.to_string()))?;

        if let Some(row) = existing {
            let id = row.id;
            let mut active: org_secrets::ActiveModel = row.into();
            active.ciphertext = ActiveValue::Set(ciphertext);
            active.key_version = ActiveValue::Set(key_version);
            active.updated_at = ActiveValue::NotSet;
            active
                .update(&conn)
                .await
                .map_err(|e| OxyError::DBError(e.to_string()))?;
            Ok(id)
        } else {
            let id = Uuid::new_v4();
            org_secrets::ActiveModel {
                id: ActiveValue::Set(id),
                org_id: ActiveValue::Set(org_id),
                name: ActiveValue::Set(name.to_string()),
                ciphertext: ActiveValue::Set(ciphertext),
                key_version: ActiveValue::Set(key_version),
                created_at: ActiveValue::NotSet,
                updated_at: ActiveValue::NotSet,
            }
            .insert(&conn)
            .await
            .map_err(|e| OxyError::DBError(e.to_string()))?;
            Ok(id)
        }
    }

    pub async fn get_by_id(id: Uuid) -> Result<String, OxyError> {
        let conn = establish_connection().await?;
        let row = OrgSecrets::find_by_id(id)
            .one(&conn)
            .await
            .map_err(|e| OxyError::DBError(e.to_string()))?
            .ok_or_else(|| OxyError::DBError(format!("org_secret {id} not found")))?;
        let bytes = binding::open_org_secret(
            &get_encryption_key(),
            row.key_version,
            row.org_id,
            &row.name,
            &row.ciphertext,
        )?;
        String::from_utf8(bytes)
            .map_err(|e| OxyError::SecretManager(format!("non-utf8 plaintext: {e}")))
    }

    pub async fn delete(id: Uuid) -> Result<(), OxyError> {
        let conn = establish_connection().await?;
        OrgSecrets::delete_by_id(id)
            .exec(&conn)
            .await
            .map_err(|e| OxyError::DBError(e.to_string()))?;
        Ok(())
    }
}

/// The one implementation of the kernel's
/// [`oxy_shared::org_secrets::OrgSecretStore`] port: the org's secrets in this
/// store, through [`OrgSecretsService`].
#[derive(Debug, Clone, Copy, Default)]
pub struct PlatformOrgSecretStore;

impl PlatformOrgSecretStore {
    /// The store as a long-lived holder keeps it.
    pub fn shared() -> SharedOrgSecretStore {
        Arc::new(Self)
    }
}

#[async_trait]
impl OrgSecretStore for PlatformOrgSecretStore {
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
