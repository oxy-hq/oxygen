//! A branch row's state, and the lock that keeps two operations off it at once.
//!
//! Provision, reset, delete and an app's release on one `(tenant, kind)` each
//! take a transaction-scoped advisory lock for their whole run — provider call
//! included — so a double-clicked provision cannot buy two branches and a reset
//! cannot interleave with a provision's credential step. Every status change is
//! also compare-and-set against the status the caller read, so a write that
//! lost track of the row (a process that started before the lock existed, a
//! hand-edited row) fails loudly instead of flipping `resetting` back to
//! `active`.
//!
//! **The lock pins one control-plane connection** for the operation's length,
//! and that transaction sits idle while the provider works (seconds on Neon).
//! A managed Postgres with `idle_in_transaction_session_timeout` set would kill
//! it mid-operation and mutual exclusion would vanish without an error, so the
//! lock transaction turns that timeout off for itself (`SET LOCAL`, which ends
//! with the transaction). Acceptable for a manual staff operation; not a
//! pattern for a request path.

use chrono::Utc;
use sea_orm::{
    ActiveModelTrait, ActiveValue, ColumnTrait, ConnectionTrait, DatabaseBackend,
    DatabaseTransaction, EntityTrait, QueryFilter, Statement, TransactionTrait,
};
use uuid::Uuid;

use crate::OltpBranch;
use crate::entity::branches::{self as oltp_branches, BranchStatus, Entity as OltpBranches};
use crate::entity::tenants as oltp_tenants;
use crate::provider::ProjectBranch;

use super::{OltpProvisioner, ProvisionerError, seal};
use crate::envelope::Binding;

/// An advisory lock held by an otherwise idle transaction; released when the
/// transaction ends — by [`Self::release`], or by the rollback a drop sends
/// when an error unwinds past it.
pub(super) struct BranchLock(DatabaseTransaction);

impl BranchLock {
    pub(super) async fn release(self) {
        if let Err(e) = self.0.commit().await {
            tracing::warn!("releasing the OLTP branch lock: {e}");
        }
    }
}

/// Scoped to the lock's transaction; the pooled session gets its own setting
/// back when the transaction ends.
const IDLE_TIMEOUT_OFF: &str = "SET LOCAL idle_in_transaction_session_timeout = 0";

/// One lock per `(tenant, kind)`, spread over Postgres' bigint key space. A
/// collision only serializes two unrelated branch operations.
fn lock_key(tenant_row_id: Uuid, kind: OltpBranch) -> i64 {
    fnv_key(&format!("oxy-oltp-branch/{tenant_row_id}/{kind}"))
}

/// One lock per `(tenant, app, environment)`, in the same key space.
fn env_lock_key(tenant_row_id: Uuid, app_id: Uuid, env_name: &str) -> i64 {
    fnv_key(&format!(
        "oxy-oltp-env-branch/{tenant_row_id}/{app_id}/{env_name}"
    ))
}

/// One lock per tenant for the count-then-record of an environment cut, so
/// two cuts cannot both see room for the last branch.
fn env_cap_lock_key(tenant_row_id: Uuid) -> i64 {
    fnv_key(&format!("oxy-oltp-env-branch-cap/{tenant_row_id}"))
}

fn fnv_key(text: &str) -> i64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100_0000_01b3);
    }
    h as i64
}

impl OltpProvisioner {
    /// Wait for, and take, the lock on this tenant's `kind` branch.
    pub(super) async fn lock_branch(
        &self,
        tenant_row_id: Uuid,
        kind: OltpBranch,
    ) -> Result<BranchLock, ProvisionerError> {
        self.lock_on(lock_key(tenant_row_id, kind)).await
    }

    /// Wait for, and take, the lock on one environment's branch.
    pub(super) async fn lock_env_branch(
        &self,
        tenant_row_id: Uuid,
        app_id: Uuid,
        env_name: &str,
    ) -> Result<BranchLock, ProvisionerError> {
        self.lock_on(env_lock_key(tenant_row_id, app_id, env_name))
            .await
    }

    /// Wait for, and take, the lock that serializes the tenant's environment
    /// cuts' cap check. Taken **after** the environment's own lock and held
    /// only for the count and the row it records, never across the provider.
    pub(super) async fn lock_env_cap(
        &self,
        tenant_row_id: Uuid,
    ) -> Result<BranchLock, ProvisionerError> {
        self.lock_on(env_cap_lock_key(tenant_row_id)).await
    }

    async fn lock_on(&self, key: i64) -> Result<BranchLock, ProvisionerError> {
        let txn = self.db.begin().await?;
        // Idle by design while the provider works — see the module header.
        txn.execute_unprepared(IDLE_TIMEOUT_OFF).await?;
        txn.execute_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT pg_advisory_xact_lock($1)",
            [key.into()],
        ))
        .await?;
        Ok(BranchLock(txn))
    }

    pub(super) async fn find_branch(
        &self,
        tenant: &oltp_tenants::Model,
        kind: OltpBranch,
    ) -> Result<Option<oltp_branches::Model>, ProvisionerError> {
        Ok(OltpBranches::find()
            .filter(oltp_branches::Column::TenantRowId.eq(tenant.id))
            .filter(oltp_branches::Column::Kind.eq(kind))
            .one(&self.db)
            .await?)
    }

    /// Which branches the tenant has — kinds only, because an operation that
    /// walks them must re-read each row under its lock, not trust this read.
    pub(super) async fn branch_kinds(
        &self,
        tenant: &oltp_tenants::Model,
    ) -> Result<Vec<OltpBranch>, ProvisionerError> {
        Ok(OltpBranches::find()
            .filter(oltp_branches::Column::TenantRowId.eq(tenant.id))
            .all(&self.db)
            .await?
            .into_iter()
            .map(|row| row.kind)
            .collect())
    }

    /// Recorded as `provisioning` straight after the provider call, so a crash
    /// in the credential step leaves a row the next run finishes — and a crash
    /// BEFORE this insert leaves a branch `create_branch` adopts by name.
    pub(super) async fn insert_branch(
        &self,
        tenant: &oltp_tenants::Model,
        kind: OltpBranch,
        cut: &ProjectBranch,
    ) -> Result<oltp_branches::Model, ProvisionerError> {
        let now = Utc::now();
        let branch_row_id = Uuid::new_v4();
        let mut active = oltp_branches::ActiveModel {
            id: ActiveValue::Set(branch_row_id),
            tenant_row_id: ActiveValue::Set(tenant.id),
            kind: ActiveValue::Set(kind),
            status: ActiveValue::Set(BranchStatus::Provisioning),
            // Read before the copy: a lower bound of what the copy carries.
            platform_schema_version: ActiveValue::Set(tenant.platform_schema_version),
            created_at: ActiveValue::Set(now.into()),
            last_reset_at: ActiveValue::Set(None),
            updated_at: ActiveValue::Set(now.into()),
            ..Default::default()
        };
        apply_cut(&mut active, branch_row_id, cut)?;
        Ok(active.insert(&self.db).await?)
    }

    /// Record a re-cut — only while the row is still `resetting`. The copy
    /// carries production's Oxy-owned objects again, at least
    /// `platform_version`'s (the tenant's, read before the copy).
    pub(super) async fn record_cut(
        &self,
        row: oltp_branches::Model,
        cut: &ProjectBranch,
        platform_version: i32,
    ) -> Result<oltp_branches::Model, ProvisionerError> {
        // Only the columns that change are Set; `update_many().set()` writes
        // exactly those.
        let mut changes = <oltp_branches::ActiveModel as Default>::default();
        apply_cut(&mut changes, row.id, cut)?;
        changes.platform_schema_version = ActiveValue::Set(platform_version);
        changes.last_reset_at = ActiveValue::Set(Some(Utc::now().into()));
        changes.updated_at = ActiveValue::Set(Utc::now().into());
        self.update_if(changes, &row, BranchStatus::Resetting).await
    }

    /// Move `row` to `to` if it is still in the status `row` was read with.
    pub(super) async fn set_status(
        &self,
        row: oltp_branches::Model,
        to: BranchStatus,
    ) -> Result<oltp_branches::Model, ProvisionerError> {
        let expected = row.status;
        let changes = oltp_branches::ActiveModel {
            status: ActiveValue::Set(to),
            updated_at: ActiveValue::Set(Utc::now().into()),
            ..Default::default()
        };
        self.update_if(changes, &row, expected).await
    }

    /// Test seam for the compare-and-set: the only way to hand `set_status` a
    /// stale row is to hold one, which no public path does under the lock.
    #[doc(hidden)]
    pub async fn set_branch_status_for_test(
        &self,
        row: oltp_branches::Model,
        to: BranchStatus,
    ) -> Result<oltp_branches::Model, ProvisionerError> {
        self.set_status(row, to).await
    }

    /// `UPDATE … WHERE id = $id AND status = $expected`, or a typed refusal
    /// naming what the row turned out to be.
    async fn update_if(
        &self,
        changes: oltp_branches::ActiveModel,
        row: &oltp_branches::Model,
        expected: BranchStatus,
    ) -> Result<oltp_branches::Model, ProvisionerError> {
        let result = OltpBranches::update_many()
            .set(changes)
            .filter(oltp_branches::Column::Id.eq(row.id))
            .filter(oltp_branches::Column::Status.eq(expected))
            .exec(&self.db)
            .await?;
        let current = OltpBranches::find_by_id(row.id).one(&self.db).await?;
        match (result.rows_affected, current) {
            (1, Some(updated)) => Ok(updated),
            (_, current) => Err(ProvisionerError::BranchStateChanged {
                branch: row.kind,
                expected: expected.as_str(),
                found: current.map_or("deleted", |r| r.status.as_str()),
            }),
        }
    }

    /// Forget what staging applied to this branch, so it re-migrates.
    pub(super) async fn clear_branch_ledger(
        &self,
        provider_branch_id: &str,
    ) -> Result<(), ProvisionerError> {
        use entity::custom_app_migrations as ledger;
        ledger::Entity::delete_many()
            .filter(ledger::Column::Store.eq(crate::branches::LEDGER_STORE_OLTP))
            .filter(ledger::Column::Target.eq(crate::branches::ledger_target(provider_branch_id)))
            .exec(&self.db)
            .await?;
        Ok(())
    }
}

/// Copy the provider's answer onto the branch row `branch_row_id`, sealing a
/// disclosed owner password bound to that row. `None` stays `None`: that
/// provider's branch shares the tenant's owner, and there is no branch-only
/// secret to keep.
fn apply_cut(
    active: &mut oltp_branches::ActiveModel,
    branch_row_id: Uuid,
    cut: &ProjectBranch,
) -> Result<(), ProvisionerError> {
    active.provider_branch_id = ActiveValue::Set(cut.id.clone());
    active.parent_branch_id = ActiveValue::Set(cut.parent_id.clone());
    active.host = ActiveValue::Set(cut.host.clone());
    active.database_name = ActiveValue::Set(cut.database.name.clone());
    active.owner_role = ActiveValue::Set(cut.owner_role.name.clone());
    active.owner_password_ciphertext = ActiveValue::Set(match &cut.owner_role.password {
        Some(pw) => Some(seal(&Binding::oltp_branch_owner(branch_row_id), pw)?),
        None => None,
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_environment_lock_is_per_app_and_environment() {
        let (t, a, b) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        assert_eq!(env_lock_key(t, a, "dev-x"), env_lock_key(t, a, "dev-x"));
        assert_ne!(env_lock_key(t, a, "dev-x"), env_lock_key(t, a, "dev-y"));
        assert_ne!(env_lock_key(t, a, "dev-x"), env_lock_key(t, b, "dev-x"));
    }

    #[test]
    fn the_lock_is_per_tenant_and_stable() {
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        assert_eq!(
            lock_key(a, OltpBranch::Staging),
            lock_key(a, OltpBranch::Staging)
        );
        assert_ne!(
            lock_key(a, OltpBranch::Staging),
            lock_key(b, OltpBranch::Staging)
        );
    }
}
