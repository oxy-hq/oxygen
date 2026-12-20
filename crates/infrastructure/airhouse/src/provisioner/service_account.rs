//! A tenant's service account: minted on provision when the row has none, and
//! swapped by a rotation. Split from the provisioner so the tenant lifecycle
//! and the credential lifecycle are each readable on their own.

use chrono::Utc;
use sea_orm::{ActiveModelTrait, ActiveValue, ColumnTrait, EntityTrait, QueryFilter};
use tracing::{info, instrument, warn};
use uuid::Uuid;

use super::{
    ProvisionerError, RotatedServiceAccount, SA_MAX_ROLE, SA_MAX_TTL_SECS, TenantProvisioner,
    service_account_name_for,
};
use crate::entity::Tenants as AirhouseTenants;
use crate::entity::tenants::{self as airhouse_tenants};

impl TenantProvisioner {
    /// Ensure the tenant for `workspace_id` has a usable SA. Idempotent.
    ///
    /// "Usable" means the local row carries both `service_account_id` and
    /// `bearer_ciphertext`. If either is missing — either because this row
    /// predates the SA migration or because a previous provision crashed
    /// between SA mint and DB persist — we mint a fresh SA. Before minting
    /// we list remote SAs by deterministic name and revoke any orphan: its
    /// bearer is unrecoverable (Airhouse only stores the hash) so reuse is
    /// impossible.
    #[instrument(skip(self), fields(workspace_id = %workspace_id))]
    pub(super) async fn ensure_service_account_for_workspace(
        &self,
        workspace_id: Uuid,
    ) -> Result<(), ProvisionerError> {
        let local = AirhouseTenants::find()
            .filter(airhouse_tenants::Column::WorkspaceId.eq(workspace_id))
            .one(&self.db)
            .await?
            .ok_or(ProvisionerError::WorkspaceNotFound(workspace_id))?;

        if local.service_account_id.is_some() && local.bearer_ciphertext.is_some() {
            return Ok(());
        }

        let sa_name = service_account_name_for(&local.airhouse_tenant_id);

        self.revoke_orphan_service_account(&sa_name).await?;

        let created = self
            .client
            .create_service_account(
                &sa_name,
                &local.airhouse_tenant_id,
                SA_MAX_ROLE,
                SA_MAX_TTL_SECS,
            )
            .await?;
        let sa_id = created.record.id.clone();
        let max_role = created.record.max_role.clone();
        let max_ttl_secs = created.record.max_ttl_secs;

        let bearer_ciphertext = self.seal_bearer(local.workspace_id, &created.bearer)?;

        let now = Utc::now().fixed_offset();
        let mut active: airhouse_tenants::ActiveModel = local.into();
        active.service_account_id = ActiveValue::Set(Some(sa_id.clone()));
        active.bearer_ciphertext = ActiveValue::Set(Some(bearer_ciphertext));
        active.bearer_max_role = ActiveValue::Set(Some(max_role));
        active.bearer_max_ttl_secs = ActiveValue::Set(Some(max_ttl_secs));
        active.sa_created_at = ActiveValue::Set(Some(now));
        active.update(&self.db).await?;

        info!(workspace_id = %workspace_id, sa_id = %sa_id, "provisioned airhouse SA");
        Ok(())
    }

    /// Adoption-by-revocation: a previous failed provision may have left a
    /// service account on the remote side. Its bearer cannot be recovered, so
    /// it is revoked before a fresh one is minted.
    async fn revoke_orphan_service_account(&self, sa_name: &str) -> Result<(), ProvisionerError> {
        // TODO: this scans every SA in the airhouse deployment. Should be
        // server-side filtered by tenant once airhouse exposes
        // `GET /tenants/{tid}/service-accounts` or
        // `GET /service-accounts?name=...`. The unfiltered list also lets
        // a separate deployment that picked the same SA name appear here
        // (we filter by exact name match before revoking, so we wouldn't
        // delete the wrong row, but the scan grows linearly with the
        // global SA count).
        let sas = self.client.list_service_accounts().await?;
        if let Some(orphan) = sas
            .into_iter()
            .find(|sa| sa.name == sa_name && sa.revoked_at.is_none())
        {
            warn!(
                sa_id = %orphan.id,
                sa_name = %sa_name,
                "found orphan airhouse SA from previous provision; revoking before re-minting"
            );
            self.client.revoke_service_account(&orphan.id).await?;
        }
        Ok(())
    }

    /// Rotate the service account for `workspace_id`. Used as the
    /// bearer-leak response — call this when an SA bearer is suspected
    /// compromised.
    ///
    /// Flow:
    /// 1. Revoke the old SA airhouse-side. New mints with the old bearer
    ///    immediately fail with 401; the broker then loads the new bearer
    ///    on its next cache-miss mint.
    /// 2. Create a fresh SA under the same deterministic name.
    /// 3. Atomic-ish DB swap: update `service_account_id`,
    ///    `bearer_ciphertext`, `sa_rotated_at` on the tenants row.
    ///
    /// Outstanding ephemerals already minted under the old SA continue to
    /// authenticate via SCRAM (their `cp_users` rows aren't touched);
    /// they expire on their own. Fresh mints route through the new SA
    /// once step 3 commits.
    ///
    /// Multi-replica caveat: in-memory broker caches in other replicas
    /// hold the old bearer until the cached credential expires (24h max).
    /// A mint attempted by another replica between steps 1 and 3 will
    /// fail with 401 — small operational hiccup, not a security gap.
    #[instrument(skip(self), fields(workspace_id = %workspace_id))]
    pub async fn rotate_service_account(
        &self,
        workspace_id: Uuid,
    ) -> Result<RotatedServiceAccount, ProvisionerError> {
        let local = AirhouseTenants::find()
            .filter(airhouse_tenants::Column::WorkspaceId.eq(workspace_id))
            .one(&self.db)
            .await?
            .ok_or(ProvisionerError::WorkspaceNotFound(workspace_id))?;
        let old_sa_id = local
            .service_account_id
            .clone()
            .ok_or(ProvisionerError::TenantHasNoServiceAccount(workspace_id))?;

        info!(workspace_id = %workspace_id, old_sa_id = %old_sa_id, "rotating airhouse SA");

        // Step 1: revoke old. Idempotent on the airhouse side — a 204 is
        // returned even when the SA was already revoked.
        self.client.revoke_service_account(&old_sa_id).await?;

        // Step 2: create new SA under the same deterministic name. The
        // airhouse-side `service_accounts` table doesn't unique on name,
        // and the previous SA is now revoked (filtered out by
        // `find_active_service_account_by_bearer`), so reusing the name
        // is safe.
        let sa_name = service_account_name_for(&local.airhouse_tenant_id);
        let created = self
            .client
            .create_service_account(
                &sa_name,
                &local.airhouse_tenant_id,
                SA_MAX_ROLE,
                SA_MAX_TTL_SECS,
            )
            .await?;
        let new_sa_id = created.record.id.clone();

        let bearer_ciphertext = self.seal_bearer(local.workspace_id, &created.bearer)?;
        let now = Utc::now().fixed_offset();

        // Step 3: persist.
        let mut active: airhouse_tenants::ActiveModel = local.into();
        active.service_account_id = ActiveValue::Set(Some(new_sa_id.clone()));
        active.bearer_ciphertext = ActiveValue::Set(Some(bearer_ciphertext));
        active.sa_rotated_at = ActiveValue::Set(Some(now));
        active.update(&self.db).await?;

        info!(
            workspace_id = %workspace_id,
            old_sa_id = %old_sa_id,
            new_sa_id = %new_sa_id,
            "rotated airhouse SA"
        );

        Ok(RotatedServiceAccount {
            workspace_id,
            old_sa_id,
            new_sa_id,
            rotated_at: now,
        })
    }
}
