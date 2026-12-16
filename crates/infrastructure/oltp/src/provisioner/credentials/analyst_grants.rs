//! Releasing and re-applying the analyst's grants across a tenant, around a
//! re-mint of the analyst role. Split out of `credentials.rs` to keep it in
//! bounds; the grants themselves are its `grant_analyst_access` and
//! `revoke_analyst_access`.

use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use tracing::info;

use super::super::{OltpProvisioner, ProvisionerError, dsn_for, open};
use super::Strictness;
use super::sealed::role_at;
use crate::entity::roles::{self as oltp_roles, Entity as OltpRoles, WriterKind};
use crate::entity::tenants as oltp_tenants;
use crate::schema::{self, WriterRef};

/// A writer's schema and the connection to it as the writer, from its stored
/// row and sealed password.
fn writer_connection(
    tenant: &oltp_tenants::Model,
    row: &oltp_roles::Model,
) -> Result<(WriterRef, String), ProvisionerError> {
    let writer = match row.writer_kind {
        WriterKind::App => WriterRef::app(&row.writer_name),
        WriterKind::Pipeline => WriterRef::pipeline(&row.writer_name),
    }?;
    let password = open(&role_at(row), &row.password_ciphertext)?;
    let dsn = schema::with_search_path(&dsn_for(tenant, &row.role_name, &password), &writer);
    Ok((writer, dsn))
}

impl OltpProvisioner {
    /// Release every analyst grant across the tenant, so the role can be
    /// dropped.
    ///
    /// Runs before a re-mint. `DROP ROLE` refuses while anything depends on the
    /// role, and the dependency `DROP OWNED BY` cannot clear from the owner's
    /// connection is the `ALTER DEFAULT PRIVILEGES` entry each WRITER created
    /// when the schema was opted into analytics — it belongs to that writer's
    /// default-privilege set, so only that writer can remove it. This connects
    /// as each writer in turn and does exactly that.
    ///
    /// Paired with [`Self::reapply_analyst_grants`], which puts back whatever
    /// the tenant is supposed to hold once the new role exists.
    pub(super) async fn release_analyst_grants(
        &self,
        tenant: &oltp_tenants::Model,
        analyst_role: &str,
    ) -> Result<(), ProvisionerError> {
        let owner_password = self.owner_password(tenant, tenant.org_id)?;
        let owner_dsn = dsn_for(tenant, &tenant.owner_role, &owner_password);

        let rows = OltpRoles::find()
            .filter(oltp_roles::Column::TenantRowId.eq(tenant.id))
            .all(&self.db)
            .await?;

        for row in rows {
            let (writer, writer_dsn) = writer_connection(tenant, &row)?;
            // Unconditional, not gated on stored visibility: this is about what
            // Postgres still HOLDS, not what the tenant chose. A schema opted
            // out after being opted in can retain an entry, and one missed
            // entry is the whole drop refused.
            self.revoke_analyst_access(
                tenant,
                &writer,
                &owner_dsn,
                &writer_dsn,
                analyst_role,
                Strictness::TolerateMissing,
            )
            .await?;
        }
        Ok(())
    }

    /// Re-apply every analyst grant this tenant is supposed to hold.
    ///
    /// Called after the analyst role is re-minted. `mint_role`'s remediation
    /// path DELETES the role through the provider and re-creates it, and
    /// Postgres keys ACL entries on the role OID — so a fresh role with the
    /// same name inherits none of the old one's grants. Every `GRANT SELECT`
    /// `set_analytics_visibility` ever issued is gone, and the analyst comes
    /// back able to authenticate and unable to read anything: `permission
    /// denied` across the org's whole `postgres_managed` path, from a call
    /// whose logs say it succeeded.
    ///
    /// This is the same fix the writer path carries, on the role with more
    /// behind it: a writer re-mint costs one schema, an analyst re-mint costs
    /// every schema at once. `reconcile_grants` repairs it, but that is
    /// reachable only from `migrator::apply_to_org`, so neither `provision` nor
    /// the console ever ran it.
    pub(super) async fn reapply_analyst_grants(
        &self,
        tenant: &oltp_tenants::Model,
        analyst_role: &str,
    ) -> Result<(), ProvisionerError> {
        let owner_password = self.owner_password(tenant, tenant.org_id)?;
        let owner_dsn = dsn_for(tenant, &tenant.owner_role, &owner_password);

        let rows = OltpRoles::find()
            .filter(oltp_roles::Column::TenantRowId.eq(tenant.id))
            .all(&self.db)
            .await?;

        for row in rows {
            // The STORED choice, falling back to the kind's default only when
            // nobody has made one — the same rule `reconcile_grants` follows.
            // Re-deriving unconditionally would reinstate a grant an operator
            // revoked.
            if !crate::migrator::effective_visibility(row.analytics_visible, &row.writer_kind) {
                continue;
            }
            let (writer, writer_dsn) = writer_connection(tenant, &row)?;
            self.grant_analyst_access(tenant, &writer, &owner_dsn, &writer_dsn, analyst_role)
                .await?;
            info!(schema = %writer.schema_name(), "re-applied analyst grants after re-mint");
        }
        Ok(())
    }
}
