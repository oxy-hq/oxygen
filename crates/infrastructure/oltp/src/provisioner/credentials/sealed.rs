//! Where the tenant-level role passwords are sealed and stored: each bound to
//! the row it is kept in (review gap G16, `entity::platform_db::binding`).

use chrono::Utc;
use sea_orm::{ActiveModelTrait, ActiveValue};

use super::super::{OltpProvisioner, ProvisionerError, seal};
use crate::entity::roles as oltp_roles;
use crate::entity::tenants as oltp_tenants;
use crate::envelope::Binding;

/// Where a writer role's sealed password is stored: its `oltp_roles` row,
/// named by the tenant and the role.
pub(super) fn role_at(row: &oltp_roles::Model) -> Binding {
    Binding::oltp_role(row.tenant_row_id, &row.role_name)
}

impl OltpProvisioner {
    /// Seal `password` into the writer's `row` and stamp it rotated.
    pub(super) async fn store_role_password(
        &self,
        row: oltp_roles::Model,
        password: &str,
    ) -> Result<(), ProvisionerError> {
        let sealed = seal(&role_at(&row), password)?;
        let mut active: oltp_roles::ActiveModel = row.into();
        active.password_ciphertext = ActiveValue::Set(sealed);
        active.rotated_at = ActiveValue::Set(Some(Utc::now().into()));
        active.update(&self.db).await?;
        Ok(())
    }

    /// Seal `password` as the tenant's analyst password and store it.
    pub(super) async fn store_analyst_password(
        &self,
        tenant: oltp_tenants::Model,
        password: &str,
    ) -> Result<oltp_tenants::Model, ProvisionerError> {
        let sealed = seal(&Binding::oltp_tenant_analyst(tenant.id), password)?;
        let mut active: oltp_tenants::ActiveModel = tenant.into();
        active.analyst_password_ciphertext = ActiveValue::Set(Some(sealed));
        active.updated_at = ActiveValue::Set(Utc::now().into());
        Ok(active.update(&self.db).await?)
    }
}
